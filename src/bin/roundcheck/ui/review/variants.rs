use super::*;

pub(super) fn paint(a: &mut App, c: &mut Canvas, x: i32, bottom: i32) {
    let seat = a.review.seat;
    let items = &a.meter.variants[seat];
    let unresolved = items.iter().filter(|v| v.unresolved).count();
    let only = a.review.unresolved_only;
    let len = if only { unresolved } else { items.len() };
    let visible = ((bottom - 313) / 75).max(1) as usize;
    a.review.first = a.review.first.min(len.saturating_sub(visible));
    let first = a.review.first;
    c.segment(
        [x, 222, 72, 29],
        &format!("All {}", items.len()),
        Action::Review(Change::Unresolved(false)),
        !only,
    );
    c.segment(
        [x + 76, 222, 136, 29],
        &format!("Unresolved {unresolved}"),
        Action::Review(Change::Unresolved(true)),
        only,
    );
    c.quiet(
        [x + 218, 222, 102, 29],
        "Back",
        Action::Review(Change::Variants),
    );
    c.label(
        x,
        250,
        320,
        "Input clues only. ? means unresolved.",
        14,
        DIM,
    );
    let Some(log) = a.linked_log() else { return };
    if len == 0 {
        c.label(
            x,
            290,
            320,
            if only {
                "No unresolved starts in this list."
            } else {
                "No tracked variants for this player."
            },
            15,
            DIM,
        );
        return;
    }
    for (i, item) in items
        .iter()
        .filter(|v| !only || v.unresolved)
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let sample = &log.samples[item.sample_index as usize];
        let y = 275 + i as i32 * 75;
        let hit = [x, y, 320, 73];
        let active = a.sample == item.sample_index as usize;
        if active || inside(hit, c.hover) {
            c.fill(hit, if active { ACTIVE } else { HOVER });
        }
        let round = log::review::round(log, item.sample_index as usize);
        let title = format!("R{round}  f{}    {}", sample.frame, item.family);
        c.label(x + 3, y + 1, 314, &title, -15, TEXT);
        let clue = if let Some(pattern) = &item.observed_pattern {
            format!("?  {pattern}    {}", item.evidence)
        } else if item.unresolved {
            format!("?  {}", item.evidence)
        } else {
            item.evidence.clone()
        };
        c.label(
            x + 3,
            y + 24,
            314,
            &clue,
            14,
            if item.unresolved { WARNING } else { INFO },
        );
        let keys = if item.relative_inputs.is_empty() {
            "No reliable input history"
        } else {
            &item.relative_inputs
        };
        c.label(x + 3, y + 46, 314, keys, 14, DIM);
        c.fill([x, y + 73, 320, 1], LINE);
        let action = Action::Review(Change::Exchange(item.sample_index));
        let status = if item.unresolved {
            "Unresolved"
        } else {
            "Input evidence"
        };
        c.commands.push((
            format!("{title}    {status}    {clue}    {keys}"),
            action,
            active,
        ));
        c.hits.push((hit, action));
    }
    c.label(
        x,
        bottom - 31,
        220,
        &format!("{} to {} of {len}", first + 1, len.min(first + visible)),
        14,
        DIM,
    );
    if first > 0 {
        c.quiet(
            [x + 229, bottom - 36, 42, 32],
            "↑",
            Action::Review(Change::Next(-(visible as i32))),
        );
    }
    if first + visible < len {
        c.quiet(
            [x + 276, bottom - 36, 42, 32],
            "↓",
            Action::Review(Change::Next(visible as i32)),
        );
    }
}
