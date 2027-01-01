#[cfg(test)]
mod variant_tests;
mod variants;
pub(crate) use variants::trails::{Trace, timeline};

use super::{fighter_name, hint, label};
use crate::{
    log::{Log, Sample, usage},
    matching,
    model::Runs,
    move_data,
    moves::Move,
};
use roundcheck::Notation;
use serde_json::{Value, json};

const LOOKBACK: usize = 24;
const MAX_STATES: usize = 256;
const MAX_EXAMPLES: usize = 512;

struct Tick<'a> {
    index: usize,
    sample: &'a Sample,
    clock: u32,
    mask: Option<u16>,
    facing: Option<u8>,
    action: Option<&'a str>,
    conflict: bool,
}

impl Tick<'_> {
    fn follows(&self, prev: &Tick<'_>) -> bool {
        self.sample.round == prev.sample.round
            && prev.clock.checked_add(1) == Some(self.clock)
            && matches!(
                self.sample.frame.checked_sub(prev.sample.frame),
                Some(0 | 1)
            )
    }

    fn input(&self) -> Option<u16> {
        let mask = self.mask?;
        let digit = match mask & 15 {
            0 => 5,
            1 => 8,
            2 => 2,
            4 => 4,
            5 => 7,
            6 => 1,
            8 => 6,
            9 => 9,
            10 => 3,
            _ => return None,
        };
        let direction = match self.facing? {
            0 => digit,
            _ => b"0321654987"[digit as usize] - b'0',
        };
        Some((mask & !15) | u16::from(direction))
    }
}

fn ticks(log: &Log, seat: usize) -> Vec<Tick<'_>> {
    let clock = |s: &Sample| s.observed.as_ref().map_or(s.frame, |o| o.clocks[seat]);
    let face = |s: &Sample| s.observed.as_ref().map(|o| o.facing[seat]);
    let mut index = 0;
    log.samples
        .chunk_by(|a, b| clock(a) == clock(b) && (a.observed.is_some() || a.round == b.round))
        .map(|group| {
            let first = &group[0];
            let conflict = group.iter().any(|s| {
                s.round != first.round
                    || s.masks[seat] != first.masks[seat]
                    || face(s) != face(first)
                    || s.observed
                        .as_ref()
                        .is_some_and(|o| o.clocks[0] != o.clocks[1])
            });
            let has_input = !conflict && (first.observed.is_none() || clock(first) != 0);
            let tick = Tick {
                index,
                sample: first,
                clock: clock(first),
                mask: has_input.then_some(first.masks[seat]).flatten(),
                facing: has_input.then_some(face(first)).flatten(),
                action: group
                    .iter()
                    .all(|s| s.action[seat] == first.action[seat])
                    .then_some(&first.action[seat]),
                conflict,
            };
            index += group.len();
            tick
        })
        .collect()
}

fn stance(fighter: Option<&str>, state: &str) -> (Option<&'static str>, &'static str) {
    match fighter {
        Some("A.B.A") if state.ends_with("_Moroha") => (Some("Jealous Rage"), "JR "),
        Some("Leo") if state.starts_with("Semuke") => (Some("Backturn"), "bt."),
        _ => (None, ""),
    }
}

struct Reference {
    prefix: String,
    rows: Vec<Move>,
}

impl Reference {
    fn new(rows: &[Move], prefix: String) -> Self {
        let rows = rows
            .iter()
            .filter(|m| m.input.len() <= 64 && m.name.len() <= 128)
            .filter_map(|m| {
                Some(Move {
                    input: m.input.strip_prefix(&prefix)?.into(),
                    name: m.name.clone(),
                    startup: String::new(),
                    active: String::new(),
                    recovery: String::new(),
                    on_block: String::new(),
                    damage: String::new(),
                })
            })
            .collect();
        Self { prefix, rows }
    }
}

fn window(ticks: &[Tick<'_>], index: usize, reference: &Reference) -> (Vec<Value>, Vec<Value>) {
    let rows = &reference.rows;
    let mut start = index;
    while start > index.saturating_sub(LOOKBACK) && ticks[start].follows(&ticks[start - 1]) {
        start -= 1;
    }
    let mut runs = Runs::new();
    let mut inputs = Vec::new();
    let mut candidates = Vec::new();
    let mut previous: Option<u16> = None;
    let mut facing = None;
    for tick in &ticks[start..=index] {
        if facing != tick.facing {
            runs.clear();
        }
        facing = tick.facing;
        let mask = tick.input();
        let pressed = mask.zip(previous).map(|(m, held)| m & !held & 0x1f0);
        let offset = ticks[index].clock - tick.clock;
        inputs.push(json!({
            "before": offset, "clock": tick.clock, "mask": tick.mask, "facing": tick.facing,
            "relative": mask.map(|m| Notation::Numpad.describe(m)), "newButtons": pressed,
            "conflict": tick.conflict,
        }));
        previous = mask;
        let Some(m) = mask else {
            runs.clear();
            candidates.clear();
            continue;
        };
        if let Some((_, end, last)) = runs.last_mut()
            && *last == m
        {
            *end = tick.clock + 1;
        } else {
            runs.push((tick.clock, tick.clock + 1, m));
        }
        if offset <= 8 && pressed.is_some_and(|p| p != 0) && !rows.is_empty() {
            for i in matching::oriented(&runs, tick.clock, rows, Some(0))
                .into_iter()
                .take(8)
            {
                candidates.push(json!({
                    "before": offset,
                    "input": format!("{}{}", reference.prefix, rows[i].input),
                    "name": rows[i].name,
                }));
            }
        }
    }
    (inputs, candidates)
}

fn snapshot(s: &Sample) -> Value {
    json!({
        "gameFrame": s.frame, "rawRound": s.round, "hp": s.hp,
        "observed": s.observed,
    })
}

fn example(
    log: &Log,
    seat: usize,
    ticks: &[Tick<'_>],
    sample_index: usize,
    reference: &Reference,
) -> Value {
    let s = &log.samples[sample_index];
    let index = ticks.partition_point(|t| t.index <= sample_index) - 1;
    let tick = &ticks[index];
    let (inputs, candidates) = window(ticks, index, reference);
    let previous = index
        .checked_sub(1)
        .map(|i| &ticks[i])
        .filter(|t| tick.follows(t));
    let mut end = index;
    while let Some(next) = ticks.get(end + 1)
        && next.follows(&ticks[end])
        && next.action == Some(&s.action[seat])
    {
        end += 1;
    }
    let next = ticks.get(end + 1).filter(|t| t.follows(&ticks[end]));
    let fighter = fighter_name(log.characters.map(|ids| ids[seat]));
    let previous_state = previous.and_then(|t| t.action);
    let input_frame = s
        .observed
        .as_ref()
        .filter(|o| o.clocks[0] == o.clocks[1])
        .and_then(|o| o.clocks[seat].checked_sub(1));
    json!({
        "sampleIndex": sample_index, "gameFrame": s.frame,
        "inputFrame0": input_frame,
        "previousStanceFromState": previous_state.and_then(|a| stance(fighter, a).0),
        "previousState": previous_state,
        "previous": previous.map(|t| snapshot(t.sample)),
        "start": snapshot(s), "last": snapshot(ticks[end].sample),
        "observedTicks": end - index + 1,
        "nextState": next.and_then(|t| t.action),
        "next": next.map(|t| snapshot(t.sample)),
        "inputs": inputs, "dustloopCandidates": candidates,
    })
}

fn report(log: &Log, seat: usize, actions: &usage::Meter, book: Option<&[Move]>) -> Value {
    let id = log.characters.map(|pair| pair[seat]);
    let fighter = fighter_name(id);
    let ticks = ticks(log, seat);
    let mut references = std::collections::HashMap::new();
    let mut unknown: Vec<_> = actions
        .rows
        .iter()
        .filter(|r| !r.label.starts_with("CmnAct") && label(id, &r.label).is_none())
        .collect();
    unknown.sort_by_key(|r| {
        (
            super::context(id, &r.label).is_some(),
            hint(id, &r.label).is_none(),
            r.indices.len(),
            r.indices[0],
        )
    });
    let context_starts = unknown
        .iter()
        .filter(|row| super::context(id, &row.label).is_some())
        .map(|r| r.indices.len())
        .sum::<usize>();
    let total = unknown.iter().map(|r| r.indices.len()).sum::<usize>();
    let mut states = Vec::new();
    let mut budget = MAX_EXAMPLES;
    for (i, row) in unknown.iter().take(MAX_STATES).enumerate() {
        let state = row.label.as_str();
        let suggested = hint(id, state);
        let (mode, prefix) = stance(fighter, state);
        let air = if state.contains("Air") { "j." } else { "" };
        let prefix = format!("{prefix}{air}");
        let reference = references
            .entry(prefix.clone())
            .or_insert_with(|| Reference::new(book.unwrap_or_default(), prefix));
        let count = budget - (unknown.len().min(MAX_STATES) - i - 1);
        let examples = row
            .indices
            .iter()
            .take(count)
            .map(|&j| example(log, seat, &ticks, j as usize, reference))
            .collect::<Vec<_>>();
        budget -= examples.len();
        states.push(json!({
            "state": state, "context": super::context(id, state), "stanceFromState": mode, "hint": suggested,
            "starts": row.indices.len(), "examples": examples,
        }));
    }
    let variants = variants::groups(log, seat, actions, &ticks);
    json!({
        "seat": seat + 1, "fighter": fighter, "characterId": id, "hasDustloop": book.is_some(),
        "variantGroups": variants,
        "unmappedStarts": total, "contextStarts": context_starts, "needsReview": total - context_starts,
        "omittedExamples": total - (MAX_EXAMPLES - budget),
        "omittedStates": unknown.len() - states.len(), "states": states,
    })
}

pub(crate) fn extract(log: &Log, books: [Option<&[Move]>; 2]) -> Value {
    let usage = usage::analyze(log);
    let seats = [0, 1].map(|i| report(log, i, &usage.actions[i], books[i]));
    json!({
        "schema": 1, "mappingRevision": move_data::active().revision,
        "basis": "Unmapped state transitions excluding CmnAct. Known phases and missing state names are included as context. Other states need review. No move counts are changed.",
        "variantBasis": variants::BASIS,
        "inputs": format!("Up to {LOOKBACK} preceding ticks. Relative numpad uses observed facing. New buttons are attack bit flags. Null means unavailable."),
        "buttons": {"P": 16, "K": 32, "S": 64, "H": 128, "D": 256},
        "limits": format!("At most {MAX_STATES} unmapped states and {MAX_EXAMPLES} unmapped examples per seat. Up to {} examples per variant group. Dustloop candidates use fresh presses up to 8 ticks before or at the start, up to 8 per press.", variants::MAX_EXAMPLES),
        "seats": seats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log;

    pub(super) fn observed(rows: &[(u32, u16, &str)]) -> Log {
        let mut csv = String::from(
            "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs\n",
        );
        for (clock, mask, name) in rows {
            let frame = clock + 20;
            csv.push_str(&format!("1,{frame},{clock},{clock},0,7,-400,0,0,{mask},123,500,0,1,100,200,300,400,420,420,Kuebiko,{name}\n"));
        }
        let mut log = log::parse(csv.as_bytes(), true).unwrap();
        log.characters = Some([6, 26]);
        log.replay_id = Some("private-id".into());
        log.stream = Some(json!({"private":"private-stream"}));
        log
    }

    fn reference(input: &str) -> Move {
        Move {
            input: input.into(),
            name: "Example".into(),
            startup: String::new(),
            active: String::new(),
            recovery: String::new(),
            on_block: String::new(),
            damage: String::new(),
        }
    }

    #[test]
    fn local_review_links_mirrored_motion_animation_and_snapshots_once() {
        let state = "ABA_ULT2_Moroha";
        let log = observed(&[
            (1, 4, "CmnActStand"),
            (2, 6, "CmnActStand"),
            (3, 2, "CmnActStand"),
            (4, 10, "CmnActStand"),
            (5, 8, "CmnActStand"),
            (6, 36, "CmnActStand"),
            (7, 36, state),
            (7, 36, state),
            (8, 36, state),
            (9, 0, "ABA_SP8"),
        ]);
        let data = extract(
            &log,
            [None, Some(&[reference("JR 632146K"), reference("632146K")])],
        );
        assert!(!data.to_string().contains("private"));
        assert_eq!(data["seats"][0]["unmappedStarts"], 0);
        let row = &data["seats"][1]["states"][0];
        assert_eq!(row["state"], state);
        assert_eq!(row["stanceFromState"], "Jealous Rage");
        assert_eq!(row["hint"], "JR 632146K  JR Keeper of the Key");
        assert_eq!(row["starts"], 1);
        let example = &row["examples"][0];
        assert_eq!(example["gameFrame"], 27);
        assert_eq!(example["inputFrame0"], 6);
        assert_eq!(example["observedTicks"], 2);
        assert_eq!(example["previousState"], "CmnActStand");
        assert_eq!(example["nextState"], "ABA_SP8");
        assert_eq!(example["start"]["observed"]["action_ids"][1], 123);
        assert_eq!(example["start"]["observed"]["x"][1], 500);
        assert_eq!(example["start"]["observed"]["tension_raw"][1], 300);
        assert_eq!(example["start"]["observed"]["burst_raw"][1], 400);
        assert_eq!(example["inputs"][5]["relative"], "6K");
        assert_eq!(example["inputs"][5]["newButtons"], 32);
        assert_eq!(example["inputs"][6]["newButtons"], 0);
        assert_eq!(
            example["dustloopCandidates"],
            json!([{"before":1,"input":"JR 632146K","name":"Example"}])
        );
        assert_eq!(usage::analyze(&log).moves[1].total, 1);
    }

    #[test]
    fn report_prioritizes_unidentified_starts_over_context_without_losing_either() {
        let log = observed(&[
            (1, 0, "WinActionWait"),
            (2, 0, "ABA_Moroha_End"),
            (3, 0, ""),
            (4, 0, "NewSpecial"),
            (5, 0, "ABA_SP2_Moroha"),
        ]);
        let data = extract(&log, [None, None]);
        let seat = &data["seats"][1];
        assert_eq!(seat["unmappedStarts"], 4);
        assert_eq!(seat["contextStarts"], 3);
        assert_eq!(seat["needsReview"], 1);
        assert_eq!(seat["states"][0]["state"], "NewSpecial");
        assert_eq!(seat["states"][3]["context"], "Missing state name");
        assert_eq!(usage::analyze(&log).moves[1].total, 1);
    }

    #[test]
    fn conflicts_gaps_rounds_and_clock_zero_cannot_create_motion_evidence() {
        let mut log = observed(&[
            (0, 24, "New1"),
            (1, 2, "CmnActStand"),
            (2, 10, "CmnActStand"),
            (3, 24, "New2"),
            (3, 8, "New2"),
            (4, 2, "CmnActStand"),
            (5, 10, "CmnActStand"),
            (7, 24, "New3"),
            (8, 2, "CmnActStand"),
            (9, 10, "CmnActStand"),
            (10, 24, "New4"),
            (11, 0, "ConflictA"),
            (11, 0, "ConflictB"),
        ]);
        for s in &mut log.samples[10..] {
            s.round = 2;
        }
        let data = extract(&log, [None, Some(&[reference("214P")])]);
        let states = data["seats"][1]["states"].as_array().unwrap();
        assert_eq!(states.len(), 4);
        for row in states {
            let e = &row["examples"][0];
            assert_eq!(e["dustloopCandidates"], json!([]));
            let inputs = e["inputs"].as_array().unwrap();
            assert!(inputs.last().unwrap()["newButtons"].is_null());
            if row["state"] == "New2" {
                assert_eq!(inputs.last().unwrap()["conflict"], true);
            } else {
                assert_eq!(inputs.len(), 1);
            }
        }
        assert!(states[0]["examples"][0]["inputFrame0"].is_null());
    }

    #[test]
    fn every_observed_direction_matches_the_frame_log() {
        let mut log = observed(&[(1, 0, "New")]);
        for raw in 0..16 {
            log.samples[0].masks[0] = Some(raw | 0x80);
            let digit = ticks(&log, 0)[0].input();
            let expected = Notation::Numpad.observed(raw | 0x80);
            if expected.starts_with("0x") {
                assert_eq!(digit, None);
            } else {
                assert_eq!(Notation::Numpad.describe(digit.unwrap()), expected);
            }
        }
    }

    #[test]
    fn changing_sides_does_not_splice_two_partial_motions() {
        let mut log = observed(&[
            (1, 2, "CmnActStand"),
            (2, 10, "CmnActStand"),
            (3, 20, "New"),
        ]);
        log.samples[2].observed.as_mut().unwrap().facing[1] = 0;
        let data = extract(&log, [None, Some(&[reference("214P")])]);
        let example = &data["seats"][1]["states"][0]["examples"][0];
        assert_eq!(example["dustloopCandidates"], json!([]));
        assert_eq!(example["inputs"][2]["newButtons"], 16);
    }

    #[test]
    fn bounded_report_keeps_rare_states_and_accounts_for_every_omission() {
        let mut log = observed(&vec![(0, 0, "New"); 600]);
        for (i, s) in log.samples.iter_mut().enumerate() {
            s.frame = i as u32;
            s.observed.as_mut().unwrap().clocks = [i as u32; 2];
            s.action[1] = if i < 300 {
                format!("New{i}")
            } else {
                format!("Frequent{}", i % 2)
            };
        }
        let data = extract(&log, [None, None]);
        let seat = &data["seats"][1];
        assert_eq!(seat["states"].as_array().unwrap().len(), MAX_STATES);
        assert_eq!(seat["omittedStates"], 302 - MAX_STATES);
        assert_eq!(seat["omittedExamples"], 600 - MAX_STATES);
        assert_eq!(seat["states"][0]["state"], "New0");
        for (i, s) in log.samples.iter_mut().enumerate() {
            s.action[1] = format!("Frequent{}", i % 2);
        }
        let data = extract(&log, [None, None]);
        let seat = &data["seats"][1];
        assert_eq!(seat["omittedExamples"], 600 - MAX_EXAMPLES);
        assert_eq!(seat["omittedStates"], 0);
    }

    #[test]
    #[ignore = "Set ROUNDCHECK_OBSERVED_CSV to a local paired observation"]
    fn paired_observation_matches_usage() {
        use sha2::{Digest, Sha256};
        use std::{env, fs, path::PathBuf};
        let path = PathBuf::from(env::var_os("ROUNDCHECK_OBSERVED_CSV").unwrap());
        let receipt: Value =
            serde_json::from_slice(&fs::read(path.with_file_name("verified-inputs.json")).unwrap())
                .unwrap();
        let csv = fs::read(path).unwrap();
        assert_eq!(
            receipt["observedSha256"],
            format!("{:x}", Sha256::digest(&csv))
        );
        assert_eq!(receipt["bothInputStreamsMatched"], true);
        let mut log = log::parse(&csv, true).unwrap();
        let ids: [u8; 2] = serde_json::from_value(receipt["characters"].clone()).unwrap();
        log.characters = Some(ids);
        let summary = usage::analyze(&log);
        let data = extract(&log, [None, None]);
        for (seat, id) in ids.into_iter().enumerate() {
            let report = &data["seats"][seat];
            let mut n = report["omittedExamples"].as_u64().unwrap() as usize;
            for state in report["states"].as_array().unwrap() {
                let name = state["state"].as_str().unwrap();
                assert!(label(Some(id), name).is_none());
                let row = summary.actions[seat]
                    .rows
                    .iter()
                    .find(|r| r.label == name)
                    .unwrap();
                assert_eq!(state["starts"], row.indices.len());
                for (i, e) in state["examples"].as_array().unwrap().iter().enumerate() {
                    let index = row.indices[i];
                    let s = &log.samples[index as usize];
                    assert_eq!(e["sampleIndex"], index);
                    assert_eq!(e["gameFrame"], s.frame);
                    assert_eq!(
                        e["inputs"].as_array().unwrap().last().unwrap()["clock"],
                        s.observed.as_ref().unwrap().clocks[seat]
                    );
                    n += 1;
                }
            }
            let common = summary.actions[seat]
                .rows
                .iter()
                .filter(|r| r.label.starts_with("CmnAct"))
                .map(|r| r.indices.len())
                .sum::<usize>();
            assert_eq!(
                n + common + summary.moves[seat].total,
                summary.actions[seat].total
            );
            assert_eq!(report["unmappedStarts"], n);
            println!("Unmapped {n} omitted {}", report["omittedExamples"]);
        }
    }

    #[test]
    fn external_logs_do_not_invent_alignment_or_export_unrelated_metadata() {
        let csv = b"qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act,p1_rec
1,60,1,7,420,420,NewState,CmnActStand,24";
        let log = log::parse(csv, true).unwrap();
        let data = extract(&log, [None, None]);
        let e = &data["seats"][0]["states"][0]["examples"][0];
        assert_eq!(e["gameFrame"], 7);
        assert_eq!(e["inputs"][0]["mask"], 24);
        assert!(e["inputs"][0]["relative"].is_null());
        assert!(e["inputFrame0"].is_null());
        assert_eq!(e["dustloopCandidates"], json!([]));
    }
}
