use super::*;

const STAND: &str = "CmnActStand";
const HIT: &str = "CmnActNokezoriLowLv3";
const GUARD: &str = "CmnActMidGuardLoop";

fn fixture(rows: &[(u32, u32, u16, u16, &str, &str)]) -> log::Log {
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
