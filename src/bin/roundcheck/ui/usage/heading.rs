use super::*;

fn sources(app: &App, c: &mut Canvas) {
    if app.log.is_some() {
        for (i, (source, label)) in [
            (Source::Replay, "Attempts"),
            (Source::Observed, "Moves"),
            (Source::Actions, "States"),
            (Source::Buttons, "Buttons"),
            (Source::Health, "HP lost"),
        ]
        .into_iter()
        .enumerate()
        {
            c.segment(
                [c.w - 626 + i as i32 * 94, 82, 86, 36],
                label,
                Action::UsageSource(source),
                source == app.meter.source,
            );
        }
    } else {
        c.button(
            [c.w - 345, 82, 180, 36],
            "Open CSV or JSONL",
            Action::Log,
            false,
        );
    }
}

pub(super) fn paint(app: &App, c: &mut Canvas) -> bool {
    sources(app, c);
    let source = app.meter.source;
    let slot = app.slots.get(app.selected);
    let log = app.log.as_ref().filter(|_| source != Source::Replay);
    let title = match source {
        Source::Replay => "Attempts",
        Source::Observed => "Moves used",
        Source::Actions => "Log actions",
        Source::Buttons => "Log buttons",
        Source::Health => "HP lost",
    };
    c.label(26, 79, 181, title, -27, TEXT);
    let compact = app.log.is_some() && c.w < 1060;
    let subtitle = if let Some(log) = log {
        if let Some(slot) = slot
            && log.replay_id.as_deref() == Some(&slot.id)
        {
            slot.name.trim_end_matches(".sav").to_owned()
        } else if compact {
            "Imported".into()
        } else {
            log.source.to_owned()
        }
    } else {
        if let Some(error) = &app.input_error {
            c.label(
                27,
                140,
                c.w - 54,
                &format!("Inputs unavailable. {error}"),
                17,
                DIM,
            );
            c.button(
                [27, 189, 160, 38],
                "Go to replays",
                Action::Tab(Section::Replays),
                true,
            );
            return false;
        }
        let Some(slot) = slot else {
            c.label(
                27,
                140,
                c.w - 54,
                "Choose a replay or open a frame log to compare both players.",
                17,
                DIM,
            );
            c.button(
                [27, 189, 160, 38],
                "Go to replays",
                Action::Tab(Section::Replays),
                true,
            );
            return false;
        };
        let name = slot.name.trim_end_matches(".sav");
        if compact {
            name.to_owned()
        } else {
            format!("{name}     {}", files::date(slot.date))
        }
    };
    c.label(
        212,
        87,
        if app.log.is_some() {
            c.w - 846
        } else {
            c.w - 570
        },
        &subtitle,
        -15,
        DIM,
    );
    c.button(
        [c.w - 156, 82, 130, 36],
        "Export JSON",
        Action::Export,
        false,
    );
    let basis = match source {
        Source::Observed => "Recognized move starts, including separate follow-ups.",
        Source::Replay => {
            "All attack presses, simultaneous buttons counted once. Tied candidates share a row. Execution unconfirmed."
        }
        Source::Actions => "Recorded state changes, including unmapped moves.",
        Source::Buttons => "New attack presses, simultaneous buttons counted once.",
        Source::Health => "Observed HP loss, including possible chip and self-damage.",
    };
    c.label(27, 122, c.w - 54, basis, 14, DIM);
    if let Some(log) = log {
        let coverage = if log.samples.is_empty() {
            "Input stream only".into()
        } else {
            format!(
                "{} samples    {} missing frames",
                log.samples.len(),
                log.missing
            )
        };
        c.label(
            c.w - 310,
            122,
            284,
            &coverage,
            14,
            if log.missing > 0 { WARNING } else { DIM },
        );
    }
    true
}
