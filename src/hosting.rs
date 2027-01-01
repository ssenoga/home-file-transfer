use super::{Share, valid};
use axum_server::tls_rustls::RustlsConfig;
use rustls_pki_types::{CertificateDer, pem::PemObject};
use std::{
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::atomic::Ordering,
    time::Duration,
};
use tokio::fs;

pub const PORT: u16 = 48787;
pub const QUESTION: &[u8] = b"HomeDrop/1 find";
pub const ANSWER: &[u8] = b"HomeDrop/1 here";

pub async fn advertise() -> io::Result<tokio::task::JoinHandle<()>> {
    let socket = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).await?;
    Ok(tokio::spawn(async move {
        let mut buf = [0; 64];
        while let Ok((n, SocketAddr::V4(peer))) = socket.recv_from(&mut buf).await {
            if peer.ip().is_private() && &buf[..n] == QUESTION {
                let _ = socket.send_to(ANSWER, peer).await;
            }
        }
    }))
}

pub async fn tls(dir: &Path, ip: &str) -> io::Result<(RustlsConfig, String)> {
    let path = dir.join(format!("tls-{ip}.pem"));
    if !path.try_exists()? {
        let key =
            rcgen::generate_simple_self_signed(vec![ip.to_string()]).map_err(io::Error::other)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        write!(tmp, "{}{}", key.cert.pem(), key.signing_key.serialize_pem())?;
        tmp.persist_noclobber(&path)?;
    }
    let cert = CertificateDer::from_pem_file(&path).map_err(io::Error::other)?;
    let digest = ring::digest::digest(&ring::digest::SHA256, cert.as_ref());
    let fingerprint = digest
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    Ok((
        RustlsConfig::from_pem_file(&path, &path).await?,
        fingerprint,
    ))
}

async fn cleanup(s: &Share, age: Duration) -> io::Result<()> {
    let mut entries = fs::read_dir(&s.dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        if !entry.file_name().to_str().is_some_and(valid) || !entry.file_type().await?.is_file() {
            continue;
        }
        if entry
            .metadata()
            .await?
            .modified()?
            .elapsed()
            .is_ok_and(|elapsed| elapsed >= age)
        {
            match s.storage.lock().unwrap().remove(&entry.path()) {
                Ok(()) => {
                    s.revision.fetch_add(1, Ordering::Release);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => eprintln!("Could not remove expired item: {e}"),
            }
        }
    }
    Ok(())
}

fn days_setting(name: &str) -> io::Result<Option<u32>> {
    std::env::var_os(name)
        .map(|value| {
            value
                .to_str()
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| io::Error::other(format!("{name} must be a positive whole number")))
        })
        .transpose()
}

pub fn schedule(s: &Share) -> io::Result<()> {
    let keep_days = days_setting("HOMEDROP_KEEP_DAYS")?;
    if let Some(days) = days_setting("HOMEDROP_TRASH_DAYS")? {
        s.storage.lock().unwrap().trash.days = days;
    }
    s.storage.lock().unwrap().keep_days = keep_days;
    let pending = s.clone();
    tokio::spawn(async move {
        loop {
            crate::storage::expire_items(&pending);
            crate::trash::expire(&pending);
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
    let pending = s.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = pending
                .storage
                .lock()
                .unwrap()
                .clear(&pending.dir, Duration::from_secs(86400))
            {
                eprintln!("Could not clear expired uploads: {e}");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
    crate::folders::schedule(s.clone());
    let Some(days) = keep_days else { return Ok(()) };
    println!("Cleanup enabled. Shared items older than {days} days will be deleted.");
    let s = s.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = cleanup(&s, Duration::from_secs(u64::from(days) * 86400)).await {
                eprintln!("Cleanup failed: {e}")
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
    Ok(())
}

#[tokio::test]
async fn cleanup_preserves_settings_and_recent_items() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let item = s.dir.join(format!("{}-t", uuid::Uuid::new_v4()));
    let code = s.dir.join("code");
    fs::write(&item, "note").await.unwrap();
    fs::write(&code, "secret").await.unwrap();
    cleanup(&s, Duration::from_secs(86400)).await.unwrap();
    assert!(item.exists());
    cleanup(&s, Duration::ZERO).await.unwrap();
    assert!(!item.exists() && code.exists());
}
