use super::*;
use crate::{matching, moves::Move};
use Action::*;

pub(super) use roundcheck::Notation;

pub(super) trait Preferences: Sized {
    fn load() -> Self;
    fn set(&mut self, value: Notation, preview: bool) -> Outcome<()>;
}

impl Preferences for Notation {
    fn load() -> Self {
        let value = local().and_then(|p| read(&p.join("Roundcheck/notation.txt"), 32));
        match value.as_deref() {
            Ok(b"Arrows") => Self::Arrows,
            Ok(b"Words") => Self::Words,
            _ => Self::Numpad,
        }
    }

    fn set(&mut self, value: Notation, preview: bool) -> Outcome<()> {
        if !preview {
            let dir = local()?.join("Roundcheck");
            std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(dir.join("notation.txt"), value.label()))
                .map_err(|e| e.to_string())?;
        }
        *self = value;
        Ok(())
    }
}

pub(super) fn index(x: i32, width: i32, last: usize) -> usize {
    let span = (width - 1).max(1);
    ((x.clamp(0, span) as u64 * last as u64 + span as u64 / 2) / span as u64) as usize
}

impl App {
    pub(super) fn cursor_frame(&self) -> Option<u32> {
        let slot = self.slots.get(self.selected)?;
        self.linked_log()?
            .input_frame(&slot.id, self.sample)
            .filter(|&f| f <= self.last_frame())
    }
    pub(super) fn sync_cursor(&mut self) {
        if let Some(f) = self.cursor_frame() {
            self.frame = f
        }
    }
    pub(super) fn last_frame(&self) -> u32 {
        self.runs
            .iter()
            .filter_map(|r| r.last().map(|run| run.1))
            .max()
            .unwrap_or_else(|| self.slots.get(self.selected).map_or(0, |s| s.frames))
            .saturating_sub(1)
    }

    pub(super) fn scrub(&mut self, hwnd: HWND, x: i32) {
        let Some([left, _, width, _]) = self.drag else {
            return;
        };
        self.positioned = true;
        if self.tab == Section::FrameLog
            && let Some(log) = &self.log
        {
            let (start, end) = self.review.bounds(log);
            self.sample = start + index(x - left, width, end - start);
            self.sync_cursor();
            self.seek_player();
        } else {
            self.frame = index(x - left, width, self.last_frame() as usize) as u32;
        }
        unsafe {
            SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }
}

fn overview(c: &Canvas, runs: &Runs, x: i32, y: i32, width: i32, total: u32, color: u32) {
    c.fill([x, y, width, 12], LINE);
    let pos = |f: u32| (i64::from(f) * i64::from(width) / i64::from(total)) as i32;
    for &(from, to, mask) in runs {
        let h = match mask {
            m if m & 0x8ff0 != 0 => 12,
            m if !matches!(m & 15, 0 | 5) => 5,
            _ => continue,
        };
        let left = pos(from);
        c.fill(
            [x + left, y + 12 - h, (pos(to) - left - 1).max(1), h],
            color,
        );
    }
}

fn hint(runs: &Runs, press: u32, rows: Option<&[Move]>, facing: Option<u8>) -> String {
    let Some(rows) = rows else {
        return "Choose this character in Dustloop for command hints.".into();
    };
    let hits = matching::choices(rows, matching::oriented(runs, press, rows, facing));
    if hits.is_empty() {
        return String::new();
    }
    let label = if hits.len() == 1 {
        "Candidate".into()
    } else {
        format!("{} candidates", hits.len())
    };
    let choices = hits
        .iter()
        .take(3)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("   or   ");
    let side = match facing {
        Some(0) => "  →",
        Some(1) => "  ←",
        _ => "",
    };
    format!("f {press}{side}    {label}    {choices}")
}

fn neighbors(frames: &[u32], hold: u32) -> [Option<u32>; 2] {
    let before = frames.partition_point(|&f| f < hold);
    let after = frames.partition_point(|&f| f <= hold);
    [frames[..before].last().copied(), frames.get(after).copied()]
}

pub(super) fn paint(a: &App, c: &mut Canvas, x: i32, w: i32, side: usize) {
    let left = x + 16;
    let width = w - 32;
    c.panel([x, 215, w, 220], PANEL, LINE);
    if a.runs.iter().all(Vec::is_empty) {
        c.label(left, 240, width, "No recorded frames available.", -17, DIM);
        return;
    }
    let total = a.last_frame() + 1;
    let logged = a.linked_log().is_some();
    let track = if logged { 295 } else { 262 };
    let notes = a.log.is_none() && !a.slots[a.selected].review.notes.is_empty();
    let rows = if logged {
        322
    } else if notes {
        309
    } else {
        293
    };
    let linked = a
        .log
        .as_ref()
        .and_then(|log| log.clock_sample(&a.slots[a.selected].id, a.frame, a.sample));
    let motion_width = ((w - 390) / 2).clamp(62, 130);
    let reserved = if linked.is_some() {
        410
    } else {
        294 + motion_width * 2
    };
    if linked.is_some() {
        c.button(
            [x + w - 386, 222, 112, 30],
            "Frame log",
            Tab(Section::FrameLog),
            false,
        );
    }
    c.label(
        left,
        225,
        w - reserved,
        &if w - reserved < 205 {
            format!("Frame {}", a.frame)
        } else {
            format!("Frame {}    {} total", a.frame, total)
        },
        -17,
        TEXT,
    );
    c.dropdown(
        [x + w - 266, 222, 107, 30],
        a.notation.label(),
        NotationMenu,
    );
    c.button([x + w - 150, 222, 62, 30], "−1 f", Step(-1), false);
    c.button([x + w - 80, 222, 62, 30], "+1 f", Step(1), false);
    for (i, color) in [LIME, LILAC].into_iter().enumerate() {
        let runs = &a.runs[i];
        overview(c, runs, left, track + 14 * i as i32, width, total, color);
        if let Some(log) = a.linked_log() {
            for drop in &a.meter.data.health[i].drops {
                if let Some(frame) = log.input_frame(&a.slots[a.selected].id, drop.index as usize)
                    && frame < total
                {
                    let at = (u64::from(frame) * (width - 1) as u64 / u64::from((total - 1).max(1)))
                        as i32;
                    c.fill([left + at, track - 2 + 14 * i as i32, 2, 7], 0xff9666);
                }
            }
        }
        let y = rows + if logged || notes { 35 } else { 42 } * i as i32;
        c.label(left, y, 28, if i == 0 { "P1" } else { "P2" }, -14, color);
        let idx = runs.partition_point(|r| r.1 <= a.frame);
        if let Some(&(from, to, mask)) = runs.get(idx).filter(|r| r.0 <= a.frame) {
            c.label(
                left + 34,
                y,
                width - 308,
                &a.notation.describe(mask),
                -16,
                TEXT,
            );
            c.label(
                left + width - 265,
                y,
                262,
                &format!("0x{mask:04X}    {from}–{}    {} f", to - 1, to - from),
                14,
                DIM,
            );
            let facing = a
                .log
                .as_ref()
                .and_then(|log| log.facing(&a.slots[a.selected].id, i, from));
            let text = hint(runs, from, a.reference.rows(i), facing);
            c.label(left + 34, y + 18, width - 34, &text, 13, color);
        } else {
            c.label(
                left + 34,
                y,
                width - 34,
                "No recorded input at this frame",
                14,
                DIM,
            );
        }
    }
    let cursor = (u64::from(a.frame) * (width - 1) as u64 / u64::from((total - 1).max(1))) as i32;
    c.fill([left + cursor, track - 1, 2, 28], TEXT);
    c.hits
        .push(([left, 255, width, if logged { 66 } else { 40 }], Seek));
    if a.linked_log().is_some() {
        landmarks::timeline(a, c, [left, 255, width, 40]);
    } else if notes {
        landmarks::input_notes(a, c, left, width, track + 28);
    }
    let runs = &a.runs[side];
    if runs.is_empty() {
        c.label(
            left,
            392,
            width,
            "Select the other seat to inspect its inputs.",
            15,
            DIM,
        );
        return;
    }
    let idx = runs.partition_point(|r| r.1 <= a.frame);
    if linked.is_none()
        && let Some(frames) = a.reference.motions(side, runs, |f| {
            a.log
                .as_ref()
                .and_then(|log| log.facing(&a.slots[a.selected].id, side, f))
        })
    {
        let hold = runs.get(idx).map_or(a.frame, |r| r.0.min(a.frame));
        let targets = neighbors(frames, hold);
        let labels = if motion_width >= 120 {
            ["‹ Previous motion", "Next motion ›"]
        } else if motion_width >= 90 {
            ["‹ Motion", "Motion ›"]
        } else {
            ["‹ Prev", "Next ›"]
        };
        for (i, label) in labels.into_iter().enumerate() {
            let b = [
                x + w - 274 - (2 - i as i32) * motion_width,
                222,
                motion_width - 4,
                30,
            ];
            if let Some(target) = targets[i] {
                c.quiet(b, label, Jump(target));
            } else {
                c.center(b, label, 14, DIM);
            }
        }
    }
    let n = if a.notation == Notation::Words { 3 } else { 5 };
    let start = idx.saturating_sub(n / 2).min(runs.len().saturating_sub(n));
    let step = (width + 6) / n as i32;
    let color = if side == 0 { LIME } else { LILAC };
    let top = if logged { 395 } else { 380 };
    for (j, &(from, to, mask)) in runs.iter().skip(start).take(n).enumerate() {
        let b = [left + j as i32 * step, top, step - 6, 429 - top];
        let active = start + j == idx;
        c.panel(
            b,
            if active || inside(b, c.hover) {
                0x293644
            } else {
                BG
            },
            if active { color } else { LINE },
        );
        c.center(
            [b[0] + 3, top, b[2] - 6, if logged { 18 } else { 25 }],
            &a.notation.describe(mask),
            -15,
            if active { color } else { TEXT },
        );
        c.center(
            [
                b[0] + 2,
                if logged { 411 } else { 405 },
                b[2] - 4,
                if logged { 18 } else { 22 },
            ],
            &format!("{from}    {} f", to - from),
            12,
            DIM,
        );
        c.hits.push((b, Jump(from)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_navigation_skips_the_current_hold_and_stops_at_edges() {
        assert_eq!(neighbors(&[], 3), [None, None]);
        let frames = [0, 7, 18];
        assert_eq!(neighbors(&frames, 0), [None, Some(7)]);
        assert_eq!(neighbors(&frames, 7), [Some(0), Some(18)]);
        assert_eq!(neighbors(&frames, 12), [Some(7), Some(18)]);
        assert_eq!(neighbors(&frames, 19), [Some(18), None]);
    }

    #[test]
    fn hint_distinguishes_ties_from_missing_reference_and_no_match() {
        let rows = [("236S", "First"), ("214S", "Second")].map(|(input, name)| Move {
            input: input.into(),
            name: name.into(),
            startup: String::new(),
            active: String::new(),
            recovery: String::new(),
            on_block: String::new(),
            damage: String::new(),
        });
        let runs = vec![(0, 2, 2), (2, 4, 3), (4, 10, 0x46)];
        assert!(hint(&runs, 4, None, None).contains("Dustloop"));
        assert!(hint(&runs, 2, Some(&rows), None).is_empty());
        let text = hint(&runs, 4, Some(&rows), None);
        for part in ["f 4", "2 candidates", "236S", "First", "214S", "Second"] {
            assert!(text.contains(part));
        }
    }

    #[test]
    fn maps_drag_endpoints_and_clamps_outside() {
        assert_eq!(index(-12, 551, 5999), 0);
        assert_eq!(index(275, 551, 5999), 3000);
        assert_eq!(index(550, 551, 5999), 5999);
        assert_eq!(index(925, 551, 5999), 5999);
        assert_eq!(index(0, 1, 0), 0);
        assert_eq!(index(1599, 1600, 2_359_260_000), 2_359_260_000);
    }
    #[test]
    fn observed_flags_are_different_from_replay_digits() {
        for (digit, flags) in [6, 2, 10, 4, 0, 8, 5, 1, 9].into_iter().enumerate() {
            assert_eq!(
                Notation::Numpad.observed(flags | 64),
                format!("{}S", digit + 1)
            );
        }
        assert_eq!(Notation::Arrows.observed(0x46), "↙ + S");
        assert_eq!(Notation::Words.observed(0x24), "Left + Kick");
        assert_eq!(Notation::Numpad.observed(0x43), "0x0043");
    }
    #[test]
    fn replay_digits_are_absolute_and_unknown_bits_survive() {
        assert_eq!(Notation::default().describe(0x46), "6S");
        assert_eq!(Notation::Arrows.describe(5), "N");
        assert_eq!(Notation::Arrows.describe(0x45), "N + S");
        assert_eq!(Notation::Arrows.describe(0x61), "↙ + K + S");
        assert_eq!(Notation::Words.describe(0x8004), "Left + Faultless Defense");
        assert_eq!(Notation::Numpad.describe(0x405), "5+Dash");
        assert_eq!(Notation::Arrows.describe(0x100a), "?10 + 0x1000");
    }
}
