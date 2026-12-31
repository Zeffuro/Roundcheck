use super::*;
use Action::*;
use filters::{Key, Status};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Library,
    Clips,
    Clip(automatic::ClipRef),
    Limit(automatic::Limit),
    Matchup,
    Result,
    State,
    Patch,
    Files,
    Score,
    Encoder,
    Subtitles,
}

fn choices(a: &App, menu: Action) -> Vec<(String, Action, bool)> {
    let mut items = Vec::new();
    let mut push = |label: &str, action, on| items.push((label.to_owned(), action, on));
    let f = &a.filters;
    match menu {
        Menu(Kind::Limit(limit)) => {
            for &n in limit.options() {
                push(
                    &limit.title(n),
                    Auto(automatic::Change::Limit(limit, n)),
                    a.auto.value(limit) == n,
                );
            }
        }
        Menu(Kind::Encoder) => {
            for (value, label, _) in settings::ENCODERS {
                push(label, Encoder(value), a.options.encoder == value);
            }
        }
        Menu(Kind::Subtitles) => {
            use settings::Overlay::*;
            for (value, title) in [
                (Off, "Off"),
                (Inputs, "Inputs"),
                (Stats, "Stats"),
                (Both, "Inputs and stats"),
            ] {
                push(title, Overlay(value), a.options.overlay == value);
            }
        }
        Menu(Kind::Library) => {
            if !a.preview && !a.playback.running() {
                push("Refresh\tF5", Refresh, false);
                if !a.filtered().is_empty() {
                    push("Check shown", CheckAll, false);
                    if let Some(slot) = a.slots.get(a.selected)
                        && a.filtered()
                            .iter()
                            .any(|&i| a.slots[i].version != slot.version)
                    {
                        push(
                            &format!("Check shown v{} only", slot.version),
                            CheckVersion,
                            false,
                        );
                    }
                }
                if a.batch.count() > 0 {
                    push("Clear checks", ClearChecks, false);
                }
                push("Open replay…", Open, false);
                push("Link replay folder…", Folder, false);
            }
            push("Reset filters", Filter(Key::Reset), false);
        }
        Menu(Kind::Matchup) => {
            push("All matchups", Filter(Key::Matchup(None)), f.pair.is_none());
            let mut pairs = std::collections::BTreeMap::new();
            for (i, s) in a.slots.iter().enumerate() {
                let mut key = s.chars.each_ref();
                key.sort();
                pairs.entry(key).or_insert(i);
            }
            for i in pairs.into_values() {
                let chars = &a.slots[i].chars;
                let active = f
                    .pair
                    .as_ref()
                    .is_some_and(|p| p == chars || p[0] == chars[1] && p[1] == chars[0]);
                push(&chars.join(" vs "), Filter(Key::Matchup(Some(i))), active);
            }
        }
        Menu(Kind::Result) => {
            push("All results", Filter(Key::Result(None)), f.result.is_none());
            for i in [1, 2, 3, 0] {
                push(
                    RESULTS[i],
                    Filter(Key::Result(Some(i))),
                    f.result == Some(i),
                );
            }
        }
        Menu(Kind::State) => {
            for (s, label) in Status::choices() {
                push(label, Filter(Key::Status(s)), f.status == s);
            }
        }
        Menu(Kind::Patch) => {
            push(
                "All patches",
                Filter(Key::Version(None)),
                f.version.is_none(),
            );
            let versions = a
                .slots
                .iter()
                .map(|s| s.version)
                .collect::<std::collections::BTreeSet<_>>();
            for v in versions.into_iter().rev() {
                push(
                    &format!("v{v}"),
                    Filter(Key::Version(Some(v))),
                    f.version == Some(v),
                );
            }
        }
        Menu(Kind::Score) => {
            if let Some(slot) = a.slots.get(a.selected) {
                let value = if slot.review.hide_result {
                    4
                } else {
                    slot.review.result
                };
                for (i, label) in ["Auto", "Win", "Loss", "Draw", "Unset"].iter().enumerate() {
                    push(label, SetResult(i), value == i);
                }
            }
        }
        NotationMenu => {
            use timeline::Notation::*;
            for n in [Numpad, Arrows, Words] {
                push(n.label(), SetNotation(n), n == a.notation);
            }
        }
        Menu(Kind::Clips) => {
            if let Some(slot) = a.slots.get(a.selected) {
                for (key, label) in a.auto.candidates(slot) {
                    push(&label, Menu(Kind::Clip(key)), false);
                }
            }
        }
        Menu(Kind::Clip(key)) => {
            push(
                "Preview in video player",
                Auto(automatic::Change::Preview(key)),
                false,
            );
            if let Some(slot) = a.slots.get(a.selected) {
                push(
                    &format!(
                        "Link to {}    {}",
                        slot.name.trim_end_matches(".sav"),
                        slot.chars.join(" vs ")
                    ),
                    Auto(automatic::Change::Link(key)),
                    false,
                );
            }
        }
        Menu(Kind::Files) => {
            if a.linked_log().is_some() {
                push("Export unmapped moves", Evidence, false);
            }
            if a.tab == Section::FrameLog && a.log.is_some() {
                push("Export frame log JSON", Export, false);
            }
            if !a.slots.is_empty() {
                if a.tab == Section::Replays {
                    push("Export replay JSON", Export, false);
                }
                if a.tab != Section::FrameLog || a.linked_log().is_some() {
                    push("Export slices", Slices, false);
                    push("Export full data", FullData, false);
                }
            }
            if let Some(slot) = a.slots.get(a.selected) {
                if let Some(label) = a.auto.label(&slot.id) {
                    push(label, Auto(automatic::Change::Open), false);
                    push("Unlink live clip", Auto(automatic::Change::Unlink), false);
                } else if a.auto.has_unlinked() {
                    push("Link live clip…", Menu(Kind::Clips), false);
                }
                if let Some(keep) = a.auto.keep(&slot.id) {
                    push(
                        "Protect automatic files",
                        Auto(automatic::Change::Keep),
                        keep,
                    );
                }
            }
            push("Open CSV or JSONL…", Log, false);
            if a.playback.latest.is_some() {
                push("Open latest check", Latest, false);
            }
            if a.recording_csv.is_some() && a.linked_log().is_some() {
                push("Open recording folder", RecordingFolder, false);
            }
            if a.log.is_some() {
                push("Close log", CloseLog, false);
            }
        }
        _ => {}
    }
    items
}

pub(super) fn pick(a: &App, hwnd: HWND, action: Action, [x, y, _, h]: Box2) -> Option<Action> {
    let items = choices(a, action);
    let d = dpi(hwnd);
    let mut point = POINT {
        x: px(x, d),
        y: px(y + h, d),
    };
    unsafe {
        if ClientToScreen(hwnd, &mut point) == 0 {
            return None;
        }
        let popup = CreatePopupMenu();
        if popup.is_null() {
            return None;
        }
        for (i, (label, _, checked)) in items.iter().enumerate() {
            let wide: Vec<_> = label.replace('&', "&&").encode_utf16().chain([0]).collect();
            AppendMenuW(
                popup,
                MF_STRING | if *checked { MF_CHECKED } else { 0 },
                i + 1,
                wide.as_ptr(),
            );
        }
        let choice = TrackPopupMenu(
            popup,
            TPM_RETURNCMD | TPM_NONOTIFY,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(popup);
        let next = items
            .get((choice as usize).checked_sub(1)?)
            .map(|row| row.1)?;
        if matches!(next, Menu(Kind::Clips | Kind::Clip(_))) {
            pick(a, hwnd, next, [x, y, 0, h])
        } else {
            Some(next)
        }
    }
}

pub(super) fn tip(c: &mut Canvas) {
    let Some(&(b, action)) = c.hits.iter().rev().find(|(b, _)| inside(*b, c.hover)) else {
        return;
    };
    let text = match action {
        Menu(Kind::Encoder) => "Auto tries your graphics hardware first, then CPU H.264.",
        Menu(Kind::Subtitles) => "Switchable subtitles keep the video image clear.",
        Menu(Kind::State) => "Live clips count as video. They do not create a frame log.",
        Menu(Kind::Limit(_)) => "Oldest automatic files first. Protected matches stay.",
        ToggleMask => "Covers names and health bars in the top 22% of the video.",
        ToggleDirect => "Start a separate offline Strive session. Close Strive first.",
        ToggleAudio => "Capture Strive audio only. Your microphone stays out.",
        Menu(Kind::Library) => "Refresh, select matches, open a replay or link a folder.",
        Menu(Kind::Files) => "Export data, open a frame log or find the recording.",
        Menu(Kind::Score) => "Auto uses a verified score. Unset hides the result.",
        Menu(Kind::Patch) => "Filter by the battle version stored in each replay.",
        Check(_) => "Space toggles the selected replay. Shift-click selects a range.",
        _ => return,
    };
    let x = b[0].min(c.w - 435);
    let y = if b[1] > 114 {
        b[1] - 38
    } else {
        b[1] + b[3] + 5
    };
    c.panel([x, y, 420, 32], 0x293644, DIM);
    c.center([x + 5, y, 410, 32], text, 13, TEXT);
}
