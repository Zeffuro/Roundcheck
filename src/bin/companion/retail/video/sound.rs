mod loopback;
pub(super) mod rolling;
use super::Result;
use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
    time::Instant,
};

pub(super) struct Track {
    pub path: PathBuf,
    pub first: Instant,
}
impl Drop for Track {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path) {
            eprintln!("Could not remove temporary game audio: {error}");
        }
    }
}

type Worker = JoinHandle<std::result::Result<Track, String>>;
pub(super) struct Capture {
    stop: Sender<()>,
    worker: Option<Worker>,
}
impl Capture {
    pub fn start(pid: u32, dir: &Path) -> Result<Self> {
        if pid == 0 {
            return Err("Missing game process for audio.".into());
        }
        let path = dir.join("game.pcm");
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("game audio".into())
            .spawn(move || {
                loopback::record(pid, path, rx)
                    .map_err(|error| format!("Game audio failed. {error}"))
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }

    fn join(&mut self) -> Result<Track> {
        let worker = self.worker.take().ok_or("Game audio already stopped.")?;
        Ok(worker.join().map_err(|_| "Game audio worker failed.")??)
    }
    pub fn check(&mut self) -> Result<()> {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            self.join()?;
            return Err("Game audio stopped early.".into());
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<Track> {
        let _ = self.stop.send(());
        self.join()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.stop.send(());
            let _ = worker.join();
        }
    }
}

struct Pcm<W> {
    out: W,
    frames: u64,
    signal: bool,
    origin: Option<u64>,
}

impl<W: Write> Pcm<W> {
    fn new(out: W) -> Self {
        Self {
            out,
            frames: 0,
            signal: false,
            origin: None,
        }
    }

    fn silence(&mut self, mut count: u64) -> io::Result<()> {
        const ZERO: [u8; 4096] = [0; 4096];
        while count > 0 {
            let n = count.min(1024);
            self.out.write_all(&ZERO[..n as usize * 4])?;
            count -= n;
            self.frames += n;
        }
        Ok(())
    }

    fn packet(&mut self, tick: u64, count: u32, bytes: Option<&[u8]>) -> Result<()> {
        // Process loopback can report a constant device position across silent gaps.
        let first = *self.origin.get_or_insert(tick);
        let elapsed = tick
            .checked_sub(first)
            .ok_or("Invalid game audio timestamp.")?;
        let expected = (elapsed as u128 * 48_000 + 5_000_000) / 10_000_000;
        if expected > self.frames as u128 + 48_000 * 600 {
            return Err("Unexpected jump in game audio timestamps.".into());
        }
        let expected = expected as u64;
        if expected > self.frames + 48 {
            self.silence(expected - self.frames)?;
        }
        let skip = if self.frames > expected + 48 {
            (self.frames - expected).min(count.into())
        } else {
            0
        };
        let frames = count as u64 - skip;
        if let Some(data) = bytes {
            let data = &data[skip as usize * 4..];
            self.signal |= data
                .as_chunks::<2>()
                .0
                .iter()
                .any(|s| i16::from_le_bytes(*s).unsigned_abs() > 4);
            self.out.write_all(data)?;
            self.frames += frames;
        } else {
            self.silence(frames)?;
        }
        Ok(())
    }
    fn finish(mut self) -> Result<()> {
        self.out.flush()?;
        if !self.signal {
            return Err(
                "No game sound detected. Check Strive sound settings or turn Game audio off."
                    .into(),
            );
        }
        Ok(())
    }
}

fn create(path: PathBuf) -> Result<(Track, BufWriter<File>)> {
    let file = File::create_new(&path)?;
    Ok((
        Track {
            path,
            first: Instant::now(),
        },
        BufWriter::new(file),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_missing_interval_and_ignores_duplicate() {
        let mut data = Vec::new();
        let mut pcm = Pcm::new(&mut data);
        pcm.packet(100_000, 480, Some(&[1; 1920])).unwrap();
        pcm.packet(100_000, 480, Some(&[2; 1920])).unwrap();
        pcm.packet(1_700_000, 480, Some(&[3; 1920])).unwrap();
        pcm.finish().unwrap();
        assert_eq!(data.len(), 8160 * 4);
        assert!(data[1920..7680 * 4].iter().all(|&b| b == 0));
        assert_eq!(data[7680 * 4], 3);
    }
    #[test]
    fn rejects_dither_and_unreasonable_timestamps() {
        let mut pcm = Pcm::new(Vec::new());
        pcm.packet(0, 480, None).unwrap();
        pcm.packet(100_000, 1, Some(&[1, 0, 255, 255])).unwrap();
        assert!(pcm.packet(u64::MAX, 1, None).is_err());
        assert!(pcm.finish().is_err());
    }
    #[test]
    fn exclusive_scratch_cleanup() {
        let path = std::env::temp_dir().join(format!("rc-audio-{}.pcm", std::process::id()));
        let (track, file) = create(path.clone()).unwrap();
        drop(file);
        assert!(create(path.clone()).is_err());
        assert!(path.exists());
        drop(track);
        assert!(!path.exists());
    }
}
