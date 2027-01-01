use super::*;
use log::retail::{Cancel, Timing};
use roundcheck::strive::enable;

fn flag(word: u32, mask: u32) -> &'static str {
    if word & mask != 0 { "on" } else { "off" }
}

fn names(word: u32, options: &[(u32, &str)]) -> String {
    let labels = options
        .iter()
        .filter_map(|(mask, label)| (word & mask != 0).then_some(*label))
        .collect::<Vec<_>>();
    if labels.is_empty() {
        "none".into()
    } else {
        labels.join("  ")
    }
}

fn movement(bits: u32) -> String {
    names(
        bits,
        &[
            (enable::WALK, "Walk"),
            (enable::BACK_WALK, "Back"),
            (enable::DASH, "Dash"),
            (enable::BACK_DASH, "Backdash"),
            (enable::JUMP, "Jump"),
            (enable::AIR_JUMP, "Air jump"),
            (enable::AIR_DASH, "Air dash"),
            (enable::AIR_BACK_DASH, "Air backdash"),
        ],
    )
}

fn cancels(c: Cancel) -> String {
    let flags = c.flags();
    if flags.is_empty() {
        "none".into()
    } else {
        flags.join("  ")
    }
}

pub(super) fn paint(
    a: &App,
    log: &log::Log,
    timing: [Timing; 2],
    c: &mut Canvas,
    x: i32,
    bottom: i32,
) {
    let i = a.sample;
    let s = &log.samples[i];
    let pitch = ((bottom - 257) / 2).clamp(110, 145);
    c.label(x, 154, 176, "Engine flags", -15, TEXT);
    for (seat, t) in timing.into_iter().enumerate() {
        let y = 179 + pitch * seat as i32;
        let color = [LIME, LILAC][seat];
        let f = t.enable_flags;
        let name = units::label(log, s, seat);
        c.label(x, y, 212, &format!("P{}    {name}", seat + 1), -16, color);
        if let Some(cancel) = t.cancel {
            let contact = if cancel.contact {
                "Contact"
            } else {
                "No contact"
            };
            c.label(
                x + 218,
                y,
                102,
                contact,
                -14,
                if cancel.contact { INFO } else { DIM },
            );
        }
        c.label(
            x,
            y + 21,
            320,
            &format!(
                "Normal {}    Special {}    Guard {}",
                if t.normals() { "on" } else { "off" },
                flag(f, enable::SPECIAL),
                flag(f, enable::GUARD)
            ),
            14,
            TEXT,
        );
        c.label(
            x,
            y + 41,
            320,
            &format!("Movement    {}", movement(f)),
            14,
            TEXT,
        );
        if let Some(cancel) = t.cancel {
            c.label(
                x,
                y + 61,
                320,
                &format!("Cancel flags    {}", cancels(cancel)),
                -14,
                INFO,
            );
        } else {
            c.label(
                x,
                y + 61,
                320,
                "Cancel data unavailable in this log",
                14,
                DIM,
            );
        }
        c.label(
            x,
            y + 81,
            320,
            &format!(
                "RC {}    Burst {}    Hitstop {}    Blockstun {}",
                flag(f, enable::ROMAN_CANCEL),
                flag(f, enable::BURST),
                t.hitstop,
                t.blockstun
            ),
            13,
            DIM,
        );
        if pitch >= 132 {
            let raw = t
                .cancel
                .map(|v| format!("    Attack {:X}", v.attack_flags))
                .unwrap_or_default();
            c.label(x, y + 102, 320, &format!("Enable {f:08X}{raw}"), 13, DIM);
        }
        c.fill([x, y + pitch - 4, 320, 1], LINE);
    }
    let y = 179 + 2 * pitch;
    c.label(x, y, 320, "Flags don’t guarantee a cancel.", 14, DIM);
    let list = &a.meter.followups;
    let pos = list.partition_point(|e| e.from_sample < i);
    let current = list.get(pos).filter(|e| e.from_sample == i).or_else(|| {
        pos.checked_sub(1)
            .and_then(|p| list.get(p))
            .filter(|e| e.to_sample == i)
    });
    if y + 66 < bottom - 35 {
        c.label(
            x,
            y + 21,
            320,
            "Contact includes blocks. Meter rules still apply.",
            14,
            DIM,
        );
    }
    if list.is_empty() {
        c.label(
            x,
            bottom - 34,
            320,
            "No matching follow-ups in this log.",
            14,
            DIM,
        );
        return;
    }
    let title = if let Some(row) = current {
        format!("P{}    {} → {}", row.player, row.from_move, row.to_move)
    } else {
        format!("{} observed follow-ups", list.len())
    };
    c.label(x, bottom - 61, 320, &title, -15, TEXT);
    let prev = pos.checked_sub(1).unwrap_or(list.len() - 1);
    let next = list.partition_point(|e| e.from_sample <= i) % list.len();
    for (j, key) in [prev, next].into_iter().enumerate() {
        let row = &list[key];
        let word = if j == 0 { "‹ Previous" } else { "Next ›" };
        c.button(
            [x + j as i32 * 162, bottom - 35, 156, 32],
            &format!("{word}    f{}", log.samples[row.from_sample].frame),
            Action::Review(Change::Exchange(row.from_sample as u32)),
            false,
        );
    }
}
