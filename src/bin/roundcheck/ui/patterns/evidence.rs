use super::*;

pub(super) fn validate(log: &log::Log, id: [u8; 32], index: usize, frame: u32) -> Outcome<()> {
    if log.capture != Some(id) {
        return Err("Could not verify the original frame log. Refresh and retry.".into());
    }
    if log.samples.get(index).is_none_or(|s| s.frame != frame) {
        return Err("The frame log changed. Pick the example again.".into());
    }
    Ok(())
}

pub(super) struct Example {
    pub window: String,
    pub setup: String,
    pub outcome: String,
    guard: [bool; 2],
}

fn lead(c: &analysis::Context, seat: usize) -> String {
    if c.moves[seat].is_empty() {
        if c.states[seat].is_empty() {
            "unknown".into()
        } else {
            format!("state {}", c.states[seat])
        }
    } else {
        c.moves[seat].clone()
    }
}

pub(super) fn describe(
    s: &Slot,
    data: &Match,
    t: Topic,
    index: usize,
    frame: u32,
) -> Option<Example> {
    let me = s.review.side;
    let other = 1 - me;
    let attacker = if matches!(t, Replies | Defense) {
        other
    } else {
        me
    };
    let hit = data.hits[attacker].iter().find(|h| {
        if t == Replies {
            h.reply.as_ref().is_some_and(|r| r.0 == index)
        } else {
            h.index == index
        }
    });
    let end = if t == Replies { hit?.index } else { index };
    let c = data.context.get(&end)?;
    let last = if t == Replies { hit?.frame } else { frame };
    let gap = c
        .gap
        .map_or_else(|| "gap unknown".into(), |x| format!("{x:.2}x start gap"));
    let window = format!("Round {}    f{} to f{last}    {gap}", c.round, c.start);
    let setup = format!(
        "Dummy P{} {}    {}    You    {}",
        other + 1,
        s.chars[other],
        lead(c, other),
        lead(c, me)
    );
    let outcome = match t {
        Conversions | Spacing => {
            let h = hit?;
            let result = match h.follow {
                Some(true) => "Followed up",
                Some(false) => "No observed follow-up",
                None if h.ko => "Opening KO, excluded",
                None => "Incomplete window, excluded",
            };
            format!("{result}    First hit {} HP", h.damage)
        }
        Replies | Defense => {
            let h = hit?;
            let state = if t == Replies {
                &h.reply.as_ref()?.2
            } else {
                &h.before
            };
            format!(
                "You   {state}     They hit with {}    {} HP",
                h.label, h.damage
            )
        }
        Resources => {
            let loss = data.losses[me].iter().find(|l| l.index == index)?;
            units::meter(loss.tension, loss.burst)
        }
        _ => format!("You   {}    Them   {}", c.states[me], c.states[other]),
    };
    Some(Example {
        window,
        setup,
        outcome,
        guard: c.guard,
    })
}

pub(super) fn recipe(
    s: &Slot,
    data: &Match,
    t: Topic,
    index: usize,
    frame: u32,
) -> Outcome<String> {
    let detail = describe(s, data, t, index, frame).ok_or("Example context unavailable.")?;
    let me = s.review.side;
    let other = 1 - me;
    let guard = |seat: usize| {
        if detail.guard[seat] {
            "guard state observed"
        } else {
            "guard unconfirmed"
        }
    };
    Ok(format!(
        "Training setup    {}    v{}    {}    target f{frame}\n{}\nYou P{} {}    {}    Dummy {}\n{}\nLast observed moves or state. Counter hit unknown. Check footage for timing and options.\n{}",
        s.name.trim_end_matches(".sav"),
        s.version,
        detail.window,
        detail.setup,
        me + 1,
        s.chars[me],
        guard(me),
        guard(other),
        detail.outcome,
        t.question()
    ))
}

pub(super) fn reference(a: &mut App, key: &str) -> Option<String> {
    if !matches!(a.patterns.topic, Conversions | Replies | Defense | Moves) {
        return None;
    }
    let (fighter, label) = key.split_once("   ")?;
    let active = a
        .slots
        .get(a.selected)
        .and_then(|s| s.chars.iter().position(|name| name == fighter))
        .and_then(|seat| a.reference.rows(seat));
    let rows = if let Some(rows) = active {
        rows
    } else {
        let id = crate::roster::id(fighter)?;
        let book = a.patterns.books.entry(id).or_insert_with(|| {
            if a.preview {
                return None;
            }
            crate::moves::cached(id, &local().ok()?.join("Roundcheck/moves"))
        });
        &book.as_ref()?.rows
    };
    let frames = brief::frame_data(rows, label)?;
    let command = label.split("  ").next()?;
    let row = rows.iter().find(|m| m.input == command)?;
    Some(format!(
        "Cached reference    {command}    {frames}    Damage {}    Check patch and variant",
        row.damage
    ))
}
