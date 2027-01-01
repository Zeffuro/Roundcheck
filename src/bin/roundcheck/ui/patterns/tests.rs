use super::*;

pub(super) const STAND: &str = "CmnActStand";
pub(super) const HIT: &str = "CmnActNokezoriLowLv3";
const GUARD: &str = "CmnActMidGuardLoop";

pub(super) fn fixture(rows: &[(u32, u32, u16, u16, &str, &str)]) -> log::Log {
    use std::fmt::Write;
    let mut csv = String::from(
        "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs\n",
    );
    for &(r, f, hp1, hp2, a, b) in rows {
        writeln!(
            csv,
            "{r},{f},{f},{f},0,1,0,0,0,0,2,100,0,1,4000,300,5500,15000,{hp1},{hp2},{a},{b}"
        )
        .unwrap();
    }
    log::parse(csv.as_bytes(), true).unwrap()
}

fn analyze(log: &log::Log) -> Match {
    Match::read(log, &log::usage::analyze(log))
}

#[test]
fn one_opening_per_reaction_and_a_new_move_required_for_follow_up() {
    let mut data = fixture(&[
        (1, 1, 420, 420, "NmlAtkAir5D", STAND),
        (1, 2, 420, 373, "NmlAtkAir5D", STAND),
        (1, 2, 420, 373, "NmlAtkAir5D", STAND),
        (1, 3, 420, 373, "NmlAtkAir5D", "CmnActBDownUpper"),
        (1, 4, 420, 342, "NmlAtk5CNear", HIT),
        (1, 5, 420, 342, STAND, STAND),
    ]);
    let result = analyze(&data);
    assert_eq!(result.hits[0].len(), 1);
    let hit = &result.hits[0][0];
    assert_eq!((hit.frame, hit.damage, hit.follow), (2, 47, Some(true)));
    assert_eq!(result.first, 1);
    data.samples[4].action[0] = "NmlAtkAir5D".into();
    assert_eq!(analyze(&data).hits[0][0].follow, Some(false));
    data.samples.remove(4);
    assert_eq!(analyze(&data).hits[0][0].follow, None);
}

#[test]
fn skip_trades_chip_and_delayed_or_discontinuous_reactions() {
    let mut data = fixture(&[
        (1, 1, 420, 420, "NmlAtk5A", STAND),
        (1, 2, 420, 385, "NmlAtk5A", STAND),
        (1, 3, 420, 385, "NmlAtk5A", STAND),
        (1, 4, 420, 385, STAND, HIT),
    ]);
    assert_eq!(analyze(&data).hits[0].len(), 1);
    data.samples[1].action[1] = GUARD.into();
    assert!(analyze(&data).hits[0].is_empty());
    data.samples[1].action[1] = STAND.into();
    data.samples[1].hp = Some([400, 385]);
    assert!(analyze(&data).hits[0].is_empty());
    data.samples[1].hp = Some([420, 385]);
    data.samples.remove(2);
    assert!(analyze(&data).hits[0].is_empty());
}

#[test]
fn ko_counter_advance_preserves_opening_and_pre_hit_resources() {
    let data = fixture(&[
        (1, 1, 300, 10, "NmlAtk5A", STAND),
        (2, 2, 300, 0, "NmlAtk5A", HIT),
        (2, 3, 300, 0, "NmlAtk5A", HIT),
    ]);
    let result = analyze(&data);
    assert_eq!(result.hits[0][0].follow, None);
    assert_eq!(result.losses[1].len(), 1);
    let loss = &result.losses[1][0];
    assert_eq!((loss.tension, loss.burst, loss.frame), (5500, 15000, 2));
    assert!(result.losses[0].is_empty());
}

#[test]
fn replies_need_guard_during_the_reviewed_move() {
    let mut data = fixture(&[
        (1, 1, 420, 420, STAND, GUARD),
        (1, 2, 420, 420, "NmlAtk5C", GUARD),
        (1, 3, 420, 420, "NmlAtk5B", GUARD),
        (1, 4, 420, 420, "NmlAtk5B", "NmlAtk5A"),
        (1, 5, 390, 420, "NmlAtk5B", "NmlAtk5A"),
        (1, 6, 390, 420, HIT, "NmlAtk5A"),
    ]);
    assert_eq!(
        analyze(&data).hits[1][0].reply,
        Some((2, 3, "5K".to_string()))
    );
    data.samples[2].action[1] = STAND.into();
    assert_eq!(analyze(&data).hits[1][0].reply, None);
}

#[test]
fn summary_distinguishes_unavailable_windows_and_unknown_results() {
    let report = Report {
        results: vec![0, 1, 1, 2, 3],
        rows: vec![(
            "Ky  5K".into(),
            Row {
                examples: vec![(0, 1, 2)],
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let summary = report.summary(Conversions);
    assert!(summary.contains("2W   1L   1D   1?"));
    assert!(summary.contains("Ky  5K\t1\t0 of 0\tn.a."));
}

pub(super) fn cohort(logs: Vec<log::Log>) -> (Vec<Slot>, filters::Facts) {
    let mut slots = crate::model::preview().unwrap();
    slots.truncate(logs.len());
    let mut facts = filters::Facts::new();
    for (i, (s, mut log)) in slots.iter_mut().zip(logs).enumerate() {
        s.chars = ["Ky".into(), "Sol".into()];
        s.review.manual_side = false;
        s.review.side = 0;
        s.detected_side = Some(0);
        s.review.result = if i == 0 { 1 } else { 2 };
        s.date = 1_798_000_000_000 + i as u64 * 172_800_000;
        s.version = 41;
        s.rival = Some(123456789);
        log.capture = Some([i as u8; 32]);
        facts.insert(s.id.clone(), filters::Fact::new(&log, i == 0));
    }
    (slots, facts)
}

pub(super) fn opening() -> log::Log {
    fixture(&[
        (1, 1, 420, 420, "NmlAtk5A", STAND),
        (1, 2, 420, 380, "NmlAtk5A", HIT),
        (1, 3, 420, 350, "NmlAtk5B", HIT),
    ])
}

#[test]
fn filters_keep_unknown_sides_missing_receipts_and_duplicate_slots_out_of_rates() {
    let (mut slots, mut facts) = cohort((0..4).map(|_| opening()).collect());
    slots[0].version = 40;
    slots[2].detected_side = None;
    slots[3].version = 42;
    facts.get_mut(&slots[3].id).unwrap().patterns.capture = None;
    slots.push(slots[1].clone());
    let mut p = Panel::default();
    let run = |p: &Panel| Report::collect(Conversions, &p.query, slots.iter().enumerate(), &facts);
    let r = run(&p);
    assert_eq!(
        (r.selected, r.verified, r.unknown_side, r.total),
        (4, 3, 1, 1)
    );
    assert_eq!(r.patch(), "Patch v41");
    assert_eq!(r.rows[0].1.examples, [(1, 1, 2)]);
    Field::Version.apply(1, &mut p, &slots);
    assert!(
        run(&p)
            .summary(Conversions)
            .contains("Mixed patches   v40, v41")
    );
    Field::Score.apply(2, &mut p, &slots);
    Field::Source.apply(1, &mut p, &slots);
    assert_eq!(run(&p).total, 1);
    Field::Opponent.apply(1, &mut p, &slots);
    assert_eq!(run(&p).total, 0);
    Field::Opponent.apply(2, &mut p, &slots);
    assert_eq!(run(&p).total, 1);
    Field::Source.apply(2, &mut p, &slots);
    assert!(run(&p).rows.is_empty());
}

#[test]
fn date_split_includes_the_cut_day_and_excludes_undated_games_and_ineligible_hits() {
    let ko = fixture(&[
        (1, 1, 400, 40, "NmlAtk5A", STAND),
        (2, 2, 400, 0, "NmlAtk5A", HIT),
        (2, 3, 400, 0, "NmlAtk5A", HIT),
    ]);
    let mut truncated = opening();
    truncated.samples.pop();
    let (mut slots, facts) = cohort(vec![opening(), ko, truncated, opening()]);
    slots[3].date = 0;
    let mut q = Query::default();
    let d = query::day(slots[1].date);
    q.period = Period::Split(d);
    let r = Report::collect(Conversions, &q, slots.iter().enumerate(), &facts);
    let row = &r.rows[0].1;
    assert_eq!(
        (row.matches, row.eligible_matches, row.eligible, row.kos),
        (3, 1, 1, 1)
    );
    assert_eq!(r.games, [1, 2]);
    assert!(
        row.diagnostics(Conversions)
            .contains("1 KO    1 incomplete")
    );
    assert!(
        row.diagnostics(Conversions)
            .contains("95% Wilson 21 to 100%")
    );
    let [before, from] = r.compare(row, Conversions).unwrap();
    assert!(before.contains("1 of 1   100%"));
    assert!(from.contains("0 of 0   n.a."));
    assert!(from.contains(&query::date(d)));
    q.period = Period::Day(d);
    let day = Report::collect(Conversions, &q, slots.iter().enumerate(), &facts);
    assert_eq!(day.rows[0].1.examples, [(1, 1, 2)]);
}

#[test]
fn usage_shares_are_per_period_and_share_links_only_target_observed_samples() {
    let mut log = opening();
    log.samples[1].masks[0] = Some(0x10);
    let (mut slots, facts) = cohort(vec![log, opening()]);
    slots[1].review.side = 1;
    slots[1].detected_side = Some(1);
    let mut q = Query::default();
    q.period = Period::Split(query::day(slots[1].date));
    let run = |t| Report::collect(t, &q, slots.iter().enumerate(), &facts);
    let r = run(Moves);
    assert_eq!(r.periods, [2, 0]);
    assert_eq!(run(Health).periods, [0, 2]);
    assert_eq!(run(Buttons).periods, [1, 0]);
    assert_eq!(run(Spacing).skipped, 1);
    let [a, b] = r.compare(&r.rows[0].1, Moves).unwrap();
    assert!(a.contains("1 of 2   50%"));
    assert!(b.contains("0 of 0   n.a."));
    for t in [
        States,
        Moves,
        Buttons,
        Health,
        Defense,
        Conversions,
        Rematches,
    ] {
        let r = run(t);
        assert!(r.total > 0);
        for (_, row) in r.rows {
            for (slot, index, frame) in row.examples {
                let s = &slots[slot];
                let data = &facts[&s.id].patterns;
                assert!(evidence::describe(s, data, t, index, frame).is_some());
            }
        }
    }
}

#[test]
fn recipe_keeps_the_reply_move_target_and_truncates_at_clock_gaps() {
    let log = fixture(&[
        (1, 1, 420, 420, "NmlAtkAir5D", STAND),
        (1, 4, 420, 420, STAND, GUARD),
        (1, 5, 420, 420, "NmlAtk5B", GUARD),
        (1, 6, 420, 420, "NmlAtk5B", "NmlAtk5A"),
        (1, 7, 390, 420, HIT, "NmlAtk5A"),
    ]);
    let (slots, facts) = cohort(vec![log]);
    let r = Report::collect(Replies, &Query::default(), slots.iter().enumerate(), &facts);
    let s = &slots[0];
    assert_eq!(r.rows[0].1.examples, [(0, 2, 5)]);
    let text = evidence::recipe(s, &facts[&s.id].patterns, Replies, 2, 5).unwrap();
    assert!(text.contains("f4 to f7") && text.contains("target f5"));
    assert!(text.contains("Dummy P2 Sol") && text.contains("5P") && text.contains("5K"));
    assert!(text.contains("guard state observed") && text.contains("Counter hit unknown"));
    assert!(!text.contains("j.D"));
}

#[test]
fn changed_capture_missing_index_or_wrong_frame_cannot_be_opened_or_saved() {
    let mut log = opening();
    log.capture = Some([4; 32]);
    assert!(evidence::validate(&log, [4; 32], 1, 2).is_ok());
    assert!(evidence::validate(&log, [2; 32], 1, 2).is_err());
    assert!(evidence::validate(&log, [4; 32], 1, 3).is_err());
    assert!(evidence::validate(&log, [4; 32], 4, 2).is_err());
}

#[test]
fn rematches_require_reliable_identity_and_keep_unscored_examples_anonymous() {
    let (mut slots, facts) = cohort((0..4).map(|_| opening()).collect());
    slots[0].review.hide_result = true;
    slots[2].rival = Some(987654321);
    slots[3].review.side = 1;
    slots[3].review.manual_side = true;
    slots[0].review.notes.push((1, "private text".into()));
    let r = Report::collect(
        Rematches,
        &Query::default(),
        slots.iter().enumerate().rev(),
        &facts,
    );
    assert_eq!((r.total, r.singles, r.skipped), (2, 1, 1));
    assert_eq!(r.rows[0].1.results, [0, 2]);
    let copy = r.summary(Rematches);
    assert!(!copy.contains("123456789") && !copy.contains("private text"));
}

#[test]
fn returning_to_a_frame_restores_the_exact_example_and_keeps_table_scroll() {
    let (slots, facts) = cohort(vec![opening(), opening()]);
    let mut p = Panel::default();
    let r = Report::collect(Moves, &p.query, slots.iter().enumerate(), &facts);
    p.scroll(3);
    p.focus_example(&r, (1, 2, 3));
    let (key, row) = &r.rows[p.active(&r)];
    assert!(key.ends_with("5K"));
    assert_eq!(p.current(key, row), 1);
    p.picker = Some(Field::Session);
    p.scroll(1);
    assert_eq!((p.offset, p.picker_offset), (3, 1));
    p.reset_rows();
    assert!(p.focus.is_none() && p.examples.is_empty() && p.picker.is_none());
}

#[test]
fn missing_spacing_and_invalid_gauges_never_dilute_their_distributions() {
    let mut rows: Vec<_> = (1..=5).map(|f| (1, f, 420, 420, STAND, STAND)).collect();
    rows.extend([
        (1, 6, 420, 420, "NmlAtk5A", STAND),
        (2, 7, 420, 0, "NmlAtk5A", HIT),
        (2, 8, 420, 0, "NmlAtk5A", HIT),
    ]);
    let mut bad = fixture(&rows);
    bad.samples[5].observed.as_mut().unwrap().tension_raw[1] = 10001;
    let (mut slots, facts) = cohort(vec![fixture(&rows), bad, opening()]);
    let r = Report::collect(Spacing, &Query::default(), slots.iter().enumerate(), &facts);
    assert_eq!((r.scaled, r.skipped, r.total), (2, 1, 2));
    assert_eq!(r.rows[0].0, "100% or farther");
    assert_eq!(r.rows[0].1.eligible, 0);
    for s in &mut slots {
        s.review.side = 1;
    }
    let r = Report::collect(
        Resources,
        &Query::default(),
        slots.iter().enumerate(),
        &facts,
    );
    assert_eq!((r.skipped, r.total), (1, 1));
    assert_eq!(r.rows[0].1.metrics(Resources, r.total), ["1 of 1", "100%"]);
}

#[test]
fn separate_pins_and_checked_sets_and_directional_matchups() {
    let (mut slots, _) = cohort(vec![opening(), opening()]);
    slots[1].review.pinned = true;
    let batch = batch::Batch::default();
    let mut panel = Panel::default();
    Field::Set.apply(3, &mut panel, &slots);
    assert!(panel.query.scope_matches(&slots[1], None, &batch));
    assert!(!panel.query.scope_matches(&slots[0], None, &batch));
    panel.query.scope = Scope::Checked;
    assert!(!panel.query.scope_matches(&slots[1], None, &batch));
    panel.query.scope = Scope::Matchup;
    slots[1].review.side = 1;
    assert!(!panel.query.scope_matches(&slots[1], slots.first(), &batch));
    slots[1].chars.reverse();
    assert!(panel.query.scope_matches(&slots[1], slots.first(), &batch));
}

#[test]
fn clean_clock_scope_requires_both_reports_and_never_promotes_conflicting_logs() {
    let coverage = |conflicts| log::Coverage {
        conflicts,
        missing: 0,
        different: 0,
    };
    let mut clean = opening();
    clean.coverage = Some([coverage(0), coverage(0)]);
    let mut conflict = opening();
    conflict.coverage = Some([coverage(0), coverage(1)]);
    let (slots, facts) = cohort(vec![clean, conflict, opening()]);
    let mut p = Panel::default();
    Field::Source.apply(2, &mut p, &slots);
    let r = Report::collect(Conversions, &p.query, slots.iter().enumerate(), &facts);
    assert_eq!((r.clean, r.verified, r.total), (1, 3, 1));
    let summary = r.summary(Conversions);
    let first = query::date(query::day(slots[0].date));
    assert!(summary.contains(&format!("{first}\tv41\t1\t1W   0L\t1\t0")));
    assert!(!summary.contains(&query::date(query::day(slots[1].date))));
}
