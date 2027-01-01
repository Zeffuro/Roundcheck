use super::*;

const TOPICS: [Topic; 5] = [Conversions, Defense, Replies, Resources, Moves];

struct Highlight {
    topic: Topic,
    title: String,
    detail: String,
    example: Option<(usize, usize, u32)>,
}

fn highlight(topic: Topic, r: &Report) -> Highlight {
    let title = if topic == Replies {
        "Guard replies"
    } else {
        topic.details().0
    };
    let best = r.rows.iter().find(|(_, row)| row.last_eligible.is_some());
    let Some((key, row)) = best else {
        let detail = match topic {
            Conversions if r.total > 0 => "Only finishing hits or incomplete windows.",
            Conversions => "No identified opening hits for you.",
            Defense => "No identified opening hits against you.",
            Replies => "No hits linked to a guard reply.",
            Resources => "No confirmed round losses with valid gauges.",
            _ => "No identified move starts.",
        };
        return Highlight {
            topic,
            title: title.into(),
            detail: detail.into(),
            example: None,
        };
    };
    let detail = match topic {
        Conversions => format!(
            "You followed up on {} of {} eligible hits within 60 frames.",
            row.follows, row.eligible
        ),
        Defense => format!(
            "They opened you up {} times for {} HP on the first hits.",
            row.eligible, row.damage
        ),
        Replies => format!(
            "{} hits after guard, {} HP on first hits. Check the timing.",
            row.eligible, row.damage
        ),
        Resources => format!(
            "{} of {} round losses with meter data. Look for an earlier chance to spend.",
            row.eligible, r.total
        ),
        _ => format!(
            "{} of {} identified moves. Check your spacing before the move.",
            row.eligible, r.total
        ),
    };
    Highlight {
        topic,
        title: format!("{title}    {key}"),
        detail,
        example: row.last_eligible,
    }
}

struct Recap {
    day: u32,
    saves: usize,
    missing: usize,
    report: Report,
    highlights: Vec<Highlight>,
}

fn recap(
    q: &Query,
    slots: &[Slot],
    selected_slot: Option<&Slot>,
    batch: &batch::Batch,
    facts: &filters::Facts,
) -> Recap {
    let day = slots
        .iter()
        .map(|s| query::day(s.date))
        .max()
        .unwrap_or_default();
    let mut ids = HashSet::new();
    let mut missing = 0;
    let latest_slots = slots.iter().enumerate().filter(|(_, s)| {
        if day == 0 || query::day(s.date) != day {
            return false;
        }
        if ids.insert(&s.id) && facts.get(&s.id).and_then(|f| f.patterns.capture).is_none() {
            missing += 1;
        }
        q.scope_matches(s, selected_slot, batch)
    });
    let mut coverage = Report::default();
    let mut latest = q.clone();
    latest.period = Period::Day(day);
    let selected = latest.select(latest_slots, facts, &mut coverage);
    let mut highlights = Vec::with_capacity(TOPICS.len());
    coverage = coverage.aggregate(Conversions, selected.iter().copied());
    highlights.push(highlight(Conversions, &coverage));
    for &topic in &TOPICS[1..] {
        let report = Report::default().aggregate(topic, selected.iter().copied());
        highlights.push(highlight(topic, &report));
    }
    Recap {
        day,
        saves: ids.len(),
        missing,
        report: coverage,
        highlights,
    }
}

pub(super) fn paint(a: &App, c: &mut Canvas) {
    let p = &a.patterns;
    let q = &p.query;
    let Recap {
        day,
        saves,
        missing,
        report: r,
        highlights,
    } = recap(q, &a.slots, a.slots.get(a.selected), &a.batch, &a.facts);
    let w = c.w - 32;
    if day == 0 {
        c.label(16, 149, w, "No local replay dates available.", -18, TEXT);
        c.button(
            [16, 190, 148, 32],
            "Open Library",
            Action::Tab(Section::Replays),
            true,
        );
        return;
    }
    let title = format!(
        "{}    {saves} local saves    {missing} without logs    {}",
        query::date(day),
        r.patch()
    );
    c.label(
        16,
        141,
        w - 164,
        &title,
        -18,
        if r.mixed() { WARNING } else { TEXT },
    );
    c.button(
        [c.w - 164, 140, 148, 31],
        "Open Practice",
        Action::Tab(Section::Practice),
        false,
    );
    let scope = format!(
        "{}    {} in set    {} verified    {} need logs    {} need a side    {} after filters",
        q.label(Field::Set),
        r.selected,
        r.verified,
        r.selected - r.verified,
        r.unknown_side,
        r.results.len()
    );
    c.label(16, 170, w, &scope, 14, DIM);
    if r.results.is_empty() {
        return layout::empty(c, &r, p);
    }
    c.label(16, 191, w, &r.session_header(), -14, TEXT);
    let pitch = ((c.h - 254) / TOPICS.len() as i32).clamp(64, 95);
    for (i, h) in highlights.into_iter().enumerate() {
        let y = 216 + pitch * i as i32;
        c.fill([16, y, w, 1], LINE);
        let top = y + (pitch - 48) / 2;
        c.label(24, top, w - 445, &h.title, -16, TEXT);
        c.label(24, top + 24, w - 230, &h.detail, 14, DIM);
        let Some((slot, index, frame)) = h.example else {
            continue;
        };
        let s = &a.slots[slot];
        let Some(id) = a.facts[&s.id].patterns.capture else {
            continue;
        };
        let name = s.name.trim_end_matches(".sav");
        c.label(
            c.w - 443,
            top,
            210,
            &format!("{name}    f{frame}    v{}", s.version),
            14,
            INFO,
        );
        let y = y + (pitch - 34) / 2;
        for (bounds, label, action) in [
            (
                [c.w - 222, y, 92, 34],
                "Review",
                Change::Open(id, index, frame),
            ),
            (
                [c.w - 123, y, 107, 34],
                "Save drill",
                Change::Drill(h.topic, id, index, frame),
            ),
        ] {
            match action {
                Change::Open(..) => c.button(bounds, label, Action::Pattern(action), false),
                _ => c.quiet(bounds, label, Action::Pattern(action)),
            }
            if let Some((command, ..)) = c.commands.last_mut() {
                command.push_str(&format!("    {}    {name} f{frame}", h.title));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{HIT, STAND, cohort, fixture, opening};
    use super::*;

    #[test]
    fn newest_day_precedes_receipts_and_prior_day_or_split_filters() {
        let (mut slots, mut facts) = cohort(vec![opening(), opening(), opening()]);
        let newest = query::day(slots[1].date);
        slots[2].date = 0;
        slots.push(slots[1].clone());
        let log = facts.remove(&slots[1].id).unwrap();
        let mut q = Query::default();
        let batch = batch::Batch::default();
        for period in [
            Period::All,
            Period::Day(query::day(slots[0].date)),
            Period::Split(newest + 1),
        ] {
            q.period = period;
            let r = recap(&q, &slots, None, &batch, &facts);
            assert_eq!((r.day, r.saves, r.missing), (newest, 1, 1));
            assert_eq!((r.report.selected, r.report.verified), (1, 0));
            assert!(r.report.results.is_empty());
            assert!(r.highlights.iter().all(|h| h.example.is_none()));
            assert!(q.period == period);
        }
        facts.insert(slots[1].id.clone(), log);
        let r = recap(&q, &slots, None, &batch, &facts);
        assert_eq!(r.report.results, [2]);
        assert_eq!(r.missing, 0);
        assert_eq!(r.highlights[0].example, Some((1, 1, 2)));
        q.scope = Scope::Pinned;
        slots[0].review.pinned = true;
        let r = recap(&q, &slots, None, &batch, &facts);
        assert_eq!((r.saves, r.report.selected), (1, 0));
    }

    #[test]
    fn highlights_are_limited_to_verified_eligible_examples_in_the_filtered_set() {
        let mut incomplete = opening();
        incomplete.samples.pop();
        let loss = fixture(&[
            (1, 1, 40, 400, STAND, "NmlAtk5A"),
            (2, 2, 0, 400, HIT, "NmlAtk5A"),
            (2, 3, 0, 400, HIT, "NmlAtk5A"),
        ]);
        let (mut slots, mut facts) = cohort(vec![
            opening(),
            incomplete,
            loss,
            opening(),
            opening(),
            opening(),
        ]);
        let date = slots[0].date;
        for (i, s) in slots.iter_mut().enumerate() {
            s.date = date + i as u64;
        }
        slots[3].detected_side = None;
        slots[4].version = 40;
        facts.get_mut(&slots[5].id).unwrap().patterns.capture = None;
        let mut p = Panel::default();
        let run = |p: &Panel| recap(&p.query, &slots, None, &batch::Batch::default(), &facts);
        let r = run(&p);
        assert_eq!(
            (
                r.saves,
                r.missing,
                r.report.unknown_side,
                r.report.results.len()
            ),
            (6, 1, 1, 3)
        );
        assert_eq!(r.highlights.len(), 5);
        let example = |t| r.highlights.iter().find(|h| h.topic == t).unwrap().example;
        assert_eq!(example(Conversions), Some((0, 1, 2)));
        assert_eq!(example(Defense), Some((2, 1, 2)));
        assert_eq!(example(Resources), Some((2, 1, 2)));
        assert_eq!(example(Replies), None);
        assert!(r.highlights[0].detail.contains("1 of 1"));
        Field::Score.apply(3, &mut p, &slots);
        assert!(run(&p).highlights[0].example.is_none());
        Field::Source.apply(1, &mut p, &slots);
        assert!(run(&p).report.results.is_empty());
    }
}
