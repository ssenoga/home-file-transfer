use crate::{
    Share,
    storage::{Bundle, Storage},
};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, SystemTime},
};
use uuid::Uuid;

#[derive(Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Folders {
    pub share: Vec<PathBuf>,
    pub photos: Vec<PathBuf>,
}

impl Folders {
    pub fn load(dir: &Path) -> io::Result<Self> {
        match fs::read(dir.join("folders.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn roots(&self, dir: &Path) -> io::Result<Vec<(PathBuf, bool)>> {
        let data = dir.canonicalize()?;
        let mut roots: Vec<(PathBuf, bool)> = Vec::new();
        for (paths, photos) in [(&self.share, false), (&self.photos, true)] {
            for path in paths {
                if !path.is_absolute() || !path.symlink_metadata()?.is_dir() {
                    return Err(io::Error::other(
                        "Choose an absolute path to a real folder.",
                    ));
                }
                let root = path.canonicalize()?;
                if root.starts_with(&data)
                    || data.starts_with(&root)
                    || roots
                        .iter()
                        .any(|(other, _)| other.starts_with(&root) || root.starts_with(other))
                {
                    return Err(io::Error::other(
                        "Choose separate folders outside HomeDrop storage.",
                    ));
                }
                roots.push((root, photos));
            }
        }
        Ok(roots)
    }

    #[cfg(any(feature = "desktop", test))]
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        self.roots(dir)?;
        crate::access::replace(dir, "folders.json", &serde_json::to_vec_pretty(self)?)
    }
}

fn walk(
    dir: &Path,
    data: &Path,
    visit: &mut impl FnMut(&Path, &fs::Metadata) -> io::Result<()>,
) -> io::Result<()> {
    let data = data.canonicalize()?;
    #[cfg(unix)]
    let storage = data.metadata()?;
    let mut todo = vec![dir.canonicalize()?];
    while let Some(folder) = todo.pop() {
        #[cfg(unix)]
        {
            // Bind mounts can expose the host directory under a second path.
            use std::os::unix::fs::MetadataExt;
            let meta = folder.metadata()?;
            if (meta.dev(), meta.ino()) == (storage.dev(), storage.ino()) {
                return Err(io::Error::other("Source includes HomeDrop storage"));
            }
        }
        if folder == data || folder.canonicalize()? != folder {
            return Err(io::Error::other("Unsafe source directory"));
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let meta = entry.metadata()?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                // Skip junctions and other reparse points, including directory links.
                if meta.file_attributes() & 0x400 != 0 {
                    continue;
                }
            }
            if meta.is_dir() {
                todo.push(entry.path())
            } else if meta.is_file() {
                visit(&entry.path(), &meta)?
            }
        }
    }
    Ok(())
}

pub fn load_photos(dir: &Path, store: &mut Storage) -> io::Result<()> {
    let archive = dir.join("photos");
    if !archive.try_exists()? {
        return Ok(());
    }
    if !archive.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Invalid photo archive"));
    }
    walk(&archive, dir, &mut |path, meta| {
        store.used += meta.len();
        if let Some((hash, _)) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.split_once('-'))
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            store.photos.insert(hash.to_owned());
        }
        Ok(())
    })
}

pub(crate) fn hash_copy(mut file: impl Read, mut out: impl Write) -> io::Result<String> {
    let mut digest = Context::new(&SHA256);
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
    }
    Ok(digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn directory(path: &Path) -> io::Result<()> {
    if let Err(e) = fs::create_dir(path)
        && (e.kind() != io::ErrorKind::AlreadyExists || !path.symlink_metadata()?.is_dir())
    {
        return Err(e);
    }
    Ok(())
}

fn import(
    s: &Share,
    config: &Folders,
    path: &Path,
    photos: bool,
    len: u64,
    modified: SystemTime,
) -> io::Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("Invalid filename"))?;
    let id = format!("{}-f-{name}", Uuid::new_v4());
    if len > 8 << 30 || !crate::valid(&id) || id.len() > 255 {
        return Err(io::Error::other("File exceeds the size or filename limit"));
    }
    if path.canonicalize()? != path {
        return Err(io::Error::other("Source path changed"));
    }
    let mut file = File::open(path)?;
    let digest = hash_copy((&mut file).take(len), io::sink())?;
    let markers = s.dir.join("auto-shared");
    let marker = markers.join(&digest);
    if photos {
        if s.storage.lock().unwrap().photos.contains(&digest) {
            return Ok(());
        }
    } else if marker.try_exists()? {
        return Ok(());
    }
    {
        let mut store = s.storage.lock().unwrap();
        store
            .check_space(len)
            .map_err(|_| io::Error::other("Insufficient HomeDrop storage"))?;
        store.used += len;
    }
    let result = (|| {
        let mut tmp = tempfile::NamedTempFile::new_in(&s.dir)?;
        file.rewind()?;
        let copied = hash_copy(file.take(len), &mut tmp)?;
        let after = path.symlink_metadata()?;
        if !after.is_file()
            || path.canonicalize()? != path
            || copied != digest
            || tmp.as_file().metadata()?.len() != len
            || after.len() != len
            || after.modified()? != modified
            || Folders::load(&s.dir)? != *config
        {
            return Err(io::Error::other(
                "Source or folder settings changed during import",
            ));
        }
        tmp.as_file().sync_all()?;
        if photos {
            let seconds = match modified.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(age) => age.as_secs() as i64,
                Err(e) => {
                    -(e.duration().as_secs() as i64) - i64::from(e.duration().subsec_nanos() != 0)
                }
            };
            let date = time::OffsetDateTime::from_unix_timestamp(seconds)
                .map_err(io::Error::other)?
                .date();
            let archive = s.dir.join("photos");
            directory(&archive)?;
            let day = archive.join(date.to_string());
            directory(&day)?;
            let filename = if name.len() <= 190 {
                format!("{digest}-{name}")
            } else {
                format!(
                    "{digest}-photo.{}",
                    path.extension().unwrap().to_string_lossy()
                )
            };
            tmp.persist_noclobber(day.join(filename))?;
            s.storage.lock().unwrap().photos.insert(digest);
        } else {
            directory(&markers)?;
            let group = Bundle {
                sender: "Host".into(),
                ..Default::default()
            };
            group.save(&s.dir, &id)?;
            if let Err(e) = File::create_new(&marker) {
                Bundle::clear(&s.dir, &id);
                return Err(e);
            }
            if let Err(e) = tmp.persist_noclobber(s.dir.join(&id)) {
                Bundle::clear(&s.dir, &id);
                fs::remove_file(marker)?;
                return Err(e.error);
            }
            s.revision.fetch_add(1, Ordering::Release);
        }
        Ok(())
    })();
    if result.is_err() {
        s.storage.lock().unwrap().used -= len;
    }
    result
}

type Seen = HashMap<PathBuf, (bool, u64, SystemTime)>;

fn scan(s: &Share, seen: &mut Seen) -> io::Result<()> {
    let config = Folders::load(&s.dir)?;
    let mut next = Seen::new();
    let mut failure = None;
    for (root, photos) in config.roots(&s.dir)? {
        walk(&root, &s.dir, &mut |path, meta| {
            if photos
                && !matches!(
                    path.extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "dng"
                )
            {
                return Ok(());
            }
            let modified = meta.modified()?;
            let stamp = (photos, meta.len(), modified);
            if seen.get(path) != Some(&stamp) {
                if !modified
                    .elapsed()
                    .is_ok_and(|age| age >= Duration::from_secs(10))
                {
                    return Ok(());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() > 1 {
                        return Ok(());
                    }
                }
                if let Err(e) = import(s, &config, path, photos, meta.len(), modified) {
                    failure.get_or_insert(e);
                    return Ok(());
                }
            }
            next.insert(path.to_owned(), stamp);
            Ok(())
        })?;
    }
    *seen = next;
    failure.map_or(Ok(()), Err)
}

pub fn schedule(s: Share) {
    tokio::spawn(async move {
        let mut seen = Seen::new();
        loop {
            let host = s.clone();
            seen = tokio::task::spawn_blocking(move || {
                let error = scan(&host, &mut seen).err();
                if let Some(e) = &error {
                    eprintln!("Cannot scan automatic folders: {e}")
                }
                host.storage.lock().unwrap().folder_error = error;
                seen
            })
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_inbox;

    fn source(path: &Path, bytes: &[u8], day: u64) {
        fs::write(path, bytes).unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86400))
            .unwrap();
    }

    fn host(dir: &Path) -> Share {
        let host = Share::new(dir.to_owned(), "code".into(), "test".into());
        *host.storage.lock().unwrap() = Storage::load(dir).unwrap();
        host
    }

    #[test]
    fn automatic_imports_survive_restart_and_respect_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let shared = tmp.path().join("public");
        let camera = tmp.path().join("private");
        for dir in [&data, &shared, &camera] {
            fs::create_dir(dir).unwrap();
        }
        fs::create_dir(shared.join("nested")).unwrap();
        let path = shared.join("nested/report.txt");
        source(&path, b"first", 1);
        source(&shared.join(".secret"), b"secret", 1);
        source(&camera.join("a.JPG"), b"photo", 1);
        source(&camera.join("skip.pdf"), b"secret", 1);
        #[cfg(unix)]
        {
            fs::hard_link(camera.join("skip.pdf"), shared.join("hard-link")).unwrap();
            std::os::unix::fs::symlink(&camera, shared.join("link")).unwrap();
            std::os::unix::fs::symlink(camera.join("skip.pdf"), shared.join("alias")).unwrap();
        }
        let s = host(&data);
        let mut seen = Seen::new();
        scan(&s, &mut seen).unwrap();
        assert!(read_inbox(&data).unwrap().is_empty());
        Folders {
            share: vec![shared.clone()],
            photos: vec![camera.clone()],
        }
        .save(&data)
        .unwrap();
        let revision = s.revision.load(Ordering::Acquire);
        scan(&s, &mut seen).unwrap();
        assert_eq!(s.revision.load(Ordering::Acquire), revision + 1);
        let items = read_inbox(&data).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].id.ends_with("-f-report.txt"));
        assert_eq!(items[0].group.as_ref().unwrap().sender, "Host");
        assert_eq!(fs::read(data.join(&items[0].id)).unwrap(), b"first");
        let day = data.join("photos/1970-01-02");
        let copy = fs::read_dir(&day).unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::read(&copy).unwrap(), b"photo");
        assert_eq!(s.storage.lock().unwrap().used, 10);
        source(&camera.join("copy.png"), b"photo", 2);
        source(&shared.join("renamed.txt"), b"first", 2);
        scan(&s, &mut seen).unwrap();
        assert_eq!(s.storage.lock().unwrap().used, 10);
        assert!(!data.join("photos/1970-01-03").exists());
        s.storage
            .lock()
            .unwrap()
            .remove(&data.join(&items[0].id))
            .unwrap();
        let s = host(&data);
        let mut seen = Seen::new();
        scan(&s, &mut seen).unwrap();
        assert!(read_inbox(&data).unwrap().is_empty());
        assert_eq!(s.storage.lock().unwrap().used, 5);
        source(&path, b"later", 3);
        source(&camera.join("a.JPG"), b"other", 3);
        scan(&s, &mut seen).unwrap();
        assert_eq!(read_inbox(&data).unwrap().len(), 1);
        assert_eq!(s.storage.lock().unwrap().photos.len(), 2);
        assert_eq!(Storage::load(&data).unwrap().used, 15);
        assert_eq!(fs::read(&copy).unwrap(), b"photo");
        assert_eq!(fs::read(&path).unwrap(), b"later");
        Folders::default().save(&data).unwrap();
        source(&path, b"disabled", 4);
        scan(&s, &mut seen).unwrap();
        assert_eq!(read_inbox(&data).unwrap().len(), 1);
    }

    #[test]
    fn invalid_roots_and_failed_imports_never_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("source");
        let data = tmp.path().join("data");
        for dir in [&root, &data] {
            fs::create_dir(dir).unwrap();
        }
        for path in [tmp.path(), &data, &root, Path::new("relative")] {
            assert!(
                Folders {
                    share: vec![path.into()],
                    photos: vec![root.clone()]
                }
                .save(&data)
                .is_err()
            );
        }
        let s = host(&data);
        let mut seen = Seen::new();
        source(&root.join("test.txt"), b"large", 1);
        Folders {
            share: vec![root],
            photos: vec![],
        }
        .save(&data)
        .unwrap();
        s.storage.lock().unwrap().limit = 3;
        assert!(scan(&s, &mut seen).is_err());
        s.storage.lock().unwrap().limit = 0;
        fs::write(data.join("auto-shared"), b"blocked").unwrap();
        assert!(scan(&s, &mut seen).is_err());
        assert_eq!(s.storage.lock().unwrap().used, 0);
        assert!(read_inbox(&data).unwrap().is_empty());
        fs::remove_file(data.join("auto-shared")).unwrap();
        scan(&s, &mut seen).unwrap();
        assert_eq!(s.storage.lock().unwrap().used, 5);
        assert_eq!(read_inbox(&data).unwrap().len(), 1);
    }
}
