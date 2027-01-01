use super::{Log, extract, tests::observed, usage};
use serde_json::{Value, json};

const STAND: &str = "CmnActStand";
const THROW: &str = "NmlAtkThrow";

fn group(log: &Log) -> Value {
    let mut report = extract(log, [None, None]);
    let groups = report["seats"][1]["variantGroups"].as_array_mut().unwrap();
    assert_eq!(groups.len(), 1);
    groups.pop().unwrap()
}

fn buffered() -> Log {
    let mut rows = (1..=10).map(|t| (t, 0, STAND)).collect::<Vec<_>>();
    rows[1].1 = 256;
    rows[2].1 = 260;
    rows[9].2 = THROW;
    observed(&rows)
}

#[test]
fn one_buffered_edge_can_reach_a_direction_then_release_before_the_start() {
    let mut log = buffered();
    let g = group(&log);
    assert_eq!(g["basis"], "buttonEdge");
    assert_eq!(g["pressInput"], "5D");
    assert_eq!(g["matchedInput"], "6D");
    let ex = &g["examples"][0];
    assert_eq!(ex["freshPressOffsets"], json!([8]));
    assert_eq!(ex["matchedInputOffset"], 7);
    let trace = super::timeline(&log, 1, &usage::analyze(&log).actions[1]);
    assert_eq!(trace[0].press_ticks_before_start, Some(8));
    assert_eq!(trace[0].match_ticks_before_start, Some(7));
    assert!(trace[0].evidence.contains("5D (−8)") && trace[0].evidence.contains("6D (−7)"));
    assert_eq!(ex["sampleIndex"], 9);
    assert_eq!(ex["relativeInputs"][9], "5");
    assert_eq!(usage::analyze(&log).moves[1].total, 1);

    log.samples[2].masks[1] = Some(4);
    assert_eq!(
        group(&log)["reason"],
        "No matching family input during press"
    );
    log.samples[0].masks[1] = Some(256);
    assert_eq!(group(&log)["reason"], "No fresh attack in window");
}

#[test]
fn dash_is_preserved_and_other_modifiers_cannot_supply_a_family_input() {
    let mut log = buffered();
    log.samples[1].masks[1] = Some(0);
    log.samples[2].masks[1] = Some(0);
    log.samples[8].masks[1] = Some(0x400);
    log.samples[9].masks[1] = Some(0x508);
    let g = group(&log);
    assert_eq!(g["pressInput"], "4D+Dash");
    assert_eq!(g["matchedInput"], "4D+Dash");
    assert_eq!(g["examples"][0]["freshPressOffsets"], json!([0]));
    for modifier in [0x200, 0x800, 0x1000, 0x8000] {
        log.samples[9].masks[1] = Some(264 | modifier);
        assert_eq!(group(&log)["reason"], "Additional button");
    }
}

#[test]
fn competing_buttons_represses_directions_and_actions_remain_visible() {
    let mut log = buffered();
    log.samples[1].masks[1] = Some(264);
    assert_eq!(group(&log)["reason"], "Competing directions");
    log.samples[1].masks[1] = Some(276);
    assert_eq!(group(&log)["reason"], "Attack chord");
    log.samples[1].masks[1] = Some(260);
    for other in [16, 260] {
        log.samples[7].masks[1] = Some(other);
        let g = group(&log);
        assert_eq!(g["reason"], "Multiple fresh presses");
        assert_eq!(g["examples"][0]["freshPressOffsets"], json!([8, 2]));
    }
    log.samples[7].masks[1] = Some(0);
    log.samples[1].action[1] = "NmlAtk2E".into();
    let g = group(&log);
    assert_eq!(g["reason"], "Intervening action");
    assert_eq!(g["examples"][0]["interveningState"], "NmlAtk2E");
}

#[test]
fn a_clean_press_needs_continuous_agreeing_clocks_and_facing() {
    for case in 0..8 {
        let mut log = buffered();
        let mid = &mut log.samples[4];
        let observed = mid.observed.as_mut().unwrap();
        match case {
            0 => observed.facing[1] = 0,
            1 => observed.clocks[0] += 1,
            2 => mid.frame += 1,
            3 => mid.round += 1,
            4 => mid.masks[1] = Some(3),
            5 => observed.clocks = [4, 4],
            6 => log.samples[0].observed.as_mut().unwrap().clocks = [0, 0],
            _ => {
                log.samples.remove(0);
            }
        }
        assert_eq!(group(&log)["basis"], "unresolved", "{case}");
    }
}

#[test]
fn a_mixed_clock_requires_one_ordered_route_continuing_into_the_counted_start() {
    let parent = "sly_SP_03";
    let follow = "sly_SP_05";
    let mut log = observed(&[
        (1, 0, parent),
        (2, 0, parent),
        (2, 0, follow),
        (2, 0, follow),
        (3, 0, follow),
    ]);
    log.characters = Some([6, 27]);
    let g = group(&log);
    assert_eq!(g["basis"], "sharedClockRoute");
    assert_eq!(g["previousState"], parent);
    assert_eq!(g["previousMove"], "214P  Dandy Step P");
    assert_eq!(g["examples"][0]["transitionSampleIndex"], 2);
    let trace = super::timeline(&log, 1, &usage::analyze(&log).actions[1]);
    assert_eq!(trace[0].transition_sample_index, Some(2));
    assert!(trace[0].evidence.contains("previous tick"));
    assert_eq!(g["examples"][0]["sampleIndex"], 4);
    assert_eq!(usage::analyze(&log).moves[1].total, 2);
    for (i, state) in [(0, "sly_SP_04"), (2, STAND), (3, parent)] {
        let old = std::mem::replace(&mut log.samples[i].action[1], state.into());
        let g = group(&log);
        assert_eq!(g["reason"], "Conflicting observations");
        assert!(g["examples"][0]["previousClockStates"].is_array());
        log.samples[i].action[1] = old;
    }
    log.samples[2].masks[1] = Some(16);
    assert_eq!(group(&log)["reason"], "Conflicting observations");
}

#[test]
fn a_late_press_or_direction_cannot_explain_an_earlier_shared_clock_transition() {
    let mut rows = (1..=8).map(|t| (t, 0, STAND)).collect::<Vec<_>>();
    rows.extend([(9, 260, STAND), (9, 260, THROW), (10, 260, THROW)]);
    let mut log = observed(&rows);
    let g = group(&log);
    assert_eq!(g["basis"], "buttonEdge");
    assert_eq!(g["examples"][0]["transitionSampleIndex"], 9);
    assert_eq!(g["examples"][0]["sampleIndex"], 10);
    assert_eq!(g["examples"][0]["freshPressOffsets"], json!([1]));
    for mask in [256, 0] {
        log.samples[8].masks[1] = Some(mask);
        log.samples[9].masks[1] = Some(mask);
        assert_eq!(group(&log)["basis"], "unresolved");
    }
}
