use super::*;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    thread::{self, JoinHandle},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

mod encode;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Save,
    CompactPlain,
    Compact,
    Subtitles,
    Burned { compact: bool },
    Open,
}

#[derive(Default)]
pub(super) struct Export {
    worker: Option<JoinHandle<Outcome<PathBuf>>>,
}

impl Export {
    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn poll(&mut self) -> Option<String> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(match self.worker.take()?.join() {
            Ok(Ok(path)) => format!("Saved clip to {}", path.display()),
            Ok(Err(message)) => format!("Clip failed. {message}"),
            Err(_) => "Clip export interrupted. Try again.".into(),
        })
    }
}

const UNAVAILABLE: &str = "Recording changed or unavailable. Refresh the library.";

fn recording(csv: &Path, id: &str) -> Outcome<PathBuf> {
    let dir = csv.parent().ok_or(UNAVAILABLE)?;
    if !storage::local_directory(dir) || library::check_folder(dir).is_err() {
        return Err(UNAVAILABLE.into());
    }
    let folder = observations::recording_folder(csv, id).ok_or(UNAVAILABLE)?;
    Ok(folder.join("replay.mp4"))
}

impl App {
    pub(super) fn clip_action(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        if self.preview {
            return Err("Open a recorded replay outside preview mode.".into());
        }
        let csv = if self.player.visible() {
            &self.log_path
        } else {
            &self.recording_csv
        }
        .clone()
        .ok_or("Select a recorded replay.")?;
        let log = self.linked_log().ok_or("Select a verified replay.")?;
        let id = log.replay_id.clone().ok_or(UNAVAILABLE)?;
        if change == Change::Open {
            let path = recording(&csv, &id)?;
            if self.player.playing() {
                self.player.toggle();
            }
            Self::open_media(hwnd, &path, true)
                .map_err(|_| "Could not open the recording. Check your default MP4 player.")?;
            self.status = "Opened the original video. Sound depends on the recording.".into();
            return Ok(());
        }
        if self.clip.busy() {
            return Err("Wait for the current clip to finish.".into());
        }
        let selection = if self.log_path.as_ref() == Some(&csv) {
            Selection::Sample(
                log.capture.ok_or(UNAVAILABLE)?,
                self.sample,
                self.video_times.clone(),
            )
        } else {
            Selection::Frame(
                self.cursor_frame()
                    .ok_or("Show the video and choose a frame first.")?,
            )
        };
        let request = Request {
            root: self.storage.output(settings::Mode::Record, None)?,
            csv,
            id,
            selection,
            offsets: self.slots[self.selected].review.video_offsets.clone(),
            subtitles: !matches!(change, Change::Save | Change::CompactPlain),
            compact: matches!(
                change,
                Change::Compact | Change::CompactPlain | Change::Burned { compact: true }
            ),
        };
        self.clip.worker = Some(
            thread::Builder::new()
                .spawn(move || match change {
                    Change::Burned { .. } => request.export(encode::Captions::Burned),
                    _ => request.save(),
                })
                .map_err(|e| format!("Cannot start clip export. {e}"))?,
        );
        self.status = "Saving clip to the Clips folder in recordings…".into();
        Ok(())
    }
}

enum Selection {
    Sample([u8; 32], usize, Vec<f64>),
    Frame(u32),
}

struct Request {
    root: PathBuf,
    csv: PathBuf,
    id: String,
    selection: Selection,
    offsets: Vec<([u8; 32], i32)>,
    subtitles: bool,
    compact: bool,
}

impl Request {
    fn save(self) -> Outcome<PathBuf> {
        self.export(encode::Captions::Track)
    }

    fn export(self, render: fn(String) -> encode::Captions) -> Outcome<PathBuf> {
        let path = recording(&self.csv, &self.id)?;
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .map_err(|e| format!("Cannot read recording. {e}"))?;
        let log = observations::read_log(&self.csv)?;
        if log.replay_id.as_ref() != Some(&self.id) {
            return Err(UNAVAILABLE.into());
        }
        let (index, mut times) = match self.selection {
            Selection::Sample(capture, i, times) if log.capture == Some(capture) => (i, times),
            Selection::Sample(..) => return Err(UNAVAILABLE.into()),
            Selection::Frame(frame) => {
                let i = log
                    .clock_sample(&self.id, frame, log.samples.len())
                    .ok_or("This recording missed the selected frame. Try a nearby frame.")?;
                (i, Vec::new())
            }
        };
        if times.is_empty() {
            times = sync::times(&self.csv, &log);
        }
        if times.len() != log.samples.len() {
            return Err(UNAVAILABLE.into());
        }
        let mut review = review::Session::default();
        review.offset = video_offset(&self.offsets, log.capture.ok_or(UNAVAILABLE)?);
        for time in &mut times {
            *time = review.video_time(*time);
        }
        let selected = *times.get(index).ok_or("No corresponding video frame.")?;
        let duration = movie_seconds(&file).ok_or("Cannot read the MP4 duration.")?;
        let (start, length) = window(selected, duration)?;
        let captions = self
            .subtitles
            .then(|| render(subtitles(&log, &times, start, length)));
        let dir = clips_dir(&self.root)?;
        encode::save(&dir, &path, start, length, captions, self.compact)
    }
}

fn clips_dir(root: &Path) -> Outcome<PathBuf> {
    let error = "Choose a local recordings folder in Settings.";
    let parent = root.parent().ok_or(error)?;
    if !storage::local_directory(parent) || library::check_folder(parent).is_err() {
        return Err(error.into());
    }
    let dir = root.join("Clips");
    for folder in [root, &dir] {
        if let Err(e) = fs::create_dir(folder)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(format!("Cannot create the clip folder. {e}"));
        }
        library::check_folder(folder).map_err(|_| error)?;
        if folder == root {
            let marker = root.join(".roundcheck-v1");
            if !marker.symlink_metadata().is_ok_and(|m| m.is_file()) {
                if fs::read_dir(root).map_err(|_| error)?.next().is_some() {
                    return Err(error.into());
                }
                File::create_new(marker).map_err(|_| error)?;
            }
        }
    }
    Ok(dir)
}

fn window(selected: f64, duration: f64) -> Outcome<(f64, f64)> {
    if !(0.0..=duration + 0.1).contains(&selected) {
        return Err("Selected time is outside the recording. Check the video offset.".into());
    }
    let length = duration.min(8.);
    Ok(((selected - 3.).clamp(0., duration - length), length))
}

// The standalone FFmpeg install has no ffprobe. Read the movie clock without decoding.
fn movie_seconds(mut file: &File) -> Option<f64> {
    let mut end = file.metadata().ok()?.len();
    let mut cursor = 0;
    let mut movie = false;
    for _ in 0..64 {
        if end - cursor < 8 {
            return None;
        }
        file.seek(SeekFrom::Start(cursor)).ok()?;
        let mut header = [0; 8];
        file.read_exact(&mut header).ok()?;
        let mut len = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let size = if len == 1 {
            let mut large = [0; 8];
            file.read_exact(&mut large).ok()?;
            len = u64::from_be_bytes(large);
            16
        } else {
            8
        };
        if len < size || len > end - cursor {
            return None;
        }
        match &header[4..] {
            b"moov" if !movie => {
                movie = true;
                end = cursor + len;
                cursor += size;
            }
            b"mvhd" if movie && len - size >= 32 => {
                let mut data = [0; 32];
                file.read_exact(&mut data).ok()?;
                let (at, ticks) = match data[0] {
                    0 => (
                        12,
                        u64::from(u32::from_be_bytes(data[16..20].try_into().ok()?)),
                    ),
                    1 => (20, u64::from_be_bytes(data[24..32].try_into().ok()?)),
                    _ => return None,
                };
                let scale = u32::from_be_bytes(data[at..at + 4].try_into().ok()?);
                let seconds = ticks as f64 / f64::from(scale);
                return (seconds > 0. && seconds <= 86400.).then_some(seconds);
            }
            _ => cursor += len,
        }
    }
    None
}

fn subtitles(log: &log::Log, times: &[f64], start: f64, length: f64) -> String {
    use std::fmt::Write;
    let ms = |t: f64| ((t - start).clamp(0., length) * 1000.).round() as u32;
    let stamp = |t: u32| format!("00:00:{:02},{:03}", t / 1000, t % 1000);
    let mut cues = String::new();
    let mut count = 0;
    for (i, &time) in times.iter().enumerate() {
        let from = ms(time);
        let until = ms(times.get(i + 1).copied().unwrap_or(start + length));
        if until <= from {
            continue;
        }
        let s = &log.samples[i];
        let [p1, p2] = s
            .masks
            .map(|m| m.map_or_else(|| "?".into(), |v| roundcheck::Notation::Numpad.observed(v)));
        let hp =
            s.hp.map_or_else(String::new, |[a, b]| format!("     {a} HP    {b} HP"));
        count += 1;
        let _ = writeln!(
            cues,
            "{count}\n{} --> {}\nP1   {p1}     P2   {p2}{hp}\n",
            stamp(from),
            stamp(until)
        );
    }
    cues
}
