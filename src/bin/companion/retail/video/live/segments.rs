#[cfg(test)]
mod tests;

use super::super::{
    Prepared, Result, Session, command, mux,
    sound::{Track, rolling},
    valid_header, warn_audio,
};
use super::hud;
use crate::{
    queue,
    retail::{native::publish_video, progress},
};
use std::{
    fs::{self, File},
    io::{self, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        mpsc::{self, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn remove(file: &Path) {
    if let Err(e) = fs::remove_file(file)
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Cannot remove {}. {e}", file.display());
    }
}

pub(super) struct Segments {
    dir: PathBuf,
    pub oldest: u64,
    pub closed: u64,
    pub writer: Writer,
}

impl Segments {
    pub fn new(root: &Path) -> Result<Self> {
        let writer = Writer::new(Job::save)?;
        let dir = root.join(format!(".buffer-{}", queue::id()));
        fs::create_dir(&dir)?;
        Ok(Self {
            dir,
            oldest: 0,
            closed: 0,
            writer,
        })
    }

    pub fn encode(&self, plan: &Prepared, source: &str) -> Result<Command> {
        let mut cmd = plan.encode_graph(source, hud::SPLIT, 1);
        let path = self
            .dir
            .to_str()
            .ok_or("Unsupported output folder name.")?
            .replace('%', "%%");
        // Closed one-second GOPs keep the segment index on the HUD sample clock.
        cmd.args([
            "-stdin",
            "-bf",
            "0",
            "-force_key_frames",
            "expr:gte(t,n_forced)",
        ]);
        if plan.encoder.ends_with("_nvenc") {
            cmd.args(["-forced-idr", "1"]);
        }
        cmd.args([
            "-f",
            "segment",
            "-segment_time",
            "1",
            "-reset_timestamps",
            "1",
            "-segment_format",
            "mp4",
        ])
        .arg(format!(r"{path}\s%d.mp4"))
        .args([
            "-map",
            "[hud]",
            "-an",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
        Ok(cmd)
    }

    fn path(&self, n: u64) -> PathBuf {
        self.dir.join(format!("s{n}.mp4"))
    }

    pub fn poll(&mut self, keep: u64, stopped: bool) -> Result<()> {
        while self.path(self.closed + 1).try_exists()? {
            self.closed += 1;
        }
        if stopped && self.path(self.closed).try_exists()? {
            self.closed += 1;
        }
        while self.oldest < keep.min(self.closed) {
            fs::remove_file(self.path(self.oldest))?;
            self.oldest += 1;
        }
        Ok(())
    }

    pub fn submit(&mut self, exe: &Path, clip: Clip, origin: Instant, end: u64) -> Result<()> {
        if clip.start < self.oldest || clip.start >= end || end > self.closed {
            return Err("Missing live video segments.".into());
        }
        for n in self.oldest..clip.start {
            remove(&self.path(n));
        }
        let job = Job {
            range: clip.start..end,
            clip,
            exe: exe.to_owned(),
            buffer: self.dir.clone(),
            origin,
        };
        self.oldest = end;
        self.writer.submit(job);
        Ok(())
    }
}

impl Drop for Segments {
    fn drop(&mut self) {
        if let Err(e) = self.writer.finish() {
            eprintln!("{e}");
        }
        // FFmpeg can close its last file after our last poll.
        for n in self.oldest.. {
            let path = self.path(n);
            if !path.exists() {
                break;
            }
            remove(&path);
        }
        if let Err(e) = fs::remove_dir(&self.dir) {
            eprintln!("Cannot remove {}. {e}", self.dir.display());
        }
    }
}

pub(super) struct Clip {
    id: String,
    pub dir: PathBuf,
    pub start: u64,
    pub health: Vec<[u8; 2]>,
    pub end: Option<u64>,
    pub audio: Option<rolling::Clip>,
}

impl Clip {
    pub fn new(root: &Path, start: u64, sound: bool) -> Result<Self> {
        let id = queue::id();
        let dir = root.join(&id);
        fs::create_dir(&dir)?;
        let audio = if sound {
            rolling::Clip::new(&dir).map_err(warn_audio).ok()
        } else {
            None
        };
        println!("Live start {id}");
        Ok(Self {
            id,
            dir,
            start,
            end: None,
            health: Vec::new(),
            audio,
        })
    }
}

const FINALIZE: Duration = Duration::from_secs(15);

pub(super) struct Writer {
    tx: Option<SyncSender<Job>>,
    worker: Option<JoinHandle<bool>>,
    deadline: Arc<OnceLock<Instant>>,
    overloaded: bool,
}

impl Writer {
    fn new(
        save: impl Fn(&mut Job, &Path, &OnceLock<Instant>) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Job>(2);
        let deadline = Arc::new(OnceLock::new());
        let limit = deadline.clone();
        let worker = thread::Builder::new()
            .name("live video".into())
            .spawn(move || {
                let mut failed = false;
                for mut job in rx {
                    let result = job.stage().and_then(|list| {
                        save(&mut job, &list, &limit)?;
                        remove(&list);
                        for n in job.range.clone() {
                            remove(&job.segment(n));
                        }
                        println!("Live saved {}", job.clip.id);
                        Ok(())
                    });
                    if let Err(e) = result {
                        job.warn(e);
                        failed = true;
                    }
                }
                failed
            })?;
        Ok(Self {
            tx: Some(tx),
            worker: Some(worker),
            deadline,
            overloaded: false,
        })
    }

    fn submit(&mut self, job: Job) {
        if let Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) =
            self.tx.as_ref().unwrap().try_send(job)
        {
            self.overloaded = true;
            match job.stage() {
                Ok(_) => job.warn("Live video writer is busy or unavailable."),
                Err(e) => job.warn(e),
            }
        }
    }

    pub fn shutdown(&self) {
        self.deadline.get_or_init(|| Instant::now() + FINALIZE);
    }

    #[cfg(test)]
    pub fn delayed() -> Result<Self> {
        Self::new(|job, list, deadline| {
            let start = Instant::now();
            while deadline.get().is_none() {
                if start.elapsed() > Duration::from_secs(14) {
                    return Err("Monitor failed to reach shutdown while writer was busy.".into());
                }
                thread::sleep(Duration::from_millis(10));
            }
            job.save(list, deadline)
        })
    }

    pub fn finish(&mut self) -> Result<()> {
        self.shutdown();
        self.tx.take();
        if let Some(worker) = self.worker.take()
            && (worker.join().map_err(|_| "Live video writer failed.")? || self.overloaded)
        {
            return Err("Some matches could not be assembled. Check their live folders for recovery segments.".into());
        }
        Ok(())
    }
}

struct Job {
    clip: Clip,
    range: Range<u64>,
    buffer: PathBuf,
    exe: PathBuf,
    origin: Instant,
}

impl Job {
    fn segment(&self, n: u64) -> PathBuf {
        self.clip.dir.join(format!("s{n:08}.mp4"))
    }

    fn warn(&self, error: impl std::fmt::Display) {
        let message = format!(
            "Could not assemble match {}. Check {} for recovery segments.",
            self.clip.id,
            self.clip.dir.display()
        );
        progress::stage(&message);
        eprintln!("{message} {error}");
    }

    fn stage(&self) -> Result<PathBuf> {
        // Only this match's closed segments change ownership, before FFmpeg runs.
        let mut failed = None;
        for n in self.range.clone() {
            let source = self.buffer.join(format!("s{n}.mp4"));
            if let Err(e) = publish_video(&source, &self.segment(n)) {
                failed = Some(format!("Could not move {}. {e}", source.display()));
            }
        }
        if let Some(e) = failed {
            return Err(e.into());
        }
        let list = self.clip.dir.join("segments.ffconcat");
        let mut file = io::BufWriter::new(File::create_new(&list)?);
        writeln!(file, "ffconcat version 1.0")?;
        for n in self.range.clone() {
            writeln!(file, "file s{n:08}.mp4")?;
        }
        file.flush()?;
        Ok(list)
    }

    fn save(&mut self, list: &Path, deadline: &OnceLock<Instant>) -> Result<()> {
        let video = self.origin + Duration::from_secs(self.range.start);
        let path = self.clip.dir.join("partial.mp4");
        let audio = self
            .clip
            .audio
            .take()
            .and_then(|a| a.finish().map_err(warn_audio).ok());
        if let Some(track) = audio {
            if let Err(e) = assemble(&self.exe, list, &path, Some((video, &track)), deadline) {
                warn_audio(e);
                assemble(&self.exe, list, &path, None, deadline)?;
            }
        } else {
            assemble(&self.exe, list, &path, None, deadline)?;
        }
        publish_video(&path, &self.clip.dir.join("replay.mp4"))?;
        if let Err(e) = File::create_new(self.clip.dir.join("health.json"))
            .and_then(|f| serde_json::to_writer(f, &self.clip.health).map_err(io::Error::other))
        {
            eprintln!("Could not save health samples. {e}");
        }
        Ok(())
    }
}

fn assemble(
    exe: &Path,
    list: &Path,
    out: &Path,
    audio: Option<(Instant, &Track)>,
    deadline: &OnceLock<Instant>,
) -> Result<()> {
    // The concat demuxer resolves relative entries using URL separators.
    let path = list.to_str().ok_or("Unsupported playlist path.")?;
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('\\', "/");
    let mut cmd = command(exe);
    cmd.args([
        "-nostdin",
        "-nostats",
        "-xerror",
        "-progress",
        "pipe:2",
        "-protocol_whitelist",
        "file",
        "-f",
        "concat",
        "-safe",
        "1",
        "-i",
    ])
    .arg(path);
    if let Some((video, track)) = audio {
        cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(&track.path)
            .args([
                "-map", "0:v:0", "-map", "1:a:0", "-c:a", "aac", "-b:a", "128k", "-af",
            ])
            .arg(mux::filter(video, track.first))
            .arg("-shortest");
    } else {
        cmd.args(["-map", "0:v:0"]);
    }
    cmd.args(["-c:v", "copy", "-f", "mp4", "fd:"])
        .stdout(File::create_new(out)?);
    let result = Session::mux_until(cmd, deadline).and_then(|_| valid_header(out));
    if result.is_err() {
        remove(out);
    }
    result
}
