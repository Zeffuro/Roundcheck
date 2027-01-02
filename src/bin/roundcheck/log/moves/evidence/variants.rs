pub(crate) mod trails;

use super::{Log, Tick, fighter_name, label, usage};
use crate::log::review;
use roundcheck::Notation;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const BASIS: &str = concat!(
    "Variant groups partition selected recognized families. Previous state means an adjacent observed route. ",
    "Shared clock route means one ordered change from the preceding move to the family within the previous clock. ",
    "An ordered dash to dash stop can precede a shared-clock 4D+Dash throw press. ",
    "transitionSampleIndex marks the first such family sample when it precedes the counted start. ",
    "Start input means a single fresh, facing-relative press on the start tick. ",
    "For Jam, a fresh neutral button on release after two down taps during uninterrupted movement is marked doubleDown. ",
    "A fresh Draw press can follow a movement-only clock with a complete 214 motion. ",
    "Diagonal press means a fresh press on the diagonal of an observed quarter circle, held for up to three ticks before reaching horizontal at the start. ",
    "Button edge means one fresh attack at the start or in the preceding eight ticks with stable facing. ",
    "Grounded Chant also accepts one earlier press in a complete 236 motion during uninterrupted 2S or 2H within the 16-tick trail. ",
    "matchedInput is the first compatible direction and button during that press, including Dash if held. ",
    "freshPressOffsets and matchedInputOffset count ticks back from the counted start. previousClockStates lists up to four successive states on a mixed clock. ",
    "observedPattern is a separate input-only clue in an unresolved example. A full motion, two down taps or a held directional Dust chord can coexist with an intervening move. ",
    "These observations do not confirm the executed variant. ",
    "Unresolved starts retain the family. Examples include up to 15 preceding relative inputs, oldest first, ending on the start tick."
);
pub(super) const MAX_EXAMPLES: usize = 16;
const BUFFER: usize = 8;
const ATTACKS: u16 = 0x1f0;
const DUST: u16 = 0x100;
const DASH: u16 = 0x400;

enum Family {
    Route(&'static [&'static str]),
    Press(&'static [&'static str]),
    QuarterCircle(&'static [&'static str]),
}

fn family(fighter: Option<&str>, state: &str) -> Option<Family> {
    use Family::{Press, QuarterCircle, Route};
    Some(match (fighter, state) {
        (_, "NmlAtkThrow" | "NmlAtkAirThrow") => Press(&["4D", "6D"]),
        (Some("Faust"), "Kuebiko") => QuarterCircle(&["4P", "4K", "4S"]),
        (Some("May"), "Arisugawa") => QuarterCircle(&["4P", "4K"]),
        (Some("Jam"), "USG_Special_04") => Press(&["2K", "2S", "2H"]),
        (Some("Asuka"), "PhysicalLaw") => Press(&["2P", "2K"]),
        (Some("Asuka"), "ASK_Ultimate1") => Press(&["6P", "6K"]),
        (Some("Asuka"), "Magic" | "Magic_air") => QuarterCircle(&["6P", "6K", "6S", "6H"]),
        (Some("Asuka"), "Draw_or_Discard" | "Draw_or_Discard_air") => {
            QuarterCircle(&["4P", "4K", "4S", "4H"])
        }
        (Some("Slayer"), "sly_SP_05" | "sly_SP_06" | "sly_SP_07" | "sly_SP_08") => {
            Route(&["sly_SP_03", "sly_SP_04"])
        }
        (Some("May"), "IrukasanJump") => Route(&["IrukasanYokoC", "IrukasanYokoD"]),
        (Some("Elphelt"), "ELP_Special3_Chudan_2nd" | "ELP_Special3_Gedan_2nd") => {
            Route(&["ELP_Special3_Chudan", "ELP_Special3_Gedan"])
        }
        _ => return None,
    })
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Evidence<'a> {
    Previous {
        parent: &'a str,
        name: String,
        shared: bool,
    },
    Input(String),
    DoubleDown(String),
    Diagonal(String, String),
    Edge(String, String),
    Unresolved(&'static str),
}

#[derive(Default)]
struct Details<'a> {
    transition: Option<usize>,
    offsets: Option<Vec<usize>>,
    competing: Option<&'a str>,
    matched_offset: Option<usize>,
}

// A single input clock can span several consecutive game frames.
fn connected(log: &Log, previous: &Tick<'_>, start: &Tick<'_>) -> bool {
    previous.clock.checked_add(1) == Some(start.clock)
        && log.samples[previous.index..=start.index]
            .windows(2)
            .all(|pair| pair[0].round == pair[1].round && review::adjacent(&pair[0], &pair[1]))
}

// Require the same parent before and inside the mixed clock, then only the counted state.
fn shared_transition(log: &Log, seat: usize, ticks: &[Tick<'_>], index: usize) -> Option<usize> {
    let prior = &ticks[index.checked_sub(2)?];
    let previous = &ticks[index - 1];
    let start = &ticks[index];
    let state = start.action?;
    let parent = previous.sample.action[seat].as_str();
    if prior.clock == 0 || prior.conflict || parent == state || !connected(log, prior, previous) {
        return None;
    }
    let dash_stop = state == "NmlAtkThrow"
        && parent == "CmnActFDashStop"
        && prior.input() == Some(4 | DASH)
        && previous.input() == Some(4 | DASH | DUST)
        && log.samples[prior.index..previous.index]
            .chunk_by(|a, b| a.action[seat] == b.action[seat])
            .map(|run| run[0].action[seat].as_str())
            .eq(["CmnActFDash", "CmnActFDashStop"]);
    if prior.action != Some(parent) && !dash_stop {
        return None;
    }
    let rows = &log.samples[previous.index..start.index];
    let split = rows.iter().take_while(|s| s.action[seat] == parent).count();
    (split > 0 && split < rows.len() && rows[split..].iter().all(|s| s.action[seat] == state))
        .then_some(previous.index + split)
}

fn button_edge<'a>(
    log: &'a Log,
    seat: usize,
    allowed: &[&str],
    ticks: &[Tick<'_>],
    index: usize,
    details: &mut Details<'a>,
) -> Evidence<'a> {
    let Some(first) = index.checked_sub(BUFFER + 1) else {
        return Evidence::Unresolved("Incomplete press window");
    };
    let start = &ticks[index];
    let mut inputs = [0; BUFFER + 2];
    for (i, tick) in ticks[first..=index].iter().enumerate() {
        let Some(input) = tick.input() else {
            return Evidence::Unresolved("Incomplete press window");
        };
        if i > 0 && !connected(log, &ticks[first + i - 1], tick) {
            return Evidence::Unresolved("Incomplete press window");
        }
        if tick.facing != start.facing {
            return Evidence::Unresolved("Facing changed in press window");
        }
        inputs[i] = input;
    }
    let offsets = details.offsets.insert(
        inputs
            .windows(2)
            .enumerate()
            .filter_map(|(i, pair)| (pair[1] & !pair[0] & ATTACKS != 0).then_some(BUFFER - i))
            .collect(),
    );
    let &[offset] = offsets.as_slice() else {
        return Evidence::Unresolved(if offsets.is_empty() {
            "No fresh attack in window"
        } else {
            "Multiple fresh presses"
        });
    };
    let press = index - offset;
    let input = inputs[press - first];
    let button = input & ATTACKS;
    if !button.is_power_of_two() {
        return Evidence::Unresolved("Attack chord");
    }
    let transition = details.transition.unwrap_or(start.index);
    let prior = ticks[press].index - 1;
    if prior >= transition {
        return Evidence::Unresolved("Press after observed transition");
    }
    let action = &log.samples[prior].action[seat];
    if let Some(other) = log.samples[prior + 1..transition]
        .iter()
        .map(|s| s.action[seat].as_str())
        .find(|&state| state != action)
    {
        details.competing = Some(other);
        return Evidence::Unresolved("Intervening action");
    }
    let mut matched = None;
    let mut matched_offset = None;
    let end = if details.transition.is_some() {
        index - 1
    } else {
        index
    };
    for (delta, &held) in inputs[press - first..=end - first].iter().enumerate() {
        if held & button == 0 {
            break;
        }
        if held & !(15 | button | DASH) != 0 {
            return Evidence::Unresolved("Additional button");
        }
        let relative = Notation::Numpad.describe(held & !DASH);
        if allowed.contains(&relative.as_str()) {
            if matched.is_some_and(|m| m & 15 != held & 15) {
                return Evidence::Unresolved("Competing directions");
            }
            matched.get_or_insert(held);
            matched_offset.get_or_insert(offset - delta);
        }
    }
    if let Some(held) = matched {
        details.matched_offset = matched_offset;
        Evidence::Edge(
            Notation::Numpad.describe(input),
            Notation::Numpad.describe(held),
        )
    } else {
        Evidence::Unresolved("No matching family input during press")
    }
}

fn diagonal_press(log: &Log, ticks: &[Tick<'_>], index: usize, input: u16) -> Option<String> {
    let diagonal = match input & 15 {
        4 => 1,
        6 => 3,
        _ => return None,
    };
    let pressed = diagonal | (input & !15);
    let mut before_press = false;
    for i in (index.saturating_sub(15)..index).rev() {
        let tick = &ticks[i];
        if tick.facing != ticks[index].facing
            || tick.action != ticks[index - 1].action
            || !connected(log, tick, &ticks[i + 1])
        {
            return None;
        }
        match tick.input()? {
            m if m == pressed && !before_press && index - i <= 3 => {}
            m if m == diagonal && i + 1 < index => before_press = true,
            2 if i + 1 < index => return Some(Notation::Numpad.describe(pressed)),
            _ => return None,
        }
    }
    None
}

fn identify<'a>(
    log: &'a Log,
    seat: usize,
    family: &Family,
    ticks: &[Tick<'a>],
    index: usize,
    details: &mut Details<'a>,
) -> Evidence<'a> {
    let start = &ticks[index];
    let Some(previous) = ticks[..index].last() else {
        return Evidence::Unresolved("Missing previous tick");
    };
    if start.conflict || previous.conflict || start.action.is_none() {
        return Evidence::Unresolved("Conflicting observations");
    }
    if previous.clock == 0 || !connected(log, previous, start) || previous.action == start.action {
        return Evidence::Unresolved("No continuous transition");
    }
    if previous.action.is_none() {
        details.transition = shared_transition(log, seat, ticks, index);
        if details.transition.is_none() {
            if start.action == Some("Draw_or_Discard")
                && let Some(input) = trails::draw_after_movement(log, seat, family, ticks, index)
            {
                return Evidence::Input(input);
            }
            return Evidence::Unresolved("Conflicting observations");
        }
    }
    match family {
        Family::Route(parents) => {
            let parent = previous.sample.action[seat].as_str();
            if parents.contains(&parent)
                && let Some(name) = label(log.characters.map(|ids| ids[seat]), parent)
            {
                Evidence::Previous {
                    parent,
                    name,
                    shared: details.transition.is_some(),
                }
            } else {
                Evidence::Unresolved("No matching preceding move")
            }
        }
        Family::Press(allowed) | Family::QuarterCircle(allowed) => {
            if details.transition.is_none()
                && start.facing == previous.facing
                && let (Some(input), Some(held)) = (start.input(), previous.input())
                && let relative = Notation::Numpad.describe(input)
                && allowed.contains(&relative.as_str())
            {
                if input & held & !15 == 0 {
                    return Evidence::Input(relative);
                }
                if matches!(family, Family::QuarterCircle(_))
                    && let Some(press) = diagonal_press(log, ticks, index, input)
                {
                    return Evidence::Diagonal(press, relative);
                }
            }
            if start.action == Some("USG_Special_04")
                && details.transition.is_none()
                && let Some(input) = trails::double_down(log, seat, family, ticks, index)
            {
                return Evidence::DoubleDown(input);
            }
            if start.action == Some("Magic")
                && details.transition.is_none()
                && let Some(edge) = trails::earlier_chant(log, family, ticks, index, details)
            {
                return edge;
            }
            button_edge(log, seat, allowed, ticks, index, details)
        }
    }
}

fn example(
    log: &Log,
    seat: usize,
    sample: u32,
    ticks: &[Tick<'_>],
    index: usize,
    details: Details<'_>,
) -> Value {
    let tick = &ticks[index];
    let inputs = trails::history(log, ticks, index)
        .into_iter()
        .map(|key| Notation::Numpad.describe(key))
        .collect::<Vec<_>>();
    let mut example = json!({
        "sampleIndex": sample, "gameFrame": log.samples[sample as usize].frame,
        "inputFrame0": tick.mask.and_then(|_| tick.clock.checked_sub(1)),
        "relativeInputs": inputs,
    });
    if let Some(transition) = details.transition {
        example["transitionSampleIndex"] = json!(transition);
    } else if let Some(previous) = ticks[..index].last()
        && previous.action.is_none()
    {
        let states = log.samples[previous.index..tick.index]
            .chunk_by(|a, b| a.action[seat] == b.action[seat])
            .take(4)
            .map(|run| &run[0].action[seat])
            .collect::<Vec<_>>();
        example["previousClockStates"] = json!(states);
    }
    if let Some(offsets) = details.offsets {
        example["freshPressOffsets"] = json!(offsets);
        if let Some(offset) = details.matched_offset {
            example["matchedInputOffset"] = json!(offset);
        }
    }
    if let Some(state) = details.competing {
        example["interveningState"] = json!(state);
    }
    example
}

pub(super) fn groups(
    log: &Log,
    seat: usize,
    actions: &usage::Meter,
    ticks: &[Tick<'_>],
) -> Vec<Value> {
    let mut groups = Vec::new();
    let id = log.characters.map(|ids| ids[seat]);
    if ticks.first().is_none_or(|t| t.sample.observed.is_none()) {
        return groups;
    }
    for row in &actions.rows {
        let state = row.label.as_str();
        let Some(family) = family(fighter_name(id), state) else {
            continue;
        };
        let Some(name) = label(id, state) else {
            continue;
        };
        let mut counts = BTreeMap::<_, (usize, Vec<Value>)>::new();
        for &sample in &row.indices {
            let index = ticks.partition_point(|t| t.index <= sample as usize) - 1;
            let mut details = Details::default();
            let evidence = identify(log, seat, &family, ticks, index, &mut details);
            let unresolved = matches!(evidence, Evidence::Unresolved(_));
            let (starts, examples) = counts.entry(evidence).or_default();
            *starts += 1;
            if examples.len() < MAX_EXAMPLES {
                let mut ex = example(log, seat, sample, ticks, index, details);
                if unresolved && let Some(pattern) = trails::pattern(log, &family, ticks, index) {
                    ex["observedPattern"] = json!(pattern);
                }
                examples.push(ex);
            }
        }
        for (evidence, (starts, examples)) in counts {
            let mut group = json!({
                "state": state, "family": name, "starts": starts,
                "omittedExamples": starts - examples.len(), "examples": examples,
            });
            match evidence {
                Evidence::Previous {
                    parent,
                    name,
                    shared,
                } => {
                    group["basis"] = if shared {
                        json!("sharedClockRoute")
                    } else {
                        json!("previousState")
                    };
                    group["previousState"] = json!(parent);
                    group["previousMove"] = json!(name);
                }
                Evidence::Input(input) => {
                    group["basis"] = json!("startInput");
                    group["startInput"] = json!(input);
                }
                Evidence::DoubleDown(input) => {
                    group["basis"] = json!("doubleDown");
                    group["startInput"] = json!(input);
                }
                Evidence::Diagonal(press, input) => {
                    group["basis"] = json!("diagonalPress");
                    group["pressInput"] = json!(press);
                    group["startInput"] = json!(input);
                }
                Evidence::Edge(press, matched) => {
                    group["basis"] = json!("buttonEdge");
                    group["pressInput"] = json!(press);
                    group["matchedInput"] = json!(matched);
                }
                Evidence::Unresolved(reason) => {
                    group["basis"] = json!("unresolved");
                    group["reason"] = json!(reason);
                }
            }
            groups.push(group);
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::super::{extract, tests::observed};
    use super::*;

    fn report(id: u8, rows: &[(u32, u16, &str)]) -> Value {
        let mut log = observed(rows);
        log.characters = Some([6, id]);
        extract(&log, [None, None])["seats"][1].take()
    }

    #[test]
    fn routes_split_a_single_family_without_promoting_inputs_or_repeating_holds() {
        let rows = [
            (1, 0, "sly_SP_03"),
            (2, 0, "sly_SP_05"),
            (2, 0, "sly_SP_05"),
            (3, 0, "sly_SP_05"),
            (4, 0, "sly_SP_04"),
            (5, 0, "sly_SP_05"),
            (6, 0, "CmnActStand"),
            (7, 16, "sly_SP_05"),
        ];
        let seat = report(27, &rows);
        let groups = seat["variantGroups"].as_array().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0]["previousMove"], "214P  Dandy Step P");
        assert_eq!(groups[1]["previousMove"], "214K  Dandy Step K");
        assert_eq!(groups[1]["examples"][0]["sampleIndex"], 5);
        assert_eq!(groups[2]["basis"], "unresolved");
        for g in groups {
            assert_eq!(g["family"], "214P/K~P  Pilebunker");
            assert_eq!(g["starts"], 1);
        }
        assert_eq!(seat["unmappedStarts"], 0);
        assert_eq!(report(1, &rows)["variantGroups"], json!([]));
    }

    #[test]
    fn mirrored_start_inputs_remain_observations_and_respect_the_family_buttons() {
        let seat = report(
            6,
            &[
                (1, 2, "CmnActStand"),
                (2, 10, "CmnActStand"),
                (3, 72, "Kuebiko"),
                (4, 0, "CmnActStand"),
                (5, 136, "Kuebiko"),
            ],
        );
        let groups = &seat["variantGroups"];
        assert_eq!(groups[0]["basis"], "startInput");
        assert_eq!(groups[0]["startInput"], "4S");
        assert_eq!(groups[0]["family"], "214P/K/S  Scarecrow");
        assert_eq!(
            groups[0]["examples"][0]["relativeInputs"],
            json!(["2", "1", "4S"])
        );
        assert_eq!(groups[0]["examples"][0]["inputFrame0"], 2);
        assert_eq!(groups[1]["basis"], "unresolved");
        assert!(groups[1]["startInput"].is_null());
    }

    #[test]
    fn diagonal_press_requires_a_clean_quarter_circle_and_a_short_single_hold() {
        let stand = "CmnActStand";
        let rows = [
            (1, 2, stand),
            (2, 6, stand),
            (3, 38, stand),
            (4, 36, "Magic"),
        ];
        let seat = report(23, &rows);
        let group = &seat["variantGroups"][0];
        assert_eq!(group["basis"], "diagonalPress");
        assert_eq!(group["pressInput"], "3K");
        assert_eq!(group["startInput"], "6K");
        assert_eq!(group["family"], "236X  Chant");
        for (i, mask) in [(0, 0), (0, 34), (1, 54), (2, 36), (2, 54)] {
            let mut bad = rows;
            bad[i].1 = mask;
            assert_eq!(report(23, &bad)["variantGroups"][0]["basis"], "unresolved");
        }
        let long = [
            (1, 2, stand),
            (2, 38, stand),
            (3, 38, stand),
            (4, 38, stand),
            (5, 38, stand),
            (6, 36, "Magic"),
        ];
        assert_eq!(report(23, &long)["variantGroups"][0]["basis"], "unresolved");
    }

    #[test]
    fn conflicts_gaps_held_buttons_chords_and_crossups_leave_the_start_unresolved() {
        for case in 0..11 {
            let mut log = observed(&[
                (1, 0, "CmnActStand"),
                (2, 0, "CmnActStand"),
                (3, 260, "NmlAtkThrow"),
            ]);
            match case {
                0 => log.samples[1].masks[1] = Some(260),
                1 => log.samples[2].masks[1] = Some(276),
                2 => log.samples[2].round += 1,
                3 => log.samples[2].observed.as_mut().unwrap().facing[1] = 0,
                4 => log.samples[2].observed.as_mut().unwrap().clocks = [4, 4],
                5 => log.samples[2].observed.as_mut().unwrap().clocks = [4, 3],
                6 => log.samples[2].frame += 1,
                7 => {
                    log.samples[0].observed.as_mut().unwrap().clocks = [2, 2];
                    log.samples[0].action[1] = "CmnActJump".into();
                }
                8 => {
                    log.samples[0].observed.as_mut().unwrap().clocks = [2, 2];
                    log.samples[0].masks[1] = Some(16);
                }
                9 => log.samples[1].masks[1] = Some(3),
                _ => {
                    log.samples.remove(0);
                    log.samples[0].observed.as_mut().unwrap().clocks = [0, 0];
                    log.samples[1].observed.as_mut().unwrap().clocks = [1, 1];
                }
            }
            let seat = &extract(&log, [None, None])["seats"][1];
            assert_eq!(seat["variantGroups"][0]["basis"], "unresolved", "{case}");
            assert_eq!(seat["variantGroups"][0]["starts"], 1);
        }
    }

    #[test]
    fn external_names_and_masks_do_not_establish_a_variant() {
        let csv = b"qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act,p1_rec
1,60,1,7,420,420,CmnActStand,CmnActStand,0
2,60,1,8,420,420,NmlAtkThrow,CmnActStand,264";
        let log = crate::log::parse(csv, true).unwrap();
        assert_eq!(usage::analyze(&log).moves[0].total, 1);
        assert_eq!(
            extract(&log, [None, None])["seats"][0]["variantGroups"],
            json!([])
        );
    }

    #[test]
    fn a_repeated_clock_can_span_frames_and_examples_stay_bounded() {
        let mut rows = vec![
            (1, 0, "CmnActStand"),
            (1, 0, "CmnActStand"),
            (2, 264, "NmlAtkAirThrow"),
        ];
        for n in 1..=MAX_EXAMPLES as u32 {
            rows.extend([
                (2 * n + 1, 0, "CmnActJump"),
                (2 * n + 2, 264, "NmlAtkAirThrow"),
            ]);
        }
        let mut log = observed(&rows);
        log.samples[0].frame -= 1;
        let seat = &extract(&log, [None, None])["seats"][1];
        let group = &seat["variantGroups"][0];
        assert_eq!(group["startInput"], "4D");
        assert_eq!(group["starts"], MAX_EXAMPLES + 1);
        assert_eq!(group["omittedExamples"], 1);
        assert_eq!(group["examples"].as_array().unwrap().len(), MAX_EXAMPLES);
        assert_eq!(group["examples"][0]["sampleIndex"], 2);
        assert_eq!(seat["omittedExamples"], 0);
        assert_eq!(usage::analyze(&log).moves[1].total, MAX_EXAMPLES + 1);
    }
}
