use crate::{
    Item, Key, Share, Status, disk, note_preview, read_inbox,
    storage::{self, Storage},
    valid,
};
use axum::{
    Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub struct Trash {
    pub days: u32,
    items: BTreeMap<String, Item>,
}

impl Default for Trash {
    fn default() -> Self {
        Self {
            days: 7,
            items: BTreeMap::new(),
        }
    }
}

impl Trash {
    pub fn load_entry(&mut self, dir: &Path, key: String) -> io::Result<u64> {
        let Some((time, uuid)) = key[6..].split_once('-') else {
            return Ok(0);
        };
        let Ok(time) = time.parse::<u64>() else {
            return Ok(0);
        };
        if Uuid::try_parse(uuid).is_err() {
            return Ok(0);
        }
        let mut items = read_inbox(&dir.join(&key))?;
        let Some(mut item) = items.pop() else {
            return Ok(0);
        };
        if !items.is_empty() {
            return Err(io::Error::other("Multiple items in a recovery directory"));
        }
        item.time = time;
        let size = item.size;
        self.items.insert(key, item);
        Ok(size)
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Serialize)]
pub struct Deleted {
    key: String,
    #[serde(flatten)]
    pub item: Item,
}

#[derive(Serialize)]
pub struct Listing {
    days: u32,
    items: Vec<Deleted>,
}

pub async fn list(
    State(s): State<Share>,
    axum::Extension(session): axum::Extension<crate::Session>,
) -> Json<Listing> {
    let store = s.storage.lock().unwrap();
    let items = store
        .trash
        .items
        .iter()
        .rev()
        .filter(|(_, item)| session.visible(&item.id, item.group.as_ref()))
        .map(|(key, item)| Deleted {
            key: key.clone(),
            item: item.clone(),
        })
        .map(|mut deleted| {
            if !session.permissions.download {
                deleted.item.hide_text();
            }
            deleted
        })
        .collect();
    Json(Listing {
        days: store.trash.days,
        items,
    })
}

pub async fn remove(
    State(s): State<Share>,
    axum::Extension(session): axum::Extension<crate::Session>,
    Query(Key { id }): Query<Key>,
) -> Result<Json<Deleted>, Status> {
    if !valid(&id) {
        return Err(Status::BAD_REQUEST);
    }
    let mut store = s.storage.lock().unwrap();
    session.check_item(&s, &id)?;
    let path = s.dir.join(&id);
    let meta = fs::symlink_metadata(&path).map_err(disk)?;
    if !meta.is_file() {
        return Err(Status::NOT_FOUND);
    }
    let time = now();
    let group = storage::Bundle::load(&s.dir, &id).map_err(disk)?;
    let preview = note_preview(&path, &id).map_err(disk)?;
    // Keep the original filename intact even when it already occupies all 255 bytes.
    let key = format!("trash-{time}-{}", Uuid::new_v4());
    let folder = s.dir.join(&key);
    fs::create_dir(&folder).map_err(disk)?;
    if let Err(e) = storage::publish(&path, &folder, &id, group.as_ref()) {
        let _ = fs::remove_dir(folder);
        return Err(disk(e));
    }
    store.untrack(&id);
    let mut item = Item {
        expires: storage::expiry(&id, group.as_ref()),
        group,
        id,
        time,
        size: meta.len(),
        preview,
    };
    store.trash.items.insert(key.clone(), item.clone());
    s.revision.fetch_add(1, Ordering::Release);
    if !session.permissions.download {
        item.hide_text();
    }
    Ok(Json(Deleted { key, item }))
}

#[derive(Deserialize)]
pub struct Selection {
    key: String,
}

pub async fn restore(
    axum::Extension(session): axum::Extension<crate::Session>,
    State(s): State<Share>,
    Query(q): Query<Selection>,
) -> Result<Status, Status> {
    let mut store = s.storage.lock().unwrap();
    let item = store.trash.items.get(&q.key).ok_or(Status::NOT_FOUND)?;
    if !session.visible(&item.id, item.group.as_ref()) {
        return Err(Status::NOT_FOUND);
    }
    let folder = s.dir.join(&q.key);
    let dest = s.dir.join(&item.id);
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(disk(e)),
        Ok(_) => return Err(Status::CONFLICT),
    }
    storage::publish(
        &folder.join(&item.id),
        &s.dir,
        &item.id,
        item.group.as_ref(),
    )
    .map_err(disk)?;
    let restored = store.trash.items.remove(&q.key).unwrap();
    store.track(&restored.id, restored.expires);
    let _ = fs::remove_dir(folder);
    s.revision.fetch_add(1, Ordering::Release);
    Ok(Status::NO_CONTENT)
}

fn discard(store: &mut Storage, dir: &Path, key: &str) -> io::Result<()> {
    let item = store.trash.items.get(key).ok_or(io::ErrorKind::NotFound)?;
    let folder = dir.join(key);
    store.remove(&folder.join(&item.id))?;
    store.trash.items.remove(key);
    let _ = fs::remove_dir(folder);
    Ok(())
}

pub async fn purge(
    axum::Extension(session): axum::Extension<crate::Session>,
    State(s): State<Share>,
    Query(q): Query<Selection>,
) -> Result<Status, Status> {
    let mut store = s.storage.lock().unwrap();
    let item = store.trash.items.get(&q.key).ok_or(Status::NOT_FOUND)?;
    if !session.visible(&item.id, item.group.as_ref()) {
        return Err(Status::NOT_FOUND);
    }
    discard(&mut store, &s.dir, &q.key).map_err(disk)?;
    Ok(Status::NO_CONTENT)
}

pub fn expire(s: &Share) {
    let mut store = s.storage.lock().unwrap();
    let age = u64::from(store.trash.days) * 86_400_000;
    let current = now();
    let keys: Vec<_> = store
        .trash
        .items
        .iter()
        .filter(|(_, item)| {
            current.saturating_sub(item.time) >= age
                || item.expires.is_some_and(|end| end <= current)
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in keys {
        if let Err(e) = discard(&mut store, &s.dir, &key) {
            eprintln!("Could not expire deleted item: {e}");
        }
    }
}

#[tokio::test]
async fn recovery_survives_restart_and_preserves_existing_items() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let id = format!("{}-t", Uuid::new_v4());
    let path = dir.path().join(&id);
    fs::write(&path, "hello").unwrap();
    let deleted = remove(State(s.clone()), crate::test_session(&s), Query(Key { id }))
        .await
        .unwrap();
    let query = || {
        Query(Selection {
            key: deleted.key.clone(),
        })
    };
    *s.storage.lock().unwrap() = Storage::load(dir.path()).unwrap();
    expire(&s);
    let listing = list(State(s.clone()), crate::test_session(&s)).await;
    assert_eq!(listing.items[0].item.preview.as_deref(), Some("hello"));
    assert_eq!(s.storage.lock().unwrap().used, 5);
    fs::write(&path, "new").unwrap();
    assert_eq!(
        restore(crate::test_session(&s), State(s.clone()), query()).await,
        Err(Status::CONFLICT)
    );
    assert_eq!(fs::read(&path).unwrap(), b"new");
    fs::remove_file(&path).unwrap();
    assert_eq!(
        restore(crate::test_session(&s), State(s.clone()), query()).await,
        Ok(Status::NO_CONTENT)
    );
    assert_eq!(
        purge(crate::test_session(&s), State(s), query()).await,
        Err(Status::NOT_FOUND)
    );
    assert_eq!(fs::read(path).unwrap(), b"hello");
}

#[test]
fn expiration_releases_only_deleted_storage() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let folder = dir.path().join(format!(
        "trash-{}-{}",
        now() - 2 * 86_400_000,
        Uuid::new_v4()
    ));
    fs::create_dir(&folder).unwrap();
    let id = format!("{}-f-{}", Uuid::new_v4(), "x".repeat(216));
    fs::write(folder.join(&id), "gone").unwrap();
    fs::write(dir.path().join(&id), "keep").unwrap();
    *s.storage.lock().unwrap() = Storage::load(dir.path()).unwrap();
    expire(&s);
    assert_eq!(s.storage.lock().unwrap().used, 8);
    s.storage.lock().unwrap().trash.days = 1;
    expire(&s);
    assert!(!folder.exists());
    assert_eq!(s.storage.lock().unwrap().used, 4);
    assert_eq!(fs::read(dir.path().join(id)).unwrap(), b"keep");
}
