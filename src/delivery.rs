use crate::{
    Extension, Key, Query, Session, Share, State, Status, access, disk, storage::Bundle, trash,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

#[derive(Clone, Serialize)]
pub struct Recipient {
    id: String,
    name: String,
    online: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Delivery {
    pub from: String,
    pub to: String,
    pub recipient: String,
    pub expires: u64,
    pub received: Option<u64>,
}

pub fn personal(id: &str) -> bool {
    id.get(36..)
        .is_some_and(|tail| tail.starts_with("-p-") || tail == "-n")
}

impl Session {
    pub fn recipients(&self, access: &access::Access) -> Vec<Recipient> {
        if self.pending || !self.permissions.browse || !self.permissions.upload {
            return vec![];
        }
        access
            .devices
            .iter()
            .filter(|(id, d)| {
                **id != self.id
                    && d.expires > access::now()
                    && !d.pending
                    && d.permissions.browse
                    && d.permissions.download
            })
            .map(|(id, d)| Recipient {
                id: access::digest(id),
                name: format!("{} · {}", d.name, &id[..8]),
                online: d.online(),
            })
            .collect()
    }

    pub fn delivery(
        &self,
        access: &access::Access,
        to: Option<&str>,
        hours: Option<u64>,
    ) -> Result<Option<Delivery>, Status> {
        let Some(to) = to else { return Ok(None) };
        let target = self
            .recipients(access)
            .into_iter()
            .find(|r| r.id == to)
            .ok_or(Status::FORBIDDEN)?;
        Ok(Some(Delivery {
            from: self.address.clone(),
            to: target.id,
            recipient: target.name,
            expires: trash::now() + hours.unwrap_or(24).min(24) * 3_600_000,
            received: None,
        }))
    }

    pub fn visible(&self, id: &str, group: Option<&Bundle>) -> bool {
        match group.and_then(|g| g.delivery.as_ref()) {
            Some(d) => d.expires > trash::now() && (d.from == self.address || d.to == self.address),
            None => !personal(id) && !crate::expired(id),
        }
    }

    pub fn check_item(&self, s: &Share, id: &str) -> Result<(), Status> {
        if !crate::valid(id) {
            return Err(Status::BAD_REQUEST);
        }
        let group = Bundle::load(&s.dir, id).map_err(disk)?;
        if !self.visible(id, group.as_ref()) {
            return Err(Status::NOT_FOUND);
        }
        Ok(())
    }
}

pub async fn confirm(
    State(s): State<Share>,
    Extension(session): Extension<Session>,
    Query(Key { id }): Query<Key>,
) -> Result<Status, Status> {
    if !crate::valid(&id) || !personal(&id) {
        return Err(Status::NOT_FOUND);
    }
    let _store = s.storage.lock().unwrap();
    let mut group = Bundle::load(&s.dir, &id)
        .map_err(disk)?
        .ok_or(Status::NOT_FOUND)?;
    let delivery = group
        .delivery
        .as_mut()
        .filter(|d| d.to == session.address && d.expires > trash::now())
        .ok_or(Status::NOT_FOUND)?;
    if !s.dir.join(&id).is_file() {
        return Err(Status::NOT_FOUND);
    }
    if delivery.received.is_none() {
        delivery.received = Some(trash::now());
        group.save(&s.dir, &id).map_err(disk)?;
        s.revision.fetch_add(1, Ordering::Release);
    }
    Ok(Status::NO_CONTENT)
}

#[tokio::test]
async fn personal_queue_is_bound_to_the_pair_and_expires_after_restart() {
    use crate::{read_inbox, storage, test_session};
    use axum::body::Body;
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), "code".into(), String::new());
    let sender = test_session(&s);
    let receiver = test_session(&s);
    let other = test_session(&s);
    {
        let mut access = s.access.lock().unwrap();
        for (session, name) in [(&sender, "Laptop"), (&receiver, "Phone")] {
            access
                .remember(dir.path(), &session.id, name.into())
                .unwrap();
        }
        access.devices.get_mut(&receiver.id).unwrap().seen = None;
        assert!(
            sender
                .recipients(&access)
                .iter()
                .any(|r| r.id == receiver.address && !r.online)
        );
    }
    let id = uuid::Uuid::new_v4().to_string();
    let transfer = |to: Option<String>, offset| {
        Query(storage::Transfer {
            id: id.clone(),
            to,
            offset,
            name: "sample.txt".into(),
            total: 6,
            bundle: None,
            caption: String::new(),
        })
    };
    let target = Some(receiver.address.clone());
    storage::chunk(
        sender.clone(),
        State(s.clone()),
        transfer(target.clone(), 0),
        Body::from("abc"),
    )
    .await
    .unwrap();
    for (who, to, offset) in [
        (&sender, None, 0),
        (&sender, Some(other.address.clone()), 0),
        (&other, target.clone(), 0),
        (&sender, target.clone(), 3),
    ] {
        assert_eq!(
            storage::status(who.clone(), State(s.clone()), transfer(to, 0))
                .await
                .unwrap()
                .0,
            (offset, false)
        );
    }
    storage::chunk(
        sender.clone(),
        State(s.clone()),
        transfer(target, 3),
        Body::from("def"),
    )
    .await
    .unwrap();
    let item = read_inbox(dir.path()).unwrap().pop().unwrap();
    let end = item.expires.unwrap();
    assert!(end > trash::now() && end <= trash::now() + 86_400_000);
    let restarted = Share::new(dir.path().into(), "code".into(), String::new());
    restarted.access.lock().unwrap().load(dir.path()).unwrap();
    let restored = Session::authorize(
        &mut restarted.access.lock().unwrap(),
        receiver.id.clone(),
        "/api/item",
        &crate::Method::GET,
    )
    .unwrap();
    restored.check_item(&restarted, &item.id).unwrap();
    assert_eq!(
        other.check_item(&restarted, &item.id),
        Err(Status::NOT_FOUND)
    );
    let mut group = item.group.unwrap();
    Bundle::clear(dir.path(), &item.id);
    assert_eq!(
        other.check_item(&restarted, &item.id),
        Err(Status::NOT_FOUND)
    );
    group.delivery.as_mut().unwrap().expires = trash::now();
    group.save(dir.path(), &item.id).unwrap();
    assert_eq!(
        restored.check_item(&restarted, &item.id),
        Err(Status::NOT_FOUND)
    );
    *restarted.storage.lock().unwrap() = storage::Storage::load(dir.path()).unwrap();
    storage::expire_items(&restarted);
    assert!(!dir.path().join(item.id).exists());
    assert_eq!(restarted.storage.lock().unwrap().used, 0);
}
