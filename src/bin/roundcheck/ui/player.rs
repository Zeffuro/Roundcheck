mod decoder;
#[cfg(test)]
mod tests;

use super::draw::{Box2, Canvas, DIM, TEXT, px};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::TryRecvError,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::Graphics::Gdi::*;

const WIDTH: i32 = 640;
const HEIGHT: i32 = 360;
const HISTORY: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) struct Player {
    path: Option<PathBuf>,
    stream: Option<decoder::Stream>,
    worker: Option<JoinHandle<()>>,
    history: VecDeque<(u64, Vec<u8>)>,
    position: u64,
    next: u64,
    playing: bool,
    ended: bool,
    clock: Option<(Instant, u64)>,
    waiting: Option<Instant>,
    last_seek: Option<Instant>,
    defer: Option<Instant>,
    error: Option<&'static str>,
}

fn index(seconds: f64) -> u64 {
    if seconds.is_finite() {
        (seconds * 60.0).round().clamp(0.0, 100_000.0) as u64
    } else {
        0
    }
}

impl Player {
    pub(super) fn open(&mut self, path: PathBuf, seconds: f64) {
        self.close();
        self.path = Some(path);
        self.seek(seconds);
    }

    pub(super) fn close(&mut self) {
        *self = Self {
            worker: self.worker.take(),
            ..Self::default()
        };
    }

    pub(super) fn visible(&self) -> bool {
        self.path.is_some()
    }

    pub(super) fn loading(&self) -> bool {
        self.visible() && self.error.is_none() && !self.ended && self.pixels().is_none()
    }

    pub(super) fn seek(&mut self, seconds: f64) {
        if !self.visible() {
            return;
        }
        self.playing = false;
        self.clock = None;
        self.waiting = None;
        self.error = None;
        self.position = index(seconds);
        if self.stream.is_some()
            && (self.pixels().is_some() || (self.next..=self.next + 4).contains(&self.position))
        {
            return;
        }
        self.ended = false;
        self.stream = None;
        self.history.clear();
        let now = Instant::now();
        let delay = Duration::from_millis(45);
        self.defer = self
            .last_seek
            .replace(now)
            .filter(|&last| now.duration_since(last) < delay)
            .map(|_| now + delay);
        // Start on a common boundary for both 30 and 60 fps recordings.
        self.next = self.position & !1;
    }

    pub(super) fn toggle(&mut self) {
        if !self.visible() || self.error.is_some() {
            return;
        }
        if self.ended {
            self.seek(0.0);
        }
        self.playing = !self.playing;
        self.clock = None;
        self.waiting = None;
    }

    pub(super) fn playing(&self) -> bool {
        self.playing
    }

    fn pixels(&self) -> Option<&[u8]> {
        self.history
            .iter()
            .rev()
            .find(|(i, _)| *i == self.position)
            .map(|(_, pixels)| pixels.as_slice())
    }

    pub(super) fn tick(&mut self) -> Option<f64> {
        if !self.visible() || self.ended || self.error.is_some() {
            return None;
        }
        let now = Instant::now();
        match self.advance(now) {
            Ok(time) => time,
            Err(error) => {
                self.stream = None;
                self.playing = false;
                self.error = Some(error);
                None
            }
        }
    }

    fn advance(&mut self, now: Instant) -> decoder::Result<Option<f64>> {
        if self.stream.is_none() {
            if self.defer.is_some_and(|until| now < until) {
                return Ok(None);
            }
            if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
                if now.duration_since(*self.waiting.get_or_insert(now)) >= TIMEOUT {
                    return Err("Video decoder did not stop.");
                }
                return Ok(None);
            }
            let path = self.path.clone().ok_or("Recording unavailable.")?;
            let (stream, worker) = decoder::start(path, self.next)?;
            self.stream = Some(stream);
            self.worker = Some(worker);
            self.waiting = None;
        }
        let target = match self.clock {
            Some((start, frame)) => frame + (now.duration_since(start).as_secs_f64() * 60.0) as u64,
            None => self.position,
        };
        let previous = self.position;
        for _ in 0..HISTORY {
            if self.next > target {
                break;
            }
            let result = self.stream.as_ref().unwrap().frames.try_recv();
            match result {
                Ok(Ok(Some(pixels))) => {
                    if self.history.len() == HISTORY {
                        self.history.pop_front();
                    }
                    self.history.push_back((self.next, pixels));
                    self.next += 1;
                    self.waiting = None;
                }
                Ok(Ok(None)) => {
                    if self.next <= self.position {
                        return Err("Recording ends before this sample.");
                    }
                    self.stream = None;
                    self.ended = true;
                    self.playing = false;
                    break;
                }
                Ok(Err(message)) => return Err(message),
                Err(TryRecvError::Disconnected) => return Err("Video decoder stopped."),
                Err(TryRecvError::Empty) => {
                    if now.duration_since(*self.waiting.get_or_insert(now)) >= TIMEOUT {
                        return Err("Video decoder timed out.");
                    }
                    break;
                }
            }
        }
        if self.next <= self.position {
            return Ok(None);
        }
        self.position = target.min(self.next - 1);
        if self.playing && (self.clock.is_none() || target - self.position > HISTORY as u64) {
            self.clock = Some((now, self.position));
        }
        Ok((previous != self.position).then_some(self.position as f64 / 60.0))
    }

    pub(super) fn paint(&self, c: &mut Canvas, rect: Box2) {
        if let Some(message) = self.error {
            c.fill(rect, 0);
            c.center(rect, message, 14, TEXT);
        } else if let Some(pixels) = self.pixels() {
            draw(c, rect, pixels);
        } else {
            c.fill(rect, 0);
            c.center(rect, "Loading video...", 14, DIM);
        }
    }
}

fn draw(c: &Canvas, [x, y, w, h]: Box2, pixels: &[u8]) {
    if pixels.len() != (WIDTH * HEIGHT * 4) as usize || w <= 0 || h <= 0 {
        return;
    }
    let bitmap = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIDTH,
            biHeight: -HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let left = px(x, c.d);
    let top = px(y, c.d);
    unsafe {
        let saved = SaveDC(c.dc);
        if saved != 0 {
            SetStretchBltMode(c.dc, HALFTONE);
            SetBrushOrgEx(c.dc, 0, 0, std::ptr::null_mut());
        }
        StretchDIBits(
            c.dc,
            left,
            top,
            px(x + w, c.d) - left,
            px(y + h, c.d) - top,
            0,
            0,
            WIDTH,
            HEIGHT,
            pixels.as_ptr().cast(),
            &bitmap,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(c.dc, saved);
        }
    }
}
