mod diagnostics;
mod guide;
pub(super) use guide::paint as guide;
mod install;
use super::*;
pub(super) use install::recovery::startup;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

const PARTS: [&str; 10] = [
    "LICENSE",
    "README.md",
    "NOTICES.txt",
    "COMPANION.md",
    "DEVELOPMENT.md",
    "Install FFmpeg.cmd",
    "roundcheck_direct.dll",
    "roundcheck-launcher.exe",
    "companion.exe",
    "roundcheck-desktop.exe",
];
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/Zeffuro/Roundcheck/releases";
const LIMIT: usize = 32 << 20;
type Package = [Vec<u8>; PARTS.len()];

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Clone, PartialEq, Debug)]
struct Asset {
    tag: String,
    size: usize,
    digest: String,
    path: String,
}

fn version(raw: &str) -> Option<[u32; 3]> {
    let mut numbers = raw.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let token = numbers.next()?;
        *n = token.parse().ok()?;
        if token != n.to_string() {
            return None;
        }
    }
    numbers.next().is_none().then_some(result)
}

fn select(bytes: &[u8], current: &str) -> Outcome<Option<Asset>> {
    let invalid = "No compatible stable Windows package. Open Releases for details.";
    let meta: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid)?;
    let tag = meta["tag_name"].as_str().ok_or(invalid)?;
    let v = tag.strip_prefix('v').ok_or(invalid)?;
    if meta["draft"] != false || meta["prerelease"] != false {
        return Err(invalid.into());
    }
    if version(v).ok_or(invalid)? <= version(current).ok_or(invalid)? {
        return Ok(None);
    }
    let name = format!("Roundcheck-{v}-windows-x64.zip");
    let mut assets = meta["assets"]
        .as_array()
        .ok_or(invalid)?
        .iter()
        .filter(|a| a["name"] == name);
    let a = assets.next().ok_or(invalid)?;
    let size = usize::try_from(a["size"].as_u64().ok_or(invalid)?).map_err(|_| invalid)?;
    let hash = a["digest"].as_str().ok_or(invalid)?;
    if assets.next().is_some()
        || a["state"] != "uploaded"
        || !(1..=LIMIT).contains(&size)
        || !hash
            .strip_prefix("sha256:")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid.into());
    }
    Ok(Some(Asset {
        tag: tag.into(),
        path: format!("/Zeffuro/Roundcheck/releases/download/{tag}/{name}"),
        size,
        digest: hash.into(),
    }))
}

fn latest(current: &str) -> Outcome<Option<Asset>> {
    let data = crate::http::download(
        "api.github.com",
        "/repos/Zeffuro/Roundcheck/releases/latest",
        512 << 10,
    )
    .map_err(|e| format!("Release check failed. {e}"))?;
    select(&data, current)
}

fn verify(asset: &Asset, bytes: &[u8]) -> Option<Package> {
    if bytes.len() != asset.size || !asset.digest.eq_ignore_ascii_case(&digest(bytes)) {
        return None;
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    zip.validate_header_consistency().ok()?;
    if zip.len() != PARTS.len() {
        return None;
    }
    let mut files: Package = std::array::from_fn(|_| Vec::new());
    let mut budget = 64u64 << 20;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).ok()?;
        let index = PARTS
            .iter()
            .position(|name| name.as_bytes() == entry.name_raw())?;
        let data = &mut files[index];
        let size = entry.size();
        if !data.is_empty()
            || entry.is_symlink()
            || entry.encrypted()
            || !(1..=budget).contains(&size)
        {
            return None;
        }
        if entry.take(size + 1).read_to_end(data).ok()? as u64 != size {
            return None;
        }
        budget -= size;
        if PARTS[index].ends_with(".exe") || PARTS[index].ends_with(".dll") {
            let offset = u32::from_le_bytes(data.get(60..64)?.try_into().ok()?) as usize;
            if !data.starts_with(b"MZ") || !data.get(offset..)?.starts_with(b"PE\0\0\x64\x86") {
                return None;
            }
        }
    }
    Some(files)
}

fn fetch(asset: &Asset) -> Outcome<Package> {
    let bytes = crate::http::release_asset(&asset.path, asset.size)
        .map_err(|e| format!("Download failed. {e}"))?;
    verify(asset, &bytes).ok_or("Archive verification failed. Nothing installed.".into())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Check,
    Finish,
    Recommended,
    Download,
    Install,
    Releases,
    Auto,
    Probe,
    Folder,
    Contrast,
}
enum ResultKind {
    Current,
    Found(Asset),
    Ready(Box<Package>),
}

#[derive(Default)]
pub(super) struct Setup {
    pub message: String,
    pub contrast: bool,
    auto: bool,
    asset: Option<Asset>,
    ready: Option<Package>,
    worker: Option<Receiver<Outcome<ResultKind>>>,
    diagnostics: diagnostics::Checks,
}

fn flag(name: &str) -> Outcome<PathBuf> {
    Ok(local()?.join("Roundcheck").join(name))
}
fn toggle(name: &str, enabled: &mut bool, preview: bool) -> Outcome<()> {
    if !preview {
        let path = flag(name)?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(path, if *enabled { "off" } else { "on" }).map_err(|e| e.to_string())?;
    }
    *enabled = !*enabled;
    Ok(())
}

impl Setup {
    pub fn init(&mut self) {
        let enabled = |s| {
            flag(s)
                .and_then(|path| read(&path, 10))
                .is_ok_and(|d| d == b"on")
        };
        self.auto = enabled("check-updates.txt");
        self.contrast = enabled("contrast.txt");
        if self.auto {
            self.check(None)
        }
    }
    fn check(&mut self, download: Option<Asset>) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.message = if download.is_some() {
            "Downloading and verifying the Windows package…"
        } else {
            "Checking stable releases… "
        }
        .into();
        self.ready = None;
        self.asset = None;
        self.worker = Some(rx);
        std::thread::spawn(move || {
            let result = latest(VERSION).and_then(|found| match found {
                Some(asset) if download.as_ref() == Some(&asset) => {
                    fetch(&asset).map(Box::new).map(ResultKind::Ready)
                }
                Some(asset) => Ok(ResultKind::Found(asset)),
                None => Ok(ResultKind::Current),
            });
            let _ = tx.send(result);
        });
    }
    pub fn poll(&mut self) -> bool {
        let changed = self.diagnostics.poll();
        let Some(rx) = &self.worker else {
            return changed;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err("Update worker stopped. Retry.".into()),
            _ => return changed,
        };
        self.worker = None;
        self.message = match result {
            Err(e) => e,
            Ok(ResultKind::Current) => format!("Up to date    v{VERSION}"),
            Ok(ResultKind::Found(asset)) => {
                let message = format!(
                    "{} available    {:.1} MB",
                    asset.tag,
                    asset.size as f64 / 1e6
                );
                self.asset = Some(asset);
                message
            }
            Ok(ResultKind::Ready(package)) => {
                self.ready = Some(*package);
                "Download verified. Ready to restart.".into()
            }
        };
        true
    }
    pub fn available(&self) -> bool {
        self.asset.is_some() || self.ready.is_some()
    }
}

impl App {
    pub(super) fn probe(&mut self) {
        self.setup
            .diagnostics
            .start(self.storage.roots().into_iter().next());
    }
    pub(super) fn setup_change(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        use Change::*;
        match change {
            Finish => self.finish_guide()?,
            Recommended => self.configure(Action::Setup(Recommended))?,
            Check => {
                self.tab = Section::Settings;
                if self.settings_page != 3 {
                    self.settings_page = 3;
                    self.probe();
                }
                if !self.setup.available() {
                    self.setup.check(None)
                }
            }
            Releases => settings::open_url(hwnd, RELEASES)?,
            Contrast => toggle("contrast.txt", &mut self.setup.contrast, self.preview)?,
            Auto => toggle("check-updates.txt", &mut self.setup.auto, self.preview)?,
            Folder => Self::open_media(
                hwnd,
                &std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .with_file_name(""),
                false,
            )?,
            Probe => self.probe(),
            Download => {
                if self.preview || !install::portable() {
                    return Err("Use Releases to update this copy. In-app installation requires the complete extracted ZIP.".into());
                }
                self.setup.check(self.setup.asset.clone());
            }
            Install => {
                if self.preview
                    || self.playback.running()
                    || self.auto.locked()
                    || self.clip.busy()
                    || self.batch.count() > 0
                    || self.scan.is_some()
                {
                    return Err("Finish recording and exports, turn off automatic capture and clear the queue first.".into());
                }
                if unsafe { GetWindowTextLengthW(self.editor) } > 0
                    || !self.drafts.is_empty()
                    || !self.search.question.is_empty()
                {
                    return Err(
                        "Save draft notes and clear any coach question before restarting.".into(),
                    );
                }
                let files = self
                    .setup
                    .ready
                    .as_ref()
                    .ok_or("Check for updates first.")?;
                if unsafe {
                    MessageBoxW(
                        hwnd,
                        w!(
                            "Replace Roundcheck and restart? The previous version stays in .roundcheck-previous. Your replay files and preferences stay in place."
                        ),
                        w!("Update Roundcheck"),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                } != IDYES
                {
                    return Ok(());
                }
                install::apply(files).map_err(|e| match e{
                    install::Failure::Install=>"Could not install. Close other copies or use Releases.",
                    install::Failure::Recovery=>"Restore the previous files from .roundcheck-previous and .roundcheck-updating before restarting."
                })?;
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn paint(a: &App, c: &mut Canvas, w: i32) {
    let s = &a.setup;
    c.label(30, 132, 180, "Application", -18, TEXT);
    c.label(
        188,
        133,
        w - 535,
        if s.message.is_empty() {
            "Stable releases from GitHub"
        } else {
            &s.message
        },
        15,
        if s.available() { LIME } else { DIM },
    );
    let (label, change) = if s.ready.is_some() {
        ("Install and restart", Change::Install)
    } else if s.asset.is_some() {
        ("Download update", Change::Download)
    } else {
        ("Check for updates", Change::Check)
    };
    if s.worker.is_none() {
        c.button([w - 326, 126, 180, 34], label, Action::Setup(change), true);
    }
    c.button(
        [w - 138, 126, 108, 34],
        "Releases",
        Action::Setup(Change::Releases),
        false,
    );
    c.segment(
        [30, 172, 212, 32],
        if s.auto {
            "Check at startup   On"
        } else {
            "Check at startup   Off"
        },
        Action::Setup(Change::Auto),
        s.auto,
    );
    c.segment(
        [252, 172, 200, 32],
        if s.contrast {
            "High contrast   On"
        } else {
            "High contrast   Off"
        },
        Action::Setup(Change::Contrast),
        s.contrast,
    );
    c.label(
        470,
        176,
        w - 500,
        "Downloads and restarts require your approval.",
        14,
        DIM,
    );
    diagnostics::paint(a, c, w, &s.diagnostics);
}
#[cfg(test)]
mod tests;
