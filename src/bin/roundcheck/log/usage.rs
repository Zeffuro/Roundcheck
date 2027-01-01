use super::{Log, Sample};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::HashMap};

const ATTACKS: u16 = 0x1f0;

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub characters: Option<[u8; 2]>,
    pub moves: [Meter; 2],
    pub health: [super::health::Health; 2],
    pub actions: [Meter; 2],
    pub buttons: [Meter; 2],
    pub source: &'static str,
}

#[derive(Debug, Default, Serialize)]
pub struct Meter {
    pub rows: Vec<Row>,
    pub total: usize,
    pub available: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Row {
    pub label: String,
    pub indices: Vec<u32>,
}

impl Meter {
    fn ranked(available: bool, rows: impl Iterator<Item = Row>) -> Self {
        let mut rows: Vec<_> = rows.collect();
        rows.sort_unstable_by_key(|row| (Reverse(row.indices.len()), row.indices[0]));
        Self {
            total: rows.iter().map(|row| row.indices.len()).sum(),
            rows,
            available,
        }
    }
}

#[derive(Default)]
struct Buttons {
    available: bool,
    held: u16,
    groups: HashMap<u16, Vec<u32>>,
}

impl Buttons {
    fn record(&mut self, index: u32, mask: u16) {
        self.available = true;
        let pressed = mask & !self.held & ATTACKS;
        self.held = mask;
        if pressed != 0 {
            self.groups.entry(pressed).or_default().push(index);
        }
    }

    fn finish(self) -> Meter {
        Meter::ranked(
            self.available,
            self.groups.into_iter().map(|(bits, indices)| {
                let label = ["P", "K", "S", "H", "D"]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, name)| (bits & (0x10 << i) != 0).then_some(name))
                    .collect::<Vec<_>>()
                    .join("+");
                Row { label, indices }
            }),
        )
    }
}

fn known(label: &str) -> Option<&str> {
    let label = label.trim();
    let id = label
        .strip_prefix("action ")
        .or_else(|| label.strip_prefix("Action "))
        .unwrap_or(label);
    if matches!(id, "" | "?" | "-1" | "4294967295")
        || label.eq_ignore_ascii_case("unknown")
        || label.eq_ignore_ascii_case("unknown action")
    {
        None
    } else {
        Some(label)
    }
}

// Conflicting snapshots at one clock provide no reliable transition for that field.
fn agreed<T: Eq>(mut readings: impl Iterator<Item = (usize, T)>) -> Option<(usize, T)> {
    let first = readings.next()?;
    readings.all(|(_, value)| value == first.1).then_some(first)
}

fn clock(s: &Sample, seat: usize) -> u32 {
    s.observed.as_ref().map_or(s.frame, |o| o.clocks[seat])
}

fn same_track(a: &Sample, b: &Sample) -> bool {
    a.observed.is_some() || a.round == b.round
}

pub(crate) fn consistent_action(samples: &[Sample], seat: usize, i: usize) -> bool {
    let s = &samples[i];
    let at_clock = |v: &&Sample| same_track(s, v) && clock(s, seat) == clock(v, seat);
    samples[..i]
        .iter()
        .rev()
        .take_while(at_clock)
        .chain(samples[i + 1..].iter().take_while(at_clock))
        .all(|v| v.action[seat] == s.action[seat])
}

fn sampled(samples: &[Sample], seat: usize) -> (Meter, Meter) {
    let mut actions = HashMap::<&str, Vec<u32>>::new();
    let mut buttons = Buttons::default();
    let mut last_action = None;
    let mut start = 0;
    let clock = |s: &Sample| clock(s, seat);
    // Strive advances the round counter on KO while inputs and the last move continue.
    for group in samples.chunk_by(|a, b| same_track(a, b) && clock(a) == clock(b)) {
        let sample = &group[0];
        if start > 0 {
            let prev = &samples[start - 1];
            if !same_track(prev, sample)
                || clock(prev).checked_add(1) != Some(clock(sample))
                || (sample.observed.is_none() && sample.frame.saturating_sub(prev.frame) > 1)
            {
                last_action = None;
                buttons.held = 0;
            }
        }
        let readings = || (start..).zip(group);
        if let Some((index, label)) =
            agreed(readings().filter_map(|(i, s)| known(&s.action[seat]).map(|label| (i, label))))
            && last_action != Some(label)
        {
            actions.entry(label).or_default().push(index as u32);
            last_action = Some(label);
        }
        // The observed cursor is one past the input. Clock zero has no input yet.
        if (sample.observed.is_none() || clock(sample) != 0)
            && let Some((index, mask)) = agreed(
                readings().filter_map(|(i, s)| s.masks[seat].map(|mask| (i, mask & ATTACKS))),
            )
        {
            buttons.record(index as u32, mask);
        }
        start += group.len();
    }
    let actions = Meter::ranked(
        !actions.is_empty(),
        actions.into_iter().map(|(label, indices)| Row {
            label: label.to_owned(),
            indices,
        }),
    );
    (actions, buttons.finish())
}

fn stream_buttons(log: &Log, seat: usize) -> Meter {
    let mut buttons = Buttons::default();
    if let Some(runs) = log
        .stream
        .as_ref()
        .and_then(|stream| stream["seats"][seat].as_array())
    {
        for run in runs {
            if let Ok((start, _, mask)) = <(u32, u16, u16)>::deserialize(run) {
                buttons.record(start, mask);
            }
        }
    }
    buttons.finish()
}

pub fn analyze(log: &Log) -> Summary {
    let mut summary = Summary {
        characters: log.characters,
        health: super::health::analyze(log),
        source: log.source,
        ..Default::default()
    };
    for seat in 0..2 {
        if log.samples.is_empty() {
            summary.buttons[seat] = stream_buttons(log, seat);
        } else {
            (summary.actions[seat], summary.buttons[seat]) = sampled(&log.samples, seat);
            let character = log.characters.map(|ids| ids[seat]);
            let rows = summary.actions[seat].rows.iter().filter_map(|row| {
                let label = super::moves::label(character, &row.label)?;
                Some(Row {
                    label,
                    indices: row.indices.clone(),
                })
            });
            summary.moves[seat] = Meter::ranked(summary.actions[seat].available, rows);
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::parse;
    use serde_json::{Value, json};

    fn check(meter: &Meter, expected: &[(&str, &[u32])]) {
        assert!(meter.available);
        assert_eq!(
            meter.total,
            expected.iter().map(|(_, v)| v.len()).sum::<usize>()
        );
        let rows: Vec<_> = meter
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.indices.as_slice()))
            .collect();
        assert_eq!(rows, expected);
    }

    fn capture(records: &[Value]) -> Summary {
        let mut lines = String::from(r#"{"type":"header","schema":1}"#);
        for record in records {
            lines.push('\n');
            lines.push_str(&record.to_string());
        }
        analyze(&parse(lines.as_bytes(), false).unwrap())
    }

    #[test]
    fn csv_splits_holds_at_gaps_and_rounds_and_ranks_by_count_then_first_seen() {
        let csv = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act,p1_rec,p2_rec
1,60,1,7,420,420,Stand,7,21,0
2,60,1,8,420,420,Stand,7,22,0
3,60,1,9,420,420,Jump,-1,53,0
4,60,1,10,420,420,Stand,7,5,0
5,60,1,11,420,420,Dash,8,69,0
6,60,1,13,420,420,Dash,8,69,0
7,60,2,0,420,420,Dash,8,69,0";
        let log = parse(csv.as_bytes(), true).unwrap();
        assert!(log.stream.is_none());
        let summary = analyze(&log);
        assert_eq!(summary.source, "Spaghetti Lab CSV");
        check(
            &summary.actions[0],
            &[("Dash", &[4, 5, 6]), ("Stand", &[0, 3]), ("Jump", &[2])],
        );
        check(
            &summary.actions[1],
            &[("action 8", &[4, 5, 6]), ("action 7", &[0])],
        );
        check(
            &summary.buttons[0],
            &[("S", &[4, 5, 6]), ("P", &[0]), ("K", &[2])],
        );
        check(&summary.buttons[1], &[]);
    }

    #[test]
    fn missing_values_do_not_release_buttons_or_restart_actions() {
        let csv = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act,p1_rec
1,60,1,0,420,420,Jump,-1,48
2,60,1,1,420,420,Unknown action,4294967295,-1
3,60,1,2,420,420,Jump,unknown,
4,60,1,3,420,420,Jump,?,112";
        let result = analyze(&parse(csv.as_bytes(), true).unwrap());
        check(&result.actions[0], &[("Jump", &[0])]);
        check(&result.buttons[0], &[("P+K", &[0]), ("S", &[3])]);
        assert!(!result.actions[1].available);
        assert!(!result.buttons[1].available);
    }

    #[test]
    fn frame_indices_stay_independent_of_afterimage_input_runs() {
        let frame = |f, bbs, mask| {
            json!({"type":"frame","f":f,"t":42,"in":[mask,null],
            "p":[{"hp":420,"bbs":bbs,"spr":"Fall"},{"hp":400}]})
        };
        let result = capture(&[
            frame(9, "", 0x8e05),
            frame(10, "Land", 0x8e85),
            frame(11, "Land", 0x8185),
            frame(13, "Land", 0x0185),
            json!({"type":"inputs","frames":[1,1],"seats":[[65552],[65552]]}),
        ]);
        assert_eq!(result.source, "Afterimage JSONL");
        check(&result.actions[0], &[("Land", &[1, 3]), ("Fall", &[0])]);
        check(
            &result.buttons[0],
            &[("H", &[1]), ("D", &[2]), ("H+D", &[3])],
        );
        assert!(!result.actions[1].available);
        assert!(!result.buttons[1].available);
    }

    #[test]
    fn inputs_only_uses_each_seats_run_starts_and_counts_only_new_buttons() {
        let result = capture(&[json!({"type":"inputs","frames":[65541,4],"seats":[
            [0xffff_0035u32,0x0001_0036,0x0002_0076,0x0002_0005,0x0001_0035],
            [0x0002_0405,0x0002_01f5]
        ]})]);
        assert!(result.actions.iter().all(|m| !m.available));
        check(&result.buttons[0], &[("P+K", &[0, 65540]), ("S", &[65536])]);
        check(&result.buttons[1], &[("P+K+S+H+D", &[2])]);
    }

    #[test]
    fn knockout_does_not_repeat_the_move_or_held_button() {
        let csv = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs
1,19,20,20,64,4294967295,0,0,0,0,92,0,0,1,0,0,0,0,54,1,FadulArc,CmnActAirGuardLoop
2,20,21,21,64,4294967295,0,0,0,0,92,0,0,1,0,0,0,0,54,0,FadulArc,CmnActAirGuardLoop
2,22,22,22,64,4294967295,0,0,0,0,33,0,0,1,0,0,0,0,54,0,FadulArc,CmnActBDownUpper";
        let mut log = parse(csv.as_bytes(), true).unwrap();
        log.characters = Some([1, 20]);
        let result = analyze(&log);
        check(&result.buttons[0], &[("S", &[0])]);
        check(&result.moves[0], &[("214K  Foudre Arc", &[0])]);
        check(&result.moves[1], &[]);
        assert_eq!(result.health[1].lost, 1);
    }

    #[test]
    fn repeated_observations_require_agreement_per_field_and_player_clock() {
        let csv = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw
1,0,0,0,128,4294967295,0,0,0,16,4294967295,0,0,1,0,0,0,0
1,1,1,1,16,7,0,0,0,32,1,0,0,1,0,0,0,0
1,1,1,1,18,7,0,0,0,32,1,0,0,1,0,0,0,0
1,2,2,2,16,8,0,0,0,32,2,0,0,1,0,0,0,0
1,2,2,3,0,9,0,0,0,96,3,0,0,1,0,0,0,0
1,3,3,4,16,7,0,0,0,96,3,0,0,1,0,0,0,0
1,4,4,5,48,8,0,0,0,96,3,0,0,1,0,0,0,0
1,4,4,5,48,9,0,0,0,0,3,0,0,1,0,0,0,0
1,5,6,6,48,7,0,0,0,96,3,0,0,1,0,0,0,0";
        let result = analyze(&parse(csv.as_bytes(), true).unwrap());
        assert_eq!(result.source, "Roundcheck observed CSV");
        check(&result.actions[0], &[("Action 7", &[1, 8])]);
        check(
            &result.actions[1],
            &[("Action 1", &[1]), ("Action 2", &[3]), ("Action 3", &[4])],
        );
        check(
            &result.buttons[0],
            &[("P", &[1]), ("K", &[6]), ("P+K", &[8])],
        );
        check(&result.buttons[1], &[("K", &[1]), ("S", &[4])]);
    }
}
