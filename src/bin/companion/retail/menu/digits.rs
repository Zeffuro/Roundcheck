use super::Frame;
use std::ptr::null_mut;
use windows_sys::{Win32::Graphics::Gdi::*, w};

const W: usize = 10;
const H: usize = 16;
type Shape = [u8; W * H];

fn shape(points: &[(usize, usize)]) -> Option<Shape> {
    let left = points.iter().map(|p| p.0).min()?;
    let right = points.iter().map(|p| p.0).max()?;
    let top = points.iter().map(|p| p.1).min()?;
    let bottom = points.iter().map(|p| p.1).max()?;
    if bottom - top < 6 || right - left < 2 {
        return None;
    }
    let mut image = [0; W * H];
    for &(x, y) in points {
        let i = (x - left) * (W - 1) / (right - left);
        let j = (y - top) * (H - 1) / (bottom - top);
        image[j * W + i] = 1;
    }
    Some(image)
}

fn distance(a: &Shape, b: &Shape) -> usize {
    a.iter()
        .enumerate()
        .filter(|(_, v)| **v == 1)
        .map(|(i, _)| {
            if b[i] != 0 {
                return 0;
            }
            let (x, y) = (i % W, i / W);
            let mut d = 9;
            for j in y.saturating_sub(2)..=(y + 2).min(H - 1) {
                for k in x.saturating_sub(2)..=(x + 2).min(W - 1) {
                    if b[j * W + k] != 0 {
                        d = d.min(y.abs_diff(j).pow(2) + x.abs_diff(k).pow(2));
                    }
                }
            }
            d
        })
        .sum::<usize>()
        * 100
        / a.iter().filter(|v| **v != 0).count().max(1)
}

pub(super) struct Digits(Vec<(u32, Shape)>);
impl Digits {
    pub fn new() -> Self {
        let mut samples = vec![];
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Self(samples);
            }
            let bitmap = CreateBitmap(48, 56, 1, 1, std::ptr::null());
            if bitmap.is_null() {
                DeleteDC(dc);
                return Self(samples);
            }
            let old = SelectObject(dc, bitmap);
            for family in [w!("Segoe UI"), w!("Arial"), w!("Calibri"), w!("Tahoma")] {
                for size in [25, 36, 44] {
                    let font = CreateFontW(-size, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 3, 0, family);
                    if font.is_null() {
                        continue;
                    }
                    let prior = SelectObject(dc, font);
                    for n in 0..10 {
                        PatBlt(dc, 0, 0, 48, 56, WHITENESS);
                        let glyph = 48 + n as u16;
                        TextOutW(dc, 0, 0, &glyph, 1);
                        let mut points = vec![];
                        for y in 0..56 {
                            for x in 0..48 {
                                if GetPixel(dc, x, y) == 0 {
                                    points.push((x as usize, y as usize));
                                }
                            }
                        }
                        if let Some(shape) = shape(&points) {
                            samples.push((n, shape));
                        }
                    }
                    SelectObject(dc, prior);
                    DeleteObject(font);
                }
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
        }
        Self(samples)
    }

    fn classify(&self, points: &[(usize, usize)]) -> Option<u32> {
        let sample = shape(points)?;
        let mut scores = [usize::MAX; 10];
        for (digit, template) in &self.0 {
            let score = distance(&sample, template) + distance(template, &sample);
            scores[*digit as usize] = scores[*digit as usize].min(score);
        }
        let mut ranked: Vec<_> = scores.into_iter().enumerate().collect();
        ranked.sort_by_key(|pair| pair.1);
        (ranked[0].1 < 160 && ranked[1].1 > ranked[0].1 + 6).then_some(ranked[0].0 as u32)
    }

    pub fn time(&self, frame: &Frame, mid: usize, level: u8) -> Option<u32> {
        let mut groups = Vec::<Vec<(usize, usize)>>::new();
        for x in (1444 * frame.w / 1920)..(1550 * frame.w / 1920) {
            for y in ((mid - 14) * frame.h / 1080)..((mid + 14) * frame.h / 1080) {
                let [b, g, _, _] = frame.pixels[y * frame.w + x].to_le_bytes();
                if g.min(b) < level {
                    continue;
                }
                if groups
                    .last()
                    .and_then(|v| v.last())
                    .is_none_or(|p| x > p.0 + 1)
                {
                    groups.push(vec![])
                }
                groups.last_mut()?.push((x, y));
            }
        }
        groups.retain(|v| v.len() >= 2);
        if groups.len() != 8 {
            return None;
        }
        let mut time = 0;
        for (index, group) in groups.iter().enumerate() {
            if matches!(index, 2 | 5) {
                if group.last()?.0 - group.first()?.0 > frame.w / 360 {
                    return None;
                }
            } else {
                time = time * 10 + self.classify(group)?;
            }
        }
        (time / 10000 < 24 && time / 100 % 100 < 60 && time % 100 < 60).then_some(time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_tied_and_empty_templates() {
        let points = [(0, 0), (3, 7), (1, 4)];
        let glyph = shape(&points).unwrap();
        assert_eq!(Digits(vec![]).classify(&points), None);
        assert_eq!(Digits(vec![(2, glyph), (3, glyph)]).classify(&points), None);
    }

    #[test]
    fn reads_complete_time_and_rejects_missing_separator_and_invalid_hours() {
        let digits = Digits::new();
        let mut frame = Frame {
            w: 1920,
            h: 1080,
            pixels: vec![0; 1920 * 1080],
        };
        let draw = |frame: &mut Frame, x: usize, n: u32| {
            let (_, glyph) = digits
                .0
                .iter()
                .find(|(d, glyph)| *d == n && (0..W).all(|x| (0..H).any(|y| glyph[y * W + x] != 0)))
                .unwrap();
            for (p, &bit) in glyph.iter().enumerate() {
                frame.pixels[(327 + p / W) * frame.w + x + p % W] =
                    if bit == 1 { 0xffffff } else { 0 };
            }
        };
        for (x, n) in [
            (1446, 2),
            (1459, 0),
            (1478, 5),
            (1491, 6),
            (1510, 0),
            (1523, 8),
        ] {
            draw(&mut frame, x, n);
        }
        for x in [1472, 1504] {
            frame.pixels[330 * 1920 + x] = 0xffffff;
            frame.pixels[338 * 1920 + x] = 0xffffff;
        }
        assert_eq!(digits.time(&frame, 335, 145), Some(205608));
        draw(&mut frame, 1446, 7);
        assert_eq!(digits.time(&frame, 335, 145), None);
        draw(&mut frame, 1446, 2);
        frame.pixels[338 * 1920 + 1472] = 0;
        assert_eq!(digits.time(&frame, 335, 145), None);
    }
}
