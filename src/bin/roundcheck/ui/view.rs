mod library;
use super::*;
use Action::*;
use library::replays;

pub(super) const SIDEBAR: i32 = 384;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Practice,
    Replays,
    Feedback,
    Settings,
    Usage,
    FrameLog,
    Patterns,
    History,
    Moves,
}

const TABS: [(Section, &str); 5] = [
    (Section::Replays, "Library"),
    (Section::FrameLog, "Review"),
    (Section::Patterns, "Trends"),
    (Section::Practice, "Practice"),
    (Section::Settings, "Settings"),
];
pub(super) fn parent(s: Section) -> Section {
    match s {
        Section::History => Section::Replays,
        Section::Moves | Section::Usage | Section::Feedback => Section::FrameLog,
        _ => s,
    }
}

pub(super) fn cycle(section: Section, back: bool) -> Action {
    let i = TABS
        .iter()
        .position(|t| t.0 == parent(section))
        .unwrap_or_default();
    Tab(TABS[(i + if back { TABS.len() - 1 } else { 1 }) % TABS.len()].0)
}

impl App {
    pub(super) fn scroll(&mut self, delta: i32, library: bool) {
        let filtered = if library { self.filtered().len() } else { 0 };
        let (at, n, visible) = match self.tab {
            Section::Feedback | Section::Settings => return,
            Section::Practice => return self.practice.scroll(delta),
            Section::FrameLog if self.log.is_none() => {
                self.frame = self
                    .frame
                    .saturating_add_signed(delta)
                    .min(self.last_frame());
                return;
            }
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
    CONTRAST.set(a.setup.contrast);
    c.fill([0, 0, c.w, 64], PANEL);
    for (i, h) in [12, 26, 19].into_iter().enumerate() {
        c.fill([24 + i as i32 * 7, 45 - h, 5, h], LIME)
    }
    c.label(55, 15, 155, "Roundcheck", -22, TEXT);
    let gap = ((c.w - 361) / TABS.len() as i32).min(135);
    for (i, (section, title)) in TABS.into_iter().enumerate() {
        let b = [183 + i as i32 * gap, 0, gap, 63];
        let active = section == parent(a.tab);
        let title = if section == Section::Settings && a.setup.available() {
            "Update ready"
        } else {
            title
        };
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
        c.commands.push((title.into(), Tab(section), active));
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
            "Pause queue"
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
    } else if parent(a.tab) != a.tab || a.tab == Section::FrameLog {
        c.button(
            [c.w - 170, 14, 146, 36],
            "‹  Back    Esc",
            Review(review::Change::Back),
            false,
        )
    } else {
        c.button(
            [c.w - 170, 14, 146, 36],
            "Jump    Ctrl K",
            Search(search::Mode::Jump),
            false,
        )
    }
    match a.tab {
        Section::Practice => practice::paint(a, c),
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
        let recap = a.tab == Section::Replays && !a.slots.is_empty();
        let room = if recap { 176 } else { 0 };
        c.label(22, y + 7, c.w - 238 - room, status, 14, DIM);
        if recap {
            let recent = a.watcher.new_session;
            c.segment(
                [c.w - 405, y + 2, 166, 32],
                if recent {
                    "New session summary"
                } else {
                    "Session summary"
                },
                Pattern(patterns::Change::LatestSession),
                recent,
            );
        }
        c.label(c.w - 222, y + 7, 166, "Art © ARC SYSTEM WORKS", 12, DIM);
        c.button(
            [c.w - 55, y + 4, 48, 27],
            "F1 ?",
            Search(search::Mode::Help),
            false,
        );
    }
    if let Some((b, _)) = a.focus.as_ref().filter(|hit| c.hits.contains(hit)) {
        let [x, y, w, h] = *b;
        for edge in [
            [x, y, w, 2],
            [x, y + h - 2, w, 2],
            [x, y, 2, h],
            [x + w - 2, y, 2, h],
        ] {
            c.fill(edge, WARNING)
        }
    }
    a.commands = std::mem::take(&mut c.commands);
    search::paint(a, c);
}

pub fn editor(a: &App, hwnd: HWND) {
    unsafe {
        let docked = a.tab == Section::FrameLog && a.review_frame().is_some();
        if a.search.active() || (!docked && a.tab != Section::Replays) || a.slots.is_empty() {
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
                px(SIDEBAR + 52, d)
            },
            if docked {
                r.bottom - px(78, d)
            } else {
                px(507, d)
            },
            if docked {
                px(186, d)
            } else {
                (r.right - px(SIDEBAR + 214, d)).max(1)
            },
            px(24, d),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub(super) fn dock(a: &App, c: &mut Canvas) {
    let Some(frame) = a.review_frame() else {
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
            &format!("Input {f}"),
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
        } else if a.log.is_none() {
            c.hits.push((b, Jump(f)));
        }
    }
    let left = c.w - 337;
    let notes = &slot.review.notes;
    let title = if let Some(at) = a.note_frame {
        format!("Draft    Input {at}")
    } else {
        notes.iter().rev().find(|r| r.0 == frame).map_or_else(
            || format!("Match notes   {}", notes.len()),
            |r| format!("Note   {}", r.1),
        )
    };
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
            "Import a Puddle Farm history, ggst-api-rs JSON or MessagePack catalogue.",
            16,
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
        assert!(cycle(Section::Replays, false) == Tab(Section::FrameLog));
        assert!(cycle(Section::Usage, true) == Tab(Section::Replays));
        assert!(cycle(Section::Feedback, false) == Tab(Section::Patterns));
        assert!(cycle(Section::Patterns, false) == Tab(Section::Practice));
        assert!(cycle(Section::Replays, true) == Tab(Section::Settings));
        assert!(cycle(Section::Settings, false) == Tab(Section::Replays));
    }
}
