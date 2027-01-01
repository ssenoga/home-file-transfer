use eframe::egui;
use semver::Version;
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

const REPO: &str = "ssenoga/home-file-transfer";
const WORKFLOW: &str = "ssenoga/home-file-transfer/.github/workflows/installers.yml";

fn installer() -> io::Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64" | "x86_64") => Ok("HomeDrop-macOS-universal.pkg"),
        ("windows", "x86_64") => Ok("HomeDrop-Windows-x64.exe"),
        ("linux", "x86_64") => Ok("HomeDrop-Linux-amd64.deb"),
        _ => Err(io::Error::other("No installer for this platform.")),
    }
}

fn newer(tag: &str) -> io::Result<bool> {
    let version = tag
        .strip_prefix('v')
        .and_then(|v| Version::parse(v).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
        .ok_or_else(|| io::Error::other("Expected a stable vX.Y.Z release."))?;
    Ok(version > Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
}

fn gh(args: &[&str], dir: &Path) -> io::Result<String> {
    #[cfg(target_os = "macos")]
    let binary = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .unwrap_or("gh");
    #[cfg(not(target_os = "macos"))]
    let binary = "gh";
    let mut command = Command::new(binary);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x08000000);
    let result = command
        .args(args)
        .args(["--repo", REPO])
        .current_dir(dir)
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .output()
        .map_err(|_| io::Error::other("Install GitHub CLI (gh) and sign in to check updates."))?;
    if !result.status.success() {
        return Err(io::Error::other(match args[0..2] {
            ["attestation", _] => "Build verification failed. Installation blocked.",
            ["release", "download"] => "Could not download the release installer.",
            _ => "Check your connection and GitHub CLI sign-in.",
        }));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn check(
    dir: &Path,
    run: impl Fn(&[&str], &Path) -> io::Result<String>,
) -> io::Result<Option<(String, PathBuf)>> {
    let name = installer()?;
    std::fs::create_dir_all(dir)?;
    let tmp = tempfile::tempdir_in(dir)?;
    let tag = run(
        &["release", "view", "--json", "tagName", "--jq", ".tagName"],
        tmp.path(),
    )?;
    if !newer(&tag)? {
        return Ok(None);
    }
    run(
        &["release", "download", &tag, "--pattern", name],
        tmp.path(),
    )?;
    run(
        &[
            "attestation",
            "verify",
            name,
            "--signer-workflow",
            WORKFLOW,
            "--source-ref",
            &format!("refs/tags/{tag}"),
            "--deny-self-hosted-runners",
        ],
        tmp.path(),
    )?;
    let dest = dir.join(name);
    std::fs::rename(tmp.path().join(name), &dest)?;
    Ok(Some((tag, dest)))
}

fn launch(path: &Path) -> io::Result<()> {
    let mut command = match std::env::consts::OS {
        "windows" => Command::new(path),
        "macos" => {
            let mut c = Command::new("/usr/bin/open");
            c.arg(path);
            c
        }
        _ => {
            let mut c = Command::new("xdg-open");
            c.arg(path);
            c
        }
    };
    command.spawn().map(|_| ())
}

type ResultChannel = mpsc::Receiver<io::Result<Option<(String, PathBuf)>>>;

pub struct Updates {
    dir: PathBuf,
    enabled: bool,
    next: Instant,
    pending: Option<ResultChannel>,
    status: String,
}

impl Updates {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            enabled: dir.join("automatic").is_file(),
            dir,
            next: Instant::now(),
            pending: None,
            status: String::new(),
        }
    }

    fn start(&mut self) {
        self.next = Instant::now() + Duration::from_secs(86400);
        let dir = self.dir.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let _ = tx.send(check(&dir, gh));
        });
    }

    pub fn tick(&mut self) {
        if self.enabled && self.pending.is_none() && Instant::now() >= self.next {
            self.start()
        }
        let Some(rx) = &self.pending else { return };
        let result = match rx.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(io::Error::other("Update check interrupted.")),
        };
        self.pending = None;
        self.status = match result {
            Ok(None) => "HomeDrop is up to date.".into(),
            Ok(Some((tag, path))) => match launch(&path) {
                Ok(()) => {
                    format!("Verified {tag}. Finish in the system installer after transfers end.")
                }
                Err(e) => format!("Could not open installer. {e}"),
            },
            Err(e) => e.to_string(),
        };
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, sw: bool) {
        let t = |key| crate::desktop::translate(sw, key);
        let help = "Uses GitHub CLI to check, download and open verified installers. Your system handles installation.";
        ui.collapsing(t("Software updates"), |ui| {
            ui.label(t(help));
            ui.add_enabled_ui(self.pending.is_none(), |ui| {
                let label = t("Check automatically on startup and daily");
                if ui.checkbox(&mut self.enabled, label).changed() {
                    let marker = self.dir.join("automatic");
                    let result = if self.enabled {
                        std::fs::create_dir_all(&self.dir)
                            .and_then(|_| std::fs::write(marker, b"1"))
                    } else {
                        std::fs::remove_file(marker)
                    };
                    if let Err(e) = result {
                        self.enabled = !self.enabled;
                        self.status = e.to_string();
                    }
                }
                if ui.button(t("Check for updates")).clicked() {
                    self.start()
                }
            });
            if self.pending.is_some() {
                ui.spinner();
            }
            if !self.status.is_empty() {
                ui.label(crate::desktop::translate(sw, &self.status));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installer_requires_matching_provenance() {
        let Ok(name) = installer() else { return };
        let dir = tempfile::tempdir().unwrap();
        for trusted in [false, true] {
            let result = check(dir.path(), |args, cwd| {
                match args {
                    ["release", "view", ..] => return Ok("v999.0.0".into()),
                    ["release", "download", "v999.0.0", "--pattern", file] if *file == name => {
                        std::fs::write(cwd.join(file), b"fixture")?;
                    }
                    [
                        "attestation",
                        "verify",
                        file,
                        "--signer-workflow",
                        WORKFLOW,
                        "--source-ref",
                        "refs/tags/v999.0.0",
                        "--deny-self-hosted-runners",
                    ] if *file == name => {
                        assert_eq!(std::fs::read(cwd.join(file))?, b"fixture");
                        if !trusted {
                            return Err(io::Error::other("bad attestation"));
                        }
                    }
                    _ => panic!("unexpected arguments: {args:?}"),
                }
                Ok(String::new())
            });
            assert_eq!(result.is_ok(), trusted);
            assert_eq!(dir.path().join(name).exists(), trusted);
        }
    }

    #[test]
    fn only_new_stable_tags() {
        assert!(newer("v999.0.0").unwrap());
        assert!(!newer(concat!("v", env!("CARGO_PKG_VERSION"))).unwrap());
        assert!(!newer("v0.0.1").unwrap());
        for tag in [
            "v999.0.0-beta",
            "v999.0.0+build",
            "../file",
            "-R",
            "v1.0.0\nother",
        ] {
            assert!(newer(tag).is_err());
        }
    }
}
