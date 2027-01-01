use super::*;
use crate::ui::observations;

pub(super) fn observed(n: usize) -> log::Log {
    let mut csv = String::from(
        "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs",
    );
    for i in 0..n {
        csv.push_str(&format!(
            "\n1,{i},{i},{i},0,0,0,0,0,0,0,0,0,1,0,15000,0,15000,420,420,CmnActStand,CmnActStand"
        ));
    }
    let mut log = log::parse(csv.as_bytes(), true).unwrap();
    log.characters = Some([1, 5]);
    log.replay_id = Some("paired".into());
    log
}

fn events(cache: &Cache) -> Vec<(usize, usize, Kind)> {
    cache
        .pins
        .iter()
        .map(|p| (p.index, p.seat, p.kind))
        .collect()
}

#[test]
fn round_counter_changes_on_ko_before_refill() {
    let mut log = observed(10);
    for s in &mut log.samples[1..3] {
        s.action = ["CmnActEntryWait".into(), "CmnActEntryWait".into()];
    }
    log.samples[3].action[0] = "NmlAtk5A".into();
    for s in &mut log.samples[4..] {
        s.round = 2;
    }
    for s in &mut log.samples[4..7] {
        s.hp = Some([420, 0]);
    }
    let cache = Cache::new(&log);
    assert_eq!(cache.kos, [4]);
    assert_eq!(cache.score, None);
    assert_eq!(
        crate::ui::review::score_label(&cache, &log, 0),
        "KO count 1-0   Partial"
    );
    assert_eq!(
        crate::ui::review::score_label(&cache, &log, 1),
        "KO count 0-1   Partial"
    );
    assert_eq!(events(&cache), [(4, 0, Kind::Ko)]);
    assert_eq!(cache.rounds.len(), 2);
    assert_eq!(cache.rounds[0].samples, [0, 6]);
    assert_eq!(cache.rounds[1].samples, [7, 9]);
    assert_eq!(cache.shades.len(), 2);
    assert_eq!(cache.shades[0].frames, Some([0, 1]));
    assert_eq!(cache.shades[1].frames, Some([3, 5]));
    assert_eq!(cache.last_move(0, 6), "5P");
    assert_eq!(cache.last_move(0, 7), "unknown");
    log.samples[5].hp = Some([420, 420]);
    log.samples[6].hp = Some([420, 420]);
    log.samples[1].action[0] = "NmlAtk5A".into();
    let cache = Cache::new(&log);
    assert!(cache.shades.is_empty());
    assert!(cache.pins.is_empty());
}

#[test]
fn newly_identified_supers_create_one_pin_for_the_right_character() {
    for (fighter, state) in [
        (6, "SugoiNaNaNaNanigaDerukana"),
        (20, "KillMachine_Land"),
        (20, "LoopTheLoop"),
        (26, "ABA_ULT2"),
    ] {
        let mut log = observed(6);
        log.characters = Some([fighter, 1]);
        for s in &mut log.samples[1..4] {
            s.action = [state.into(), state.into()];
        }
        assert_eq!(events(&Cache::new(&log)), [(1, 0, Kind::Super)]);
    }
}

#[test]
fn exact_states_only_and_one_wall_event_across_phases() {
    let mut log = observed(17);
    for s in &mut log.samples[1..3] {
        s.action = ["DragonInstall".into(), "PotemkinBuster".into()];
    }
    for s in &mut log.samples[3..5] {
        s.action = ["WSB_Master_Wait".into(), "WSB_Slave_Slide".into()];
    }
    for s in &mut log.samples[5..7] {
        s.action = ["WSB_Master_Slide".into(), "WSB_Slave_Slide".into()];
    }
    for s in &mut log.samples[7..9] {
        s.action = ["RideTheLightning".into(), "CmnActBurst".into()];
    }
    for s in &mut log.samples[9..11] {
        s.action = ["RideTheLightningExe".into(), "DragonInstall".into()];
    }
    for s in &mut log.samples[11..13] {
        s.action = ["WSB_Master_Wait".into(), "CmnActBurstEnd".into()];
    }
    log.samples[13].action[0] = "SacredEdge".into();
    log.samples[15].action[1] = "Giganter".into();
    log.samples[16].action[1] = "Giganter".into();
    log.samples[16].observed.as_mut().unwrap().clocks = [16, 15];
    let cache = Cache::new(&log);
    assert_eq!(
        events(&cache),
        [
            (1, 0, Kind::Install),
            (3, 0, Kind::Wall),
            (7, 0, Kind::Super),
            (7, 1, Kind::Burst)
        ]
    );
    log.characters = None;
    assert_eq!(
        events(&Cache::new(&log)),
        [(3, 0, Kind::Wall), (7, 1, Kind::Burst)]
    );
}

#[test]
fn wall_transitions_require_a_matching_pair() {
    for phase in ["Up", "Down", "Bound", "Slide"] {
        let mut log = observed(8);
        for s in &mut log.samples[1..3] {
            s.action = ["WSB_Master_Wait".into(), format!("WSB_Slave_{phase}")];
        }
        for s in &mut log.samples[3..5] {
            s.action = [format!("WSB_Master_{phase}"), format!("WSB_Slave_{phase}")];
        }
        assert_eq!(events(&Cache::new(&log)), [(1, 0, Kind::Wall)]);
        for s in &mut log.samples[1..5] {
            s.action[1] = "WSB_Slave_Other".into();
        }
        assert!(events(&Cache::new(&log)).is_empty());
    }
}

#[test]
fn top_losses_require_persistent_hp_and_continuity() {
    let mut log = observed(10);
    for (s, v) in log
        .samples
        .iter_mut()
        .zip([420, 412, 395, 365, 345, 345, 145, 345, 80, 80])
    {
        s.hp = Some([v, 420]);
    }
    log.samples[7].hp = None;
    assert_eq!(
        events(&Cache::new(&log)),
        [
            (2, 0, Kind::Loss(17)),
            (3, 0, Kind::Loss(30)),
            (4, 0, Kind::Loss(20))
        ]
    );
    log.samples[7].hp = Some([345, 420]);
    log.samples[8].frame += 2;
    log.samples[9].frame += 2;
    assert_eq!(events(&Cache::new(&log)).len(), 3);
}

#[test]
fn clock_zero_gaps_and_unlinked_data_never_jump_to_replay() {
    let mut log = observed(9);
    let pin = |index| Pin {
        index,
        seat: 0,
        kind: Kind::Burst,
    };
    let mut axis = Axis {
        markers: None,
        first: 0,
        area: [8, 255, 336, 40],
        last: 6,
        replay: true,
    };
    assert!(axis.target(&log, pin(0)).is_none());
    assert!(axis.target(&log, pin(7)) == Some((6, Action::Jump(6))));
    assert!(axis.target(&log, pin(8)).is_none());
    log.samples[7].observed.as_mut().unwrap().clocks = [7, 6];
    assert!(axis.target(&log, pin(7)).is_none());
    log.replay_id = None;
    assert!(axis.target(&log, pin(2)).is_none());
    axis.replay = false;
    assert!(axis.target(&log, pin(2)) == Some((2, Action::LogJump(2))));
    let cache = Cache {
        pins: vec![pin(2), pin(2)],
        ..Default::default()
    };
    let boxes: Vec<_> = axis.layout(&log, &cache).map(|p| p.2).collect();
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0][1] + boxes[0][3] <= boxes[1][1]);
}

#[test]
fn unobserved_hp_and_tension_only_logs() {
    let log = log::parse(
        b"qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act
1,60,0,1,420,420,NmlAtk5A,0
2,60,0,2,395,420,CmnActBurst,0
3,60,0,3,395,420,CmnActBurst,0",
        true,
    )
    .unwrap();
    let cache = Cache::new(&log);
    assert!(cache.rounds.is_empty());
    assert_eq!(events(&cache), [(1, 0, Kind::Loss(25))]);
    assert_eq!(cache.last_move(0, 2), "5P");
    assert_eq!(cache.last_move(1, 2), "unknown");
    let mut log = observed(1);
    let s = &mut log.samples[0];
    s.hp = None;
    s.observed.as_mut().unwrap().tension_raw = [5000, 10001];
    assert_eq!(level(s, 0, false, 60), None);
    assert_eq!(level(s, 0, true, 60), Some(30));
    assert_eq!(level(s, 1, true, 60), Some(60));
    assert!(Cache::new(&log).pins.is_empty());
    assert!(Cache::new(&log::Log::default()).rounds.is_empty());
}

#[test]
#[ignore = "Set ROUNDCHECK_OBSERVED_CSV to a local paired observation"]
fn paired_observation() {
    let path = std::env::var_os("ROUNDCHECK_OBSERVED_CSV").unwrap();
    let log = observations::read_log(std::path::Path::new(&path)).unwrap();
    let id = log.replay_id.as_deref().unwrap();
    let cache = Cache::new(&log);
    assert!(!cache.pins.is_empty());
    for replay in [false, true] {
        let last = if replay {
            log.input_frame(id, log.samples.len() - 1).unwrap() as usize
        } else {
            log.samples.len() - 1
        };
        let axis = Axis {
            markers: None,
            first: 0,
            area: [
                12,
                29,
                if replay { 500 } else { 336 },
                if replay { 40 } else { 104 },
            ],
            last,
            replay,
        };
        for seat in 0..2 {
            let filtered = Axis {
                markers: Some(seat),
                ..axis
            };
            assert!(
                filtered
                    .layout(&log, &cache)
                    .all(|(p, _, _, _)| p.seat == seat)
            );
        }
        let mut hits = vec![(axis.area, Action::Seek)];
        for (pin, target, hit, action) in axis.layout(&log, &cache) {
            let s = &log.samples[pin.index];
            println!("{} f{} at {} {:?}", pin.description(), s.frame, target, hit);
            assert!(inside(
                axis.area,
                (hit[0] + hit[2] - 1, hit[1] + hit[3] - 1)
            ));
            hits.push((hit, action));
        }
        assert_eq!(hits.len(), cache.pins.len() + 1);
        for (b, action) in &hits[1..] {
            let center = (b[0] + b[2] / 2, b[1] + b[3] / 2);
            assert!(
                hits.iter()
                    .rev()
                    .find(|(b, _)| inside(*b, center))
                    .unwrap()
                    .1
                    == *action
            );
        }
    }
}
