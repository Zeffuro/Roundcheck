use super::{TIMEOUT, decoder, output::Output};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc::TryRecvError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const BLOCK: u64 = decoder::PCM_FRAMES as u64;
const POLL: Duration = Duration::from_millis(4);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Clock {
    frame: AtomicU64,
    #[cfg(test)]
    head: AtomicU64,
    #[cfg(test)]
    max_delta: AtomicU64,
}

#[derive(Default)]
pub(super) struct Audio {
    enabled: bool,
    failed: bool,
    clock: Option<Arc<Clock>>,
    worker: Option<JoinHandle<bool>>,
}

impl Audio {
    pub fn label(&self) -> &'static str {
        if self.failed {
            "Retry audio"
        } else if self.enabled {
            "Mute"
        } else {
            "Unmute"
        }
    }

    pub fn status(&self) -> &'static str {
        if self.failed {
            "No audio"
        } else if self.enabled {
            "Audio on"
        } else {
            "Muted"
        }
    }

    pub fn toggle(&mut self) {
        self.stop();
        self.enabled = !self.enabled;
        self.failed = false;
    }

    pub fn mute(&mut self) {
        self.stop();
        self.enabled = false;
        self.failed = false;
    }

    pub fn stop(&mut self) {
        self.clock = None;
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }

    pub fn sync(&mut self, path: &Path, frame: u64, half_speed: bool) {
        if !self.enabled {
            return;
        }
        if let Some(worker) = &self.worker
            && worker.is_finished()
        {
            let success = self.worker.take().unwrap().join().unwrap_or(false);
            if self.clock.is_some() && !success {
                self.mute();
                self.failed = true;
                return;
            }
        }
        if let Some(clock) = &self.clock {
            clock.frame.store(frame, Relaxed);
        } else if self.worker.is_none() {
            let clock = Arc::new(Clock::default());
            clock.frame.store(frame, Relaxed);
            let weak = Arc::downgrade(&clock);
            let path = path.to_owned();
            match thread::Builder::new().spawn(move || play(weak, path, frame, half_speed).is_ok())
            {
                Ok(worker) => {
                    self.clock = Some(clock);
                    self.worker = Some(worker);
                }
                Err(_) => {
                    self.enabled = false;
                    self.failed = true;
                }
            }
        }
    }
}

fn play(clock: Weak<Clock>, path: PathBuf, frame: u64, half_speed: bool) -> Result<()> {
    if clock.strong_count() == 0 {
        return Ok(());
    }
    let track = decoder::Track::Audio { half_speed };
    let (stream, worker) = decoder::start(path, frame, track)?;
    let result = render(clock, &stream, frame, if half_speed { 1600 } else { 800 });
    drop(stream);
    let _ = worker.join();
    result
}

fn render(clock: Weak<Clock>, stream: &decoder::Stream, frame: u64, rate: u64) -> Result<()> {
    let mut output = Output::open()?;
    let capacity = u64::from(output.capacity);
    if capacity < BLOCK {
        return Err("Audio buffer too small.".into());
    }
    let mut cursor = frame * rate;
    let mut waiting = None;
    let mut ended = false;
    loop {
        let Some(current) = clock.upgrade() else {
            return Ok(());
        };
        let target = current.frame.load(Relaxed) * rate;
        let queued = u64::from(output.queued()?);
        if ended && queued == 0 {
            return Ok(());
        }
        if !ended && queued + BLOCK <= capacity && cursor + BLOCK <= target + capacity {
            match stream.frames.try_recv() {
                Ok(result) => {
                    waiting = None;
                    let Some(bytes) = result? else {
                        ended = true;
                        continue;
                    };
                    let count = bytes.len() as u64 / 4;
                    let skip = late_samples(cursor, target, queued).min(count);
                    cursor += count;
                    if skip < count {
                        let samples = &bytes[skip as usize * 4..];
                        output.write(samples)?;
                        #[cfg(test)]
                        if samples.iter().any(|&v| v != 0) {
                            let head = cursor - u64::from(output.queued()?);
                            current.max_delta.fetch_max(head.abs_diff(target), Relaxed);
                            current.head.store(head, Relaxed);
                        }
                    }
                    continue;
                }
                Err(TryRecvError::Disconnected) => return Err("Audio decoder stopped.".into()),
                Err(TryRecvError::Empty) => {
                    if waiting.get_or_insert_with(Instant::now).elapsed() >= TIMEOUT {
                        return Err("Audio decoder timed out.".into());
                    }
                }
            }
        }
        drop(current);
        thread::park_timeout(POLL);
    }
}

fn late_samples(cursor: u64, target: u64, queued: u64) -> u64 {
    // Allow 20 ms of timer jitter while the output is running.
    let late = (target + queued).saturating_sub(cursor);
    if queued == 0 || late > BLOCK * 2 {
        late
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::player::Player;

    #[test]
    fn late_pcm_is_discarded_without_skipping_on_normal_timer_jitter() {
        assert_eq!(late_samples(0, 4800, 0), 4800);
        assert_eq!(late_samples(4500, 4800, 0), 300);
        assert_eq!(late_samples(5600, 4800, 960), 0);
        assert_eq!(late_samples(5600, 8000, 960), 3360);
        assert_eq!(late_samples(7200, 4800, 960), 0);
    }

    #[test]
    fn failed_audio_does_not_stop_video_or_retry_each_tick() {
        let mut player = Player::default();
        player.open("replay.mp4".into(), 0.);
        player.toggle_audio();
        player.toggle();
        let (tx, frames) = std::sync::mpsc::channel();
        player.stream = Some(decoder::fixture(frames));
        player.audio.clock = Some(Arc::default());
        player.audio.worker = Some(thread::spawn(|| false));
        wait_for_stop(&player);
        tx.send(Ok(Some(vec![0]))).unwrap();
        tx.send(Ok(Some(vec![1]))).unwrap();
        let now = Instant::now();
        player.tick_at(now);
        assert_eq!(player.audio_label(), "Retry audio");
        assert_eq!(
            player.tick_at(now + Duration::from_millis(17)),
            Some(1. / 60.)
        );
        assert!(player.playing() && player.audio.worker.is_none());
        player.toggle_audio();
        assert_eq!(player.audio_label(), "Mute");
        tx.send(Err("Decode failed.")).unwrap();
        player.tick_at(now + Duration::from_millis(35));
        assert_eq!(player.audio_status(), "Muted");
    }

    fn wait_for_stop(player: &Player) {
        let start = Instant::now();
        while player
            .audio
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(POLL);
        }
    }

    #[test]
    #[ignore = "Requires FFmpeg. Generates a video with no audio stream."]
    fn missing_stream_leaves_video_playable() {
        use std::{fs, os::windows::process::CommandExt, process::Command};
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let dir = std::env::temp_dir().join(format!("preview-no-audio-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("replay.mp4");
        let status = Command::new(roundcheck::ffmpeg::find().unwrap())
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=160x90:r=30:d=4",
                "-an",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());

        let mut player = Player::default();
        player.open(path.clone(), 0.);
        player.toggle_audio();
        player.tick();
        assert!(player.audio.worker.is_none());
        player.toggle();
        let start = Instant::now();
        while !player.audio.failed {
            player.tick();
            assert!(player.playing() && start.elapsed() < TIMEOUT);
            thread::sleep(POLL);
        }
        let position = player.position;
        while player.position == position {
            player.tick();
            assert!(player.playing() && start.elapsed() < TIMEOUT);
            thread::sleep(POLL);
        }
        assert_eq!(player.audio_status(), "No audio");
        assert!(player.audio.worker.is_none());
        player.close();
        player.worker.take().unwrap().join().unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    fn check_sync(player: &mut Player) {
        let start = Instant::now();
        let mut previous = 0;
        let mut checked = 0;
        while checked < 20 {
            player.tick();
            assert!(player.playing() && player.audio.enabled);
            assert!(start.elapsed() < TIMEOUT);
            if let Some(clock) = &player.audio.clock {
                let head = clock.head.load(Relaxed);
                if head != previous {
                    previous = head;
                    checked += 1;
                }
            }
            thread::sleep(Duration::from_millis(16));
        }
        let clock = player.audio.clock.as_ref().unwrap();
        let max_error = clock.max_delta.load(Relaxed);
        println!(
            "{} max sampled audio delta {:.1} ms",
            player.speed_label(),
            max_error as f64 / 48.
        );
        assert!(max_error <= 2880);
        let rate = if player.half_speed { 1600 } else { 800 };
        thread::sleep(Duration::from_millis(120));
        assert!(clock.head.load(Relaxed).abs_diff(player.position * rate) <= 2880);
    }

    #[test]
    #[ignore = "Set ROUNDCHECK_PREVIEW_VIDEO to a replay.mp4 with audio and a Windows playback endpoint. Writes only silence."]
    fn silent_native_audio_tracks_decoded_video() {
        let path = PathBuf::from(std::env::var_os("ROUNDCHECK_PREVIEW_VIDEO").unwrap());
        let mut player = Player::default();
        player.open(path, 10.);
        player.toggle();
        let start = Instant::now();
        while player.position < 603 {
            player.tick();
            assert!(start.elapsed() < TIMEOUT);
            thread::sleep(POLL);
        }
        assert!(player.audio.worker.is_none());
        player.toggle_audio();
        check_sync(&mut player);
        player.toggle_speed();
        assert!(player.audio.clock.is_none());
        check_sync(&mut player);
        player.seek(66.483);
        assert!(player.audio.clock.is_none() && !player.playing());
        player.toggle();
        check_sync(&mut player);
        player.toggle_audio();
        assert!(player.playing() && player.audio.clock.is_none());
        wait_for_stop(&player);
        player.toggle_audio();
        check_sync(&mut player);
        player.toggle();
        assert!(player.audio.clock.is_none());
        wait_for_stop(&player);
        player.toggle();
        check_sync(&mut player);
        player.close();
        wait_for_stop(&player);
        assert_eq!(player.audio_label(), "Unmute");
    }
}
