//! Offline migration. Only explicitly recognized content can become a restored file.
use crate::{folders::hash_copy, storage::Bundle};
use age::{pq::Identity, secrecy::ExposeSecret};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::Path,
    time::SystemTime,
};

const MAGIC: &[u8] = b"HomeDrop migration 1\n";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    size: u64,
    modified: SystemTime,
    bundle: Option<String>,
    caption: String,
}

#[derive(Default, Debug, PartialEq)]
struct Summary {
    shared: u64,
    photos: u64,
    markers: u64,
    expired: u64,
    bytes: u64,
}

fn invalid() -> io::Error {
    io::Error::other("Invalid or incomplete HomeDrop archive")
}

fn fresh(path: &Path) -> io::Result<&Path> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Choose a new destination",
            ));
        }
    }
    Ok(path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new(".")))
}

fn keygen(path: &Path) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(fresh(path)?)?;
    writeln!(tmp, "{}", Identity::generate().to_string().expose_secret())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn key(path: &Path) -> io::Result<Identity> {
    let mut text = String::new();
    File::open(path)?.take(4096).read_to_string(&mut text)?;
    let text = age::secrecy::SecretString::from(text);
    text.expose_secret()
        .trim()
        .parse()
        .map_err(|_| io::Error::other("Invalid recovery key file"))
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_entry(entry: &Entry, summary: &mut Summary) -> io::Result<bool> {
    if entry.name.contains(['\\', '\0']) || entry.size > 8 << 30 {
        return Err(invalid());
    }
    let parts: Vec<_> = entry.name.split('/').collect();
    match parts.as_slice() {
        [id] if crate::valid(id) && !crate::delivery::personal(id) && id.len() <= 255 => {
            if crate::expired(id) {
                summary.expired += 1;
                return Ok(false);
            }
            if entry
                .bundle
                .as_ref()
                .is_some_and(|v| v.len() != 36 || uuid::Uuid::try_parse(v).is_err())
                || entry.caption.chars().count() > 120
                || entry.caption.chars().any(char::is_control)
                || (entry.bundle.is_none() && !entry.caption.is_empty())
                || (crate::is_note(id) && entry.size > crate::NOTE_LIMIT)
            {
                return Err(invalid());
            }
            summary.shared += 1;
        }
        ["photos", day, file]
            if day.len() == 10
                && day.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
                && file.len() <= 255
                && !file.contains(':')
                && !file.chars().any(char::is_control)
                && file
                    .split_once('-')
                    .is_some_and(|(hash, name)| is_hash(hash) && !name.is_empty()) =>
        {
            summary.photos += 1;
        }
        ["auto-shared", hash] if is_hash(hash) && entry.size == 0 => summary.markers += 1,
        _ => return Err(invalid()),
    }
    summary.bytes = summary.bytes.checked_add(entry.size).ok_or_else(invalid)?;
    Ok(true)
}

fn regular(path: &Path) -> io::Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid());
        }
    }
    Ok(meta)
}

fn entries(dir: &Path, mut output: Option<&mut dyn Write>) -> io::Result<Summary> {
    let mut summary = Summary::default();
    let mut add = |name: String, group: Bundle| -> io::Result<()> {
        let path = dir.join(&name);
        let meta = regular(&path)?;
        let entry = Entry {
            name,
            size: meta.len(),
            modified: meta.modified()?,
            bundle: group.bundle,
            caption: group.caption,
        };
        if !check_entry(&entry, &mut summary)? {
            return Ok(());
        }
        let Some(out) = output.as_deref_mut() else {
            return Ok(());
        };
        let header = serde_json::to_vec(&entry)?;
        out.write_all(&(header.len() as u32).to_le_bytes())?;
        out.write_all(&header)?;
        let digest = hash_copy(File::open(&path)?.take(entry.size), &mut *out)?;
        let after = regular(&path)?;
        if after.len() != entry.size || after.modified()? != entry.modified {
            return Err(io::Error::other("Source changed during export"));
        }
        out.write_all(digest.as_bytes())
    };
    for file in fs::read_dir(dir)? {
        let file = file?;
        let name = file.file_name().into_string().map_err(|_| invalid())?;
        if crate::valid(&name) && !crate::delivery::personal(&name) {
            let sidecar = dir.join(Bundle::name(&name));
            if sidecar.try_exists()? {
                regular(&sidecar)?;
            }
            let group = Bundle::load(dir, &name)?.unwrap_or_default();
            if group.delivery.is_none() {
                add(name, group)?;
            }
        } else if matches!(name.as_str(), "photos" | "auto-shared") {
            if !file.file_type()?.is_dir() {
                return Err(invalid());
            }
            for child in fs::read_dir(file.path())? {
                let child = child?;
                let sub = child.file_name().into_string().map_err(|_| invalid())?;
                if name == "photos" {
                    if !child.file_type()?.is_dir() {
                        return Err(invalid());
                    }
                    for photo in fs::read_dir(child.path())? {
                        let leaf = photo?.file_name().into_string().map_err(|_| invalid())?;
                        add(format!("photos/{sub}/{leaf}"), Bundle::default())?;
                    }
                } else {
                    add(format!("auto-shared/{sub}"), Bundle::default())?;
                }
            }
        }
    }
    Ok(summary)
}

fn unpack(input: impl Read, key: &Identity, dir: Option<&Path>) -> io::Result<Summary> {
    let decoder = age::Decryptor::new(input).map_err(io::Error::other)?;
    let mut reader = decoder
        .decrypt(std::iter::once(key as &dyn age::Identity))
        .map_err(io::Error::other)?;
    let mut magic = [0; MAGIC.len()];
    reader.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(invalid());
    }
    let mut summary = Summary::default();
    let mut names = HashSet::new();
    loop {
        let mut size = [0; 4];
        reader.read_exact(&mut size)?;
        let len = u32::from_le_bytes(size) as usize;
        if len == 0 {
            break;
        }
        if len > 8192 {
            return Err(invalid());
        }
        let mut header = vec![0; len];
        reader.read_exact(&mut header)?;
        let entry: Entry = serde_json::from_slice(&header)?;
        let restore = check_entry(&entry, &mut summary)?;
        if !names.insert(entry.name.clone()) {
            return Err(invalid());
        }
        let file = if let Some(dir) = dir.filter(|_| restore) {
            let path = dir.join(&entry.name);
            fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
            Some(File::create_new(path)?)
        } else {
            None
        };
        let mut stream = (&mut reader).take(entry.size);
        let hash = match &file {
            Some(f) => hash_copy(&mut stream, f)?,
            None => hash_copy(&mut stream, io::sink())?,
        };
        if stream.limit() != 0 {
            return Err(invalid());
        }
        let mut expected = [0; 64];
        reader.read_exact(&mut expected)?;
        if expected != hash.as_bytes()
            || (entry.name.starts_with("photos/")
                && !entry.name.rsplit('/').next().unwrap().starts_with(&hash))
        {
            return Err(invalid());
        }
        if let (Some(file), Some(dir)) = (file, dir) {
            file.set_modified(entry.modified)?;
            file.sync_all()?;
            if entry.bundle.is_some() && crate::valid(&entry.name) {
                Bundle {
                    bundle: entry.bundle,
                    caption: entry.caption,
                    ..Default::default()
                }
                .save(dir, &entry.name)?;
            }
        }
    }
    if reader.read(&mut [0])? != 0 {
        return Err(invalid());
    }
    Ok(summary)
}

fn export(dir: &Path, archive: &Path, key: &Identity) -> io::Result<(Summary, String)> {
    if !dir.is_dir() {
        return Err(io::Error::other("Inbox not found"));
    }
    let _lock = crate::lock_store(dir)?;
    let parent = fresh(archive)?;
    if parent.canonicalize()?.starts_with(dir.canonicalize()?) {
        return Err(io::Error::other("Export outside the inbox"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let recipient = key.to_public();
    let encoder = age::Encryptor::with_recipients(std::iter::once(&recipient as _))
        .map_err(io::Error::other)?;
    let mut out = encoder.wrap_output(&mut tmp)?;
    out.write_all(MAGIC)?;
    entries(dir, Some(&mut out))?;
    out.write_all(&0u32.to_le_bytes())?;
    out.finish()?;
    tmp.as_file().sync_all()?;
    let summary = unpack(tmp.reopen()?, key, None)?;
    let digest = hash_copy(tmp.reopen()?, io::sink())?;
    tmp.persist_noclobber(archive)?;
    Ok((summary, digest))
}

fn inspect(
    archive: &Path,
    key: &Identity,
    restore: Option<(&str, &Path)>,
) -> io::Result<(Summary, String)> {
    let mut input = File::open(archive)?;
    let digest = hash_copy(&mut input, io::sink())?;
    input.rewind()?;
    let summary = if let Some((expected, dest)) = restore {
        if expected != digest {
            return Err(io::Error::other("Archive SHA-256 mismatch"));
        }
        let mut staging = tempfile::Builder::new();
        staging.prefix(".homedrop-restore-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staging.permissions(fs::Permissions::from_mode(0o700));
        }
        let tmp = staging.tempdir_in(fresh(dest)?)?;
        let result = unpack(&mut input, key, Some(tmp.path()))?;
        File::create_new(tmp.path().join(".homedrop-volume"))?;
        fresh(dest)?;
        fs::rename(tmp.path(), dest)?;
        let _ = tmp.keep();
        result
    } else {
        unpack(input, key, None)?
    };
    Ok((summary, digest))
}

pub fn run(args: &[OsString]) -> io::Result<()> {
    let usage = || {
        io::Error::other(
            "Usage: migrate plan | keygen KEY | export KEY ARCHIVE | preview KEY ARCHIVE | restore KEY ARCHIVE SHA256 NEW_DIRECTORY",
        )
    };
    let Some((op, rest)) = args.split_first() else {
        return Err(usage());
    };
    let (summary, digest) = match (op.to_str(), rest) {
        (Some("plan"), []) => {
            let dir = crate::data_dir()?;
            let _lock = crate::lock_store(&dir)?;
            let plan = entries(&dir, None)?;
            println!(
                "Would export {} shared items, {} private photos, {} duplicate records, {} bytes. Skipping {} expired items.",
                plan.shared, plan.photos, plan.markers, plan.bytes, plan.expired
            );
            println!(
                "Excluded: access credentials, personal deliveries, deleted items, unfinished uploads and host settings."
            );
            return Ok(());
        }
        (Some("keygen"), [file]) => return keygen(Path::new(file)),
        (Some("export"), [file, archive]) => export(
            &crate::data_dir()?,
            Path::new(archive),
            &key(Path::new(file))?,
        )?,
        (Some("preview"), [file, archive]) => {
            inspect(Path::new(archive), &key(Path::new(file))?, None)?
        }
        (Some("restore"), [file, archive, expected, dest]) => inspect(
            Path::new(archive),
            &key(Path::new(file))?,
            Some((expected.to_str().ok_or_else(usage)?, Path::new(dest))),
        )?,
        _ => return Err(usage()),
    };
    println!(
        "Verified {} shared items, {} private photos, {} duplicate records, {} bytes. Skipped {} expired items.",
        summary.shared, summary.photos, summary.markers, summary.bytes, summary.expired
    );
    println!("SHA-256 {digest}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn encrypted_migration_keeps_content_and_leaves_access_behind() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("host");
        fs::create_dir(&dir)?;
        let keypath = root.path().join("key");
        keygen(&keypath)?;
        assert!(keygen(&keypath).is_err());
        let identity = key(&keypath)?;
        let archive = root.path().join("backup.age");
        let dest = root.path().join("restored");
        let id = format!("{}-f-hello.txt", Uuid::new_v4());
        let note = format!("{}-t", Uuid::new_v4());
        fs::write(dir.join(&id), vec![4; 160000])?;
        fs::write(dir.join(&note), "test message")?;
        let group = Bundle {
            bundle: Some(Uuid::new_v4().to_string()),
            caption: "Holiday".into(),
            sender: "sensitive identifier".into(),
            ..Default::default()
        };
        group.save(&dir, &id)?;
        let photo = crate::access::digest("photo");
        let photo_path = format!("photos/2025-01-01/{photo}-one.jpg");
        fs::create_dir_all(dir.join("photos/2025-01-01"))?;
        fs::write(dir.join(&photo_path), "photo")?;
        fs::create_dir(dir.join("auto-shared"))?;
        fs::write(dir.join("auto-shared").join(&photo), "")?;
        let private = format!("{}-p-secret", Uuid::new_v4());
        let expired = format!("{}-t-1000000000000", Uuid::new_v4());
        let excluded = [
            "code",
            "devices.json",
            "tls-192.168.1.2.pem",
            "folders.json",
            "language",
            "limit-gib",
            "partial.part",
            &private,
            &expired,
        ];
        for name in excluded {
            fs::write(dir.join(name), "sensitive identifier")?
        }
        let plan = entries(&dir, None)?;
        assert_eq!(
            (plan.shared, plan.photos, plan.markers, plan.expired),
            (2, 1, 1, 1)
        );
        let lock = crate::lock_store(&dir)?;
        assert!(export(&dir, &archive, &identity).is_err());
        drop(lock);
        let (summary, digest) = export(&dir, &archive, &identity)?;
        assert_eq!(
            (
                summary.shared,
                summary.photos,
                summary.markers,
                summary.bytes
            ),
            (2, 1, 1, 160017)
        );
        assert!(export(&dir, &archive, &identity).is_err());
        assert!(
            !fs::read(&archive)?
                .windows(12)
                .any(|w| w == b"test message")
        );
        assert!(inspect(&archive, &Identity::generate(), None).is_err());
        assert_eq!(
            inspect(&archive, &identity, None)?,
            (summary, digest.clone())
        );
        assert!(inspect(&archive, &identity, Some(("wrong", &dest))).is_err());
        assert!(!dest.exists());
        inspect(&archive, &identity, Some((&digest, &dest)))?;
        assert!(inspect(&archive, &identity, Some((&digest, &dest))).is_err());
        for name in excluded {
            assert!(!dest.join(name).exists())
        }
        assert_eq!(fs::read(dest.join(&id))?, fs::read(dir.join(&id))?);
        assert_eq!(fs::read(dest.join(&note))?, b"test message");
        assert_eq!(fs::read(dest.join(photo_path))?, b"photo");
        assert!(dest.join("auto-shared").join(photo).is_file());
        let restored = Bundle::load(&dest, &id)?.unwrap();
        assert_eq!(restored.caption, group.caption);
        assert_eq!(restored.bundle, group.bundle);
        assert!(restored.sender.is_empty());
        assert_eq!(crate::storage::Storage::load(&dest)?.used, 160017);
        assert_eq!(crate::read_inbox(&dest)?.len(), 2);
        let mut bytes = fs::read(&archive)?;
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&archive, &bytes)?;
        let bad_digest = hash_copy(&bytes[..], io::sink())?;
        let rejected = root.path().join("rejected");
        assert!(inspect(&archive, &identity, Some((&bad_digest, &rejected))).is_err());
        assert!(!rejected.exists());
        Ok(())
    }

    #[test]
    fn archive_paths_are_allowlisted() {
        for name in [
            "code",
            "devices.json",
            "../code",
            "/private",
            "auto-shared/../code",
            "photos/2025-01-01/../../code",
            "photos\\secret",
            &format!("{}-n", Uuid::new_v4()),
        ] {
            let entry = Entry {
                name: name.into(),
                size: 0,
                modified: SystemTime::now(),
                bundle: None,
                caption: String::new(),
            };
            assert!(check_entry(&entry, &mut Summary::default()).is_err());
        }
    }
}
