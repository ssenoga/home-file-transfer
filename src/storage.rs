use crate::{Share, Status, access, disk, valid};
use axum::{
    Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::atomic::Ordering,
    time::Duration,
};
use uuid::Uuid;

pub const CHUNK: u64 = 4 << 20;
pub const GIB: u64 = 1 << 30;

#[derive(Default)]
pub struct Storage {
    pub used: u64,
    pub pending: u64,
    pub photos: std::collections::HashSet<String>,
    pub folder_error: Option<io::Error>,
    timed: std::collections::BTreeSet<(u64, String)>,
    pub limit: u64,
    pub keep_days: Option<u32>,
    pub trash: crate::trash::Trash,
}

fn partial(name: &str) -> bool {
    name.strip_suffix(".part").is_some_and(|id| {
        (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            || (id.len() == 36 && Uuid::try_parse(id).is_ok())
    })
}

pub fn expire_items(s: &Share) {
    let mut store = s.storage.lock().unwrap();
    let now = crate::trash::now();
    let due: Vec<_> = store
        .timed
        .iter()
        .take_while(|(end, _)| *end <= now)
        .map(|(_, id)| id.clone())
        .collect();
    if !due.is_empty() {
        for id in due {
            if let Err(e) = store.remove(&s.dir.join(&id)) {
                if e.kind() == io::ErrorKind::NotFound {
                    store.untrack(&id);
                } else {
                    eprintln!("Could not expire item: {e}");
                }
            }
        }
        s.revision.fetch_add(1, Ordering::Release);
    }
}

impl Storage {
    pub fn track(&mut self, id: &str, expires: Option<u64>) {
        if let Some(time) = expires {
            self.timed.insert((time, id.to_owned()));
        }
    }
    pub fn untrack(&mut self, id: &str) {
        if crate::delivery::personal(id) {
            self.timed.retain(|(_, key)| key != id);
        } else if let Some(time) = crate::deadline(id) {
            self.timed.remove(&(time, id.to_owned()));
        }
    }
    pub fn check_space(&self, additional: u64) -> Result<(), Status> {
        if self.limit != 0 && self.used + additional > self.limit {
            return Err(Status::INSUFFICIENT_STORAGE);
        }
        Ok(())
    }

    pub fn load(dir: &Path) -> io::Result<Self> {
        let mut storage = Self::default();
        crate::folders::load_photos(dir, &mut storage)?;
        let path = dir.join("limit-gib");
        if path.try_exists()? {
            storage.limit = fs::read_to_string(path)?
                .trim()
                .parse::<u32>()
                .map_err(io::Error::other)? as u64
                * GIB;
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with("trash-") && item.file_type()?.is_dir() {
                storage.used += storage.trash.load_entry(dir, name)?;
                continue;
            }
            if !(valid(&name) || partial(&name)) || !item.file_type()?.is_file() {
                continue;
            }
            let len = item.metadata()?.len();
            let group = if crate::delivery::personal(&name) {
                Bundle::load(dir, &name)?
            } else {
                None
            };
            storage.track(&name, expiry(&name, group.as_ref()));
            storage.used += len;
            if partial(&name) {
                storage.pending += len;
            }
        }
        Ok(storage)
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn set_limit(&mut self, dir: &Path, gib: u32) -> io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        write!(tmp, "{gib}")?;
        tmp.persist(dir.join("limit-gib"))?;
        self.limit = u64::from(gib) * GIB;
        Ok(())
    }
    pub fn remove(&mut self, path: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
        fs::remove_file(path)?;
        if let Some(id) = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|id| valid(id))
        {
            if !path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n.to_string_lossy().starts_with("trash-"))
            {
                self.untrack(id);
            }
            Bundle::clear(path.parent().unwrap(), id);
        }
        self.used = self.used.saturating_sub(meta.len());
        if path
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(partial)
        {
            self.pending = self.pending.saturating_sub(meta.len());
        }
        Ok(())
    }
    pub fn clear(&mut self, dir: &Path, age: Duration) -> io::Result<()> {
        for item in fs::read_dir(dir)? {
            let item = item?;
            if partial(&item.file_name().to_string_lossy())
                && item.file_type()?.is_file()
                && item
                    .metadata()?
                    .modified()?
                    .elapsed()
                    .is_ok_and(|elapsed| elapsed >= age)
            {
                self.remove(&item.path())?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Bundle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<crate::delivery::Delivery>,
    #[serde(default)]
    pub sender: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
    pub caption: String,
}

pub fn expiry(id: &str, group: Option<&Bundle>) -> Option<u64> {
    group
        .and_then(|g| g.delivery.as_ref())
        .map(|d| d.expires)
        .or_else(|| crate::deadline(id))
}

impl Bundle {
    pub(crate) fn name(id: &str) -> String {
        format!("bundle-{}.json", access::digest(id))
    }

    pub fn load(dir: &Path, id: &str) -> io::Result<Option<Self>> {
        match fs::read(dir.join(Self::name(id))) {
            Ok(data) => Ok(Some(serde_json::from_slice(&data)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, dir: &Path, id: &str) -> io::Result<()> {
        access::replace(dir, &Self::name(id), &serde_json::to_vec(self)?)
    }

    pub fn clear(dir: &Path, id: &str) {
        if let Err(e) = fs::remove_file(dir.join(Self::name(id)))
            && e.kind() != io::ErrorKind::NotFound
        {
            eprintln!("Could not remove bundle metadata: {e}");
        }
    }
}

// Write the caption before publishing the file, including on restore.
pub fn publish(source: &Path, dir: &Path, id: &str, group: Option<&Bundle>) -> io::Result<()> {
    if let Some(group) = group {
        group.save(dir, id)?;
    }
    if let Err(e) = fs::rename(source, dir.join(id)) {
        if group.is_some() {
            Bundle::clear(dir, id);
        }
        return Err(e);
    }
    if group.is_some() && source.parent() != Some(dir) {
        Bundle::clear(source.parent().unwrap(), id);
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Transfer {
    pub to: Option<String>,
    pub id: String,
    pub name: String,
    pub total: u64,
    #[serde(default)]
    pub offset: u64,
    pub bundle: Option<String>,
    #[serde(default)]
    pub caption: String,
}

impl Transfer {
    // A partial or completed personal upload can only be resumed by this pair.
    fn bind(&mut self, session: &crate::Session) -> Result<(), Status> {
        if let Some(to) = &self.to {
            self.destination()?;
            let key = access::digest(&format!(
                "{}:{}:{}:{}:{}",
                session.address, to, self.id, self.total, self.name
            ));
            self.id = Uuid::try_parse(&key[..32]).unwrap().to_string();
        }
        Ok(())
    }

    // Unbound UUID-only partials still count toward the quota but cannot be resumed safely.
    fn part_name(&self) -> String {
        let prefix = if self.to.is_some() { "personal:" } else { "" };
        let key = access::digest(&format!("{prefix}{}:{}:{}", self.id, self.total, self.name));
        format!("{key}.part")
    }

    fn destination(&self) -> Result<String, Status> {
        let kind = if self.to.is_some() { "p" } else { "f" };
        let name = format!("{}-{kind}-{}", self.id, self.name);
        if self.id.len() != 36 || !valid(&name) || name.len() > 255 {
            return Err(Status::BAD_REQUEST);
        }
        if self
            .bundle
            .as_ref()
            .is_some_and(|id| id.len() != 36 || Uuid::try_parse(id).is_err())
            || self.bundle.is_none() && !self.caption.is_empty()
            || self.caption.chars().count() > 120
            || self.caption.chars().any(char::is_control)
        {
            return Err(Status::BAD_REQUEST);
        }
        if self.total > 8 * GIB {
            return Err(Status::PAYLOAD_TOO_LARGE);
        }
        Ok(name)
    }
}

fn length(path: &Path) -> Result<Option<u64>, Status> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m.len())),
        Ok(_) => Err(Status::BAD_REQUEST),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(disk(e)),
    }
}

pub async fn status(
    axum::Extension(session): axum::Extension<crate::Session>,
    State(s): State<Share>,
    Query(mut q): Query<Transfer>,
) -> Result<Json<(u64, bool)>, Status> {
    session.delivery(&s.access.lock().unwrap(), q.to.as_deref(), None)?;
    q.bind(&session)?;
    let dest = q.destination()?;
    let _guard = s.storage.lock().unwrap();
    if let Some(len) = length(&s.dir.join(&dest))? {
        session.check_item(&s, &dest)?;
        if len != q.total {
            return Err(Status::CONFLICT);
        }
        return Ok(Json((len, true)));
    }
    let offset = length(&s.dir.join(q.part_name()))?.unwrap_or(0);
    if offset > q.total {
        return Err(Status::CONFLICT);
    }
    Ok(Json((offset, false)))
}

fn append(
    s: &Share,
    session: &crate::Session,
    q: &Transfer,
    data: &[u8],
) -> Result<Status, Status> {
    let dest = q.destination()?;
    let path = s.dir.join(q.part_name());
    let len = data.len() as u64;
    if len > CHUNK
        || q.offset > q.total
        || len > q.total - q.offset
        || (len == 0 && q.offset != q.total)
    {
        return Err(Status::BAD_REQUEST);
    }
    let mut access = s.access.lock().unwrap();
    let device = session.uploader(&mut access)?;
    if !device.permissions.browse {
        return Err(Status::FORBIDDEN);
    }
    let delivery = session.delivery(&access, q.to.as_deref(), None)?;
    let mut storage = s.storage.lock().unwrap();
    if length(&s.dir.join(&dest))?.is_some() || length(&path)?.unwrap_or(0) != q.offset {
        return Err(Status::CONFLICT);
    }
    storage.check_space(q.total - q.offset)?;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .map_err(disk)?;
    if let Err(e) = file.write_all(data) {
        file.set_len(q.offset).map_err(disk)?;
        return Err(disk(e));
    }
    storage.used += len;
    storage.pending += len;
    if q.offset + len != q.total {
        return Ok(Status::NO_CONTENT);
    }
    file.sync_all().map_err(disk)?;
    drop(file);
    let group = Bundle {
        delivery,
        sender: session.sender(),
        bundle: q.bundle.clone(),
        caption: q.caption.clone(),
    };
    publish(&path, &s.dir, &dest, Some(&group)).map_err(disk)?;
    storage.track(&dest, expiry(&dest, Some(&group)));
    storage.pending -= q.total;
    s.revision.fetch_add(1, Ordering::Release);
    Ok(Status::CREATED)
}

pub async fn chunk(
    axum::Extension(session): axum::Extension<crate::Session>,
    State(s): State<Share>,
    Query(mut q): Query<Transfer>,
    body: axum::body::Body,
) -> Result<Status, Status> {
    q.bind(&session)?;
    let data = axum::body::to_bytes(body, CHUNK as usize)
        .await
        .map_err(|_| Status::PAYLOAD_TOO_LARGE)?;
    tokio::task::spawn_blocking(move || append(&s, &session, &q, &data))
        .await
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)?
}

#[test]
fn resumes_after_restart_without_duplication_or_overwriting() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Share::new(tmp.path().into(), String::new(), String::new());
    let mut q = Transfer {
        to: None,
        id: Uuid::new_v4().to_string(),
        name: "test.zip".into(),
        total: 6,
        offset: 0,
        bundle: None,
        caption: String::new(),
    };
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"123"),
        Ok(Status::NO_CONTENT)
    );
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"123"),
        Err(Status::CONFLICT)
    );
    let mut usage = Storage::load(tmp.path()).unwrap();
    assert_eq!(usage.pending, 3);
    usage.limit = 5;
    *s.storage.lock().unwrap() = usage;
    q.offset = 3;
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"456"),
        Err(Status::INSUFFICIENT_STORAGE)
    );
    s.storage.lock().unwrap().limit = 6;
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"456"),
        Ok(Status::CREATED)
    );
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"456"),
        Err(Status::CONFLICT)
    );
    assert_eq!(
        fs::read(tmp.path().join(q.destination().unwrap())).unwrap(),
        b"123456"
    );
    assert_eq!(s.storage.lock().unwrap().pending, 0);
    q.id = "../code".into();
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"456"),
        Err(Status::BAD_REQUEST)
    );
}

#[test]
fn persisted_limit_and_discard_preserve_completed_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    Storage::default().set_limit(dir, 2).unwrap();
    let file = dir.join(format!("{}-f-user.part", Uuid::new_v4()));
    fs::write(&file, b"hello").unwrap();
    fs::write(dir.join(format!("{}.part", Uuid::new_v4())), b"xyz").unwrap();
    let mut storage = Storage::load(dir).unwrap();
    assert_eq!(
        (storage.limit, storage.used, storage.pending),
        (2 * GIB, 8, 3)
    );
    storage.clear(dir, Duration::from_secs(86400)).unwrap();
    assert_eq!(storage.pending, 3);
    storage.clear(dir, Duration::ZERO).unwrap();
    assert_eq!((storage.used, storage.pending), (5, 0));
    assert!(file.exists());
}

#[tokio::test]
async fn partial_is_bound_to_the_original_name_and_length() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Share::new(tmp.path().into(), String::new(), String::new());
    let mut q = Transfer {
        to: None,
        id: Uuid::new_v4().to_string(),
        name: "first".into(),
        total: 6,
        offset: 0,
        bundle: None,
        caption: String::new(),
    };
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"abc"),
        Ok(Status::NO_CONTENT)
    );
    q.offset = 3;
    q.name = "other".into();
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"xyz"),
        Err(Status::CONFLICT)
    );
    q.name = "first".into();
    q.total = 3;
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b""),
        Err(Status::CONFLICT)
    );
    q.total = 6;
    fs::write(tmp.path().join(q.part_name()), b"oversize").unwrap();
    assert_eq!(
        status(crate::test_session(&s), State(s), Query(q))
            .await
            .unwrap_err(),
        Status::CONFLICT
    );
}

#[tokio::test]
async fn bundle_follows_file_through_recovery_and_cleanup() {
    use crate::{Key, read_inbox, trash};
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let mut q = Transfer {
        to: None,
        id: Uuid::new_v4().to_string(),
        name: "photo.jpg".into(),
        total: 3,
        offset: 0,
        bundle: Some("../invalid".into()),
        caption: "Holiday 🏝".into(),
    };
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"abc"),
        Err(Status::BAD_REQUEST)
    );
    q.bundle = Some(Uuid::new_v4().to_string());
    assert_eq!(
        append(&s, &crate::test_session(&s), &q, b"abc"),
        Ok(Status::CREATED)
    );
    let id = q.destination().unwrap();
    let check = || {
        let items = read_inbox(dir.path()).unwrap();
        assert_eq!(items.len(), 1);
        let group = items[0].group.as_ref().unwrap();
        assert_eq!(group.bundle, q.bundle);
        assert_eq!(group.caption, q.caption);
    };
    check();
    let deleted = trash::remove(
        State(s.clone()),
        crate::test_session(&s),
        Query(Key { id: id.clone() }),
    )
    .await
    .unwrap();
    *s.storage.lock().unwrap() = Storage::load(dir.path()).unwrap();
    let listing = serde_json::to_value(&deleted.0).unwrap();
    let query = serde_json::from_value(listing).unwrap();
    trash::restore(crate::test_session(&s), State(s.clone()), Query(query))
        .await
        .unwrap();
    check();
    s.storage
        .lock()
        .unwrap()
        .remove(&dir.path().join(id))
        .unwrap();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
