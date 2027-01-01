use crate::{folders::Folders, updates::Updates};
use std::path::PathBuf;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

use eframe::egui;
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::mpsc,
    time::{Duration, Instant},
};

use crate::hosting::{ANSWER, PORT, QUESTION};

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

pub fn translate(sw: bool, key: &str) -> &str {
    static SW: std::sync::LazyLock<BTreeMap<&str, &str>> =
        std::sync::LazyLock::new(|| serde_json::from_str(include_str!("sw.json")).unwrap());
    if sw {
        SW.get(key).copied().unwrap_or(key)
    } else {
        key
    }
}

fn tray(ctx: &egui::Context, sw: bool) -> Option<TrayIcon> {
    let image = image::load_from_memory(include_bytes!("icon-192.png"))
        .ok()?
        .thumbnail(32, 32)
        .into_rgba8();
    let icon = Icon::from_rgba(image.into_raw(), 32, 32).ok()?;
    let menu = Menu::with_items(&[
        &MenuItem::with_id("show", translate(sw, "Show HomeDrop"), true, None),
        &MenuItem::with_id("minimize", translate(sw, "Minimize"), true, None),
        &MenuItem::with_id("quit", translate(sw, "Quit HomeDrop"), true, None),
    ])
    .ok()?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("HomeDrop")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(true)
        .build()
        .ok()?;
    let ctx = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
        use egui::ViewportCommand;
        match event.id.0.as_str() {
            "show" => {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            "minimize" => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
            "quit" => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => {}
        }
    })));
    Some(tray)
}

struct Desktop {
    tray: Option<TrayIcon>,
    updates: Updates,
    language: PathBuf,
    sw: bool,
    discovery: Option<Discovery>,
    events: mpsc::Receiver<Result<Details, String>>,
    sender: mpsc::Sender<Result<Details, String>>,
    hosting: bool,
    details: Option<Details>,
    error: Option<String>,
    reveal: bool,
    pending: Option<String>,
    sources: io::Result<[String; 2]>,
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
        let sw = self.sw;
        let t = |key| translate(sw, key);
        ui.label(t("Match the browser ID before approving. Requests expire in five minutes. Revoking a regular browser rotates the access code."));
        ui.collapsing(t("Upload-only guest QR"), |ui| {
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
                if ui.button(t("Create new QR")).clicked() {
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
                if ui.button(t("Cancel invitation")).clicked() {
                    access.guest = None;
                    access.record("Cancelled guest QR".into());
                }
            }
        });
        if access.devices.is_empty() {
            ui.weak(t("No active sessions."));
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
                ui.weak(t(if device.online() { "Online" } else { "Offline" }));
                if device.pending {
                    approve = ui.button(t("Approve")).clicked();
                    if ui.button(t("Deny")).clicked() {
                        revoke = Some((id.clone(), false));
                    }
                } else if self.pending.as_ref() == Some(id) {
                    if ui.button(t("Confirm revoke")).clicked() {
                        revoke = Some((id.clone(), device.remaining.is_none()));
                    }
                    if ui.button(t("Cancel")).clicked() {
                        self.pending = None;
                    }
                } else if ui.button(t("Revoke")).clicked() {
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
                    ui.checkbox(&mut p.browse, t("Browse"));
                    ui.checkbox(&mut p.upload, t("Upload"));
                    ui.add_enabled_ui(p.browse, |ui| {
                        ui.checkbox(&mut p.download, t("Download"));
                        ui.checkbox(&mut p.delete, t("Delete"));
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
        ui.collapsing(t("Access history · this run"), |ui| {
            for (time, event) in &access.history {
                ui.label(format!("{}s ago · {event}", now.saturating_sub(*time)));
            }
        });
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(10., 10.);
        ui.horizontal_wrapped(|ui| {
            ui.heading(egui::RichText::new("HomeDrop").size(30.).strong());
            let old = self.sw;
            ui.selectable_value(&mut self.sw, false, "English");
            ui.selectable_value(&mut self.sw, true, "Kiswahili");
            if old != self.sw {
                self.tray = tray(ui.ctx(), self.sw);
                if let Err(e) = std::fs::create_dir_all(self.language.parent().unwrap())
                    .and_then(|_| std::fs::write(&self.language, if self.sw { "sw" } else { "en" }))
                {
                    self.notice = e.to_string();
                }
            }
        });
        let sw = self.sw;
        let t = |key| translate(sw, key);
        ui.label(t("Share files and text over your private network."));
        ui.separator();
        ui.heading(t("This computer"));
        if let Some((launch, enabled)) = &mut self.startup {
            if ui
                .checkbox(enabled, t("Open HomeDrop and host this inbox at login"))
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
            ui.weak(t("Login settings unavailable."));
        }
        self.updates.draw(ui, sw);
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(d) = &self.details {
            let help = t(
                "Enter one absolute folder path per line. Scans include subfolders every minute.",
            );
            let stop = t("Clear a list and save to stop future imports. Existing copies stay.");
            ui.collapsing(t("Automatic folders"), |ui| {
                let [share, photos] = match &mut self.sources {
                    Ok(fields) => fields,
                    Err(e) => {
                        ui.label(e.to_string());
                        return;
                    }
                };
                ui.label(help);
                ui.strong(t("Share all files with everyone"));
                ui.text_edit_multiline(share);
                ui.strong(t("Back up photos privately on this computer"));
                ui.text_edit_multiline(photos);
                ui.weak(stop);
                if ui.button(t("Save folders")).clicked() {
                    let paths = |text: &str| {
                        text.lines()
                            .filter(|p| !p.is_empty())
                            .map(PathBuf::from)
                            .collect()
                    };
                    let config = Folders {
                        share: paths(share),
                        photos: paths(photos),
                    };
                    self.notice = match config.save(&d.share.dir) {
                        Ok(()) => t("Folders saved. Changes apply on the next scan.").to_owned(),
                        Err(e) => e.to_string(),
                    };
                }
                let store = d.share.storage.lock().unwrap();
                ui.label(format!("{} · {}", t("Private photos"), store.photos.len()));
                if let Some(e) = &store.folder_error {
                    ui.colored_label(ui.visuals().error_fg_color, e.to_string());
                }
            });
            ui.collapsing(t("Storage"), |ui| {
                let mut store = d.share.storage.lock().unwrap();
                ui.label(format!(
                    "{:.2} MiB used, including {:.2} MiB unfinished",
                    store.used as f64 / 1048576.,
                    store.pending as f64 / 1048576.
                ));
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("Limit in GiB (0 for unlimited)"));
                    ui.add(egui::DragValue::new(&mut self.limit));
                    if ui.button(t("Save limit")).clicked() {
                        self.notice = match store.set_limit(&d.share.dir, self.limit) {
                            Ok(()) => "Storage limit saved.".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                });
                ui.weak(t("Lowering the limit never removes existing items."));
                if store.pending > 0 {
                    if self.clear_pending {
                        ui.label(t(
                            "Discard all partial transfers, including active uploads?",
                        ));
                        if ui.button(t("Confirm discard")).clicked() {
                            self.clear_pending = false;
                            self.notice = match store.clear(&d.share.dir, Duration::ZERO) {
                                Ok(()) => "Unfinished uploads cleared.".into(),
                                Err(e) => e.to_string(),
                            };
                        }
                        if ui.button(t("Cancel")).clicked() {
                            self.clear_pending = false;
                        }
                    } else if ui.button(t("Discard unfinished uploads")).clicked() {
                        self.clear_pending = true;
                    }
                }
            });
            let details = d.clone();
            let mut access = details.share.access.lock().unwrap();
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to(t("Open inbox"), &d.url);
                ui.monospace(&d.url);
                if ui.button(t("Copy link")).clicked() {
                    ui.ctx().copy_text(d.url.clone())
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("Access code"));
                if self.reveal {
                    ui.monospace(&access.code);
                }
                if ui
                    .button(t(if self.reveal { "Hide" } else { "Show" }))
                    .clicked()
                {
                    self.reveal = !self.reveal;
                }
                if ui.button(t("Copy code")).clicked() {
                    ui.ctx().copy_text(access.code.clone())
                }
            });
            ui.label(t(
                "Compare this SHA-256 fingerprint with the browser certificate.",
            ));
            ui.add(egui::Label::new(egui::RichText::new(&d.fingerprint).monospace()).wrap());
            if !d.advertised {
                ui.label(t("Discovery unavailable. Share the link manually."));
            }
            ui.label(t("Minimize to keep sharing. Quit to stop hosting."));
            let now = crate::access::now();
            access.devices.retain(|_, d| d.expires > now);
            let waiting = access.devices.values().filter(|d| d.pending).count();
            if waiting > 0 {
                ui.strong(format!(
                    "{waiting} waiting for approval. Open Manage devices."
                ));
            }
            ui.collapsing(t("Manage devices"), |ui| {
                self.manage_devices(ui, &details, &mut access, now);
            });
        } else if self.hosting {
            ui.spinner();
        } else {
            if ui.button(t("Start an inbox")).clicked() {
                self.start();
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        ui.separator();
        ui.heading(t("Nearby inboxes"));
        ui.label(t(
            "Check the fingerprint on the other computer before joining.",
        ));
        let mut count = 0;
        for ip in self.discovery.iter().flat_map(|d| d.nearby.keys()) {
            let url = format!("https://{ip}:8787");
            if self.details.as_ref().is_some_and(|d| d.url == url) {
                continue;
            }
            ui.hyperlink_to(format!("{} {ip}", t("Join")), url);
            count += 1;
        }
        if count == 0 {
            ui.weak(t(if self.discovery.is_some() {
                "No other inboxes found yet. You can also open the host link in your browser."
            } else {
                "Allow local network access or open the host link in your browser."
            }));
        }
        if self.discovery.is_none() && ui.button(t("Retry discovery")).clicked() {
            self.discovery = Discovery::new().ok();
        }
    }
    fn start(&mut self) {
        self.hosting = true;
        self.error = None;
        let tx = self.sender.clone();
        tokio::spawn(async move {
            if let Err(e) = super::host(super::HostMode::Desktop(tx.clone())).await {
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
        self.updates.tick();
        ctx.request_repaint_after(Duration::from_millis(500));
        while let Ok(event) = self.events.try_recv() {
            match event {
                Ok(details) => {
                    self.limit =
                        (details.share.storage.lock().unwrap().limit / crate::storage::GIB) as u32;
                    self.sources = Folders::load(&details.share.dir).map(|folders| {
                        [folders.share, folders.photos].map(|list| {
                            list.iter()
                                .map(|p| p.to_string_lossy())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                    });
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
    let dir = std::env::home_dir()
        .ok_or_else(|| io::Error::other("Cannot locate your home directory"))?
        .join(".home-file-transfer");
    let language = dir.join("language");
    let mut app = Desktop {
        tray: None,
        updates: Updates::new(dir.join("updates")),
        sw: std::fs::read_to_string(&language).is_ok_and(|s| s == "sw"),
        language,
        startup,
        pending: None,
        sources: Ok(Default::default()),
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
    eframe::run_native(
        "HomeDrop",
        options,
        Box::new(move |cc| {
            app.tray = tray(&cc.egui_ctx, app.sw);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| io::Error::other(e.to_string()))
}

#[test]
fn language_catalog() {
    assert_eq!(translate(true, "Show HomeDrop"), "Onyesha HomeDrop");
    assert_eq!(translate(false, "Download"), "Download");
    assert_eq!(translate(true, "HomeDrop"), "HomeDrop");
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
    let host = crate::hosting::advertise().await.unwrap();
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
