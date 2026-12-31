use super::{
    BufWriter, File, Instant, Path, Result, Track, Write, create, io, loopback, mpsc, thread,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

const SECOND: usize = 48_000 * 4;
const CAPACITY: usize = SECOND * 8;

#[derive(Default)]
struct Buffer {
    first: Option<Instant>,
    offset: u64,
    bytes: VecDeque<u8>,
}

struct Writer(Arc<Mutex<Buffer>>);

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut buf = self.0.lock().unwrap();
        let excess = (buf.bytes.len() + data.len()).saturating_sub(CAPACITY);
        let discard = excess.min(buf.bytes.len());
        buf.bytes.drain(..discard);
        buf.offset += excess as u64;
        buf.bytes.extend(&data[excess - discard..]);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Clip {
    file: BufWriter<File>,
    track: Track,
    next: Option<u64>,
    signal: bool,
}

impl Clip {
    #[cfg(test)]
    pub fn fixture(dir: &Path, first: Instant) -> Result<Self> {
        let mut clip = Self::new(dir)?;
        let mut buffer = Buffer {
            first: Some(first),
            ..Default::default()
        };
        for _ in 0..18 {
            buffer.bytes.extend((0..SECOND / 4).flat_map(|i| {
                let pulse = if i % 120 < 60 { 256i16 } else { -256 };
                let [a, b] = pulse.to_le_bytes();
                [a, b, a, b]
            }));
            clip.drain(&mut buffer)?;
        }
        Ok(clip)
    }

    pub fn new(dir: &Path) -> Result<Self> {
        let (track, file) = create(dir.join("game.pcm"))?;
        Ok(Self {
            file,
            track,
            next: None,
            signal: false,
        })
    }

    fn drain(&mut self, buffer: &mut Buffer) -> Result<()> {
        let Some(first) = buffer.first else {
            return Ok(());
        };
        if let Some(next) = self.next {
            if next != buffer.offset {
                return Err("Process audio buffer overrun.".into());
            }
        } else {
            self.track.first =
                first + Duration::from_secs_f64(buffer.offset as f64 / SECOND as f64);
        }
        for bytes in [buffer.bytes.as_slices().0, buffer.bytes.as_slices().1] {
            self.signal |= bytes
                .as_chunks::<2>()
                .0
                .iter()
                .any(|v| i16::from_le_bytes(*v).unsigned_abs() > 4);
            self.file.write_all(bytes)?;
        }
        buffer.offset += buffer.bytes.len() as u64;
        self.next = Some(buffer.offset);
        buffer.bytes.clear();
        Ok(())
    }

    pub fn finish(mut self) -> Result<Track> {
        self.file.flush()?;
        if !self.signal {
            return Err("No game sound detected.".into());
        }
        drop(self.file);
        Ok(self.track)
    }
}

pub struct Stream {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<std::result::Result<(), String>>>,
    buffer: Arc<Mutex<Buffer>>,
}

impl Stream {
    pub fn start(pid: u32) -> Result<Self> {
        if pid == 0 {
            return Err("Missing game process for audio.".into());
        }
        let (stop, rx) = mpsc::channel();
        let buffer = Arc::new(Mutex::new(Buffer::default()));
        let writer = Writer(buffer.clone());
        let clock = buffer.clone();
        let worker = thread::Builder::new()
            .name("live game audio".into())
            .spawn(move || {
                loopback::stream(pid, rx, writer, |at| clock.lock().unwrap().first = Some(at))
                    .map_err(|e| e.to_string())
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
            buffer,
        })
    }

    pub fn poll(&mut self, clip: Option<&mut Clip>) -> Result<()> {
        if self
            .worker
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            self.worker
                .take()
                .unwrap()
                .join()
                .map_err(|_| "Game audio worker failed.")??;
            return Err("Game audio stopped early.".into());
        }
        if let Some(clip) = clip {
            clip.drain(&mut self.buffer.lock().unwrap())?;
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_audio_rolls_forward_and_preserves_sample_time() {
        let first = Instant::now();
        let buf = Arc::new(Mutex::new(Buffer {
            first: Some(first),
            ..Default::default()
        }));
        let mut writer = Writer(buf.clone());
        writer.write_all(&vec![1; SECOND]).unwrap();
        writer.write_all(&vec![2; CAPACITY]).unwrap();
        let dir = std::env::temp_dir().join(crate::queue::id());
        std::fs::create_dir(&dir).unwrap();
        let mut clip = Clip::new(&dir).unwrap();
        clip.drain(&mut buf.lock().unwrap()).unwrap();
        writer.write_all(&[3; 4]).unwrap();
        clip.drain(&mut buf.lock().unwrap()).unwrap();
        let track = clip.finish().unwrap();
        assert_eq!(track.first, first + Duration::from_secs(1));
        let data = std::fs::read(&track.path).unwrap();
        assert_eq!(data.len(), CAPACITY + 4);
        assert!(data[..CAPACITY].iter().all(|&b| b == 2));
        assert_eq!(&data[CAPACITY..], &[3; 4]);
        drop(track);
        std::fs::remove_dir(dir).unwrap();
    }
}
