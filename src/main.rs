#![cfg_attr(
    all(feature = "desktop", target_os = "windows"),
    windows_subsystem = "windows"
)]
mod access;
mod delivery;
#[cfg(feature = "desktop")]
mod desktop;
mod folders;
mod hosting;
mod images;
mod migration;
mod storage;
mod trash;
#[cfg(feature = "desktop")]
mod updates;
use axum::{
    Extension, Router,
    body::Body,
    extract::{Query, Request, State},
    http::{HeaderMap, Method, StatusCode as Status, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, IsTerminal},
    net::{IpAddr, Ipv4Addr, UdpSocket},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};
use tokio::{fs, io::AsyncWriteExt};

use uuid::Uuid;

type Listing = Option<(u64, Vec<Item>)>;

#[derive(Clone)]
struct Share {
    dir: PathBuf,
    host: String,
    access: Arc<std::sync::Mutex<access::Access>>,
    revision: Arc<AtomicU64>,
    thumbnails: Arc<images::Thumbnails>,
    listing: Arc<tokio::sync::Mutex<Listing>>,
    storage: Arc<std::sync::Mutex<storage::Storage>>,
}

impl Share {
    fn new(dir: PathBuf, code: String, host: String) -> Self {
        Self {
            dir,
            access: Arc::new(std::sync::Mutex::new(access::Access {
                code,
                ..Default::default()
            })),
            host,
            storage: Default::default(),
            thumbnails: Default::default(),
            listing: Default::default(),
            revision: Arc::new(AtomicU64::new(Uuid::new_v4().as_u64_pair().0)),
        }
    }
}

fn token(headers: &HeaderMap) -> Result<&str, Status> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix("__Host-home_share="))
        .ok_or(Status::UNAUTHORIZED)
}

fn cookie(token: &str, age: &str) -> [(header::HeaderName, String); 1] {
    [(
        header::SET_COOKIE,
        format!("__Host-home_share={token}; Path=/; Secure; HttpOnly; SameSite=Strict{age}"),
    )]
}

async fn remember(
    State(s): State<Share>,
    headers: HeaderMap,
    name: String,
) -> Result<impl IntoResponse, Status> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        return Err(Status::BAD_REQUEST);
    }
    let value = token(&headers)?;
    s.access
        .lock()
        .unwrap()
        .remember(&s.dir, &access::digest(value), name.into())
        .map_err(disk)?;
    Ok(cookie(value, &format!("; Max-Age={}", access::LIFETIME)))
}

async fn logout(State(s): State<Share>, headers: HeaderMap) -> Result<impl IntoResponse, Status> {
    s.access
        .lock()
        .unwrap()
        .remove(&s.dir, &access::digest(token(&headers)?), false)
        .map_err(disk)?;
    Ok(cookie("", "; Max-Age=0"))
}

async fn pair(State(s): State<Share>, headers: HeaderMap) -> Result<impl IntoResponse, Status> {
    let token = Uuid::new_v4();
    let url = format!("https://{}/#pair={token}", s.host);
    let svg = qrcode::QrCode::new(url)
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(260, 260)
        .build();
    let mut access = s.access.lock().unwrap();
    if !access.valid(&access::digest(self::token(&headers)?)) {
        return Err(Status::UNAUTHORIZED);
    }
    access.pairing = Some((token, std::time::Instant::now()));
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg))
}

fn matches_host(req: &Request, expected: &str) -> bool {
    // HTTP/2 normally carries the host in :authority instead of the Host header.
    let authority = req.uri().authority().map(|a| a.as_str());
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok());
    authority.or(host) == Some(expected) && host.is_none_or(|v| v == expected)
}

async fn guard(State(s): State<Share>, req: Request, next: Next) -> Result<Response, Status> {
    let h = req.headers();
    if !matches_host(&req, &s.host) {
        return Err(Status::FORBIDDEN);
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) && !h.contains_key("x-share") {
        return Err(Status::FORBIDDEN);
    }
    let inbox = req.uri().path() == "/api" && req.method() == Method::GET;
    let mut req = req;
    if req.uri().path().starts_with("/api") {
        let id = access::digest(token(req.headers())?);
        let session = Session::authorize(
            &mut s.access.lock().unwrap(),
            id,
            req.uri().path(),
            req.method(),
        )?;
        req.extensions_mut().insert(session);
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    if inbox {
        let storage = s.storage.lock().unwrap();
        if let Some(days) = storage.keep_days {
            h.insert("x-keep-days", days.into());
        }
        h.insert(
            "x-storage",
            format!("{},{},{}", storage.used, storage.limit, storage.pending)
                .parse()
                .unwrap(),
        );
    }
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert("default-src 'self'; img-src 'self' blob:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
    Ok(res)
}

async fn login(
    State(s): State<Share>,
    headers: HeaderMap,
    name: String,
) -> Result<[(header::HeaderName, String); 1], Status> {
    let name = name.trim();
    if name.chars().count() > 40 || name.chars().any(char::is_control) {
        return Err(Status::BAD_REQUEST);
    }
    let mut access = s.access.lock().unwrap();
    let token = headers
        .get("x-share")
        .and_then(|v| v.to_str().ok())
        .and_then(|value| access.login(value))
        .ok_or(Status::UNAUTHORIZED)?;
    let device = access.devices.get_mut(&access::digest(&token)).unwrap();
    if !name.is_empty() && device.remaining.is_none() {
        device.name = name.into();
    }
    Ok(cookie(&token, ""))
}

#[derive(Clone, Serialize)]
struct Session {
    #[serde(skip)]
    id: String,
    browser: String,
    address: String,
    recipients: Vec<delivery::Recipient>,
    name: String,
    trusted: bool,
    pending: bool,
    permissions: access::Permissions,
    remaining: Option<u64>,
    expires: u64,
}

impl Session {
    fn authorize(
        access: &mut access::Access,
        id: String,
        path: &str,
        method: &Method,
    ) -> Result<Self, Status> {
        if !access.valid(&id) {
            return Err(Status::UNAUTHORIZED);
        }
        let device = access.devices.get_mut(&id).unwrap();
        if !device.allows(path, method) {
            return Err(Status::FORBIDDEN);
        }
        let returning = !device.online();
        device.seen = Some(std::time::Instant::now());
        let mut session = Session {
            recipients: vec![],
            browser: id[..8].into(),
            address: access::digest(&id),
            name: device.name.clone(),
            trusted: device.trusted,
            pending: device.pending,
            permissions: device.permissions,
            remaining: device.remaining,
            expires: device.expires,
            id,
        };
        if path == "/api/session" {
            session.recipients = session.recipients(access);
        }
        if returning {
            access.record(format!("{} reconnected", session.sender()));
        }
        Ok(session)
    }

    fn sender(&self) -> String {
        format!("{} · {}", self.name, self.browser)
    }

    fn uploader<'a>(
        &self,
        access: &'a mut access::Access,
    ) -> Result<&'a mut access::Device, Status> {
        access
            .devices
            .get_mut(&self.id)
            .filter(|d| d.expires > access::now() && !d.pending && d.permissions.upload)
            .ok_or(Status::FORBIDDEN)
    }
}

#[cfg(test)]
fn test_session(s: &Share) -> Extension<Session> {
    let mut a = s.access.lock().unwrap();
    let code = a.code.clone();
    let id = access::digest(&a.login(&code).unwrap());
    Extension(Session::authorize(&mut a, id, "/api", &Method::GET).unwrap())
}

#[derive(Clone, Serialize)]
struct Item {
    id: String,
    size: u64,
    time: u64,
    preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires: Option<u64>,
    #[serde(flatten)]
    group: Option<storage::Bundle>,
}

impl Item {
    fn hide_text(&mut self) {
        if self.preview.is_some() {
            self.preview = Some("Text note".into());
        }
    }
}

// Keep the original deadline in the filename across restarts and restores.
fn deadline(id: &str) -> Option<u64> {
    let value = id.get(36..)?.strip_prefix("-t-")?;
    if value.len() != 13 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn expired(id: &str) -> bool {
    deadline(id).is_some_and(|end| end <= trash::now())
}

fn is_note(id: &str) -> bool {
    matches!(id.get(36..), Some("-t" | "-n")) || deadline(id).is_some()
}

fn valid(id: &str) -> bool {
    id.get(..36).is_some_and(|v| Uuid::try_parse(v).is_ok())
        && id.get(36..).is_some_and(|v| {
            is_note(id)
                || ((v.starts_with("-f-") || v.starts_with("-p-"))
                    && v.len() > 3
                    && !v.contains(['/', '\\'])
                    && (!cfg!(windows)
                        || (!v.contains([':', '*', '?', '"', '<', '>', '|'])
                            && !v.ends_with(['.', ' '])))
                    && !v.chars().any(char::is_control))
        })
}

fn disk(e: io::Error) -> Status {
    eprintln!("{e}");
    if e.kind() == io::ErrorKind::NotFound {
        Status::NOT_FOUND
    } else {
        Status::INTERNAL_SERVER_ERROR
    }
}

async fn list(
    State(s): State<Share>,
    Extension(session): Extension<Session>,
    headers: HeaderMap,
) -> Result<Response, Status> {
    storage::expire_items(&s);
    let revision = s.revision.load(Ordering::Acquire).to_string();
    if headers
        .get("x-inbox-version")
        .is_some_and(|v| v == revision.as_str())
    {
        return Ok(Status::NO_CONTENT.into_response());
    }
    let mut listing = s.listing.lock().await;
    let current = s.revision.load(Ordering::Acquire);
    if listing.as_ref().is_none_or(|(rev, _)| *rev != current) {
        let items = tokio::task::spawn_blocking(move || read_inbox(&s.dir))
            .await
            .map_err(|_| Status::INTERNAL_SERVER_ERROR)?
            .map_err(disk)?;
        *listing = Some((current, items));
    }
    let (rev, items) = listing.as_ref().unwrap();
    let items: Vec<_> = items
        .iter()
        .filter(|i| session.visible(&i.id, i.group.as_ref()))
        .cloned()
        .map(|mut i| {
            if !session.permissions.download {
                i.hide_text();
            }
            i
        })
        .collect();
    Ok(([("x-inbox-version", rev.to_string())], axum::Json(items)).into_response())
}

const NOTE_LIMIT: u64 = 1 << 20;
const PREVIEW_BYTES: u64 = 320;

async fn search_notes(
    Extension(session): Extension<Session>,
    State(s): State<Share>,
    query: String,
) -> Result<axum::Json<Vec<String>>, Status> {
    use tokio::io::AsyncReadExt;
    static SEARCHES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    if query.trim().is_empty() {
        return Err(Status::BAD_REQUEST);
    }
    if query.len() as u64 > NOTE_LIMIT {
        return Err(Status::PAYLOAD_TOO_LARGE);
    }
    let _permit = SEARCHES.acquire().await.unwrap();
    let query = query.trim().to_lowercase();
    let mut hits = Vec::new();
    let mut entries = fs::read_dir(&s.dir).await.map_err(disk)?;
    let mut bytes = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(disk)? {
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if !is_note(&id) || !valid(&id) || expired(&id) {
            continue;
        }
        let meta = match entry.metadata().await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result.map_err(disk)?,
        };
        // Short notes are already searched in full by the browser.
        if !meta.is_file() || meta.len() <= PREVIEW_BYTES {
            continue;
        }
        if !session.visible(
            &id,
            storage::Bundle::load(&s.dir, &id).map_err(disk)?.as_ref(),
        ) {
            continue;
        }
        let file = match fs::File::open(entry.path()).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result.map_err(disk)?,
        };
        bytes.clear();
        file.take(NOTE_LIMIT)
            .read_to_end(&mut bytes)
            .await
            .map_err(disk)?;
        if String::from_utf8_lossy(&bytes)
            .to_lowercase()
            .contains(&query)
        {
            hits.push(id);
        }
    }
    Ok(axum::Json(hits))
}

fn note_preview(path: &std::path::Path, id: &str) -> io::Result<Option<String>> {
    use std::io::Read;
    if !is_note(id) {
        return Ok(None);
    }
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(PREVIEW_BYTES)
        .read_to_end(&mut buf)?;
    let end = std::str::from_utf8(&buf).map_or_else(|e| e.valid_up_to(), str::len);
    Ok(Some(String::from_utf8_lossy(&buf[..end]).into_owned()))
}

fn read_inbox(dir: &std::path::Path) -> io::Result<Vec<Item>> {
    use std::fs;
    let mut items = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .filter(|name| valid(name))
            .map(String::from)
        else {
            continue;
        };
        let meta = match entry.metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if !meta.is_file() {
            continue;
        }
        let time = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let preview = match note_preview(&entry.path(), &id) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        let group = storage::Bundle::load(dir, &id)?;
        items.push(Item {
            expires: storage::expiry(&id, group.as_ref()),
            group,
            id,
            size: meta.len(),
            time,
            preview,
        });
    }
    items.sort_by(|a, b| (b.time, &b.id).cmp(&(a.time, &a.id)));
    Ok(items)
}

#[derive(Deserialize)]
struct Upload {
    to: Option<String>,
    hours: Option<u64>,
    name: Option<String>,
}

// Charge a streamed upload before each write, including while the request is suspended.
struct Reservation<'a> {
    share: &'a Share,
    session: &'a Session,
    bytes: u64,
}

impl Reservation<'_> {
    fn reserve(&mut self, len: u64) -> Result<(), Status> {
        let mut access = self.share.access.lock().unwrap();
        let device = self.session.uploader(&mut access)?;
        let mut store = self.share.storage.lock().unwrap();
        store.check_space(len)?;
        if let Some(left) = &mut device.remaining {
            *left = left.checked_sub(len).ok_or(Status::PAYLOAD_TOO_LARGE)?;
        }
        store.used += len;
        self.bytes += len;
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.bytes != 0 {
            let mut access = self.share.access.lock().unwrap();
            if let Some(left) = access
                .devices
                .get_mut(&self.session.id)
                .and_then(|d| d.remaining.as_mut())
            {
                *left += self.bytes;
            }
            self.share.storage.lock().unwrap().used -= self.bytes;
        }
    }
}

async fn upload(
    State(s): State<Share>,
    Extension(session): Extension<Session>,
    Query(q): Query<Upload>,
    mut body: Body,
) -> Result<(Status, String), Status> {
    let uid = Uuid::new_v4();
    if let Some(hours) = q.hours
        && (q.name.is_some() || !matches!(hours, 1 | 24 | 168))
    {
        return Err(Status::BAD_REQUEST);
    }
    let personal = q.to.is_some();
    if personal {
        session.delivery(&s.access.lock().unwrap(), q.to.as_deref(), q.hours)?;
    }
    let (mut id, limit) = match q.name {
        Some(name) if personal => (format!("{uid}-p-{name}"), 8_u64 << 30),
        None if personal => (format!("{uid}-n"), NOTE_LIMIT),
        Some(name) => (format!("{uid}-f-{name}"), 8_u64 << 30),
        None => (format!("{uid}-t"), NOTE_LIMIT),
    };
    if !valid(&id) || id.len() > 255 {
        return Err(Status::BAD_REQUEST);
    }
    let mut reservation = Reservation {
        share: &s,
        session: &session,
        bytes: 0,
    };
    let tmp = tempfile::NamedTempFile::new_in(&s.dir).map_err(disk)?;
    let mut file = fs::File::from_std(tmp.reopen().map_err(disk)?);
    use axum::body::HttpBody;
    while let Some(frame) =
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await
    {
        if let Ok(data) = frame.map_err(|_| Status::BAD_REQUEST)?.into_data() {
            let len = data.len() as u64;
            if reservation.bytes + len > limit {
                return Err(Status::PAYLOAD_TOO_LARGE);
            }
            reservation.reserve(len)?;
            file.write_all(&data).await.map_err(disk)?;
        }
    }
    file.flush().await.map_err(disk)?;
    let mut access = s.access.lock().unwrap();
    session.uploader(&mut access)?;
    let mut store = s.storage.lock().unwrap();
    store.check_space(0)?;
    if let Some(hours) = q.hours
        && !personal
    {
        let hours = store
            .keep_days
            .map_or(hours, |days| hours.min(u64::from(days) * 24));
        id.push_str(&format!("-{}", trash::now() + hours * 3_600_000));
    }
    let group = storage::Bundle {
        delivery: session.delivery(&access, q.to.as_deref(), q.hours)?,
        sender: session.sender(),
        ..Default::default()
    };
    group.save(&s.dir, &id).map_err(disk)?;
    if let Err(e) = tmp.persist_noclobber(s.dir.join(&id)) {
        storage::Bundle::clear(&s.dir, &id);
        return Err(disk(e.error));
    }
    store.track(&id, storage::expiry(&id, Some(&group)));
    reservation.bytes = 0;
    s.revision.fetch_add(1, Ordering::Release);
    Ok((Status::CREATED, uid.to_string()))
}

#[derive(Deserialize)]
struct Key {
    id: String,
}

async fn download(
    Extension(session): Extension<Session>,
    State(s): State<Share>,
    Query(q): Query<Key>,
    req: Request,
) -> Result<Response, Status> {
    session.check_item(&s, &q.id)?;
    let path = s.dir.join(&q.id);
    let meta = fs::symlink_metadata(&path).await.map_err(disk)?;
    if !meta.is_file() {
        return Err(Status::NOT_FOUND);
    }
    let name = if is_note(&q.id) {
        "note.txt"
    } else {
        &q.id[39..]
    };
    let inline = req.uri().path() == "/api/preview";
    let mime = if inline {
        let (_, ext) = name
            .rsplit_once('.')
            .ok_or(Status::UNSUPPORTED_MEDIA_TYPE)?;
        match ext.to_ascii_lowercase().as_str() {
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "wav" => "audio/wav",
            "ogg" | "oga" | "opus" => "audio/ogg",
            "flac" => "audio/flac",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "webm" => "video/webm",
            "ogv" => "video/ogg",
            "pdf" => "application/pdf",
            _ => return Err(Status::UNSUPPORTED_MEDIA_TYPE),
        }
    } else {
        "application/octet-stream"
    };
    let disposition = if inline { "inline" } else { "attachment" };
    let encoded = percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC);
    let mut response = tower_http::services::ServeFile::new(path)
        .try_call(req)
        .await
        .map_err(disk)?
        .map(Body::new);
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, mime.parse().unwrap());
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("{disposition}; filename*=UTF-8''{encoded}")
            .parse()
            .unwrap(),
    );
    if mime == "application/pdf" {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; object-src 'self'; frame-ancestors 'self'; base-uri 'none'; form-action 'none'".parse().unwrap(),
        );
    }
    Ok(response)
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|arg| arg == "migrate") {
        return migration::run(&args[2..]);
    }
    let desktop = args.iter().any(|a| a == "--desktop");
    #[cfg(feature = "desktop")]
    {
        let bundled = cfg!(target_os = "macos")
            && std::env::current_exe()?.ends_with("Contents/MacOS/HomeDrop");
        if bundled || cfg!(windows) || desktop {
            return desktop::run(args.iter().any(|a| a == "--host"));
        }
    }
    #[cfg(not(feature = "desktop"))]
    if desktop {
        return Err(io::Error::other(
            "This build only supports terminal hosting",
        ));
    }
    host(HostMode::Terminal).await
}

fn private_ip(value: &str) -> io::Result<Ipv4Addr> {
    value
        .parse::<Ipv4Addr>()
        .ok()
        .filter(Ipv4Addr::is_private)
        .ok_or_else(|| io::Error::other("HOMEDROP_IP must be a private IPv4 address"))
}

fn local_ip() -> io::Result<Ipv4Addr> {
    if let Some(value) = std::env::var_os("HOMEDROP_IP") {
        return private_ip(&value.to_string_lossy());
    }
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("192.0.2.1:80")?;
    let IpAddr::V4(ip) = socket.local_addr()?.ip() else {
        unreachable!()
    };
    if !ip.is_private() {
        return Err(io::Error::other("Connect to a private home network first"));
    }
    Ok(ip)
}

fn data_dir() -> io::Result<PathBuf> {
    if let Some(value) = std::env::var_os("HOMEDROP_DATA_DIR") {
        let path = PathBuf::from(value);
        if !path.is_absolute()
            || path.parent().is_none()
            || !path.symlink_metadata().is_ok_and(|m| m.is_dir())
            || !path
                .join(".homedrop-volume")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            return Err(io::Error::other(
                "HOMEDROP_DATA_DIR must point to a dedicated directory with a .homedrop-volume marker. Check the mount.",
            ));
        }
        return Ok(path);
    }
    Ok(std::env::home_dir()
        .ok_or_else(|| io::Error::other("Cannot locate your home directory"))?
        .join(".home-file-transfer"))
}

fn lock_store(dir: &std::path::Path) -> io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".host.lock"))?;
    file.try_lock().map_err(|_| {
        io::Error::other("Cannot lock the inbox. Stop any running host before exporting.")
    })?;
    Ok(file)
}

enum HostMode {
    Terminal,
    #[cfg(feature = "desktop")]
    Desktop(std::sync::mpsc::Sender<Result<desktop::Details, String>>),
}

async fn host(mode: HostMode) -> io::Result<()> {
    let ip = local_ip()?;
    let listener = tokio::net::TcpListener::bind((ip, 8787)).await?;
    let host = listener.local_addr()?.to_string();
    let dir = data_dir()?;
    if std::env::var_os("HOMEDROP_DATA_DIR").is_none() {
        std::fs::create_dir_all(&dir)?;
    }
    let _lock = lock_store(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let code_path = dir.join("code");
    let code = match std::fs::read_to_string(&code_path) {
        Ok(code) => code,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let code = Uuid::new_v4().simple().to_string()[..10].to_string();
            std::fs::write(code_path, &code)?;
            code
        }
        Err(e) => return Err(e),
    };
    if code.len() != 10 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(io::Error::other("Invalid access code file"));
    }
    let (tls, fingerprint) = hosting::tls(&dir, &ip.to_string()).await?;
    let share = Share::new(dir, code.clone(), host.clone());
    share.access.lock().unwrap().approval = !matches!(mode, HostMode::Terminal);
    share.access.lock().unwrap().load(&share.dir)?;
    *share.storage.lock().unwrap() = storage::Storage::load(&share.dir)?;
    hosting::schedule(&share)?;
    let advertisement = hosting::advertise().await;
    match mode {
        #[cfg(feature = "desktop")]
        HostMode::Desktop(sender) => {
            let _ = sender.send(Ok(desktop::Details {
                url: format!("https://{host}"),
                share: share.clone(),
                fingerprint,
                advertised: advertisement.is_ok(),
            }));
        }
        HostMode::Terminal => {
            println!(
                "Verify this SHA-256 certificate fingerprint before connecting\n{fingerprint}\nOpen https://{host} on both computers"
            );
            if io::stdout().is_terminal() {
                println!("Access code  {code}\nKeep this window open. Press Ctrl+C to stop.");
            } else if std::env::var_os("HOMEDROP_DATA_DIR").is_some() {
                println!("Access code stored in HOMEDROP_DATA_DIR/code");
            } else {
                println!("Access code stored in ~/.home-file-transfer/code");
            }
        }
    }
    let app = Router::new()
        .route("/", get(async || Html(include_str!("index.html"))))
        .route(
            "/sw.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    concat!("const kiswahili=", include_str!("sw.json")),
                )
            }),
        )
        .route(
            "/app.webmanifest",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "application/manifest+json")],
                    include_str!("app.webmanifest"),
                )
            }),
        )
        .route(
            "/share-worker.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("share-worker.js"),
                )
            }),
        )
        .route(
            "/icon-192.png",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("icon-192.png").as_slice(),
                )
            }),
        )
        .route(
            "/icon-512.png",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("icon-512.png").as_slice(),
                )
            }),
        )
        .route(
            "/inbox.css",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("inbox.css"),
                )
            }),
        )
        .route(
            "/client-zip.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    concat!(
                        "/* client-zip 2.6.0\n",
                        include_str!("vendor/client-zip.LICENSE"),
                        "*/\n",
                        include_str!("vendor/client-zip.js")
                    ),
                )
            }),
        )
        .route("/api/transfer", get(storage::status).post(storage::chunk))
        .route("/login", post(login))
        .route(
            "/api/session",
            get(async |Extension(session): Extension<Session>| axum::Json(session)),
        )
        .route("/api/confirm", post(delivery::confirm))
        .route("/api/pair", post(pair))
        .route("/api/remember", post(remember))
        .route("/api/logout", post(logout))
        .route("/api", get(list).post(upload))
        .route("/api/search", post(search_notes))
        .route("/api/image", get(images::preview))
        .route("/api/preview", get(download))
        .route("/api/item", get(download).delete(trash::remove))
        .route(
            "/api/trash",
            get(trash::list).post(trash::restore).delete(trash::purge),
        )
        .layer(middleware::from_fn_with_state(share.clone(), guard))
        .with_state(share);
    let result = axum_server::from_tcp_rustls(listener.into_std()?, tls)?
        .serve(app.into_make_service())
        .await;
    if let Ok(task) = advertisement {
        task.abort();
    }
    result
}

#[test]
fn host_override_requires_private_ipv4() {
    for value in [
        "0.0.0.0",
        "127.0.0.1",
        "::",
        "localhost",
        "",
        "192.0.2.5",
        "172.32.0.1",
    ] {
        assert!(private_ip(value).is_err());
    }
    for value in ["192.168.0.42", "10.1.2.3", "172.16.0.2"] {
        assert_eq!(private_ip(value).unwrap().to_string(), value);
    }
}

#[test]
fn only_share_items() {
    let id = Uuid::new_v4();
    assert!(valid(&format!("{id}-f-📄.txt")));
    assert!(valid(&format!("{id}-t")));
    for path in [
        "code",
        "../code",
        "-f-../../code",
        "-f-",
        "-t/../code",
        "-f-a\nb",
    ] {
        assert!(!valid(path) && !valid(&format!("{id}{path}")));
    }
}

#[tokio::test]
async fn inbox_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    s.revision.store(1, Ordering::Release);
    let mut headers = HeaderMap::new();
    headers.insert("x-inbox-version", "1".parse().unwrap());
    assert_eq!(
        list(State(s.clone()), test_session(&s), headers.clone())
            .await
            .unwrap()
            .status(),
        Status::NO_CONTENT
    );
    let bytes = &b"\x00\xffHello"[..];
    let result = upload(
        State(s.clone()),
        test_session(&s),
        Query(Upload {
            to: None,
            name: Some("report 📄.bin".into()),
            hours: None,
        }),
        Body::from(bytes),
    )
    .await;
    let (status, uid) = result.unwrap();
    assert_eq!(status, Status::CREATED);
    let response = list(State(s.clone()), test_session(&s), headers)
        .await
        .unwrap();
    assert_eq!(response.headers()["x-inbox-version"], "2");
    let id = read_inbox(dir.path()).unwrap().pop().unwrap().id;
    assert!(id.starts_with(&uid));
    let partial = download(
        test_session(&s),
        State(s.clone()),
        Query(Key { id: id.clone() }),
        Request::builder()
            .header(header::RANGE, "bytes=2-")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(partial.status(), Status::PARTIAL_CONTENT);
    assert_eq!(
        axum::body::to_bytes(partial.into_body(), 100)
            .await
            .unwrap(),
        &bytes[2..]
    );
    let file = download(
        test_session(&s),
        State(s.clone()),
        Query(Key { id: id.clone() }),
        Request::new(Body::empty()),
    )
    .await
    .unwrap();
    assert_eq!(
        axum::body::to_bytes(file.into_body(), 100).await.unwrap(),
        bytes
    );
    let deleted = trash::remove(State(s.clone()), crate::test_session(&s), Query(Key { id }))
        .await
        .unwrap();
    assert_eq!(deleted.item.size, bytes.len() as u64);
    assert!(read_inbox(dir.path()).unwrap().is_empty());
    assert_eq!(s.revision.load(Ordering::Acquire), 3);
    let too_large = upload(
        State(s.clone()),
        test_session(&s),
        Query(Upload {
            to: None,
            name: None,
            hours: None,
        }),
        Body::from(vec![0; 1048577]),
    )
    .await;
    assert_eq!(too_large, Err(Status::PAYLOAD_TOO_LARGE));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn pairing_is_single_use_and_expires() {
    use std::time::{Duration, Instant};
    let mut s = access::Access {
        code: "test".into(),
        ..Default::default()
    };
    let id = Uuid::new_v4();
    s.pairing = Some((id, Instant::now()));
    assert!(!s.accept("wrong"));
    assert!(s.accept(&id.to_string()));
    assert!(!s.accept(&id.to_string()));
    s.pairing = Some((id, Instant::now() - Duration::from_secs(121)));
    assert!(!s.accept(&id.to_string()));
}

#[test]
fn accepts_http2_authority_and_rejects_conflicting_host() {
    let mut req = Request::builder()
        .uri("https://example.test:8787/")
        .body(Body::empty())
        .unwrap();
    assert!(matches_host(&req, "example.test:8787"));
    req.headers_mut()
        .insert(header::HOST, "other.test".parse().unwrap());
    assert!(!matches_host(&req, "example.test:8787"));
    assert!(!matches_host(&req, "other.test"));
}

#[tokio::test]
async fn pending_upload_reserves_quota_until_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    s.storage.lock().unwrap().limit = 5;
    let session = test_session(&s);
    let mut pending = Reservation {
        share: &s,
        session: &session,
        bytes: 0,
    };
    pending.reserve(3).unwrap();
    let send = || {
        upload(
            State(s.clone()),
            test_session(&s),
            Query(Upload {
                to: None,
                name: None,
                hours: None,
            }),
            Body::from("abc"),
        )
    };
    assert_eq!(send().await, Err(Status::INSUFFICIENT_STORAGE));
    drop(pending);
    assert_eq!(send().await.unwrap().0, Status::CREATED);
    assert_eq!(s.storage.lock().unwrap().used, 3);
}

#[tokio::test]
async fn search_long_notes_across_preview_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let id = format!("{}-t", Uuid::new_v4());
    let text = format!("{}Été at the lake", "x".repeat(319));
    for name in [&id, &format!("{}-f-note.txt", Uuid::new_v4()), "code"] {
        std::fs::write(dir.path().join(name), &text).unwrap();
    }
    assert_eq!(
        search_notes(test_session(&s), State(s.clone()), "ÉTÉ AT".into())
            .await
            .unwrap()
            .0,
        std::slice::from_ref(&id)
    );
    let _deleted = trash::remove(State(s.clone()), crate::test_session(&s), Query(Key { id }))
        .await
        .unwrap();
    assert!(
        search_notes(test_session(&s), State(s), "lake".into())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn timed_notes_expire_after_restart_even_in_trash() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), String::new(), String::new());
    let send = |hours| {
        upload(
            State(s.clone()),
            test_session(&s),
            Query(Upload {
                to: None,
                name: None,
                hours: Some(hours),
            }),
            Body::from("link"),
        )
    };
    assert_eq!(send(2).await, Err(Status::BAD_REQUEST));
    send(1).await.unwrap();
    let item = read_inbox(dir.path()).unwrap().pop().unwrap();
    assert_eq!(item.preview.as_deref(), Some("link"));
    let end = item.expires.unwrap();
    assert!(end > trash::now() && end <= trash::now() + 3_600_000);
    let deleted = trash::remove(
        State(s.clone()),
        test_session(&s),
        Query(Key {
            id: item.id.clone(),
        }),
    )
    .await
    .unwrap();
    let folder = dir.path().join(
        serde_json::to_value(deleted.0).unwrap()["key"]
            .as_str()
            .unwrap(),
    );
    let old = format!("{}-t-{}", Uuid::new_v4(), trash::now() - 1000);
    storage::Bundle::clear(&folder, &item.id);
    fs::rename(folder.join(item.id), folder.join(&old))
        .await
        .unwrap();
    let id = format!("{}-t-{}", Uuid::new_v4(), trash::now() - 1000);
    fs::write(dir.path().join(&id), "text").await.unwrap();
    *s.storage.lock().unwrap() = storage::Storage::load(dir.path()).unwrap();
    assert_eq!(s.storage.lock().unwrap().used, 8);
    assert_eq!(
        download(
            test_session(&s),
            State(s.clone()),
            Query(Key { id }),
            Request::new(Body::empty())
        )
        .await
        .unwrap_err(),
        Status::NOT_FOUND
    );
    let response = list(State(s.clone()), test_session(&s), HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 128)
            .await
            .unwrap(),
        "[]"
    );
    trash::expire(&s);
    assert_eq!(s.storage.lock().unwrap().used, 0);
    assert!(!folder.exists());
}

#[tokio::test]
async fn guest_is_upload_only_and_shares_one_allowance_across_requests() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), "host".into(), String::new());
    let qr = Uuid::new_v4();
    let session = {
        let mut a = s.access.lock().unwrap();
        a.approval = true;
        a.guest = Some(access::Guest {
            token: qr,
            expires: access::now(),
            limit: 5,
        });
        assert!(a.login(&qr.to_string()).is_none());
        a.guest.as_mut().unwrap().expires += 120;
        let id = access::digest(&a.login(&qr.to_string()).unwrap());
        assert!(a.login(&qr.to_string()).is_none());
        for path in [
            "/api",
            "/api/item",
            "/api/image",
            "/api/preview",
            "/api/search",
            "/api/transfer",
            "/api/trash",
            "/api/remember",
            "/api/pair",
        ] {
            for method in [Method::GET, Method::HEAD, Method::DELETE, Method::POST] {
                if path == "/api" && method == Method::POST {
                    continue;
                }
                assert_eq!(
                    Session::authorize(&mut a, id.clone(), path, &method).err(),
                    Some(Status::FORBIDDEN),
                    "{method} {path}"
                );
            }
        }
        Session::authorize(&mut a, id, "/api", &Method::POST).unwrap()
    };
    let send = || {
        upload(
            State(s.clone()),
            Extension(session.clone()),
            Query(Upload {
                to: None,
                name: Some("gift.txt".into()),
                hours: None,
            }),
            Body::from("abc"),
        )
    };
    let mut pending = Reservation {
        share: &s,
        session: &session,
        bytes: 0,
    };
    pending.reserve(3).unwrap();
    assert_eq!(send().await, Err(Status::PAYLOAD_TOO_LARGE));
    drop(pending);
    assert_eq!(send().await.unwrap().0, Status::CREATED);
    assert_eq!(send().await, Err(Status::PAYLOAD_TOO_LARGE));
    let items = read_inbox(dir.path()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].group.as_ref().unwrap().sender, session.sender());
    s.access
        .lock()
        .unwrap()
        .devices
        .get_mut(&session.id)
        .unwrap()
        .expires = 0;
    assert_eq!(send().await, Err(Status::FORBIDDEN));
    s.access
        .lock()
        .unwrap()
        .remove(dir.path(), &session.id, false)
        .unwrap();
    assert_eq!(send().await, Err(Status::FORBIDDEN));
    assert_eq!(s.storage.lock().unwrap().used, 3);
}

#[tokio::test]
async fn approval_and_restricted_access_survive_remembering() {
    let dir = tempfile::tempdir().unwrap();
    let s = Share::new(dir.path().into(), "host".into(), String::new());
    let session = {
        let mut a = s.access.lock().unwrap();
        a.approval = true;
        let id = access::digest(&a.login("host").unwrap());
        for method in [Method::GET, Method::POST] {
            assert_eq!(
                Session::authorize(&mut a, id.clone(), "/api", &method).err(),
                Some(Status::FORBIDDEN)
            );
        }
        a.update(dir.path(), &id, |d| {
            d.pending = false;
            d.permissions.download = false;
            d.permissions.upload = false;
            d.permissions.delete = false;
        })
        .unwrap();
        a.remember(dir.path(), &id, "Office".into()).unwrap();
        a.devices.clear();
        a.load(dir.path()).unwrap();
        for (path, method) in [
            ("/api/item", Method::GET),
            ("/api/preview", Method::GET),
            ("/api", Method::POST),
            ("/api/item", Method::DELETE),
            ("/api/trash", Method::GET),
            ("/api/search", Method::POST),
            ("/api/pair", Method::POST),
        ] {
            assert_eq!(
                Session::authorize(&mut a, id.clone(), path, &method).err(),
                Some(Status::FORBIDDEN)
            );
        }
        Session::authorize(&mut a, id, "/api", &Method::GET).unwrap()
    };
    std::fs::write(
        dir.path().join(format!("{}-t", Uuid::new_v4())),
        "private text",
    )
    .unwrap();
    let res = list(State(s), Extension(session), HeaderMap::new())
        .await
        .unwrap();
    let body = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()[0]["preview"],
        "Text note"
    );
}
