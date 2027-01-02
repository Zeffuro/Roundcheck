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

#[test]
fn jam_requires_two_clean_down_taps_before_the_neutral_button() {
    let mut rows = (1..=16).map(|t| (t, 0, STAND)).collect::<Vec<_>>();
    for t in [4, 5, 6, 12, 13, 14] {
        rows[t] = (t as u32 + 1, 2, "CmnActStand2Crouch");
    }
    rows[15] = (16, 32, "USG_Special_04");
    let mut log = observed(&rows);
    log.characters = Some([6, 32]);
    let g = group(&log);
    assert_eq!(g["basis"], "doubleDown");
    assert_eq!(g["startInput"], "5K");
    for (i, key, action) in [
        (9, 0, "NmlAtk2A"),
        (15, 96, "USG_Special_04"),
        (9, 2, STAND),
    ] {
        let mut bad = observed(&rows);
        bad.characters = log.characters;
        bad.samples[i].masks[1] = Some(key);
        bad.samples[i].action[1] = action.into();
        assert_eq!(group(&bad)["basis"], "unresolved");
    }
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

fn asuka(keys: &[u16; 16], normal: &'static str) -> Log {
    let mut rows: Vec<_> = (1..=16)
        .zip(keys)
        .map(|(t, &key)| (t, key, normal))
        .collect();
    rows[15].2 = "Magic";
    let mut log = observed(&rows);
    log.characters = Some([6, 23]);
    log
}

#[test]
fn earlier_chant_requires_one_complete_motion_during_the_same_normal() {
    let keys = [2, 2, 18, 22, 20, 20, 20, 4, 0, 0, 0, 0, 0, 0, 0, 0];
    let log = asuka(&keys, "NmlAtk2C");
    let g = group(&log);
    assert_eq!(g["basis"], "buttonEdge");
    assert_eq!(g["pressInput"], "2P");
    assert_eq!(g["matchedInput"], "6P");
    assert_eq!(g["examples"][0]["freshPressOffsets"], json!([13]));
    assert_eq!(g["examples"][0]["matchedInputOffset"], 11);
    let trace = super::timeline(&log, 1, &usage::analyze(&log).actions[1]);
    assert_eq!(trace[0].press_ticks_before_start, Some(13));
    assert_eq!(trace[0].match_ticks_before_start, Some(11));
    assert!(!trace[0].unresolved);

    let diagonal = [2, 2, 2, 6, 22, 20, 20, 20, 20, 0, 0, 0, 0, 0, 0, 0];
    let g = group(&asuka(&diagonal, "NmlAtk2C"));
    assert_eq!(g["pressInput"], "3P");
    assert_eq!(g["examples"][0]["matchedInputOffset"], 10);
    let kick = [2, 2, 2, 2, 2, 34, 34, 38, 36, 36, 36, 4, 4, 4, 4, 4];
    let g = group(&asuka(&kick, "NmlAtk2D"));
    assert_eq!(g["matchedInput"], "6K");
    assert_eq!(g["examples"][0]["freshPressOffsets"], json!([10]));
    assert_eq!(g["examples"][0]["matchedInputOffset"], 7);

    for (i, mask) in [(0, 18), (2, 50), (3, 18), (3, 6), (4, 8), (9, 8)] {
        let mut bad = keys;
        bad[i] = mask;
        assert_eq!(group(&asuka(&bad, "NmlAtk2C"))["basis"], "unresolved");
    }
    for case in 0..6 {
        let mut bad = asuka(&keys, "NmlAtk2C");
        match case {
            0 => bad.samples[3].observed.as_mut().unwrap().facing[1] = 0,
            1 => bad.samples[3].observed.as_mut().unwrap().clocks = [4, 5],
            2 => bad.samples[4].round += 1,
            3 => bad.samples[5].frame += 1,
            4 => bad.samples[8].action[1] = STAND.into(),
            _ => bad.samples[15].action[1] = "Magic_air".into(),
        }
        assert_eq!(group(&bad)["basis"], "unresolved", "{case}");
    }
}

#[test]
fn a_mixed_movement_clock_can_precede_a_fresh_draw_but_not_supply_its_press() {
    let crouch = "CmnActStand2Crouch";
    let mut rows: Vec<_> = (1..=13).map(|t| (t, 2, crouch)).collect();
    rows.extend([
        (14, 10, crouch),
        (15, 8, crouch),
        (15, 8, "CmnActCrouch2Stand"),
        (15, 8, "CmnActBWalk"),
        (16, 24, "Draw_or_Discard"),
    ]);
    let mut log = observed(&rows);
    log.characters = Some([6, 23]);
    let g = group(&log);
    assert_eq!(g["basis"], "startInput");
    assert_eq!(g["startInput"], "4P");
    let ex = &g["examples"][0];
    assert_eq!(ex["sampleIndex"], 17);
    assert!(ex["transitionSampleIndex"].is_null());
    assert_eq!(
        ex["previousClockStates"],
        json!([crouch, "CmnActCrouch2Stand", "CmnActBWalk"])
    );
    for case in 0..5 {
        let mut bad = observed(&rows);
        bad.characters = log.characters;
        match case {
            0 => bad.samples[15].action[1] = "NmlAtk2A".into(),
            1 => bad.samples[13].masks[1] = Some(2),
            2 => bad.samples[14].masks[1] = Some(24),
            3 => bad.samples[17].masks[1] = Some(56),
            _ => {
                for s in &mut bad.samples[14..17] {
                    s.masks[1] = Some(24);
                }
            }
        }
        assert_eq!(group(&bad)["basis"], "unresolved", "{case}");
    }
}

#[test]
fn a_dash_stop_must_continue_into_the_clock_of_the_back_throw_press() {
    let dash = "CmnActFDash";
    let stop = "CmnActFDashStop";
    let mut rows: Vec<_> = (1..=7).map(|t| (t, 0x400, dash)).collect();
    rows.extend([
        (8, 0x408, dash),
        (8, 0x408, stop),
        (9, 0x508, stop),
        (9, 0x508, THROW),
        (10, 0x109, THROW),
    ]);
    let g = group(&observed(&rows));
    assert_eq!(g["basis"], "buttonEdge");
    assert_eq!(g["matchedInput"], "4D+Dash");
    assert_eq!(g["examples"][0]["transitionSampleIndex"], 10);
    assert_eq!(g["examples"][0]["sampleIndex"], 11);
    assert_eq!(g["examples"][0]["matchedInputOffset"], 1);
    for (i, state) in [(7, STAND), (8, dash), (9, dash), (9, STAND)] {
        let mut bad = observed(&rows);
        bad.samples[i].action[1] = state.into();
        assert_eq!(group(&bad)["basis"], "unresolved");
    }
    let mut bad = observed(&rows);
    bad.samples[8].masks[1] = Some(0x508);
    assert_eq!(group(&bad)["basis"], "unresolved");
}
