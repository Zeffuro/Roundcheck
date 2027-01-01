use super::*;
use Action::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Replays,
    Feedback,
    Settings,
    Usage,
    FrameLog,
    Patterns,
    History,
    Moves,
}

const TABS: [(Section, &str); 8] = [
    (Section::Replays, "Replays"),
    (Section::Feedback, "Feedback"),
    (Section::Usage, "Usage"),
    (Section::FrameLog, "Frame log"),
    (Section::Patterns, "Patterns"),
    (Section::Moves, "Dustloop"),
    (Section::History, "History"),
    (Section::Settings, "Settings"),
];

pub(super) fn cycle(section: Section, back: bool) -> Action {
    let i = TABS.iter().position(|t| t.0 == section).unwrap_or_default();
    Tab(TABS[(i + if back { TABS.len() - 1 } else { 1 }) % TABS.len()].0)
}

impl App {
    pub(super) fn scroll(&mut self, delta: i32, library: bool) {
        let filtered = if library { self.filtered().len() } else { 0 };
        let (at, n, visible) = match self.tab {
            Section::Feedback | Section::Settings => return,
            Section::Replays if library => (&mut self.first, filtered, self.visible),
            Section::Replays => (
                &mut self.notes_at,
                self.slots
                    .get(self.selected)
                    .map_or(0, |s| s.review.notes.len()),
                1,
            ),
            Section::FrameLog => (
                &mut self.sample,
                self.log.as_ref().map_or(0, |l| l.samples.len()),
                1,
            ),
            Section::Moves => return self.reference.scroll(delta),
            Section::Patterns => return self.patterns.scroll(delta),
            Section::Usage => {
                for page in &mut self.reference.pages {
                    page.scroll(delta);
                }
                return;
            }
            Section::History => (&mut self.history_at, self.history.len(), 1),
        };
        *at = at
            .saturating_add_signed(delta as isize)
            .min(n.saturating_sub(visible))
    }
}

pub fn paint(a: &mut App, c: &mut Canvas) {
    c.fill([0, 0, c.w, 64], PANEL);
    for (i, h) in [12, 26, 19].into_iter().enumerate() {
        c.fill([24 + i as i32 * 7, 45 - h, 5, h], LIME)
    }
    c.label(55, 15, 155, "Roundcheck", -22, TEXT);
    let gap = ((c.w - 361) / TABS.len() as i32).min(135);
    for (i, (section, title)) in TABS.into_iter().enumerate() {
        let b = [183 + i as i32 * gap, 0, gap, 63];
        let active = section == a.tab;
        c.center(
            b,
            title,
            if gap < 85 {
                -12
            } else if gap < 120 {
                -14
            } else {
                -16
            },
            if active || inside(b, c.hover) {
                TEXT
            } else {
                DIM
            },
        );
        if active {
            c.fill([b[0] + 14, 61, gap - 28, 3], LIME)
        }
        c.hits.push((b, Tab(section)))
    }
    if a.preview {
        c.label(c.w - 165, 18, 150, "●   PREVIEW", -14, LIME);
    } else if a.playback.stopping() {
        c.center([c.w - 170, 13, 146, 38], "Stopping…", -14, DIM);
    } else if !a.playback.running() && (a.auto.capturing() || a.auto.pending()) {
        let label = if a.auto.recording() {
            "Stop recording"
        } else if a.auto.capturing() {
            "Stop live watch"
        } else {
            "Cancel queue"
        };
        c.button([c.w - 170, 13, 146, 38], label, Stop, false);
    } else if a.tab == Section::Replays || a.playback.running() {
        let batch_title;
        let title = if a.playback.running() {
            "Stop player"
        } else if a.batch.count() > 0 {
            let verb = if a.options.mode == settings::Mode::Record {
                "Record"
            } else {
                "Analyze"
            };
            let count = a.batch.count();
            let noun = if count == 1 { "save" } else { "saves" };
            batch_title = format!("{verb} {count} {noun}");
            &batch_title
        } else if a.playback.available(a.slots.get(a.selected)) {
            match (a.options.mode, a.options.direct) {
                (settings::Mode::Normal, false) => "Play in Strive",
                (settings::Mode::Normal, true) => "Play via DLL",
                (settings::Mode::Record, false) => "Play and record",
                (settings::Mode::Record, true) => "Record via DLL",
                (settings::Mode::Fast, _) => "Reuse log",
            }
        } else if a.options.direct {
            "Direct DLL"
        } else {
            "Launch Strive"
        };
        c.button(
            [c.w - 170, 13, 146, 38],
            title,
            if a.playback.running() { Stop } else { Launch },
            false,
        )
    }
    match a.tab {
        Section::Feedback => feedback::paint(a, c),
        Section::Settings => settings_view::paint(a, c),
        Section::Replays => replays(a, c),
        Section::Usage => usage::paint(a, c),
        Section::FrameLog => inspector::paint(a, c),
        Section::Moves => reference::paint(a, c),
        Section::Patterns => patterns::paint(a, c),
        Section::History => history(a, c),
    }
    if a.show_tip {
        menu::tip(c);
    }
    let y = c.h - 36;
    c.fill([0, y, c.w, 1], LINE);
    if a.playback.running() {
        let x = if a.playback.recording() {
            c.label(22, y + 7, 115, "●  Recording", -14, LIME);
            138
        } else {
            22
        };
        c.label(x, y + 7, c.w - x - 20, &a.status, 13, LIME);
    } else {
        let queue;
        let status = if a.batch.count() > 0
            && a.tab == Section::Replays
            && a.status.starts_with("Queue    ")
        {
            queue = a.queue_status();
            &queue
        } else {
            &a.status
        };
        c.label(22, y + 7, c.w - 238, status, 13, DIM);
        c.label(c.w - 222, y + 7, 217, "Art  © ARC SYSTEM WORKS", 12, DIM);
    }
}

pub fn editor(a: &App, hwnd: HWND) {
    unsafe {
        let docked = a.tab == Section::FrameLog && a.cursor_frame().is_some();
        if (!docked && a.tab != Section::Replays) || a.slots.is_empty() {
            ShowWindow(a.editor, SW_HIDE);
            return;
        }
        let d = dpi(hwnd);
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        SetWindowPos(
            a.editor,
            null_mut(),
            if docked {
                r.right - px(327, d)
            } else {
                px(356, d)
            },
            if docked {
                r.bottom - px(78, d)
            } else {
                px(507, d)
            },
            if docked {
                px(186, d)
            } else {
                (r.right - px(518, d)).max(1)
            },
            px(24, d),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

fn replays(a: &mut App, c: &mut Canvas) {
    let rows = a.filtered();
    let n = rows.len();
    c.fill([0, 64, 304, c.h - 100], 0x111822);
    filters::bar(a, c, n);
    let pitch = 58;
    let top = 146;
    let footer = 38;
    a.visible = ((c.h - top - footer) / pitch).max(1) as usize;
    a.first = a.first.min(n.saturating_sub(a.visible));
    for (row, &j) in rows.iter().skip(a.first).take(a.visible).enumerate() {
        let s = &a.slots[j];
        let y = top + row as i32 * pitch;
        let b = [14, y, 275, pitch - 5];
        let active = j == a.selected;
        c.panel(
            b,
            if active { ACTIVE } else { PANEL },
            if active {
                0x54775a
            } else if inside(b, c.hover) {
                DIM
            } else {
                LINE
            },
        );
        let opponent = 1 - s.review.side;
        a.portraits.draw(
            c,
            &s.chars[opponent],
            21,
            y + 7,
            39,
            if opponent == 1 { LILAC } else { LIME },
        );
        let fact = a.facts.get(&s.id);
        let live = a.auto.has_clip(&s.id);
        let badge = filters::badge(s, fact, false);
        let checks = !a.preview && s.path.is_some() && (inside(b, c.hover) || a.batch.count() > 0);
        let right = if checks { 254 } else { 282 };
        c.label(
            69,
            y + 3,
            right - 69 - if badge.is_empty() { 0 } else { 48 },
            &format!("vs {}", s.chars[opponent]),
            -15,
            if active { LIME } else { TEXT },
        );
        if !badge.is_empty() {
            c.center(
                [right - 48, y + 4, 48, 21],
                &badge,
                -13,
                if badge.starts_with('W') { LIME } else { LILAC },
            );
        }
        let date = files::short_date(s.date);
        let name = s.name.trim_end_matches(".sav");
        c.label(
            69,
            y + 25,
            right - 69 - if fact.is_some() || live { 36 } else { 0 },
            &format!("{name}    {date}"),
            13,
            DIM,
        );
        if fact.is_some() || live {
            c.center(
                [right - 35, y + 26, 35, 20],
                if live {
                    "Live"
                } else if fact.is_some_and(|f| f.video) {
                    "Vid"
                } else {
                    "Log"
                },
                -12,
                LILAC,
            );
        }
        c.hits.push((b, Select(j)));
        if checks {
            let checked = a.batch.checked(s);
            let area = [254, y + 5, 33, 42];
            let rect = [260, y + 16, 20, 20];
            c.panel(
                rect,
                if checked { LIME } else { BG },
                if checked || inside(area, c.hover) {
                    LIME
                } else {
                    DIM
                },
            );
            if checked {
                c.center(rect, "✓", -15, BG);
            }
            if !a.playback.running() {
                c.hits.push((area, Check(j)));
            }
        }
    }
    if n == 0 && !a.slots.is_empty() {
        c.label(22, 212, 260, "No matches for these filters", -16, TEXT);
        c.label(22, 243, 260, "Your current replay stays open.", 14, DIM);
        c.button(
            [22, 285, 150, 34],
            "Reset filters",
            Filter(filters::Key::Reset),
            false,
        );
    }
    if n > a.visible {
        let h = a.visible as i32 * pitch;
        c.fill(
            [
                296,
                top + h * a.first as i32 / n as i32,
                3,
                (h * a.visible as i32 / n as i32).max(6),
            ],
            DIM,
        )
    }
    let x = 330;
    let w = c.w - x - 26;
    let Some(s) = a.slots.get(a.selected) else {
        c.label(x, 132, w, "Your replay library", -32, TEXT);
        c.label(
            x,
            187,
            w,
            "Open a REP###.sav or select a replay to link its whole folder.",
            17,
            DIM,
        );
        c.label(
            x,
            222,
            w,
            "Try Preview to explore the timeline without opening your saves.",
            16,
            DIM,
        );
        c.button([x, 285, 150, 42], "Open replay", Open, true);
        c.button([x + 162, 285, 140, 42], "Try preview", Preview, false);
        return;
    };
    c.label(
        x,
        81,
        w - 400,
        &format!("{}    v{}", s.name.trim_end_matches(".sav"), s.version),
        -14,
        DIM,
    );
    c.button(
        [c.w - 426, 75, 137, 34],
        "Get feedback",
        Tab(Section::Feedback),
        true,
    );
    c.dropdown(
        [c.w - 279, 75, 116, 34],
        &filters::badge(s, a.facts.get(&s.id), true),
        Menu(menu::Kind::Score),
    );
    c.dropdown(
        [c.w - 155, 75, 129, 34],
        "Export & files",
        Menu(menu::Kind::Files),
    );
    let half = (w - 14) / 2;
    for (i, color) in [LIME, LILAC].into_iter().enumerate() {
        let left = x + i as i32 * (half + 14);
        let b = [left, 124, half, 80];
        let mine = s.review.side == i;
        c.panel(
            b,
            if mine {
                if i == 0 { ACTIVE } else { 0x2d2842 }
            } else {
                PANEL
            },
            if mine || inside(b, c.hover) {
                color
            } else {
                LINE
            },
        );
        a.portraits.draw(c, &s.chars[i], left + 7, 130, 68, color);
        c.label(
            left + 87,
            133,
            half - 95,
            &format!(
                "P{}    {}",
                i + 1,
                if !mine {
                    "OPPONENT"
                } else if s.detected_side == Some(i) && !s.review.manual_side {
                    "YOUR SIDE (AUTO)"
                } else {
                    "YOUR SIDE"
                }
            ),
            -13,
            color,
        );
        c.label(left + 87, 155, half - 95, &s.chars[i], -24, TEXT);
        c.hits.push((b, Side(i)))
    }
    timeline::paint(a, c, x, w, s.review.side);
    c.label(
        x,
        446,
        w - 320,
        &format!("Match notes    {}", s.review.notes.len()),
        -18,
        TEXT,
    );
    c.panel([x, 483, w, (c.h - 532).max(88)], PANEL, LINE);
    c.panel([x + 13, 497, w - 148, 42], BG, LINE);
    c.button([x + w - 124, 497, 110, 42], "Add note", Add, false);
    if s.review.notes.is_empty() {
        c.label(
            x + 19,
            544,
            w - 38,
            if a.linked_log().is_some() {
                "Drag to inspect inputs. Select a marker to review an exchange."
            } else {
                "Drag to a frame to add a note. Choose Get feedback for a review."
            },
            14,
            DIM,
        );
    }
    for (j, (i, (frame, note))) in s
        .review
        .notes
        .iter()
        .enumerate()
        .rev()
        .skip(a.notes_at)
        .enumerate()
    {
        let y = 541 + j as i32 * 33;
        if y + 31 > c.h - 47 {
            break;
        }
        c.label(x + 19, y, 95, &format!("f {frame}"), -14, LIME);
        c.label(x + 120, y, w - 144, note, 15, TEXT);
        c.hits.push(([x + 12, y, w - 24, 31], Note(i)))
    }
}

pub(super) fn dock(a: &App, c: &mut Canvas) {
    let Some(frame) = a.cursor_frame() else {
        return;
    };
    let slot = &a.slots[a.selected];
    let top = c.h - 118;
    let width = c.w - 386;
    let start = frame
        .saturating_sub(2)
        .min(a.last_frame().saturating_sub(4));
    let step = width / 5;
    for i in 0..5 {
        let f = start + i;
        if f > a.last_frame() {
            break;
        }
        let x = 30 + i as i32 * step;
        let b = [x, top, step - 5, 72];
        let active = f == frame;
        c.panel(
            b,
            if active || inside(b, c.hover) {
                0x243446
            } else {
                PANEL
            },
            if active { LIME } else { LINE },
        );
        c.center(
            [x, top + 2, b[2], 21],
            &format!("f {f}"),
            -13,
            if active { TEXT } else { DIM },
        );
        for (seat, color) in [LIME, LILAC].into_iter().enumerate() {
            let runs = &a.runs[seat];
            if let Some(run) = runs
                .get(runs.partition_point(|r| r.1 <= f))
                .filter(|r| r.0 <= f)
            {
                c.center(
                    [x + 3, top + 23 + seat as i32 * 21, b[2] - 6, 22],
                    &a.notation.describe(run.2),
                    -14,
                    color,
                );
            }
        }
        if let Some(j) = a
            .linked_log()
            .and_then(|l| l.clock_sample(&slot.id, f, a.sample))
        {
            c.hits.push((b, LogJump(j as u32)));
        }
    }
    let left = c.w - 337;
    let notes = &slot.review.notes;
    let title = notes.iter().rev().find(|r| r.0 == frame).map_or_else(
        || format!("Match notes   {}", notes.len()),
        |r| format!("Note   {}", r.1),
    );
    c.label(left, top, 307, &title, -15, TEXT);
    c.panel([left, top + 32, 205, 40], BG, LINE);
    c.button([left + 213, top + 32, 94, 40], "Add note", Add, false);
}

fn history(a: &App, c: &mut Canvas) {
    c.label(
        32,
        90,
        c.w - 440,
        &format!("Match history    {}", a.history.len()),
        -27,
        TEXT,
    );
    c.button([c.w - 206, 88, 174, 42], "Import history", History, true);
    if a.history.is_empty() {
        c.label(
            32,
            158,
            c.w - 64,
            "Open a Puddle Farm player history, ggst-api-rs JSON or MessagePack catalogue.",
            18,
            DIM,
        );
        return;
    }
    c.button([c.w - 356, 88, 136, 42], "Export JSON", Export, false);
    for (j, row) in a.history.iter().skip(a.history_at).enumerate() {
        let y = 160 + 44 * j as i32;
        if y + 44 > c.h - 45 {
            break;
        }
        if j % 2 == 0 {
            c.fill([32, y, c.w - 64, 44], PANEL)
        }
        for (i, (x, width)) in [
            (47, 232),
            (290, c.w - 575),
            (c.w - 280, 119),
            (c.w - 145, 103),
        ]
        .into_iter()
        .enumerate()
        {
            c.label(
                x,
                y + 10,
                width,
                &row[i],
                16,
                if i == 3 { LIME } else { TEXT },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_navigation_reaches_usage_and_wraps_in_both_directions() {
        assert!(cycle(Section::Replays, false) == Tab(Section::Feedback));
        assert!(cycle(Section::Feedback, false) == Tab(Section::Usage));
        assert!(cycle(Section::Usage, true) == Tab(Section::Feedback));
        assert!(cycle(Section::Usage, false) == Tab(Section::FrameLog));
        assert!(cycle(Section::Replays, true) == Tab(Section::Settings));
        assert!(cycle(Section::Settings, false) == Tab(Section::Replays));
    }
}
