use super::*;
use std::{fs, os::windows::process::CommandExt};
type Check = (&'static str, String, bool);
#[derive(Default)]
pub(super) struct Checks {
    worker: Option<Receiver<Vec<Check>>>,
    data: Vec<Check>,
}
fn supports_capture() -> bool {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut u32) -> i32;
    }
    let mut version = [0u32; 69];
    version[0] = size_of_val(&version) as u32;
    unsafe { RtlGetVersion(version.as_mut_ptr()) == 0 && version[3] >= 20348 }
}
fn game() -> Option<bool> {
    let path = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?).join(
        r"Steam\steamapps\common\GUILTY GEAR STRIVE\RED\Binaries\Win64\GGST-Win64-Shipping.exe",
    );
    let mut sha = Sha256::new();
    std::io::copy(&mut fs::File::open(path).ok()?, &mut sha).ok()?;
    Some(format!("{:x}", sha.finalize()) == roundcheck::strive::SHA256)
}
fn check(dir: Option<PathBuf>) -> Vec<Check> {
    let mut rows = Vec::new();
    let game = game();
    rows.push((
        "Steam build",
        match game {
            Some(true) => format!("{} supported", roundcheck::strive::STEAM_BUILD),
            Some(false) => "Unsupported build. Existing logs remain available.".into(),
            None => "Strive was not found in the default Steam library.".into(),
        },
        game == Some(true),
    ));
    let direct = std::env::current_exe().ok().is_some_and(|exe| {
        [
            "companion.exe",
            "roundcheck-launcher.exe",
            "roundcheck_direct.dll",
        ]
        .iter()
        .all(|n| exe.with_file_name(n).is_file())
    });
    rows.push((
        "Offline playback",
        if direct {
            "Companion, launcher and DLL found"
        } else {
            "Extract all files from the Windows ZIP."
        }
        .into(),
        direct,
    ));
    let ff = roundcheck::ffmpeg::find().and_then(|path| {
        let v = std::process::Command::new(path)
            .arg("-version")
            .creation_flags(0x08000000)
            .output()
            .ok()?;
        v.status.success().then(|| {
            String::from_utf8_lossy(&v.stdout)
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let present = ff.is_some();
    rows.push((
        "Video tools",
        ff.unwrap_or_else(|| "Run Install FFmpeg.cmd in the application folder.".into()),
        present,
    ));
    let capacity = dir
        .as_deref()
        .and_then(|path| automatic::space::available(path).ok())
        .map(|bytes| bytes >> 30);
    rows.push((
        "Recording drive",
        capacity.map_or_else(
            || "Choose a local folder.".into(),
            |gb| format!("{gb} GB free    Keep room for temporary files."),
        ),
        capacity.is_some_and(|gb| gb > 0),
    ));
    let supported = supports_capture();
    rows.push((
        "Game audio",
        if supported {
            "Windows supports process capture. Check Volume Mixer."
        } else {
            "Loopback needs Windows build 20348 or newer."
        }
        .into(),
        supported,
    ));
    rows
}
impl Checks {
    pub(super) fn result(&self, key: &str) -> (&str, bool) {
        if self.worker.is_some() {
            return ("Checking…", false);
        }
        self.data
            .iter()
            .find(|r| r.0 == key)
            .map(|r| (r.1.as_str(), r.2))
            .unwrap_or(("Run setup checks to retry.", false))
    }
    pub(super) fn start(&mut self, dir: Option<PathBuf>) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(check(dir));
        });
    }
    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.worker else { return false };
        match rx.try_recv() {
            Ok(data) => self.data = data,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => self.data = vec![("Checks", "Setup check interrupted. Retry.".into(), false)],
        }
        self.worker = None;
        true
    }
}

pub(super) fn paint(a: &App, c: &mut Canvas, w: i32, checks: &Checks) {
    c.label(30, 226, 250, "Setup checks", -20, TEXT);
    if checks.worker.is_some() {
        c.label(250, 229, 240, "Checking this PC…", 15, DIM);
    } else {
        c.button(
            [w - 160, 222, 130, 32],
            "Run checks",
            Action::Setup(Change::Probe),
            false,
        );
    }
    let mut row = |i: i32, key: &str, text: &str, ok: bool, button: &str, action: Action| {
        let y = 268 + i * 43;
        c.fill([30, y, w - 60, 1], LINE);
        c.label(32, y + 8, 160, key, -15, TEXT);
        c.label(
            198,
            y + 9,
            w - 401,
            text,
            14,
            if ok { DIM } else { WARNING },
        );
        c.button([w - 192, y + 5, 162, 32], button, action, false);
    };
    row(
        0,
        "Replay folder",
        &format!(
            "{} local saves    {} indexed logs",
            a.slots.len(),
            a.facts.len()
        ),
        !a.slots.is_empty(),
        "Link folder",
        Action::Folder,
    );
    for (i, (key, text, ok)) in checks.data.iter().enumerate() {
        let (button, action) = match i {
            0 => ("Releases", Action::Setup(Change::Releases)),
            1 | 2 => ("App folder", Action::Setup(Change::Folder)),
            3 => ("Choose folder", Action::Storage(false)),
            _ => ("Recording", Action::SettingsPage(1)),
        };
        row(i as i32 + 1, key, text, *ok, button, action);
    }
    row(
        6,
        "Reference data",
        &format!(
            "{} fighters    Move revision {}    Checked daily on launch",
            crate::roster::all().len(),
            crate::move_data::active().revision
        ),
        true,
        "Browse moves",
        Action::Tab(Section::Moves),
    );
}
