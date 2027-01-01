use super::*;
use log::guard::Exit;

fn change(log: &log::Log, exit: &Exit, seat: usize) -> String {
    let Some(i) = exit.next[seat] else {
        return format!("No new state in {}f", exit.through);
    };
    let s = &log.samples[i];
    let dt = s.frame - log.samples[exit.last].frame;
    let name = match s.action[seat].as_str() {
        "CmnActBWalk" => "Walk back".into(),
        "CmnActFWalk" => "Walk forward".into(),
        "CmnActLandingStiff" => "Landing".into(),
        "CmnActJumpPre" => "Prejump".into(),
        name if name.starts_with("CmnActNokezori") => "Hit reaction".into(),
        _ => units::label(log, s, seat),
    };
    format!("+{dt}f  {name}")
}

fn outcome(log: &log::Log, exit: &Exit) -> String {
    if let Some((i, [p1, p2])) = exit.loss {
        let lost = match (p1, p2) {
            (0, n) => format!("P2 −{n} HP"),
            (n, 0) => format!("P1 −{n} HP"),
            (a, b) => format!("P1 −{a}   P2 −{b}"),
        };
        format!("{lost} f{}", log.samples[i].frame)
    } else {
        format!("No HP drop in {}f", exit.through)
    }
}

pub(super) fn paint(a: &mut App, c: &mut Canvas, x: i32, bottom: i32) {
    let Some(slot) = a.slots.get(a.selected).filter(|_| a.linked_log().is_some()) else {
        c.label(x, 166, 320, "Requires a paired frame log.", 15, DIM);
        return;
    };
    panel::seats(a, c, x, Some(slot));
    let seat = a.review.seat;
    let history = &a.meter.guards[seat];
    let len = history.exits.len();
    let pitch = 77;
    let visible = ((bottom - 292) / pitch).max(1) as usize;
    a.review.first = a.review.first.min(len.saturating_sub(visible));
    let first = a.review.first;
    let log = a.log.as_ref().unwrap();
    c.label(x, 189, 320, "After guard    +f from last loop", -16, TEXT);
    c.label(
        x,
        211,
        320,
        "Block uses Dustloop for the opposing move.",
        14,
        DIM,
    );
    c.label(
        x,
        231,
        320,
        "Normals shows who regained attacks first.",
        14,
        DIM,
    );
    for (n, exit) in history.exits.iter().skip(first).take(visible).enumerate() {
        let s = &log.samples[exit.last];
        let y = 256 + pitch * n as i32;
        let hit = [x, y, 320, pitch - 2];
        let active = log.samples.get(a.sample).is_some_and(|sample| {
            (s.frame..=s.frame.saturating_add(exit.through)).contains(&sample.frame)
                && log::review::round(log, a.sample) == s.round
        });
        if active || inside(hit, c.hover) {
            c.fill(hit, if active { ACTIVE } else { HOVER });
        }
        let title = format!("R{}  f{}", s.round, s.frame);
        let hp = match exit.normal_frames {
            Some(frames) if exit.loss.is_none() => {
                format!("Normals    {}", advantage::normal_lead(frames))
            }
            _ => outcome(log, exit),
        };
        c.label(x + 3, y + 1, 119, &title, -14, TEXT);
        c.label(
            x + 127,
            y + 1,
            189,
            &hp,
            14,
            if exit.loss.is_some() { WARNING } else { DIM },
        );
        let labels = [0, 1].map(|p| format!("P{}  {}", p + 1, change(log, exit, p)));
        for (i, color) in [LIME, LILAC].into_iter().enumerate() {
            c.label(x + 3 + i as i32 * 160, y + 47, 155, &labels[i], -13, color);
        }
        let opponent = 1 - seat;
        let reference = advantage::read(log, exit, opponent, slot, &a.reference);
        let title_line = reference
            .as_ref()
            .map(|r| r.title(opponent))
            .unwrap_or_else(|| "No matching move at guard exit".into());
        c.label(
            x + 3,
            y + 24,
            251,
            &title_line,
            14,
            if reference.as_ref().is_some_and(|r| r.on_block.is_some()) {
                INFO
            } else {
                DIM
            },
        );
        c.fill([x, y + pitch - 2, 320, 1], LINE);
        let action = Action::Review(Change::Exchange(exit.last as u32));
        c.commands.push((
            format!(
                "Guard {title}    {}    {}    {hp}    {title_line}",
                labels[0], labels[1]
            ),
            action,
            active,
        ));
        c.hits.push((hit, action));
        if reference.is_some()
            && let Some(pin) = advantage::target(log, exit, opponent)
        {
            pin.button(
                c,
                [x + 260, y + 20, 60, 27],
                &format!("{}  f{}", title_line, s.frame),
            );
        }
    }
    if len == 0 {
        c.label(
            x,
            270,
            320,
            "No verified guard exits for this player.",
            15,
            DIM,
        );
    }
    let status = if len == 0 {
        format!("{} skipped", history.skipped)
    } else {
        format!(
            "{} to {} of {len}    {} skipped",
            first + 1,
            len.min(first + visible),
            history.skipped
        )
    };
    c.label(x, bottom - 31, 225, &status, 14, DIM);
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

pub(in crate::ui) fn summary(app: &brief::Match, log: &log::Log, seat: usize, out: &mut String) {
    use std::fmt::Write;
    let history = &app.meter.guards[seat];
    if history.exits.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "P{} guard exits    {} observed, {} skipped. First new states within 15 game frames of last guard loop, ignoring guard end for the defender. HP drops include the final guard frame. Stop at renewed guard, first HP loss or a gap. These timings cannot establish advantage or a punish.",
        seat + 1,
        history.exits.len(),
        history.skipped
    );
    for exit in history
        .exits
        .iter()
        .filter(|e| e.normal_frames.is_some())
        .take(3)
    {
        let s = &log.samples[exit.last];
        if let Some([a, b]) = exit.normal_frames {
            let _ = writeln!(
                out,
                "  R{} f{}    Normal attacks enabled P1 f{a}, P2 f{b} ({}). Cancels and other actions may differ.",
                s.round,
                s.frame,
                advantage::normal_lead([a, b])
            );
        }
    }
    for (s, r) in history
        .exits
        .iter()
        .filter_map(|exit| {
            let r = advantage::read(log, exit, 1 - seat, app.slot, app.reference)?;
            r.on_block.as_ref()?;
            Some((&log.samples[exit.last], r))
        })
        .take(3)
    {
        let _ = writeln!(
            out,
            "  R{} f{}    Opposing move at guard exit, Dustloop only    {}. Block contact, cancel and patch match unconfirmed.",
            s.round,
            s.frame,
            r.title(1 - seat)
        );
    }
    for exit in history.exits.iter().filter(|e| e.loss.is_some()).take(3) {
        let s = &log.samples[exit.last];
        let _ = writeln!(
            out,
            "  R{} f{}    P1 {}    P2 {}    {}",
            s.round,
            s.frame,
            change(log, exit, 0),
            change(log, exit, 1),
            outcome(log, exit)
        );
    }
}
