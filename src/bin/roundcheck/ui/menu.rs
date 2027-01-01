use super::*;
use Action::*;
use filters::{Key, Status};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Library,
    Share,
    ExportClip,
    Commands,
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
            for (value, title, _) in settings::SUBTITLES {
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
                    .is_some_and(|p| filters::same_matchup(p, chars));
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
                if slot.review.manual_side {
                    let label = match slot.detected_side {
                        Some(0) => "Use detected side (P1)",
                        Some(1) => "Use detected side (P2)",
                        _ => "Clear my side",
                    };
                    push(label, AutoSide, false);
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
        Menu(Kind::Commands) => return a.commands.clone(),
        Menu(Kind::Share) => {
            push("Copy coach summary", CopyFeedback(false), false);
            if a.slots
                .get(a.selected)
                .is_some_and(|s| !s.review.notes.is_empty())
            {
                push("Copy summary with notes", CopyFeedback(true), false);
                if a.linked_log().is_some() {
                    push("Moment JSON with matching notes", SliceNotes, false);
                }
            }
            if a.linked_log().is_some() {
                push("Moment JSON", Slices, false);
            }
            push("Full match JSON", FullData, false);
        }
        Menu(Kind::ExportClip) => {
            use clip::Change::{Burned, Compact, CompactPlain, Save, Subtitles};
            for (size, compact, plain, track) in [
                ("Original size", false, Save, Subtitles),
                ("Up to 720p", true, CompactPlain, Compact),
            ] {
                push(&format!("{size}, no subtitles"), Clip(plain), false);
                push(&format!("{size}, switchable subtitles"), Clip(track), false);
                push(
                    &format!("{size}, burned-in subtitles"),
                    Clip(Burned { compact }),
                    false,
                );
            }
        }
        Menu(Kind::Files) => {
            if a.recording_csv.is_some() && a.linked_log().is_some() {
                push("Open MP4 with sound", Clip(clip::Change::Open), false);
                if a.tab == Section::FrameLog {
                    push("Clip 8s around cursor…", Menu(Kind::ExportClip), false);
                }
            }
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
                if a.tab != Section::FrameLog || a.linked_log().is_some() || a.log.is_none() {
                    push("Share for coaching…", Menu(Kind::Share), false);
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
            push("Open exports folder", ExportFolder, false);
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
        if matches!(next, Menu(_) | NotationMenu) {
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
    let Some(text) = help(action) else {
        return;
    };
    let width = (c.w - 20).min(510);
    let x = b[0].min(c.w - width - 10);
    let y = if b[1] > 114 {
        b[1] - 40
    } else {
        b[1] + b[3] + 5
    };
    c.fill([x, y, width, 34], RAISED);
    c.fill([x, y, 2, 34], INFO);
    c.center([x + 6, y, width - 12, 34], text, 14, TEXT);
}

pub(super) fn help(action: Action) -> Option<&'static str> {
    Some(match action {
        Setup(setup::Change::Recommended) => {
            "Sets 1080p, 60 fps, High and Auto. Recording stays optional."
        }
        Setup(setup::Change::Finish) => "Return to your matches. Quick start stays in Settings.",
        Setup(setup::Change::Check) => "Check GitHub for a newer stable Windows version.",
        SettingsPage(3) => "Check Steam support, video tools, disk space and updates.",
        SettingsPage(4) => "Link your replay folder and choose a video preset.",
        Pattern(patterns::Change::LatestSession) => {
            "Review the most recent session and save examples for practice."
        }
        History => "Import match results. History contains no inputs or frame data.",
        LoadMatchup => "Fetch both move lists from Dustloop by character name.",
        Side(_) => "Set your side for this replay. Trends uses this choice.",
        Review(review::Change::Reference(_)) => {
            "Check Dustloop frame data without leaving this moment."
        }
        Folder => "Select a numbered REP save to watch its whole folder.",
        TogglePlay => "Play or pause at the current frame. Space also works.",
        Speed => "Switch between normal playback and half speed.",
        Auto(automatic::Change::Advanced) => {
            "Set storage limits for automatic recordings and replay copies."
        }
        Auto(automatic::Change::Skip) => "Remove one pending job. Its files stay in place.",
        Auto(automatic::Change::Keep) => "Protect this match from automatic cleanup.",
        Auto(automatic::Change::Mode(automatic::Mode::After)) => {
            "After closing Strive, replay new matches to record frame logs."
        }
        Auto(automatic::Change::Mode(automatic::Mode::Live)) => {
            "Record the Strive window during matches. Menu frames may appear."
        }
        Menu(Kind::Encoder) => settings_view::ENCODER_HINT,
        Review(review::Change::Expand(_)) => "Show or hide the games in this set.",
        Review(review::Change::Exchange(_)) => "Jump to this sample and zoom in on the exchange.",
        CopyFeedback(false) => "Copies a summary without names, profiles or notes.",
        CopyFeedback(true) => "Includes your notes. Check them before sharing.",
        PreviewAudio => "Play the recording's audio. New previews start muted.",
        Action::Quality(_) => "High at 60 fps is recommended for frame review.",
        Clip(clip::Change::Save) => "Three seconds before and five after. Names may be visible.",
        Review(review::Change::Flags) => {
            "Inspect movement and cancel flags. Meter, contact and move-specific rules still apply."
        }
        Review(review::Change::Markers) => "Cycle timeline pins between P1, P2 and both players.",
        Review(review::Change::Variants) => {
            "Review facing-relative inputs and routes. ? means the variant remains unresolved."
        }
        Review(review::Change::Group) => "Group nearby games with the same known rival and patch.",
        Review(review::Change::Pin) => "Pin to compare in Trends. Recording checks stay separate.",
        Review(review::Change::Offset(_)) => {
            "Shift the preview and clips. Replay inputs stay unchanged."
        }
        Review(review::Change::Loop) => "Set start and end at two different video positions.",
        Review(review::Change::Pane(review::Pane::Guard)) => {
            "Compare normal attack timing after a block. Data also shows the listed advantage."
        }
        Review(review::Change::Pane(review::Pane::Frame)) => {
            "Reference timings may differ from this replay patch."
        }
        Practice(practice::Change::Save) => {
            "Save a local drill pointing to this exact captured exchange."
        }
        Menu(Kind::Subtitles) => "Switchable subtitles keep the video image clear.",
        Menu(Kind::State) => "Live clips count as video. They do not create a frame log.",
        Menu(Kind::Limit(_)) => "Oldest automatic files first. Protected matches stay.",
        ToggleMask => "Covers names and health bars in the top 22% of the video.",
        ToggleDirect => {
            "Close Strive first. Offline playback can briefly show the window and update system saves."
        }
        ToggleAudio => "Capture Strive audio only. Your microphone stays out.",
        Menu(Kind::Library) => "Refresh, select matches, open a replay or link a folder.",
        Menu(Kind::Files) => "Export data, open a frame log or find the recording.",
        Menu(Kind::Score) => "Auto uses a verified score. Unset hides the result.",
        Menu(Kind::Patch) => "Filter by the battle version stored in each replay.",
        Check(_) => "Space toggles the selected replay. Shift-click selects a range.",
        _ => return None,
    })
}
