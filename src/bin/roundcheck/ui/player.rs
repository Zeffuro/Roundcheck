mod audio;
mod decoder;
mod output;
#[cfg(test)]
mod tests;

use super::draw::{Box2, Canvas, DIM, LINE, PANEL, TEXT, px};
use std::{
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    sync::mpsc::TryRecvError,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::Graphics::Gdi::*;

const WIDTH: i32 = 640;
const HEIGHT: i32 = 360;
const HISTORY: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(8);
const SEEK_INTERVAL: Duration = Duration::from_millis(80);

#[derive(Default)]
pub(super) struct Player {
    path: Option<PathBuf>,
    audio: audio::Audio,
    stream: Option<decoder::Stream>,
    worker: Option<JoinHandle<()>>,
    history: VecDeque<(u64, Rc<Vec<u8>>)>,
    displayed: Option<Rc<Vec<u8>>>,
    position: u64,
    next: u64,
    playing: bool,
    half_speed: bool,
    hidden: bool,
    ended: bool,
    clock: Option<(Instant, u64)>,
    waiting: Option<Instant>,
    next_start: Option<Instant>,
    poll_after: Option<Instant>,
    pending: Option<(u64, Instant)>,
    error: Option<&'static str>,
}

pub(super) fn index(seconds: f64) -> u64 {
    if seconds.is_finite() {
        (seconds * 60.0).round().clamp(0.0, 100_000.0) as u64
    } else {
        0
    }
}

impl Player {
    pub(super) fn open(&mut self, path: PathBuf, seconds: f64) {
        self.close();
        self.reset_hidden();
        self.path = Some(path);
        self.seek(seconds);
    }

    pub(super) fn close(&mut self) {
        self.audio.mute();
        *self = Self {
            audio: std::mem::take(&mut self.audio),
            worker: self.worker.take(),
            hidden: self.hidden,
            half_speed: self.half_speed,
            ..Self::default()
        };
    }

    pub(super) fn hide(&mut self) {
        self.hidden = true;
    }

    pub(super) fn reset_hidden(&mut self) {
        self.hidden = false;
    }

    pub(super) fn can_auto_open(&self) -> bool {
        !self.hidden && !self.visible()
    }

    pub(super) fn visible(&self) -> bool {
        self.path.is_some()
    }

    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
            || (self.visible() && self.error.is_none() && !self.ended && self.pixels().is_none())
    }

    pub(super) fn seek(&mut self, seconds: f64) {
        self.seek_at(index(seconds), Instant::now());
    }

    fn seek_at(&mut self, frame: u64, now: Instant) {
        if !self.visible() {
            return;
        }
        self.audio.stop();
        self.playing = false;
        self.clock = None;
        self.pending = None;
        if self.stream.is_some() {
            if let Some(pixels) = self.cached(frame) {
                self.displayed = Some(Rc::clone(pixels));
                self.position = frame;
                self.waiting = None;
                return;
            }
            if (self.next..=self.next + 4).contains(&frame) {
                self.position = frame;
                return;
            }
            // Let a slow decoder deliver a scrub frame while the pointer is moving.
            if self.loading() {
                self.pending = Some((frame, now + SEEK_INTERVAL));
                return;
            }
        }
        self.restart(frame);
    }

    fn restart(&mut self, frame: u64) {
        self.position = frame;
        self.waiting = None;
        self.error = None;
        self.ended = false;
        self.stream = None;
        self.history.clear();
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
        if let Some((frame, _)) = self.pending.take() {
            self.restart(frame);
        }
        self.audio.stop();
        self.playing = !self.playing;
        self.clock = None;
        self.waiting = None;
    }

    pub(super) fn playing(&self) -> bool {
        self.playing
    }

    pub(super) fn toggle_speed(&mut self) {
        self.audio.stop();
        self.half_speed = !self.half_speed;
        self.clock = None;
    }

    pub(super) fn toggle_audio(&mut self) {
        if self.visible() && self.error.is_none() {
            self.audio.toggle();
        }
    }

    pub(super) fn audio_label(&self) -> &'static str {
        self.audio.label()
    }

    pub(super) fn audio_status(&self) -> &'static str {
        self.audio.status()
    }

    pub(super) fn speed_label(&self) -> &'static str {
        if self.half_speed { "0.5x" } else { "1x" }
    }

    fn cached(&self, frame: u64) -> Option<&Rc<Vec<u8>>> {
        self.history
            .iter()
            .rev()
            .find(|(i, _)| *i == frame)
            .map(|(_, pixels)| pixels)
    }

    fn pixels(&self) -> Option<&[u8]> {
        self.cached(self.position).map(|p| p.as_slice())
    }

    pub(super) fn presentation(&self) -> impl PartialEq + use<> {
        (
            self.position,
            self.playing,
            self.loading(),
            self.audio_status(),
            self.error,
        )
    }

    fn rate(&self) -> u64 {
        if self.half_speed { 30 } else { 60 }
    }

    pub(super) fn delay(&self, now: Instant) -> Option<Duration> {
        if !self.playing && !self.loading() {
            return None;
        }
        let mut delay = Duration::ZERO;
        if let Some((start, frame)) = self.clock {
            let ticks = self.position.saturating_sub(frame) + 1;
            let deadline = Duration::from_nanos((ticks * 1_000_000_000).div_ceil(self.rate()));
            delay = deadline.saturating_sub(now.duration_since(start));
        }
        if let Some(after) = self.poll_after {
            delay = delay.max(after.saturating_duration_since(now));
        }
        Some(delay)
    }

    pub(super) fn tick(&mut self) -> Option<f64> {
        let now = Instant::now();
        let result = self.tick_at(now);
        self.poll_after =
            (self.loading() || self.waiting.is_some()).then(|| now + Duration::from_millis(5));
        result
    }

    fn tick_at(&mut self, now: Instant) -> Option<f64> {
        if !self.visible() || self.ended || self.error.is_some() {
            return None;
        }
        if let Some((frame, deadline)) = self.pending
            && now >= deadline
        {
            self.pending = None;
            self.restart(frame);
        }
        let result = self.advance(now);
        if let Some((frame, _)) = self.pending {
            if result.is_err() || self.pixels().is_some() {
                self.pending = None;
                self.restart(frame);
            }
            return None;
        }
        match result {
            Ok(time) => {
                if self.playing
                    && self.clock.is_some()
                    && let Some(path) = &self.path
                {
                    self.audio.sync(path, self.position, self.half_speed);
                } else if self.ended {
                    self.audio.stop();
                }
                time
            }
            Err(error) => {
                self.audio.mute();
                self.stream = None;
                self.playing = false;
                self.error = Some(error);
                None
            }
        }
    }

    fn advance(&mut self, now: Instant) -> decoder::Result<Option<f64>> {
        if self.stream.is_none() {
            if self.next_start.is_some_and(|until| now < until) {
                return Ok(None);
            }
            if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
                if now.duration_since(*self.waiting.get_or_insert(now)) >= TIMEOUT {
                    return Err("Video decoder did not stop.");
                }
                return Ok(None);
            }
            let path = self.path.clone().ok_or("Recording unavailable.")?;
            let (stream, worker) = decoder::start(path, self.next, decoder::Track::Video)?;
            self.next_start = Some(now + SEEK_INTERVAL);
            self.stream = Some(stream);
            self.worker = Some(worker);
            self.waiting = None;
        }
        let target = match self.clock {
            Some((start, frame)) => {
                frame
                    + (now.duration_since(start).as_nanos() * u128::from(self.rate())
                        / 1_000_000_000) as u64
            }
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
                    self.history.push_back((self.next, Rc::new(pixels)));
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
        self.displayed = self.cached(self.position).cloned();
        if self.playing && (self.clock.is_none() || target - self.position > HISTORY as u64) {
            self.clock = Some((now, self.position));
        }
        Ok((previous != self.position).then_some(self.position as f64 / 60.0))
    }

    pub(super) fn paint(&self, c: &mut Canvas, rect: Box2) {
        if let Some(pixels) = &self.displayed {
            draw(c, rect, pixels);
            if let Some(message) = self.error {
                let [x, y, w, h] = rect;
                let strip = [x, y + h - 26, w, 26];
                c.fill(strip, PANEL);
                c.center(strip, message, 14, TEXT);
            }
        } else {
            c.panel(rect, PANEL, LINE);
            c.center(rect, self.error.unwrap_or("Opening recording..."), 14, DIM);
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
