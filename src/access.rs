use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub const LIFETIME: u64 = 30 * 86400;
#[derive(Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub expires: u64,
    pub trusted: bool,
}

#[derive(Default)]
pub struct Access {
    pub code: String,
    pub pairing: Option<(Uuid, Instant)>,
    pub devices: BTreeMap<String, Device>,
}

fn now() -> u64 {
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
    pub fn issue(&mut self) -> String {
        self.devices.retain(|_, d| d.expires > now());
        let token = Uuid::new_v4().to_string();
        self.devices.insert(
            digest(&token),
            Device {
                name: "Temporary browser".into(),
                expires: now() + 86400,
                trusted: false,
            },
        );
        token
    }
    pub fn valid(&self, id: &str) -> bool {
        self.devices.get(id).is_some_and(|d| d.expires > now())
    }
    pub fn remember(&mut self, dir: &Path, id: &str, name: String) -> io::Result<()> {
        if !self.valid(id) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let previous = self
            .devices
            .insert(
                id.into(),
                Device {
                    name,
                    expires: now() + LIFETIME,
                    trusted: true,
                },
            )
            .unwrap();
        if let Err(e) = self.save(dir) {
            self.devices.insert(id.into(), previous);
            return Err(e);
        }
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
    let one = digest(&a.issue());
    let two = digest(&a.issue());
    let temp = digest(&a.issue());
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
