use super::*;
use crate::icons;
use std::ptr::null;
use windows::core::{IUnknown, Interface};
use windows_sys::Win32::Graphics::GdiPlus as gp;
use windows_sys::Win32::UI::Shell::SHCreateMemStream;

const SIZE: i32 = 96;
const PIXELS: usize = (SIZE * SIZE) as usize;
const PARGB: i32 = 0x000e200b;

enum Update {
    Image(usize, Vec<u32>),
    Done(Outcome<usize>),
}

pub(super) struct Portraits {
    bitmaps: Vec<HBITMAP>,
    updates: Option<Receiver<Update>>,
    manual: bool,
    faces: bool,
}

impl Drop for Portraits {
    fn drop(&mut self) {
        for &bitmap in &self.bitmaps {
            if !bitmap.is_null() {
                unsafe { DeleteObject(bitmap) };
            }
        }
    }
}

impl Portraits {
    pub fn new(hwnd: HWND) -> Self {
        let mut images = Self {
            bitmaps: vec![null_mut(); roundcheck::CHARACTERS.len()],
            updates: None,
            manual: false,
            faces: !matches!(
                local()
                    .and_then(|p| read(&p.join("Roundcheck/icons/style.txt"), 32))
                    .as_deref(),
                Ok(b"minis")
            ),
        };
        images.refresh(hwnd, false, false);
        images
    }

    pub fn label(&self) -> &'static str {
        if self.updates.is_some() {
            "Loading…"
        } else if self.bitmaps.iter().any(|b| !b.is_null()) {
            if self.faces {
                "Use minis"
            } else {
                "Use portraits"
            }
        } else {
            "Get icons"
        }
    }

    pub fn refresh(&mut self, hwnd: HWND, manual: bool, force: bool) {
        if self.updates.is_some() {
            return;
        }
        let Ok(dir) = local().map(|root| root.join("Roundcheck/icons")) else {
            return;
        };
        if !manual && !dir.is_dir() {
            return;
        }
        if manual && !force && self.bitmaps.iter().any(|b| !b.is_null()) {
            self.faces = !self.faces;
        }
        let faces = self.faces;
        self.manual = manual;
        let (tx, rx) = mpsc::channel();
        self.updates = Some(rx);
        std::thread::spawn(move || {
            let mut token = 0;
            let init = gp::GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..Default::default()
            };
            if unsafe { gp::GdiplusStartup(&mut token, &init, null_mut()) } != gp::Ok {
                let _ = tx.send(Update::Done(Err(
                    "Unable to start the image decoder.".into()
                )));
                return;
            }
            let load = || {
                for id in 0..roundcheck::CHARACTERS.len() {
                    let file = icons::path(&dir, id, faces);
                    if let Ok(bytes) =
                        std::fs::File::open(file).and_then(|f| icons::read_image(f, faces))
                        && let Some(data) = thumbnail(&bytes)
                        && tx.send(Update::Image(id, data)).is_err()
                    {
                        break;
                    }
                }
            };
            if !force {
                load();
            }
            let result = icons::refresh(&dir, force, faces, |bytes| thumbnail(bytes).is_some());
            if force || !matches!(result, Ok(0)) {
                load();
            }
            unsafe { gp::GdiplusShutdown(token) };
            if manual && result.is_ok() {
                let _ = std::fs::write(
                    dir.join("style.txt"),
                    if faces { "portraits" } else { "minis" },
                );
            }
            let _ = tx.send(Update::Done(result));
        });
        unsafe { SetTimer(hwnd, 2, 100, None) };
    }

    pub fn poll(&mut self, hwnd: HWND, status: &mut String) {
        let Some(rx) = &self.updates else { return };
        let mut changed = false;
        loop {
            let result = match rx.try_recv() {
                Ok(Update::Image(id, data)) => {
                    let bmp = bitmap(&data);
                    if !bmp.is_null() {
                        let old = std::mem::replace(&mut self.bitmaps[id], bmp);
                        if !old.is_null() {
                            unsafe { DeleteObject(old) };
                        }
                        changed = true;
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => Err("Icon refresh interrupted.".into()),
                Ok(Update::Done(result)) => result,
            };
            if self.manual {
                let count = self.bitmaps.iter().filter(|b| !b.is_null()).count();
                *status = format!(
                    "{count} icons available    {}",
                    result
                        .map(|n| format!("{n} updated    F6 to refresh"))
                        .unwrap_or_else(|e| e)
                );
            }
            self.updates = None;
            unsafe { KillTimer(hwnd, 2) };
            changed = true;
            break;
        }
        if changed {
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
    }

    pub fn draw(&self, c: &mut Canvas, name: &str, x: i32, y: i32, size: i32, edge: u32) {
        c.fill([x, y, size, size], edge);
        c.fill([x + 1, y + 1, size - 2, size - 2], BG);
        let image = roundcheck::CHARACTERS
            .iter()
            .position(|&n| n == name)
            .map(|id| self.bitmaps[id])
            .unwrap_or(null_mut());
        if image.is_null() {
            let area = [x, y, size, size];
            let initials = name
                .strip_prefix("Character ")
                .map(|s| format!("#{s}"))
                .unwrap_or_else(|| name.chars().take(2).collect::<String>().to_uppercase());
            c.center(area, &initials, -size / 3, DIM);
        } else {
            c.icon(image, x + 2, y + 2, size - 4, SIZE);
        }
    }
}

fn thumbnail(bytes: &[u8]) -> Option<Vec<u32>> {
    let mut pixels = vec![0u32; PIXELS];
    unsafe {
        let mut source = null_mut();
        let raw = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
        if raw.is_null() {
            return None;
        }
        let stream = IUnknown::from_raw(raw);
        if gp::GdipLoadImageFromStream(stream.as_raw(), &mut source) != gp::Ok {
            return None;
        }
        let mut target = null_mut();
        let mut ok = false;
        if gp::GdipCreateBitmapFromScan0(
            SIZE,
            SIZE,
            SIZE * 4,
            PARGB,
            pixels.as_mut_ptr().cast(),
            &mut target,
        ) == gp::Ok
        {
            let mut graphics = null_mut();
            if gp::GdipGetImageGraphicsContext(target.cast(), &mut graphics) == gp::Ok {
                gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBicubic);
                ok = gp::GdipDrawImageRectI(graphics, source, 0, 0, SIZE, SIZE) == gp::Ok;
                gp::GdipDeleteGraphics(graphics);
            }
            gp::GdipDisposeImage(target.cast());
        }
        gp::GdipDisposeImage(source);
        ok.then_some(pixels)
    }
}

fn bitmap(pixels: &[u32]) -> HBITMAP {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biBitCount: 32,
            biPlanes: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut dest = null_mut();
        let bmp = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut dest, null_mut(), 0);
        if !bmp.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), dest.cast(), PIXELS);
        }
        bmp
    }
}
