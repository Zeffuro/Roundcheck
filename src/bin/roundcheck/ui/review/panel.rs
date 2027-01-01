use super::*;
use Action::{Review as Act, Tab};
use usage::{Rows, Source};

pub(in crate::ui) fn paint(a: &mut App, c: &mut Canvas) {
    let x = c.w - 342;
    c.fill([x - 11, 114, 1, c.h - 239], LINE);
    let mut left = x;
    for (pane, title, width) in [
        (Pane::Summary, "Summary", 76),
        (Pane::Activity, "Activity", 65),
        (Pane::Guard, "Guard", 55),
        (Pane::Frame, "Frame", 58),
        (Pane::Notes, "Notes", 54),
    ] {
        c.segment(
            [left, 114, width, 30],
            title,
            Act(Change::Pane(pane)),
            a.review.pane == pane,
        );
        left += width + 3;
    }
    let bottom = c.h - 131;
    if let Some(target) = a.review.pinned {
        if target.paint(a, c, x, bottom) {
            return;
        }
        a.review.pinned = None;
    }
    match a.review.pane {
        Pane::Activity => activity(a, c, x, bottom),
        Pane::Summary => summary(a, c, x, bottom),
        Pane::Guard => guard::paint(a, c, x, bottom),
        Pane::Frame => frame(a, c, x, bottom),
        Pane::Notes => notes(a, c, x, bottom),
    }
}
fn summary(a: &App, c: &mut Canvas, x: i32, bottom: i32) {
    let Some(log) = a.linked_log() else {
        c.label(
            x,
            165,
            320,
            if a.log.is_some() {
                "External observations"
            } else {
                "Saved inputs only"
            },
            -19,
            TEXT,
        );
        c.label(
            x,
            199,
            320,
            "Use Activity to inspect both players.",
            15,
            DIM,
        );
        c.button(
            [x, 245, 150, 33],
            "Compare usage",
            Tab(Section::Usage),
            false,
        );
        if a.log.is_none() {
            c.button(
                [x, 290, 150, 33],
                "Setup checks",
                Action::SettingsPage(3),
                false,
            );
        }
        return;
    };
    let slot = &a.slots[a.selected];
    let side = slot.review.side;
    c.label(
        x,
        154,
        320,
        &format!(
            "P{}    {}    {}",
            side + 1,
            slot.chars[side],
            score_label(&a.landmarks, log, side)
        ),
        -16,
        TEXT,
    );
    c.label(
        x,
        179,
        320,
        &format!(
            "{} missing frames    {} conflicting inputs",
            log.missing, a.landmarks.conflicts.uncertain
        ),
        14,
        DIM,
    );
    let title = if slot.local_side().is_some() {
        "Your largest HP losses"
    } else {
        "Largest HP losses"
    };
    c.label(x, 212, 210, title, -16, TEXT);
    let events = match a.review.markers {
        Some(0) => "P1 events",
        Some(1) => "P2 events",
        _ => "All events",
    };
    c.button([x + 212, 206, 108, 29], events, Act(Change::Markers), false);
    let list = feedback::moments(&a.meter.data.health[side].drops);
    if list.is_empty() {
        c.label(x, 247, 315, "No HP drops in this log.", 14, DIM);
    }
    let mut y = 240;
    for &m in list.iter().take(3) {
        if y + 42 > bottom - 69 {
            break;
        }
        let b = [x, y, 320, 41];
        if inside(b, c.hover) {
            c.fill(b, HOVER);
        }
        c.fill([x, y + 41, 320, 1], LINE);
        c.label(x + 6, y + 7, 83, &format!("−{} HP", m.loss), -15, LILAC);
        c.label(
            x + 91,
            y + 7,
            203,
            &format!("R{}    f{} to {}", m.round, m.first, m.last),
            15,
            TEXT,
        );
        c.center([x + 290, y, 29, 41], "›", -20, INFO);
        c.hits.push((b, Act(Change::Exchange(m.index))));
        y += 45;
    }
    if y + 100 < bottom - 65 {
        c.label(x, y + 13, 320, "Round ends", -16, TEXT);
        for (i, &j) in a.landmarks.kos.iter().take(3).enumerate() {
            let s = &log.samples[j];
            let win = s.hp.is_some_and(|p| p[side] > 0);
            c.button(
                [x + 107 * i as i32, y + 46, 100, 33],
                &format!(
                    "R{}    {}",
                    log::review::round(log, j),
                    if win { "Win" } else { "Loss" }
                ),
                Action::LogJump(j as u32),
                false,
            );
        }
    }
    let dummy = practice::recipe(a, a.sample).ok().and_then(|s| {
        let mut it = s.split("    ").skip(1);
        Some(format!("{}    {}", it.next()?, it.next()?))
    });
    c.label(
        x,
        bottom - 66,
        320,
        dummy
            .as_deref()
            .unwrap_or("Use the current frame for training"),
        14,
        DIM,
    );
    c.button(
        [x, bottom - 38, 150, 34],
        "Save drill",
        Action::Practice(practice::Change::Save),
        true,
    );
    c.button(
        [x + 161, bottom - 38, 159, 34],
        "Copy setup",
        Action::Practice(practice::Change::Recipe),
        false,
    );
}
pub(super) fn seats(a: &App, c: &mut Canvas, x: i32, slot: Option<&Slot>) {
    let seat = a.review.seat;
    for i in 0..2 {
        let name = slot.map_or("", |s| &s.chars[i]);
        c.segment(
            [x + 108 * i as i32, 155, 102, 29],
            &format!("P{}  {name}", i + 1),
            Act(Change::Seat(i)),
            seat == i,
        );
    }
}
fn activity(a: &mut App, c: &mut Canvas, x: i32, bottom: i32) {
    let seat = a.review.seat;
    let src = if a.log.is_none() {
        Source::Replay
    } else {
        a.meter.source
    };
    let slot = a
        .slots
        .get(a.selected)
        .filter(|_| a.linked_log().is_some() || a.log.is_none());
    seats(a, c, x, slot);
    c.button(
        [x + 216, 155, 104, 29],
        "Compare",
        Tab(Section::Usage),
        false,
    );
    if a.log.is_some() {
        for (i, (s, title)) in [
            (Source::Observed, "Moves"),
            (Source::Replay, "Tries"),
            (Source::Actions, "States"),
            (Source::Buttons, "Keys"),
            (Source::Health, "HP"),
        ]
        .into_iter()
        .enumerate()
        {
            c.segment(
                [x + 65 * i as i32, 191, 61, 28],
                title,
                Act(Change::Source(s)),
                s == src && !a.review.variants,
            )
        }
    }
    if a.review.variants && slot.is_some() && a.log.is_some() {
        variants::paint(a, c, x, bottom);
        return;
    }
    let data = &a.meter.data;
    let (rows, len, unit) = match src {
        Source::Replay => {
            let Some(slot) = slot else {
                c.label(x, 235, 320, "Requires matching replay inputs.", 15, DIM);
                return;
            };
            let u = usage::player(a, slot, seat);
            (Rows::Replay(u), u.rows.len(), "Attempts only")
        }
        Source::Health => {
            let indices = &a.meter.ranked_drops[seat];
            (
                Rows::Health(&data.health[seat], indices),
                indices.len(),
                "HP lost",
            )
        }
        _ => {
            let (m, title) = match src {
                Source::Observed => (&data.moves[seat], "Recognized starts"),
                Source::Actions => (&data.actions[seat], "States"),
                _ => (&data.buttons[seat], "Button presses"),
            };
            (Rows::Log(m), m.rows.len(), title)
        }
    };
    let visible = ((bottom - 306) / 31).max(1) as usize;
    let first = a.review.first.min(len.saturating_sub(visible));
    c.label(
        x,
        227,
        320,
        &format!(
            "{unit}    {} to {} of {len}",
            (first + 1).min(len),
            (first + visible).min(len)
        ),
        14,
        DIM,
    );
    if len == 0 {
        c.label(
            x,
            263,
            320,
            "No entries. Check the other sources.",
            15,
            TEXT,
        );
    }
    let count = a.meter.variants[seat].len();
    if slot.is_some() && count > 0 && src == Source::Observed {
        c.quiet(
            [x + 218, 222, 102, 29],
            &format!("Variants {count}"),
            Act(Change::Variants),
        );
    }
    let capture = a.linked_log().and_then(|log| log.capture);
    for (i, j) in (first..len).take(visible).enumerate() {
        let (label, frames, _, count) = rows.row(j);
        if frames.is_empty() {
            continue;
        }
        let y = 255 + i as i32 * 31;
        let replay = src == Source::Replay;
        let cursor = if replay { a.frame } else { a.sample as u32 };
        let at = usage::jump_frame(frames, cursor);
        let current = frames.contains(&cursor);
        let target = capture
            .filter(|_| src == Source::Observed)
            .map(|capture| MoveRef {
                capture,
                seat,
                index: frames[0],
            });
        let (b, button) = move_ref::row_bounds(x, y, target.is_some());
        if inside(b, c.hover) || current {
            c.fill(b, ACTIVE);
        }
        c.label(
            x + 5,
            y + 3,
            b[2] - 59,
            &label,
            15,
            if seat == 0 { LIME } else { LILAC },
        );
        c.center([x + b[2] - 50, y, 50, 30], &count.to_string(), -15, TEXT);
        c.hits.push((
            b,
            if replay {
                Action::Jump(at)
            } else {
                Action::LogJump(at)
            },
        ));
        if let Some(target) = target {
            target.button(c, button, &label);
        }
    }
    c.button([x, bottom - 37, 48, 32], "↑", Act(Change::Next(-1)), false);
    c.button(
        [x + 52, bottom - 37, 48, 32],
        "↓",
        Act(Change::Next(1)),
        false,
    );
    if a.reference.lookup_label().is_some() && slot.is_some() {
        c.button(
            [x + 112, bottom - 37, 208, 32],
            "Load matchup data",
            Action::LoadMatchup,
            false,
        );
    } else {
        c.label(
            x + 108,
            bottom - 31,
            213,
            "Select for next occurrence",
            14,
            DIM,
        );
    }
    a.review.first = first;
}
fn frame(a: &App, c: &mut Canvas, x: i32, bottom: i32) {
    let Some(log) = &a.log else {
        c.label(
            x,
            173,
            320,
            "Inputs below. No observations available.",
            15,
            DIM,
        );
        return;
    };
    let Some(s) = log.samples.get(a.sample) else {
        return;
    };
    if let Some(timing) = s.observed.as_ref().and_then(|o| o.timing) {
        c.quiet(
            [x + 180, 147, 140, 28],
            if a.review.flags {
                "Frame details"
            } else {
                "Flags & cancels"
            },
            Act(Change::Flags),
        );
        if a.review.flags {
            flags::paint(a, log, timing, c, x, bottom);
            return;
        }
        c.label(x, 154, 176, &units::gap(log, a.sample), 14, DIM);
    } else {
        c.label(x, 154, 320, &units::gap(log, a.sample), 14, DIM);
    }
    let pitch = ((bottom - 230) / 2).clamp(112, 164);
    for (seat, color) in [LIME, LILAC].into_iter().enumerate() {
        let y = 180 + pitch * seat as i32;
        let input = s.masks[seat]
            .map(|m| {
                if s.observed.is_some() {
                    a.notation.observed(m)
                } else {
                    format!("0x{m:04X}")
                }
            })
            .unwrap_or_default();
        let detail = landmarks::meter(a, log, seat, a.sample);
        let target = a
            .linked_log()
            .and_then(|log| MoveRef::frame(log, seat, a.sample));
        let verified = target.is_some_and(|t| t.fighter(a).is_some());
        let (heading, button) = move_ref::row_bounds(x, y, target.is_some());
        if let Some(target) = target {
            target.button(c, button, &detail.label);
        }
        c.label(
            x,
            y,
            heading[2],
            &format!("P{}    {input}    {}", seat + 1, detail.label),
            -16,
            color,
        );
        let hp = s.hp.map_or_else(String::new, |v| format!("{} HP", v[seat]));
        if let Some(state) = &s.observed {
            let meter = units::meter(state.tension_raw[seat], state.burst_raw[seat]);
            c.label(x, y + 27, 320, &format!("{hp}    {meter}"), 14, TEXT);
            c.label(
                x,
                y + 49,
                320,
                &format!(
                    "{}    X {}    Y {}    Clock {}",
                    if state.facing[seat] == 0 {
                        "Right"
                    } else {
                        "Left"
                    },
                    state.x[seat],
                    state.y[seat],
                    state.clocks[seat]
                ),
                13,
                DIM,
            );
        } else {
            c.label(x, y + 27, 320, &hp, 14, TEXT);
        }
        let timing = s.observed.as_ref().and_then(|o| o.timing).map(|p| p[seat]);
        if let Some(t) = timing {
            c.label(
                x,
                y + 70,
                320,
                &format!("{}    Action time {}f", s.action[seat], t.action_time),
                -13,
                color,
            );
        } else if (verified || !detail.has_reference)
            && let Some((phase, tint)) = detail.status(s.frame)
        {
            c.label(
                x,
                y + 70,
                320,
                &format!("{phase}    {}", s.action[seat]),
                -13,
                tint,
            );
        } else {
            c.label(x, y + 70, 320, &s.action[seat], 13, DIM);
        }
        if let Some(t) = timing {
            let line = format!(
                "Hitstop {}    Blockstun {}    Normals {}",
                t.hitstop,
                t.blockstun,
                if t.normals() { "on" } else { "off" }
            );
            c.label(
                x,
                y + 91,
                320,
                &line,
                14,
                if t.hitstop > 0 { WARNING } else { INFO },
            );
        }
        let offset = if timing.is_some() { 113 } else { 91 };
        if pitch >= offset + 20 {
            if let Some(context) = &detail.context {
                c.label(x, y + offset, 320, context, 14, TEXT);
            } else if verified
                && detail.has_reference
                && let Some(d) = a
                    .reference
                    .rows(seat)
                    .and_then(|rows| brief::frame_data(rows, &detail.label))
            {
                let d = d
                    .replace("Startup", "Ref. start")
                    .replace("Recovery", "Rec.")
                    .replace("On block", "Block");
                c.label(x, y + offset, 320, &d, 13, WARNING);
            } else if timing.is_none() {
                c.label(x, y + offset, 320, "Timing unknown", 13, DIM);
            }
        }
        if pitch >= offset + 44 {
            c.label(
                x,
                y + offset + 22,
                320,
                &format!("Last move    {}", a.landmarks.last_move(seat, a.sample)),
                13,
                DIM,
            );
        }
    }
    if a.player.visible() {
        if 180 + pitch * 2 + 21 < bottom - 36 {
            c.label(
                x,
                bottom - 62,
                320,
                &format!("{}    Video alignment is approximate", a.review.source),
                13,
                DIM,
            );
        }
        c.button(
            [x, bottom - 35, 65, 32],
            "−1f",
            Act(Change::Offset(-1)),
            false,
        );
        c.button(
            [x + 71, bottom - 35, 177, 32],
            &format!("Video {:+}f    Reset", a.review.offset),
            Act(Change::Reset),
            false,
        );
        c.button(
            [x + 254, bottom - 35, 65, 32],
            "+1f",
            Act(Change::Offset(1)),
            false,
        );
    } else if a.linked_log().is_some() {
        c.button(
            [x, bottom - 35, 198, 32],
            "Load matchup data",
            Action::LoadMatchup,
            false,
        );
    }
}
fn notes(a: &mut App, c: &mut Canvas, x: i32, bottom: i32) {
    if a.review_frame().is_none() {
        c.label(x, 165, 320, "No matching input frame.", 15, DIM);
        return;
    }
    let list = &a.slots[a.selected].review.notes;
    let n = ((bottom - 194) / 44).max(1) as usize;
    a.review.first = a.review.first.min(list.len().saturating_sub(n));
    c.label(
        x,
        157,
        320,
        &format!("{} local notes    Use the field below", list.len()),
        14,
        DIM,
    );
    for (j, (i, (frame, note))) in list
        .iter()
        .enumerate()
        .rev()
        .skip(a.review.first)
        .take(n)
        .enumerate()
    {
        let y = 190 + 44 * j as i32;
        let b = [x, y, 320, 41];
        c.fill(b, if inside(b, c.hover) { ACTIVE } else { PANEL });
        c.label(x + 6, y + 7, 72, &format!("f{frame}"), -14, LIME);
        c.label(x + 81, y + 7, 231, note, 15, TEXT);
        c.hits.push((b, Action::Note(i)));
    }
}
