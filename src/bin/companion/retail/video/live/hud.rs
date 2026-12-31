pub(super) const HZ: u64 = 5;
pub(super) const BYTES: usize = 480 * 60 * 3;
pub(super) const SPLIT: &str =
    "split=2[main][probe];[probe]fps=5,scale=480:270,crop=480:60:0:0,format=rgb24[hud];[main]";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Hud {
    Absent,
    Fight,
    Opening,
}

pub(super) fn detect(rgb: &[u8]) -> Hud {
    let count =
        |x: usize, y: usize, width: usize, height: usize, test: fn(i16, i16, i16) -> bool| {
            let mut hits = 0;
            for row in y..y + height {
                for col in x..x + width {
                    let i: usize = (row * 480 + col) * 3;
                    if test(rgb[i].into(), rgb[i + 1].into(), rgb[i + 2].into()) {
                        hits += 1;
                    }
                }
            }
            hits
        };
    // Timer face, bright numerals and both sets of round hearts survive low HP.
    if count(231, 29, 18, 12, |r, g, b| r.max(g).max(b) < 105) < 80
        || count(231, 29, 18, 12, |r, g, b| {
            r >= 125 && g >= 115 && b + 12 < r
        }) < 12
        || [196, 265]
            .into_iter()
            .any(|x| count(x, 17, 19, 8, |r, g, b| r > 120 && g + 75 < r && b + 55 < r) < 15)
    {
        return Hud::Absent;
    }
    if [106, 266].into_iter().all(|x| {
        count(x, 30, 108, 4, |r, g, b| {
            r > 175 && (113..=228).contains(&g) && b > 85 && r >= g + 18 && g >= b - 8
        }) >= 100
    }) {
        Hud::Opening
    } else {
        Hud::Fight
    }
}

#[derive(Default)]
pub(super) struct Detector {
    pub tick: u64,
    last: u64,
    hits: u64,
    waiting_for_gap: bool,
    start: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Start(u64),
    End(u64),
}

impl Detector {
    pub fn sample(&mut self, hud: Hud) -> Option<Event> {
        self.tick += 1;
        if hud != Hud::Absent {
            self.last = self.tick;
        } else if self.tick - self.last >= HZ {
            self.waiting_for_gap = false;
        }
        if let Some(start) = self.start {
            if self.tick - self.last >= 8 * HZ || self.tick - start >= 600 * HZ {
                return self.end();
            }
        } else if hud == Hud::Opening && !self.waiting_for_gap {
            self.hits += 1;
            if self.hits == 4 {
                self.start = Some(self.tick);
                return Some(Event::Start(self.prebuffer()));
            }
        } else {
            self.hits = 0;
        }
        None
    }

    pub fn prebuffer(&self) -> u64 {
        (self.tick / HZ).saturating_sub(5)
    }

    pub fn end(&mut self) -> Option<Event> {
        self.start.take()?;
        self.hits = 0;
        self.waiting_for_gap = self.tick - self.last < HZ;
        Some(Event::End(self.tick.min(self.last + 2 * HZ).div_ceil(HZ)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Event::*, Hud::*, *};

    #[test]
    fn rejects_flashes_and_bridges_inter_round_and_super_gaps() {
        let mut d = Detector::default();
        for _ in 0..30 {
            for frame in [Opening, Opening, Opening, Absent, Fight] {
                assert_eq!(d.sample(frame), None);
            }
        }
        for _ in 0..3 {
            assert_eq!(d.sample(Opening), None);
        }
        assert_eq!(d.sample(Opening), Some(Start(25)));
        for _ in 0..2 {
            for _ in 0..39 {
                assert_eq!(d.sample(Absent), None);
            }
            assert_eq!(d.sample(Fight), None);
        }
        for _ in 0..39 {
            assert_eq!(d.sample(Absent), None);
        }
        assert_eq!(d.sample(Absent), Some(End(49)));
        assert_eq!(d.end(), None);
    }

    #[test]
    fn save_closes_once_then_requires_a_gap_before_rematch() {
        let mut d = Detector::default();
        assert_eq!(d.end(), None);
        assert_eq!((0..4).find_map(|_| d.sample(Opening)), Some(Start(0)));
        assert_eq!(d.end(), Some(End(1)));
        for _ in 0..15 {
            assert_eq!(d.sample(Opening), None);
        }
        for _ in 0..HZ {
            assert_eq!(d.sample(Absent), None);
        }
        assert_eq!((0..4).find_map(|_| d.sample(Opening)), Some(Start(0)));
    }

    #[test]
    fn hearts_and_clock_are_insufficient_to_open_a_match() {
        let mut frame = vec![0; BYTES];
        let paint = |frame: &mut [u8], x: usize, y: usize, n: usize, color: [u8; 3]| {
            for i in y * 480 + x..y * 480 + x + n {
                frame[i * 3..i * 3 + 3].copy_from_slice(&color);
            }
        };
        assert_eq!(detect(&frame), Absent);
        paint(&mut frame, 231, 32, 14, [200, 190, 115]);
        for x in [196, 265] {
            paint(&mut frame, x, 21, 17, [190, 15, 34]);
        }
        assert_eq!(detect(&frame), Fight);
        for x in [106, 266] {
            paint(&mut frame, x, 31, 104, [235, 180, 144]);
        }
        assert_eq!(detect(&frame), Opening);
        frame.fill(255);
        assert_eq!(detect(&frame), Absent);
    }
}
