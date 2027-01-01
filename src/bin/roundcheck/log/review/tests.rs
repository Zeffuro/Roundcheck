use super::*;
use crate::log::{Coverage, retail::State};

fn sample(frame: u32, round: u32, hp: [u16; 2]) -> Sample {
    Sample {
        frame,
        round,
        hp: Some(hp),
        observed: Some(State {
            timing: None,
            clocks: [frame; 2],
            action_ids: [None; 2],
            x: [0; 2],
            y: [0; 2],
            facing: [0, 1],
            tension_raw: [0; 2],
            burst_raw: [15000; 2],
        }),
        masks: [Some(0); 2],
        action: ["CmnActStand".into(), "CmnActStand".into()],
        seconds: 0.,
    }
}

fn complete() -> Log {
    let mut log = Log {
        replay_id: Some("paired".into()),
        coverage: Some(std::array::from_fn(|_| Coverage {
            conflicts: 0,
            different: 0,
            missing: 0,
        })),
        samples: vec![
            sample(0, 1, FULL),
            sample(1, 1, [35, 12]),
            sample(2, 2, [35, 0]),
            sample(3, 2, [35, 0]),
            sample(3, 2, FULL),
            sample(4, 2, FULL),
            sample(5, 2, [25, 10]),
            sample(6, 2, [25, 0]),
            sample(7, 2, [25, 0]),
        ],
        ..Default::default()
    };
    log.samples[8].action[0] = "CmnActMatchWin".into();
    log
}

#[test]
fn raw_counter_changes_only_on_the_first_ko() {
    let log = complete();
    assert_eq!(kos(&log), [2, 7]);
    assert_eq!(score(&log), Some([2, 0]));
    assert_eq!(
        (0..log.samples.len())
            .map(|i| round(&log, i))
            .collect::<Vec<_>>(),
        [1, 1, 1, 1, 2, 2, 2, 2, 2]
    );
    assert_eq!(log.samples[2].round, 2);
    assert_eq!(round(&log, usize::MAX), 0);
}

#[test]
fn three_round_result_is_in_seat_order() {
    let mut log = complete();
    log.samples[7] = sample(6, 3, [0, 10]);
    log.samples[8] = sample(7, 3, [0, 10]);
    log.samples.extend([
        sample(8, 3, FULL),
        sample(9, 3, [45, 23]),
        sample(10, 3, [0, 23]),
        sample(11, 3, [0, 23]),
    ]);
    log.samples[12].action[1] = "CmnActMatchWin".into();
    assert_eq!(score(&log), Some([1, 2]));
    assert_eq!(round(&log, 7), 2);
}

#[test]
fn incomplete_or_disputed_results_stay_unset() {
    for case in 0..14 {
        let mut log = complete();
        match case {
            0 => log.replay_id = None,
            1 => log.coverage = None,
            2 => log.coverage.as_mut().unwrap()[0].missing = 1,
            3 => log.coverage.as_mut().unwrap()[1].different = 1,
            4 => log.coverage.as_mut().unwrap()[1].conflicts = 1,
            5 => log.samples[8].action.swap(0, 1),
            6 => log.samples[8].action[0] = "CmnActRoundWin".into(),
            7 => log.samples[6].hp = None,
            8 => log.samples[3].hp = Some([0, 0]),
            9 => log.samples[1].observed.as_mut().unwrap().clocks = [0, 1],
            10 => log.samples[3].action[0] = "CmnActMatchWin".into(),
            11 => log.samples[4].action[1] = "CmnActMatchWin".into(),
            12 => log.samples[8].round = 5,
            _ => log.samples[0].hp = Some([20, 12]),
        }
        assert_eq!(score(&log), None, "case {case}");
    }
}

#[test]
fn zero_needs_positive_predecessor_and_independent_confirmation() {
    for case in 0..6 {
        let mut log = complete();
        log.samples.truncate(4);
        match case {
            0 => log.samples[1].hp = None,
            1 => log.samples[2].hp = Some([0, 0]),
            2 => log.samples[3].hp = Some([35, 4]),
            3 => log.samples[3].observed.as_mut().unwrap().clocks = [2, 2],
            4 => log.samples[2].observed = None,
            _ => log.samples[3].frame = 7,
        }
        assert!(kos(&log).is_empty(), "case {case}");
    }
}

#[test]
fn conflicts_need_an_opening_entry_wait_and_are_counted_per_seat_clock() {
    let mut log = complete();
    log.samples.insert(1, sample(0, 1, FULL));
    log.samples.insert(2, sample(0, 1, FULL));
    log.samples.insert(3, sample(0, 1, FULL));
    for s in &mut log.samples[..3] {
        s.observed.as_mut().unwrap().clocks = [1; 2];
    }
    log.samples[1].masks = [Some(1); 2];
    log.samples[3].observed.as_mut().unwrap().clocks = [2; 2];
    for s in &mut log.samples[4..] {
        let state = s.observed.as_mut().unwrap();
        state.clocks = [s.frame + 2; 2];
    }
    for c in log.coverage.as_mut().unwrap() {
        c.conflicts = 1;
    }
    assert_eq!(
        conflicts(&log),
        Conflicts {
            intro: 0,
            uncertain: 2
        }
    );
    assert_eq!(score(&log), None);
    log.samples[2].action[0] = "CmnActEntryWait".into();
    assert_eq!(conflicts(&log).intro, 0);
    log.samples[3].action = ["CmnActEntryWait".into(), "CmnActEntryWait".into()];
    assert_eq!(
        conflicts(&log),
        Conflicts {
            intro: 2,
            uncertain: 0
        }
    );
    assert_eq!(score(&log), Some([2, 0]));
    log.samples[7].masks[0] = Some(3);
    log.coverage.as_mut().unwrap()[0].conflicts += 1;
    assert_eq!(
        conflicts(&log),
        Conflicts {
            intro: 2,
            uncertain: 1
        }
    );
    assert_eq!(score(&log), None);
}

#[test]
fn burst_requires_a_named_start_across_clocks_even_with_meter_changes() {
    let mut log = Log {
        samples: vec![
            sample(1, 1, FULL),
            sample(2, 1, FULL),
            sample(2, 1, FULL),
            sample(3, 1, FULL),
            sample(4, 1, FULL),
        ],
        ..Default::default()
    };
    log.samples[1].observed.as_mut().unwrap().burst_raw = [0, 0];
    log.samples[1].action = ["Action 103".into(), "CmnActBurstEnd".into()];
    assert!(bursts(&log).is_empty());
    for s in &mut log.samples[2..] {
        s.action[1] = "CmnActBurst".into();
    }
    assert_eq!(bursts(&log), [2]);
    assert!(!burst_at(&log, 2, 0));
    log.samples[3].action[1] = "CmnActStand".into();
    assert!(bursts(&log).is_empty());
    log.samples[3].action[1] = "CmnActBurst".into();
    log.samples[3].observed.as_mut().unwrap().clocks = [4, 4];
    assert!(bursts(&log).is_empty());
}

#[test]
fn burst_flicker_in_a_repeated_clock_is_not_a_second_start() {
    let mut log = Log {
        samples: [1, 2, 3, 3, 3, 4].map(|t| sample(t, 1, FULL)).into(),
        ..Default::default()
    };
    for s in &mut log.samples[1..] {
        s.action[0] = "CmnActBurst".into();
    }
    log.samples[3].action[0] = "CmnActStand".into();
    assert_eq!(bursts(&log), [1]);
}
