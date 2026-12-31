use super::{Result, Window};
use std::ptr::null_mut;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    UI::WindowsAndMessaging::{GetClientRect, IsIconic},
};

pub(super) struct Frame {
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u32>,
}

pub(super) fn capture(window: &Window) -> Result<Frame> {
    let mut r = RECT::default();
    unsafe {
        if IsIconic(window.0) != 0
            || GetClientRect(window.0, &mut r) == 0
            || !(640..=7680).contains(&r.right)
            || !(360..=4320).contains(&r.bottom)
        {
            return Err("Restore the Strive window for automatic selection.".into());
        }
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err("Cannot create capture surface".into());
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = r.right;
        info.bmiHeader.biHeight = -r.bottom;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            DeleteDC(dc);
            return Err("No capture bitmap".into());
        }
        let old = SelectObject(dc, bmp);
        // Client only, with full content rendering for an occluded game window.
        let ok = PrintWindow(window.0, dc, 3) != 0;
        GdiFlush();
        let (w, h) = (r.right as usize, r.bottom as usize);
        let pixels = if ok && !bits.is_null() {
            std::slice::from_raw_parts(bits.cast::<u32>(), w * h).to_vec()
        } else {
            vec![]
        };
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        if pixels.is_empty() {
            return Err("Strive window capture failed".into());
        }
        Ok(Frame { w, h, pixels })
    }
}

impl Frame {
    pub fn tone(&self, [x, y, w, h]: [usize; 4]) -> [usize; 3] {
        let mut sum = [0usize; 3];
        let mut n = 0;
        for j in (y..y + h).step_by(4) {
            for i in (x..x + w).step_by(4) {
                let [b, g, r, _] = self.pixel(i, j);
                for (s, v) in sum.iter_mut().zip([r, g, b]) {
                    *s += v as usize;
                }
                n += 1;
            }
        }
        sum.map(|v| v / n)
    }
    pub fn same(&self, other: &Self, [x, y, w, h]: [usize; 4]) -> bool {
        if self.w != other.w || self.h != other.h {
            return false;
        }
        let mut changes = 0;
        for j in (y..y + h).step_by(2) {
            for i in (x..x + w).step_by(2) {
                if self.pixel(i, j)[..3]
                    .iter()
                    .zip(other.pixel(i, j))
                    .any(|(&a, b)| a.abs_diff(b) > 20)
                {
                    changes += 1;
                }
            }
        }
        changes * 400 < w * h
    }
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        self.pixels[(y * self.h / 1080) * self.w + x * self.w / 1920].to_le_bytes()
    }

    pub fn red_rows(&self) -> Vec<(usize, usize)> {
        let mut rows: Vec<(usize, usize)> = vec![];
        for y in (0..1080).step_by(2) {
            let votes = (480..1440)
                .step_by(8)
                .filter(|&x| {
                    let [b, g, r, _] = self.pixel(x, y);
                    r > 130 && g < 90 && b < 105
                })
                .count();
            if votes > 45 {
                if let Some(range) = rows.last_mut()
                    && range.1 + 6 >= y
                {
                    range.1 = y;
                } else {
                    rows.push((y, y));
                }
            }
        }
        rows
    }
}

#[derive(Debug)]
pub(super) struct Word {
    pub text: String,
    pub x: usize,
    pub y: usize,
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub(super) struct Reader(OcrEngine, Runtime);
impl Reader {
    pub fn new() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let runtime = Runtime;
        Ok(Self(
            OcrEngine::TryCreateFromUserProfileLanguages()?,
            runtime,
        ))
    }

    pub fn words(
        &self,
        frame: &Frame,
        [x, y, w, h]: [usize; 4],
        scale: usize,
    ) -> Result<Vec<Word>> {
        let mut pixels = Vec::with_capacity(w * h * scale * scale);
        for row in 0..h * scale {
            for col in 0..w * scale {
                let i = (x * scale + col) * frame.w / (1920 * scale);
                let j = (y * scale + row) * frame.h / (1080 * scale);
                let [b, g, r, _] = frame.pixels[j * frame.w + i].to_le_bytes();
                let gray = ((u16::from(b) + u16::from(g) * 2 + u16::from(r)) / 4) as u8;
                if w < 400 {
                    let fx = (x * scale + col) * frame.w % (1920 * scale);
                    let fy = (y * scale + row) * frame.h % (1080 * scale);
                    let p = |i: usize, j: usize| {
                        let i = i.min(frame.w - 1);
                        let j = j.min(frame.h - 1);
                        let [b, g, r, _] = frame.pixels[j * frame.w + i].to_le_bytes();
                        (r as usize + 2 * g as usize + b as usize) / 4
                    };
                    let ax = 1920 * scale;
                    let ay = 1080 * scale;
                    let smooth = ((p(i, j) * (ax - fx) + p(i + 1, j) * fx) * (ay - fy)
                        + (p(i, j + 1) * (ax - fx) + p(i + 1, j + 1) * fx) * fy)
                        / (ax * ay);
                    pixels.push(255 - smooth as u8);
                } else {
                    pixels.push(255 - gray);
                }
            }
        }
        let writer = DataWriter::new()?;
        writer.WriteBytes(&pixels)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            (w * scale) as i32,
            (h * scale) as i32,
        )?;
        let result = self.0.RecognizeAsync(&bitmap)?.join()?;
        let mut words = vec![];
        for line in result.Lines()? {
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                words.push(Word {
                    text: word.Text()?.to_string().to_ascii_lowercase(),
                    x: x + (r.X + r.Width / 2.) as usize / scale,
                    y: y + (r.Y + r.Height / 2.) as usize / scale,
                });
            }
        }
        Ok(words)
    }
}
