use eframe::egui;
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::mpsc,
    time::{Duration, Instant},
};

const PORT: u16 = 48787;
const QUESTION: &[u8] = b"HomeDrop/1 find";
const ANSWER: &[u8] = b"HomeDrop/1 here";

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

struct Discovery {
    socket: UdpSocket,
    next: Instant,
    nearby: BTreeMap<Ipv4Addr, Instant>,
}

impl Discovery {
    fn new() -> io::Result<Self> {
        let socket = UdpSocket::bind((super::local_ip()?, 0))?;
        socket.set_broadcast(true)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            next: Instant::now(),
            nearby: BTreeMap::new(),
        })
    }
    fn poll(&mut self) -> io::Result<()> {
        let now = Instant::now();
        if now >= self.next {
            self.socket.send_to(QUESTION, (Ipv4Addr::BROADCAST, PORT))?;
            self.next = now + Duration::from_secs(5);
            self.nearby
                .retain(|_, seen| now.duration_since(*seen) < Duration::from_secs(16));
        }
        let mut buf = [0; 64];
        for _ in 0..64 {
            let Ok((n, SocketAddr::V4(peer))) = self.socket.recv_from(&mut buf) else {
                break;
            };
            if eligible(*peer.ip(), peer.port()) && &buf[..n] == ANSWER {
                self.nearby.insert(*peer.ip(), now);
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Details {
    pub url: String,
    pub share: super::Share,
    pub fingerprint: String,
    pub advertised: bool,
}

struct Desktop {
    discovery: Option<Discovery>,
    events: mpsc::Receiver<Result<Details, String>>,
    sender: mpsc::Sender<Result<Details, String>>,
    hosting: bool,
    details: Option<Details>,
    error: Option<String>,
    reveal: bool,
    pending: Option<String>,
    limit: u32,
    guest_mib: u64,
    guest_minutes: u64,
    clear_pending: bool,
    startup: Option<(auto_launch::AutoLaunch, bool)>,
    notice: String,
}

fn guest_qr(ui: &mut egui::Ui, url: &str) {
    let Ok(code) = qrcode::QrCode::new(url) else {
        ui.label("Could not create QR.");
        return;
    };
    let width = code.width();
    let scale = (ui.available_width().min(280.) / (width + 8) as f32)
        .floor()
        .max(1.);
    let (rect, _) = ui.allocate_exact_size(
        egui::Vec2::splat(scale * (width + 8) as f32),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0., egui::Color32::WHITE);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let pos = rect.min + egui::vec2((x + 4) as f32, (y + 4) as f32) * scale;
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(pos, egui::Vec2::splat(scale)),
                    0.,
                    egui::Color32::BLACK,
                );
            }
        }
    }
}

impl Desktop {
    fn manage_devices(
        &mut self,
        ui: &mut egui::Ui,
        d: &Details,
        access: &mut crate::access::Access,
        now: u64,
    ) {
        ui.label("Match the browser ID before approving. Requests expire in five minutes. Revoking a regular browser rotates the access code.");
        ui.collapsing("Upload-only guest QR", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.guest_mib)
                        .range(1..=8192)
                        .suffix(" MiB total"),
                );
                ui.add(
                    egui::DragValue::new(&mut self.guest_minutes)
                        .range(1..=1440)
                        .suffix(" min"),
                );
                if ui.button("Create new QR").clicked() {
                    access.guest = Some(crate::access::Guest {
                        token: uuid::Uuid::new_v4(),
                        expires: now + self.guest_minutes * 60,
                        limit: self.guest_mib << 20,
                    });
                    access.record("Created guest QR".into());
                }
            });
            if let Some(g) = access.guest.as_ref().filter(|g| g.expires > now) {
                ui.label(format!(
                    "One scan · {} MiB · {}s left including upload time",
                    g.limit >> 20,
                    g.expires - now
                ));
                guest_qr(ui, &format!("{}/#pair={}", d.url, g.token));
                if ui.button("Cancel invitation").clicked() {
                    access.guest = None;
                    access.record("Cancelled guest QR".into());
                }
            }
        });
        if access.devices.is_empty() {
            ui.weak("No active sessions.");
        }
        let mut change = None;
        let mut revoke = None;
        for (id, device) in &access.devices {
            ui.separator();
            let mut p = device.permissions;
            let mut approve = false;
            ui.horizontal_wrapped(|ui| {
                ui.monospace(&id[..8]);
                ui.label(&device.name);
                ui.weak(if device.online() { "Online" } else { "Offline" });
                if device.pending {
                    approve = ui.button("Approve").clicked();
                    if ui.button("Deny").clicked() {
                        revoke = Some((id.clone(), false));
                    }
                } else if self.pending.as_ref() == Some(id) {
                    if ui.button("Confirm revoke").clicked() {
                        revoke = Some((id.clone(), device.remaining.is_none()));
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending = None;
                    }
                } else if ui.button("Revoke").clicked() {
                    self.pending = Some(id.clone());
                }
            });
            if let Some(n) = device.remaining {
                ui.weak(format!(
                    "Upload only · {} KiB left · {}s remaining",
                    n >> 10,
                    device.expires - now
                ));
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut p.browse, "Browse");
                    ui.checkbox(&mut p.upload, "Upload");
                    ui.add_enabled_ui(p.browse, |ui| {
                        ui.checkbox(&mut p.download, "Download");
                        ui.checkbox(&mut p.delete, "Delete");
                    });
                });
                if !p.browse {
                    p.download = false;
                    p.delete = false;
                }
                if approve || p != device.permissions {
                    change = Some((id.clone(), p, approve));
                }
            }
        }
        if let Some((id, p, approve)) = change {
            match access.update(&d.share.dir, &id, |device| {
                device.permissions = p;
                if approve {
                    device.pending = false;
                    device.expires = now + 86400;
                }
            }) {
                Ok(()) => access.record(format!(
                    "{} · {}",
                    &id[..8],
                    if approve {
                        "Approved"
                    } else {
                        "Permissions changed"
                    }
                )),
                Err(e) => self.notice = format!("Could not save permissions. {e}"),
            }
        }
        if let Some((id, rotate)) = revoke {
            self.pending = None;
            self.reveal = false;
            self.notice = match access.remove(&d.share.dir, &id, rotate) {
                Ok(()) if rotate => "Device revoked. Use Show to see the new access code.".into(),
                Ok(()) => "Access ended.".into(),
                Err(e) => format!("Could not save all changes. {e}"),
            };
        }
        ui.collapsing("Access history · this run", |ui| {
            for (time, event) in &access.history {
                ui.label(format!("{}s ago · {event}", now.saturating_sub(*time)));
            }
        });
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(10., 10.);
        ui.heading(egui::RichText::new("HomeDrop").size(30.).strong());
        ui.label("Share files and text over your private network.");
        ui.separator();
        ui.heading("This computer");
        if let Some((launch, enabled)) = &mut self.startup {
            if ui
                .checkbox(enabled, "Open HomeDrop and host this inbox at login")
                .changed()
            {
                let result = if *enabled {
                    launch.enable()
                } else {
                    launch.disable()
                };
                self.notice = match result {
                    Ok(()) => String::new(),
                    Err(e) => {
                        *enabled = !*enabled;
                        format!("Startup setting failed. {e}")
                    }
                };
            }
        } else {
            ui.weak("Login settings unavailable.");
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(d) = &self.details {
            ui.collapsing("Storage", |ui| {
                let mut store = d.share.storage.lock().unwrap();
                ui.label(format!(
                    "{:.2} MiB used, including {:.2} MiB unfinished",
                    store.used as f64 / 1048576.,
                    store.pending as f64 / 1048576.
                ));
                ui.horizontal_wrapped(|ui| {
                    ui.label("Limit in GiB (0 for unlimited)");
                    ui.add(egui::DragValue::new(&mut self.limit));
                    if ui.button("Save limit").clicked() {
                        self.notice = match store.set_limit(&d.share.dir, self.limit) {
                            Ok(()) => "Storage limit saved.".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                });
                ui.weak("Lowering the limit never removes existing items.");
                if store.pending > 0 {
                    if self.clear_pending {
                        ui.label("Discard all partial transfers, including active uploads?");
                        if ui.button("Confirm discard").clicked() {
                            self.clear_pending = false;
                            self.notice = match store.clear(&d.share.dir, Duration::ZERO) {
                                Ok(()) => "Unfinished uploads cleared.".into(),
                                Err(e) => e.to_string(),
                            };
                        }
                        if ui.button("Cancel").clicked() {
                            self.clear_pending = false;
                        }
                    } else if ui.button("Discard unfinished uploads").clicked() {
                        self.clear_pending = true;
                    }
                }
            });
            let details = d.clone();
            let mut access = details.share.access.lock().unwrap();
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("Open inbox", &d.url);
                ui.monospace(&d.url);
                if ui.button("Copy link").clicked() {
                    ui.ctx().copy_text(d.url.clone())
                }
            });
            ui.horizontal(|ui| {
                ui.label("Access code");
                if self.reveal {
                    ui.monospace(&access.code);
                }
                if ui
                    .button(if self.reveal { "Hide" } else { "Show" })
                    .clicked()
                {
                    self.reveal = !self.reveal;
                }
                if ui.button("Copy code").clicked() {
                    ui.ctx().copy_text(access.code.clone())
                }
            });
            ui.label("Compare this SHA-256 fingerprint with the browser certificate.");
            ui.add(egui::Label::new(egui::RichText::new(&d.fingerprint).monospace()).wrap());
            if !d.advertised {
                ui.label("Discovery unavailable. Share the link manually.");
            }
            ui.label("Keep this window open while sharing. Quit to stop hosting.");
            let now = crate::access::now();
            access.devices.retain(|_, d| d.expires > now);
            let waiting = access.devices.values().filter(|d| d.pending).count();
            if waiting > 0 {
                ui.strong(format!(
                    "{waiting} waiting for approval. Open Manage devices."
                ));
            }
            ui.collapsing("Manage devices", |ui| {
                self.manage_devices(ui, &details, &mut access, now);
            });
        } else if self.hosting {
            ui.spinner();
        } else {
            if ui.button("Start an inbox").clicked() {
                self.start();
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        ui.separator();
        ui.heading("Nearby inboxes");
        ui.label("Check the fingerprint on the other computer before joining.");
        let mut count = 0;
        for ip in self.discovery.iter().flat_map(|d| d.nearby.keys()) {
            let url = format!("https://{ip}:8787");
            if self.details.as_ref().is_some_and(|d| d.url == url) {
                continue;
            }
            ui.hyperlink_to(format!("Join {ip}"), url);
            count += 1;
        }
        if count == 0 {
            ui.weak(if self.discovery.is_some() {
                "No other inboxes found yet. You can also open the host link in your browser."
            } else {
                "Allow local network access or open the host link in your browser."
            });
        }
        if self.discovery.is_none() && ui.button("Retry discovery").clicked() {
            self.discovery = Discovery::new().ok();
        }
    }
    fn start(&mut self) {
        self.hosting = true;
        self.error = None;
        let tx = self.sender.clone();
        tokio::spawn(async move {
            if let Err(e) = super::host(Some(tx.clone())).await {
                let _ = tx.send(Err(e.to_string()));
            }
        });
    }
}

fn eligible(ip: Ipv4Addr, port: u16) -> bool {
    ip.is_private() && port == PORT
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(500));
        while let Ok(event) = self.events.try_recv() {
            match event {
                Ok(details) => {
                    self.limit =
                        (details.share.storage.lock().unwrap().limit / crate::storage::GIB) as u32;
                    self.details = Some(details);
                }
                Err(message) => {
                    self.error = Some(message);
                    self.hosting = false;
                    self.details = None;
                }
            }
        }
        if self.discovery.as_mut().is_some_and(|d| d.poll().is_err()) {
            self.discovery = None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(24))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.draw(ui);
                });
            });
    }
}

fn startup_setting() -> io::Result<Option<(auto_launch::AutoLaunch, bool)>> {
    Ok(auto_launch::AutoLaunchBuilder::new()
        .set_app_name("HomeDrop")
        .set_app_path(&std::env::current_exe()?.to_string_lossy())
        .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
        .set_args(&["--desktop", "--host"])
        .build()
        .ok()
        .and_then(|launch| launch.is_enabled().ok().map(|enabled| (launch, enabled))))
}

pub fn run(start: bool) -> io::Result<()> {
    let (sender, events) = mpsc::channel();
    let startup = startup_setting()?;
    let mut app = Desktop {
        startup,
        pending: None,
        limit: 0,
        guest_mib: 100,
        guest_minutes: 15,
        clear_pending: false,
        notice: String::new(),
        discovery: Discovery::new().ok(),
        events,
        sender,
        hosting: false,
        details: None,
        error: None,
        reveal: false,
    };
    if start {
        app.start();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([540., 495.])
            .with_min_inner_size([360., 320.]),
        ..Default::default()
    };
    eframe::run_native("HomeDrop", options, Box::new(move |_| Ok(Box::new(app))))
        .map_err(|e| io::Error::other(e.to_string()))
}

#[test]
fn only_private_homedrop_endpoints() {
    assert!(eligible(Ipv4Addr::new(192, 168, 1, 2), PORT));
    assert!(!eligible(Ipv4Addr::LOCALHOST, PORT));
    assert!(!eligible(Ipv4Addr::new(192, 168, 1, 2), 80));
    assert!(!eligible(Ipv4Addr::new(203, 0, 113, 8), PORT));
}

#[tokio::test]
#[ignore = "requires a private network with UDP broadcast"]
async fn discovers_local_host() {
    let ip = super::local_ip().unwrap();
    let host = advertise().await.unwrap();
    let mut client = Discovery::new().unwrap();
    for _ in 0..30 {
        client.poll().unwrap();
        if client.nearby.contains_key(&ip) {
            host.abort();
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("No announcement received");
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn login_setting_uses_isolated_home() {
    if let Ok(root) = std::env::var("HOMEDROP_TEST_HOME") {
        let path = std::path::PathBuf::from(root);
        assert_eq!(std::env::home_dir().unwrap(), path);
        assert!(path.join("test-marker").exists());
        let (setting, enabled) = startup_setting().unwrap().unwrap();
        assert!(!enabled);
        setting.enable().unwrap();
        let plist =
            std::fs::read_to_string(path.join("Library/LaunchAgents/HomeDrop.plist")).unwrap();
        assert!(
            setting.is_enabled().unwrap()
                && plist.contains("--host")
                && plist.contains("--desktop")
        );
        setting.disable().unwrap();
        assert!(!setting.is_enabled().unwrap());
        return;
    }
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("Library")).unwrap();
    std::fs::write(home.path().join("test-marker"), "").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env("HOME", home.path())
        .env("HOMEDROP_TEST_HOME", home.path())
        .arg("login_setting_uses_isolated_home")
        .status()
        .unwrap();
    assert!(status.success());
}
