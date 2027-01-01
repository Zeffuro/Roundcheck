use super::Move;
use std::ops::Range;

#[derive(Debug, PartialEq)]
pub(crate) enum Phase {
    Startup,
    Active(usize),
    Gap,
    Recovery,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Timing {
    windows: Vec<Range<u32>>,
    end: u32,
}

fn frames(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

pub(crate) fn timing(row: &Move) -> Option<Timing> {
    let mut start = frames(&row.startup)?.checked_sub(1)?;
    let mut windows = Vec::new();
    let mut parts = row.active.split('(');
    let mut active = parts.next()?;
    // Parentheses between active windows count inactive frames.
    loop {
        let length = frames(active).filter(|n| *n > 0)?;
        let end = start + length;
        if end > 600 {
            return None;
        }
        windows.push(start..end);
        let Some(part) = parts.next() else {
            let end = end + frames(&row.recovery)?;
            return (end <= 600).then_some(Timing { windows, end });
        };
        let (gap, next) = part.split_once(')')?;
        start = end + frames(gap).filter(|n| *n > 0)?;
        active = next;
    }
}

impl Timing {
    pub(crate) fn phase(&self, elapsed: u32) -> Option<Phase> {
        if elapsed >= self.end {
            return None;
        }
        for (i, window) in self.windows.iter().enumerate() {
            if elapsed < window.start {
                return Some(if i == 0 { Phase::Startup } else { Phase::Gap });
            }
            if window.contains(&elapsed) {
                return Some(Phase::Active(i + 1));
            }
        }
        Some(Phase::Recovery)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dipper() -> Move {
        Move {
            input: "236K".into(),
            startup: "7".into(),
            active: "12(7)3".into(),
            recovery: "30".into(),
            name: "Stun Dipper".into(),
            damage: String::new(),
            on_block: "-19 [-14]".into(),
        }
    }

    #[test]
    fn separate_active_windows_do_not_count_the_gap_as_active() {
        let t = timing(&dipper()).unwrap();
        for (range, phase) in [
            (0..6, Phase::Startup),
            (6..18, Phase::Active(1)),
            (18..25, Phase::Gap),
            (25..28, Phase::Active(2)),
            (28..58, Phase::Recovery),
        ] {
            for f in range {
                assert_eq!(t.phase(f).as_ref(), Some(&phase));
            }
        }
        assert_eq!(t.phase(58), None);
        let mut row = dipper();
        row.active = "1 (2) 3 (4) 5".into();
        assert_eq!(timing(&row).unwrap().phase(16), Some(Phase::Active(3)));
    }

    #[test]
    fn malformed_or_ambiguous_windows_have_no_estimate() {
        for active in [
            "",
            "0",
            "3, 3",
            "2~4",
            "1+2",
            "3[4]",
            "(2)3",
            "2(3)",
            "3()2",
            "3(0)2",
            "1(1)0",
            "1(-2)3",
            "2(3))4",
            "3(5)2?",
            "3(600)1",
            "4294967295",
        ] {
            let mut row = dipper();
            row.active = active.into();
            assert_eq!(timing(&row), None, "{active}");
        }
        for recovery in ["?", "1+2", "573", "4294967295"] {
            let mut row = dipper();
            row.recovery = recovery.into();
            assert_eq!(timing(&row), None);
        }
    }
}
