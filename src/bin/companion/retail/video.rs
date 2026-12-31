mod mux;
mod process;
mod sound;
#[cfg(test)]
mod tests;

use super::{Game, Result, pad, progress, target::Window};
use crate::quality::{Quality, Rates};
use process::Session;
use std::{
    env,
    fs::File,
    io::Read,
    os::windows::process::CommandExt,
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
    time::Instant,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const ENCODERS: [&str; 7] = [
    "av1_nvenc",
    "av1_qsv",
    "av1_amf",
    "h264_nvenc",
    "h264_qsv",
    "h264_amf",
    "libx264",
];

fn choices(name: &str) -> Result<&'static [&'static str]> {
    match name {
        "auto" => Ok(&ENCODERS),
        "av1" => Ok(&ENCODERS[..3]),
        "h264" => Ok(&ENCODERS[3..]),
        _ => ENCODERS
            .iter()
            .position(|&s| s == name)
            .map(|i| &ENCODERS[i..=i])
            .ok_or_else(|| "Unknown encoder. Run companion encoders to see options.".into()),
    }
}

#[derive(Clone, Copy)]
struct Format {
    mask_hud: bool,
    width: u32,
    height: u32,
    fps: u32,
    quality: Quality,
    rates: Rates,
}

impl Format {
    fn new((height, fps): (u32, u32), quality: Quality) -> Result<Self> {
        let rates = quality
            .rates(height, fps)
            .ok_or("Use height 480, 720 or 1080 and 30 or 60 fps.")?;
        Ok(Self {
            mask_hud: false,
            width: (height * 8).div_ceil(9) * 2,
            height,
            fps,
            quality,
            rates,
        })
    }
}

const FILTERS: &str = concat!(
    "setpts=PTS-STARTPTS,",
    "metadata=mode=add:key=rc_first:value=1:enable='eq(n,0)',",
    r"metadata=mode=print:key=rc_first:file='pipe\:2':direct=1,",
);

pub(super) struct Prepared {
    exe: PathBuf,
    format: Format,
    pub(super) encoder: &'static str,
}

pub(super) struct Recorder {
    session: Session,
    path: PathBuf,
    window: Window,
    checked: Instant,
    audio: Option<sound::Capture>,
    exe: PathBuf,
}

fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn executable(dir: &Path, excluded: Option<&Path>) -> Option<PathBuf> {
    if !local(dir) {
        return None;
    }
    let exe = dir.join("ffmpeg.exe").canonicalize().ok()?;
    if !local(&exe) || !exe.is_file() || !exe.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    if let Some(cwd) = excluded
        && exe
            .parent()?
            .as_os_str()
            .eq_ignore_ascii_case(cwd.as_os_str())
    {
        return None;
    }
    Some(exe)
}

fn find() -> Result<PathBuf> {
    if let Some(exe) = env::current_exe()?
        .parent()
        .and_then(|p| executable(p, None))
    {
        return Ok(exe);
    }
    let cwd = env::current_dir()?.canonicalize()?;
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .find_map(|dir| executable(&dir, Some(&cwd)))
        .ok_or_else(|| "Install FFmpeg with gfxcapture beside companion.exe or on an absolute local PATH entry.".into())
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(exe.parent().unwrap())
        .creation_flags(CREATE_NO_WINDOW)
        .env_remove("FFREPORT")
        .args(["-hide_banner", "-loglevel", "error", "-n"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn checked_exe() -> Result<PathBuf> {
    pad::check()?;
    let exe = find()?;
    progress::stage("Checking FFmpeg window capture and video encoders.");
    let help = |topic: &str| {
        let mut cmd = command(&exe);
        cmd.args(["-h", topic]);
        Session::help(cmd)
    };
    if !help("filter=gfxcapture")?
        .lines()
        .any(|line| line.split_whitespace().next() == Some("hwnd"))
    {
        return Err("Update FFmpeg to a build with gfxcapture hwnd support.".into());
    }
    if !help("protocol=fd")?.contains("fd AVOptions") {
        return Err("Update FFmpeg to a build with the fd output protocol.".into());
    }
    Ok(exe)
}

pub fn encoders() -> Result<()> {
    pad::listen()?;
    let exe = checked_exe()?;
    let mut found = false;
    for encoder in ENCODERS {
        pad::check()?;
        let candidate = Prepared {
            exe: exe.clone(),
            format: Format::new((720, 60), Quality::default())?,
            encoder,
        };
        match candidate.probe() {
            Ok(()) => {
                println!("{encoder} available");
                found = true;
            }
            Err(error) => println!(
                "{encoder} unavailable   {}",
                error.to_string().lines().next().unwrap_or_default()
            ),
        }
    }
    if found {
        Ok(())
    } else {
        Err("No encoder succeeded.".into())
    }
}

pub(super) fn prepare(
    name: &str,
    size: (u32, u32),
    mask_hud: bool,
    quality: &str,
) -> Result<Prepared> {
    let mut format = Format::new(size, quality.parse()?)?;
    format.mask_hud = mask_hud;
    let choices = choices(name)?;
    let exe = checked_exe()?;
    let mut failures = Vec::new();
    for &encoder in choices {
        pad::check()?;
        let candidate = Prepared {
            exe: exe.clone(),
            format,
            encoder,
        };
        match candidate.probe() {
            Ok(()) => {
                progress::stage(&format!(
                    "{}p{} video with {encoder} at {} kbps ({quality}).",
                    format.height,
                    format.fps,
                    candidate.bitrate()
                ));
                return Ok(candidate);
            }
            Err(error) => failures.push(format!("{encoder}: {error}")),
        }
    }
    pad::check()?;
    Err(format!(
        "Encoder {name} unavailable. Try Auto or CPU H.264. {}",
        failures.join("\n")
    )
    .into())
}

fn window_source(hwnd: usize, format: Format) -> Result<String> {
    if hwnd == 0 {
        return Err("Missing GGST window handle.".into());
    }
    let Format {
        width, height, fps, ..
    } = format;
    Ok(format!(
        "gfxcapture=hwnd={hwnd}:capture_cursor=0:max_framerate={fps}:width={width}:height={height}:resize_mode=scale_aspect,hwdownload,format=bgra"
    ))
}

impl Prepared {
    pub(super) fn height(&self) -> u32 {
        self.format.height
    }

    fn bitrate(&self) -> u32 {
        let rates = self.format.rates;
        match self.encoder {
            "libx264" => rates.x264,
            name if name.starts_with("h264_") => rates.h264,
            _ => rates.av1,
        }
    }

    pub(super) fn description(&self) -> serde_json::Value {
        serde_json::json!({
            "width": self.format.width,
            "height": self.height(),
            "fps": self.format.fps,
            "quality": self.format.quality.name(),
            "targetKbps": self.bitrate(),
            "maskHud": self.format.mask_hud,
        })
    }

    fn encode(&self, source: &str) -> Command {
        let fps = self.format.fps;
        let mask = if self.format.mask_hud {
            "drawbox=x=0:y=0:w=iw:h=ih*0.22:color=black:t=fill,"
        } else {
            ""
        };
        let mut cmd = command(&self.exe);
        cmd.args([
            "-nostats",
            "-xerror",
            "-progress",
            "pipe:2",
            "-filter_complex",
        ])
        .arg(format!("{source},{FILTERS}{mask}fps={fps},format=nv12[v]"))
        .args(["-map", "[v]", "-an", "-c:v", self.encoder, "-g"])
        .arg((fps * 2).to_string());
        let compact = self.format.quality == Quality::Compact;
        match self.encoder {
            "av1_nvenc" if compact => cmd.args(["-preset", "p5", "-rc", "cbr"]),
            "av1_nvenc" | "h264_nvenc" if !compact => cmd.args(["-preset", "p5", "-rc", "vbr"]),
            "av1_amf" | "h264_amf" if !compact => {
                cmd.args(["-quality", "quality", "-rc", "vbr_peak"])
            }
            "libx264" => cmd.args(["-preset", "veryfast"]),
            _ => &mut cmd,
        };
        let kbps = self.bitrate();
        cmd.arg("-b:v").arg(format!("{kbps}k"));
        if !compact && self.encoder != "libx264" {
            cmd.arg("-maxrate").arg(format!("{}k", kbps * 2));
            cmd.arg("-bufsize").arg(format!("{}k", kbps * 4));
        }
        cmd
    }

    fn probe(&self) -> Result<()> {
        let Format {
            width, height, fps, ..
        } = self.format;
        let mut cmd = self.encode(&format!("testsrc2=s={width}x{height}:r={fps},format=bgra"));
        cmd.args(["-nostdin", "-frames:v", "8", "-f", "null", "-"]);
        Session::launch(cmd)?.complete()
    }

    pub(super) fn start(&self, game: &Game, dir: &Path, game_audio: bool) -> Result<Recorder> {
        pad::check()?;
        let window = Window::find(game)?;
        let source = window_source(window.0 as usize, self.format)?;
        let mut recorder = self.record(dir, &source, window)?;
        if game_audio {
            let pid = unsafe { windows_sys::Win32::System::Threading::GetProcessId(game.handle.0) };
            if pid == 0 {
                return Err("Cannot identify the audio source.".into());
            }
            match sound::Capture::start(pid, dir) {
                Ok(track) => recorder.audio = Some(track),
                Err(e) => warn_audio(e),
            }
        }
        Ok(recorder)
    }

    fn record(&self, dir: &Path, source: &str, window: Window) -> Result<Recorder> {
        let path = dir.join("partial.mp4");
        // Give FFmpeg a seekable, exclusively created file, never a user-supplied URL.
        let file = File::create_new(&path)
            .map_err(|error| format!("Cannot create {}: {error}", path.display()))?;
        let mut cmd = self.encode(source);
        cmd.args(["-stdin", "-f", "mp4", "fd:"])
            .stdin(Stdio::piped())
            .stdout(file);
        let session = Session::launch(cmd)?;
        Ok(Recorder {
            session,
            path,
            window,
            checked: Instant::now(),
            audio: None,
            exe: self.exe.clone(),
        })
    }
}

impl Recorder {
    pub(super) fn check(&mut self, game: &Game) -> Result<()> {
        if self.checked.elapsed().as_millis() >= 200 {
            self.checked = Instant::now();
            if Window::find(game)?.0 != self.window.0 {
                return Err("Strive window changed while recording.".into());
            }
            self.session.check()?;
            if let Some(audio) = &mut self.audio
                && let Err(e) = audio.check()
            {
                warn_audio(e);
                self.audio = None;
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self, completed: bool) -> Result<(Instant, PathBuf, bool)> {
        self.session.complete()?;
        let start = self
            .session
            .first()
            .ok_or("FFmpeg never confirmed a video frame.")?;
        valid_header(&self.path)?;
        if completed && let Some(audio) = self.audio {
            progress::stage("Adding game audio to the recording.");
            let joined = audio.finish().and_then(|data| {
                mux::combine(&self.exe, &self.path, start, &data.path, data.first)
            });
            return Ok(select_output(start, self.path, joined));
        }
        Ok((start, self.path, false))
    }
}

fn warn_audio(error: impl std::fmt::Display) {
    eprintln!("Saving video without game sound. {error}");
}

fn select_output(
    start: Instant,
    silent: PathBuf,
    joined: Result<PathBuf>,
) -> (Instant, PathBuf, bool) {
    match joined {
        Ok(path) => {
            if let Err(e) = std::fs::remove_file(silent) {
                eprintln!("Could not remove temporary video. {e}");
            }
            (start, path, true)
        }
        Err(e) => {
            warn_audio(e);
            (start, silent, false)
        }
    }
}

#[test]
fn silence_keeps_the_completed_video() {
    let path = PathBuf::from("partial.mp4");
    let start = Instant::now();
    assert_eq!(
        select_output(start, path.clone(), Err("No game sound detected".into())),
        (start, path, false)
    );
}

fn valid_header(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    if &header[4..] != b"ftyp" || file.metadata()?.len() < 512 {
        return Err("FFmpeg did not produce a valid MP4 header.".into());
    }
    Ok(())
}
