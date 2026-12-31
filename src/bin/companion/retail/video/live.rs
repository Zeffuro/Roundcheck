mod hud;
mod segments;
#[cfg(test)]
mod tests;

use super::{
    Prepared, Result, Session, Window, pad, prepare, progress, sound::rolling, warn_audio,
    window_source,
};
use crate::retail::{Handle, IMAGE, game_pid, name};
use hud::{Detector, Event, Hud};
use segments::{Clip, Segments};
use std::{
    fs::{self, File},
    io::{self, BufRead, Read},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        QueryFullProcessImageNameW, WaitForSingleObject,
    },
};

struct Source {
    handle: Handle,
}

impl Source {
    fn open(pid: u32) -> Result<Self> {
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let handle = Handle(handle);
        let mut path = [0; 1024];
        let mut len = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(handle.0, 0, path.as_mut_ptr(), &mut len) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let path = PathBuf::from(name(&path[..len as usize]));
        if path.file_name() != Some(IMAGE.as_ref()) {
            return Err("GGST process changed.".into());
        }
        Ok(Self { handle })
    }

    fn running(&self) -> Result<bool> {
        match unsafe { WaitForSingleObject(self.handle.0, 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(io::Error::last_os_error().into()),
        }
    }
}

fn lock(root: &Path) -> Result<(File, PathBuf)> {
    use std::os::windows::fs::MetadataExt;
    let root = root.canonicalize()?;
    if !roundcheck::ffmpeg::local(&root) {
        return Err("Use a local recording folder.".into());
    }
    let marker = root.join(".roundcheck-v1");
    let meta = marker.symlink_metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Expected a Roundcheck marker file.".into());
    }
    let file = File::options().read(true).write(true).open(marker)?;
    file.try_lock()
        .map_err(|_| "Another companion is using this output folder")?;
    let dir = root.join("live");
    if !dir.try_exists()? {
        fs::create_dir(&dir)?;
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Invalid live recording folder.".into());
    }
    Ok((file, dir))
}

fn commands(mut input: impl BufRead + Send + 'static) -> Result<Receiver<()>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("live controls".into())
        .spawn(move || {
            let mut line = String::new();
            loop {
                line.clear();
                let Ok(1..=64) = input.by_ref().take(65).read_line(&mut line) else {
                    break;
                };
                if line.trim() == "end" {
                    let _ = tx.try_send(());
                }
            }
        })?;
    Ok(rx)
}

pub fn run(
    root: &Path,
    encoder: &str,
    size: (u32, u32),
    quality: &str,
    mask: bool,
    sound: bool,
) -> Result<()> {
    super::Format::new(size, quality.parse()?)?;
    super::choices(encoder)?;
    let (_lock, dir) = lock(root)?;
    let control = commands(io::BufReader::new(io::stdin()))?;
    pad::listen()?;
    let Some(pid) = game_pid()? else {
        return Ok(());
    };
    let game = Source::open(pid)?;
    progress::stage("Waiting for the Strive window.");
    loop {
        if matches!(control.try_recv(), Err(TryRecvError::Disconnected)) || !game.running()? {
            return Ok(());
        }
        pad::check()?;
        if Window::for_pid(pid).is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let encoder = encoder.to_owned();
    let quality = quality.to_owned();
    let probe = thread::Builder::new()
        .name("live encoder check".into())
        .spawn(move || prepare(&encoder, size, mask, &quality).map_err(|e| e.to_string()))?;
    while !probe.is_finished() {
        if matches!(
            control.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ) || !game.running()?
        {
            return Ok(());
        }
    }
    let plan = probe.join().map_err(|_| "Encoder check failed.")??;
    if matches!(control.try_recv(), Err(TryRecvError::Disconnected)) || !game.running()? {
        return Ok(());
    }
    if game_pid()? != Some(pid) {
        return Err("GGST process changed.".into());
    }
    let window = Window::for_pid(pid)?;
    let source = window_source(window.0 as usize, plan.format)?;
    let mut stream = Monitor::start(&plan, &dir, &source, sound.then_some(pid))?;
    progress::stage("Waiting for a match in the Strive window.");
    let mut checked = Instant::now();
    let result = (|| -> Result<()> {
        loop {
            match control.try_recv() {
                Ok(()) => stream.end(),
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => {}
            }
            if !game.running()? || pad::check().is_err() {
                return Ok(());
            }
            if checked.elapsed() >= Duration::from_millis(200) {
                if Window::for_pid(pid).ok().is_none_or(|w| w.0 != window.0) {
                    return Ok(());
                }
                checked = Instant::now();
            }
            stream.poll()?;
        }
    })();
    let saved = stream.stop();
    if let Err(e) = result {
        if let Err(failure) = saved {
            eprintln!("Failed to finish live video. {failure}");
        }
        return Err(e);
    }
    saved
}

struct Monitor<'a> {
    plan: &'a Prepared,
    root: &'a Path,
    session: Session,
    samples: Receiver<(Hud, [u8; 2])>,
    history: std::collections::VecDeque<[u8; 2]>,
    audio: Option<rolling::Stream>,
    detector: Detector,
    clip: Option<Clip>,
    parts: Segments,
    last_sample: Instant,
}

impl<'a> Monitor<'a> {
    fn start(plan: &'a Prepared, root: &'a Path, source: &str, pid: Option<u32>) -> Result<Self> {
        let parts = Segments::new(root)?;
        let mut session = Session::launch(parts.encode(plan, source)?)?;
        let mut stdout = session.output().ok_or("Missing FFmpeg HUD stream.")?;
        let (tx, samples) = mpsc::sync_channel(32);
        thread::Builder::new()
            .name("live HUD".into())
            .spawn(move || {
                let mut rgb = vec![0; hud::BYTES];
                while stdout.read_exact(&mut rgb).is_ok() {
                    let hud = hud::detect(&rgb);
                    let hp = roundcheck::health::read_bars(&rgb).unwrap_or([255; 2]);
                    if tx.try_send((hud, hp)).is_err() {
                        break;
                    }
                }
            })?;
        let audio = pid.and_then(|pid| rolling::Stream::start(pid).map_err(warn_audio).ok());
        Ok(Self {
            plan,
            root,
            session,
            samples,
            history: Default::default(),
            audio,
            detector: Detector::default(),
            clip: None,
            parts,
            last_sample: Instant::now(),
        })
    }

    fn end(&mut self) {
        if let Some(Event::End(end)) = self.detector.end()
            && let Some(clip) = &mut self.clip
        {
            clip.end = Some(end);
        }
    }

    fn sound(&mut self) {
        if let Some(audio) = &mut self.audio
            && let Err(e) = audio.poll(self.clip.as_mut().and_then(|c| c.audio.as_mut()))
        {
            warn_audio(e);
            self.audio = None;
            if let Some(clip) = &mut self.clip {
                clip.audio = None;
            }
        }
    }

    fn poll(&mut self) -> Result<()> {
        match self.samples.recv_timeout(Duration::from_millis(50)) {
            Ok((hud, hp)) => {
                self.history.push_back(hp);
                if self.history.len() > 3100 {
                    self.history.pop_front();
                }
                self.last_sample = Instant::now();
                match self.detector.sample(hud) {
                    Some(Event::Start(start)) => {
                        if self.clip.is_some() {
                            return Err("Previous clip has not closed.".into());
                        }
                        self.clip = Some(Clip::new(
                            self.root,
                            start.max(self.parts.oldest),
                            self.audio.is_some(),
                        )?);
                    }
                    Some(Event::End(end)) => self.clip.as_mut().unwrap().end = Some(end),
                    None => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.session.check()?;
                return Err("FFmpeg HUD stream stopped.".into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if self.last_sample.elapsed() >= Duration::from_secs(8) {
                    return Err("FFmpeg HUD stream stalled.".into());
                }
            }
        }
        self.session.check()?;
        self.sound();
        self.update(false)?;
        if self.detector.tick / hud::HZ > self.parts.closed + 5 {
            return Err("FFmpeg did not produce timely video segments.".into());
        }
        Ok(())
    }

    fn update(&mut self, stopped: bool) -> Result<()> {
        let keep = self
            .clip
            .as_ref()
            .map_or_else(|| self.detector.prebuffer(), |c| c.start);
        self.parts.poll(keep, stopped)?;
        if let Some(end) = self.clip.as_ref().and_then(|c| c.end)
            && (stopped || self.parts.closed >= end)
        {
            let origin = self.session.first().ok_or("Missing capture timestamp.")?;
            let mut clip = self.clip.take().unwrap();
            let base = self.detector.tick.saturating_sub(self.history.len() as u64);
            let start = (clip.start * hud::HZ).saturating_sub(base);
            let len = end.min(self.parts.closed).saturating_sub(clip.start) * hud::HZ;
            clip.health = self
                .history
                .iter()
                .skip(start as usize)
                .take(len as usize)
                .copied()
                .collect();
            self.parts
                .submit(&self.plan.exe, clip, origin, end.min(self.parts.closed))?;
        }
        Ok(())
    }

    fn stop(mut self) -> Result<()> {
        self.parts.writer.shutdown();
        self.end();
        let stopped = self.session.stop_stream();
        self.sound();
        self.audio = None;
        self.update(stopped.is_ok())?;
        if let Some(clip) = &mut self.clip {
            clip.end = Some(self.parts.closed);
            self.update(false)?;
        }
        self.parts.writer.finish()?;
        if let Err(e) = stopped {
            eprintln!("Live stream stopped. {e}");
        }
        Ok(())
    }
}
