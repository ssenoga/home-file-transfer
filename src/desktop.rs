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

pub struct Details {
    pub url: String,
    pub code: String,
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
}

impl Desktop {
    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(10., 10.);
        ui.heading(egui::RichText::new("HomeDrop").size(30.).strong());
        ui.label("Share files and text over your private network.");
        ui.separator();
        ui.heading("This computer");
        if let Some(d) = &self.details {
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
                    ui.monospace(&d.code);
                }
                if ui
                    .button(if self.reveal { "Hide" } else { "Show" })
                    .clicked()
                {
                    self.reveal = !self.reveal;
                }
                if ui.button("Copy code").clicked() {
                    ui.ctx().copy_text(d.code.clone())
                }
            });
            ui.label("Compare this SHA-256 fingerprint with the browser certificate.");
            ui.add(egui::Label::new(egui::RichText::new(&d.fingerprint).monospace()).wrap());
            if !d.advertised {
                ui.label("Discovery unavailable. Share the link manually.");
            }
            ui.label("Keep this window open while sharing. Quit to stop hosting.");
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
                Ok(details) => self.details = Some(details),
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

pub fn run(start: bool) -> io::Result<()> {
    let (sender, events) = mpsc::channel();
    let mut app = Desktop {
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
