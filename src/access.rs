use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub const LIFETIME: u64 = 30 * 86400;
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub browse: bool,
    pub upload: bool,
    pub download: bool,
    pub delete: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            browse: true,
            upload: true,
            download: true,
            delete: true,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub expires: u64,
    pub trusted: bool,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(skip)]
    pub pending: bool,
    #[serde(skip)]
    pub remaining: Option<u64>,
    #[serde(skip)]
    pub seen: Option<Instant>,
}

impl Device {
    pub fn online(&self) -> bool {
        self.seen.is_some_and(|t| t.elapsed().as_secs() < 15)
    }

    pub fn allows(&self, path: &str, method: &axum::http::Method) -> bool {
        use axum::http::Method;
        let p = self.permissions;
        let read = matches!(*method, Method::GET | Method::HEAD);
        match path {
            "/api/session" | "/api/logout" => true,
            _ if self.pending => false,
            "/api/remember" => self.remaining.is_none(),
            "/api/pair" => p == Permissions::default(),
            "/api" if *method == Method::POST => p.upload,
            "/api" => read && p.browse,
            "/api/transfer" => p.browse && p.upload,
            "/api/item" if *method == Method::DELETE => p.browse && p.delete,
            "/api/item" | "/api/preview" | "/api/image" | "/api/search" | "/api/confirm" => {
                p.browse && p.download
            }
            "/api/trash" => p.browse && p.delete,
            _ => false,
        }
    }
}

pub struct Guest {
    pub token: Uuid,
    pub expires: u64,
    pub limit: u64,
}

#[derive(Default)]
pub struct Access {
    pub code: String,
    pub approval: bool,
    pub guest: Option<Guest>,
    pub history: std::collections::VecDeque<(u64, String)>,
    pub pairing: Option<(Uuid, Instant)>,
    pub devices: BTreeMap<String, Device>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn digest(value: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, value.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(name))?;
    Ok(())
}

impl Access {
    pub fn load(&mut self, dir: &Path) -> io::Result<()> {
        let bytes = match std::fs::read(dir.join("devices.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let (binding, mut devices): (String, BTreeMap<String, Device>) =
            serde_json::from_slice(&bytes)?;
        if binding == digest(&self.code) {
            devices.retain(|id, d| {
                id.len() == 64
                    && id.bytes().all(|b| b.is_ascii_hexdigit())
                    && d.trusted
                    && d.expires > now()
            });
            self.devices = devices;
        }
        Ok(())
    }
    fn save(&self, dir: &Path) -> io::Result<()> {
        let remembered: BTreeMap<_, _> = self
            .devices
            .iter()
            .filter(|(_, d)| d.trusted && d.expires > now())
            .collect();
        replace(
            dir,
            "devices.json",
            &serde_json::to_vec(&(digest(&self.code), remembered))?,
        )
    }
    pub fn accept(&mut self, value: &str) -> bool {
        if value == self.code {
            return true;
        }
        if self.pairing.is_some_and(|(id, start)| {
            Uuid::try_parse(value) == Ok(id) && start.elapsed().as_secs() < 120
        }) {
            self.pairing = None;
            return true;
        }
        false
    }
    pub fn record(&mut self, event: String) {
        self.history.push_front((now(), event));
        self.history.truncate(100);
    }

    pub fn login(&mut self, value: &str) -> Option<String> {
        let guest = if self
            .guest
            .as_ref()
            .is_some_and(|g| g.expires > now() && g.token.to_string() == value)
        {
            self.guest.take()
        } else if self.accept(value) {
            None
        } else {
            return None;
        };
        Some(self.issue(guest))
    }

    fn issue(&mut self, guest: Option<Guest>) -> String {
        self.devices.retain(|_, d| d.expires > now());
        let token = Uuid::new_v4().to_string();
        let id = digest(&token);
        let pending = guest.is_none() && self.approval;
        let name = if guest.is_some() { "Guest" } else { "Browser" };
        self.record(format!(
            "{name} {} {}",
            &id[..8],
            if pending {
                "requested access"
            } else {
                "joined"
            }
        ));
        self.devices.insert(
            id,
            Device {
                name: name.into(),
                pending,
                seen: Some(Instant::now()),
                remaining: guest.as_ref().map(|g| g.limit),
                permissions: if guest.is_some() {
                    Permissions {
                        browse: false,
                        upload: true,
                        download: false,
                        delete: false,
                    }
                } else {
                    Permissions::default()
                },
                expires: guest
                    .map_or_else(|| now() + if pending { 300 } else { 86400 }, |g| g.expires),
                trusted: false,
            },
        );
        token
    }
    pub fn valid(&self, id: &str) -> bool {
        self.devices.get(id).is_some_and(|d| d.expires > now())
    }
    pub fn update(
        &mut self,
        dir: &Path,
        id: &str,
        edit: impl FnOnce(&mut Device),
    ) -> io::Result<()> {
        let device = self
            .devices
            .get_mut(id)
            .filter(|d| d.expires > now() && d.remaining.is_none())
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let previous = device.clone();
        edit(device);
        if device.trusted
            && let Err(e) = self.save(dir)
        {
            self.devices.insert(id.into(), previous);
            return Err(e);
        }
        Ok(())
    }

    pub fn remember(&mut self, dir: &Path, id: &str, name: String) -> io::Result<()> {
        self.update(dir, id, |d| {
            d.name = name;
            d.trusted = true;
            d.expires = now() + LIFETIME;
        })?;
        self.record(format!(
            "{} remembered as {}",
            &id[..8],
            self.devices[id].name
        ));
        Ok(())
    }
    pub fn remove(&mut self, dir: &Path, id: &str, rotate: bool) -> io::Result<()> {
        let Some(device) = self.devices.remove(id) else {
            return Ok(());
        };
        if rotate {
            let code = Uuid::new_v4().simple().to_string()[..10].to_string();
            if let Err(e) = replace(dir, "code", code.as_bytes()) {
                self.devices.insert(id.into(), device);
                return Err(e);
            }
            self.code = code;
            self.pairing = None;
        }
        if (rotate || device.trusted)
            && let Err(e) = self.save(dir)
        {
            if !rotate {
                self.devices.insert(id.into(), device);
            }
            return Err(e);
        }
        let event = if device.pending {
            "Request closed"
        } else if rotate {
            "Revoked"
        } else {
            "Session ended"
        };
        self.record(format!("{} · {} · {event}", device.name, &id[..8]));
        Ok(())
    }
}

#[test]
fn remembers_only_selected_devices_and_revokes_individually() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut a = Access {
        code: "original".into(),
        ..Default::default()
    };
    let one = digest(&a.issue(None));
    let two = digest(&a.issue(None));
    let temp = digest(&a.issue(None));
    for id in [&one, &two] {
        a.remember(path, id, "Laptop".into()).unwrap();
    }
    a.remove(path, &one, true).unwrap();
    assert!(!a.accept("original") && !a.valid(&one) && a.valid(&two) && a.valid(&temp));
    let mut restored = Access {
        code: std::fs::read_to_string(path.join("code")).unwrap(),
        ..Default::default()
    };
    restored.load(path).unwrap();
    assert!(restored.valid(&two) && !restored.valid(&one) && !restored.valid(&temp));
    restored.remove(path, &two, false).unwrap();
    restored.load(path).unwrap();
    assert!(!restored.valid(&two));
}
