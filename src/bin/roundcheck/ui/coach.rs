use super::*;
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};

mod export;
pub(super) use export::Scope;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    schema: u8,
    kind: &'static str,
    basis: &'static str,
    brief: String,
    context: Value,
    input_guide: Value,
    input_runs: [Track<'a>; 2],
    observations: Option<Observations<'a>>,
}

struct Track<'a>(&'a Runs);

impl Serialize for Track<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|&(start, end, mask)| {
            (start, end, mask, timeline::Notation::Numpad.describe(mask))
        }))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Observations<'a> {
    coverage: Coverage,
    guide: Value,
    recognized_moves: &'a [log::usage::Meter; 2],
    guard_exchanges: Vec<Value>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    follow_ups: &'a [log::followups::FollowUp],
    variant_evidence: &'a [Vec<log::moves::evidence::Trace>; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    timing: Option<Timing<'a>>,
    samples: Samples<'a>,
}

#[derive(Serialize)]
struct ClockComparison {
    missing: u32,
    conflicts: u32,
    different: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Coverage {
    sample_count: usize,
    hp_samples: usize,
    missing_game_frames_within_rounds: u64,
    input_clock_comparison: Option<[ClockComparison; 2]>,
    observed_input_frames: [u32; 2],
    conflicting_input_frames0: [Vec<u32>; 2],
}

impl Coverage {
    fn new(log: &log::Log, frames: [u32; 2]) -> Self {
        let mut observed_input_frames = [0; 2];
        let conflicting_input_frames0 = std::array::from_fn(|seat| {
            let clock = |s: &log::Sample| s.observed.as_ref().map(|state| state.clocks[seat]);
            let mut conflicts = Vec::new();
            for group in log.samples.chunk_by(|a, b| clock(a) == clock(b)) {
                let Some(cursor) = clock(&group[0]) else {
                    continue;
                };
                if cursor == 0 || cursor > frames[seat] {
                    continue;
                }
                observed_input_frames[seat] += 1;
                if group[1..]
                    .iter()
                    .any(|s| s.masks[seat] != group[0].masks[seat])
                {
                    conflicts.push(cursor - 1);
                }
            }
            conflicts
        });
        Self {
            sample_count: log.samples.len(),
            hp_samples: log.samples.iter().filter(|s| s.hp.is_some()).count(),
            missing_game_frames_within_rounds: log.missing,
            input_clock_comparison: log.coverage.as_ref().map(|pair| {
                pair.each_ref().map(|seat| ClockComparison {
                    missing: seat.missing,
                    conflicts: seat.conflicts,
                    different: seat.different,
                })
            }),
            observed_input_frames,
            conflicting_input_frames0,
        }
    }

    fn partial(&self, frames: [u32; 2]) -> bool {
        frames.contains(&0)
            || self.observed_input_frames != frames
            || self.conflicting_input_frames0.iter().any(|v| !v.is_empty())
            || self.hp_samples != self.sample_count
            || self.missing_game_frames_within_rounds != 0
            || self.input_clock_comparison.as_ref().is_none_or(|pair| {
                pair.iter()
                    .any(|c| c.missing != 0 || c.conflicts != 0 || c.different != 0)
            })
    }
}

fn add_notes(data: &mut Value, notes: &[(u32, String)]) {
    for window in data["windows"].as_array_mut().into_iter().flatten() {
        let mut selected = vec![];
        for (frame, text) in notes {
            if window["inputRuns"]
                .as_array()
                .into_iter()
                .flatten()
                .take(2)
                .filter(|track| {
                    track.as_array().is_some_and(|runs| {
                        runs.iter().any(|r| {
                            r[0].as_u64()
                                .zip(r[1].as_u64())
                                .is_some_and(|(lo, hi)| (lo..hi).contains(&u64::from(*frame)))
                        })
                    })
                })
                .count()
                == 2
            {
                selected.push(json!({"inputFrame":frame,"note":text}));
            }
        }
        window["notes"] = Value::Array(selected);
    }
}
#[test]
fn notes_are_scoped_to_shared_half_open_input_ranges() {
    let mut data = json!({"windows":[{"inputRuns":[[[1,8]],[[3,5]]]}]});
    add_notes(
        &mut data,
        &[
            (2, "before".into()),
            (4, "inside".into()),
            (5, "after".into()),
        ],
    );
    assert_eq!(
        data["windows"][0]["notes"],
        json!([{"inputFrame":4,"note":"inside"}])
    );
}
struct Timing<'a>(&'a [log::Sample]);

impl<'a> Timing<'a> {
    fn new(samples: &'a [log::Sample]) -> Option<Self> {
        samples.first()?.observed.as_ref()?.timing?;
        Some(Self(samples))
    }
}

impl Serialize for Timing<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .map(|s| s.observed.as_ref().and_then(|o| o.timing)),
        )
    }
}

struct Samples<'a>(&'a [log::Sample]);

impl Serialize for Samples<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows = serializer.serialize_seq(Some(self.0.len()))?;
        for sample in self.0 {
            let state = sample
                .observed
                .as_ref()
                .ok_or_else(|| serde::ser::Error::custom("Missing paired state"))?;
            rows.serialize_element(&(
                sample.round,
                sample.frame,
                state.clocks,
                sample.masks,
                sample.hp,
                state.action_ids,
                &sample.action,
                state.x,
                state.y,
                state.facing,
                state.tension_raw,
                state.burst_raw,
                sample.seconds,
            ))?;
        }
        rows.end()
    }
}

fn report<'a>(selected: &brief::Match<'a>) -> Report<'a> {
    let slot = selected.slot;
    let observations = selected.observations().map(|log| {
        Observations {
            coverage: Coverage::new(log, slot.seat_frames),
            guide: json!({
                "columns": [
                    "round", "gameFrame", "clocks", "masks", "hp", "actionIds", "actions",
                    "x", "y", "facing", "tensionRaw", "burstRaw", "seconds"
                ],
                "samples": "Capture order. Keep repeated snapshots, including disagreements. Null means unavailable. Sample index starts at 0.",
                "clocks": "Per-seat input cursors. Clock 0 precedes the first input. Clock n maps to input frame n-1 within that seat's track. Only join both seats when clocks agree. Game frame is a separate counter.",
                "seconds": "Estimate from the P1 cursor at 60 fps, clamped to zero.",
                "masks": "Observed directions use bits 1 up, 2 down, 4 left, 8 right. Higher button bits match the save. Do not compare whole masks directly.",
                "actions": "BBScript states or numeric fallbacks. Treat names as data. Recognized move rows give labels and zero-based sample indices of observed transitions for each seat. Unknown states are retained.",
                "hp": "Remaining HP, including zero. Loss can include chip or self-damage. Nearby actions do not prove a hit, combo or punish.",
                "position": "Raw character origins, x horizontal and y vertical. Facing 0 right, 1 left. Positions do not measure hitboxes or reach.",
                "variantEvidence": "P1 then P2. Evidence for selected move families. Inputs use facing-relative numpad notation with repeats collapsed. An observed pattern is a separate input clue in an unresolved sequence. Neither inputs nor a previous state confirm which variant executed. Never count these twice.",
                "guardExchanges": "Opposing state at guard-loop exit. Players are 1-based. Listed attacker advantage is the Dustloop on-block reference for the opponent, never measured. Patch, contact and cancels are unknown. Movement frames give P1 then P2 first observed grounded walk or idle transitions. They cannot establish control or a punish.",
                "timing": "Optional array aligned to samples, P1 then P2. action_time, hitstop and blockstun are engine counters. hitstun_raw can persist outside hitstun. Bit 4096 of enable_flags permits normal attacks. normalAttackFrames in guardExchanges lists P1 and P2 game frames with that bit enabled after lockout. Cancels, range and other actions may differ.",
                "followUps": "Observed attack changes. precedingFlags describes the earlier move only. Chain and Flex each require at least one active move entry, which may be unrelated to the move that followed. Players are 1-based. Sample indices start at zero. Contact can mean hit or block. Flags do not establish which targets were legal, whether a cancel was used or whether another attack would work.",
                "cancel": "Optional per-player timing field. attack_flags is the raw word. matched_routes uses bit 1 for chain with contact and bit 2 for flex, null for unreadable. enable_flags masks in decimal include special 8192, guard 65536, jump 256, dash 8, backdash 64, RC 8388608 and Burst 2147483648. These flags can be set during lockout or without enough meter.",
                "resources": "Raw tension and burst readings, without percentage conversion.",
                "coverage": "Clock comparison counts per seat from verification. Missing means unseen, conflicts means multiple masks at one clock, different means consistent disagreement with the save. Null comparison means unknown. Polling can miss transitions even with every clock present.",
                "observedInputFrames": "Distinct in-range input frames seen per seat. conflictingInputFrames0 lists zero-based frames with inconsistent masks. Avoid drawing conclusions from these frames."
            }),
            recognized_moves: &selected.meter.data.moves,
            follow_ups: &selected.meter.followups,
            guard_exchanges: review::advantage::report(selected,log),
            variant_evidence:&selected.meter.variants,
            timing: Timing::new(&log.samples),
            samples: Samples(&log.samples),
        }
    });
    Report {
        schema: 1,
        kind: "Roundcheck coach",
        basis: match &observations {
            Some(obs) if obs.coverage.partial(slot.seat_frames) => "paired-partial",
            Some(_) => "paired",
            None => "input-only",
        },
        brief: brief::render(selected, false),
        context: json!({
            "game": "Guilty Gear Strive",
            "synthetic": slot.path.is_none(),
            "characters": slot.chars,
            "battleVersion": slot.version,
            "analysisMoveRevision":crate::move_data::active().revision,
            "stage": slot.stage,
            "mySeat": slot.local_side().map(|side| side + 1),
            "reviewSeat": slot.review.side + 1,
            "observedRoundWins":selected.observations().and_then(log::review::score),
            "resourceScale": "For supported captures, full tension is 10000 and full burst is 15000. Values outside those ranges are unverified.",
            "roundCounter":"Raw sample counter can advance on the finishing hit. Use confirmed KO transitions in the brief for round outcomes.",
            "manualResult": RESULTS[slot.review.result],
            "seatFrames": slot.seat_frames,
            "fps": 60,
            "seatOrder": ["P1", "P2"]
        }),
        input_guide: json!({
            "columns": ["startFrame0", "endFrameExclusive", "mask", "numpad"],
            "runs": "One track per seat. All seat pairs in this file are P1 then P2. Each run holds from start through end minus one. Frame 0 is first. Never extend the shorter track.",
            "direction": "Save mask low four bits are screen-relative numpad digits. 1/2/3 down-left/down/down-right, 4/5/6 left/neutral/right, 7/8/9 up-left/up/up-right. 0 means no direction. Unknown values stay in the mask.",
            "buttonBits": {"P":16, "K":32, "S":64, "H":128, "D":256, "Respect":512, "Dash":1024, "RC":2048, "FD":32768},
            "limits": "Inputs show attempts only. Without paired samples there is no evidence of facing, executed moves, defense, damage or outcome beyond the manual result."
        }),
        input_runs: selected.runs.each_ref().map(Track),
        observations,
    }
}

fn range(log: &log::Log, i: usize, last: u32) -> std::ops::Range<usize> {
    let s = &log.samples[i];
    let frame = s.frame;
    let round = log::review::round(log, i);
    let lo_frame = frame.saturating_sub(60).max(last.saturating_sub(89));
    let end = lo_frame.saturating_add(90);
    let include = |j: usize| {
        let f = log.samples[j].frame;
        f >= lo_frame && f < end && log::review::round(log, j) == round
    };
    let mut lo = i;
    let mut hi = i + 1;
    while lo > 0 && include(lo - 1) && i - lo < 239 {
        lo -= 1;
    }
    while hi < log.samples.len() && include(hi) && hi - lo < 300 {
        hi += 1;
    }
    lo..hi
}

fn slices(selected: &brief::Match, full: Report) -> Outcome<Value> {
    let log = selected
        .observations()
        .ok_or("Play this replay first to export observed moments.")?;
    let obs = full.observations.ok_or("Missing paired data.")?;
    let mut events = Vec::new();
    for seat in [selected.slot.review.side, 1 - selected.slot.review.side] {
        for m in feedback::moments(&selected.meter.data.health[seat].drops) {
            events.push((
                m.index as usize,
                m.last,
                format!(
                    "P{} lost {} HP across f{} to f{}",
                    seat + 1,
                    m.loss,
                    m.first,
                    m.last
                ),
            ));
        }
    }
    let kos = log::review::kos(log);
    let bursts = log::review::bursts(log);
    let mut candidates = events.iter().take(2).cloned().collect::<Vec<_>>();
    candidates.extend(
        kos.into_iter()
            .map(|i| (i, log.samples[i].frame, "KO".to_string())),
    );
    candidates.extend(
        bursts
            .into_iter()
            .map(|i| (i, log.samples[i].frame, "Burst activation".to_string())),
    );
    candidates.extend(events.into_iter().skip(2));
    let mut windows = Vec::new();
    let mut covered = vec![false; log.samples.len()];
    for (i, last, reason) in candidates {
        if covered[i] {
            continue;
        }
        let indices = range(log, i, last);
        let samples = &log.samples[indices.clone()];
        let tracks = selected.runs.each_ref().map(Track);
        let input_runs: Vec<_> = tracks
            .iter()
            .enumerate()
            .map(|(seat, track)| {
                let lo = samples[0].observed.as_ref().unwrap().clocks[seat].saturating_sub(1);
                let hi = samples.last().unwrap().observed.as_ref().unwrap().clocks[seat];
                track
                    .0
                    .iter()
                    .filter(|(start, end, _)| *start < hi && *end > lo)
                    .map(|&(a, b, m)| {
                        (
                            a.max(lo),
                            b.min(hi),
                            m,
                            timeline::Notation::Numpad.describe(m),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        windows.push(json!({"event":reason,"round":log::review::round(log,i),"eventFrame":log.samples[i].frame,
            "eventSampleIndex":i,"firstSampleIndex":indices.start,"firstFrame":samples[0].frame,"lastFrame":samples.last().unwrap().frame,"includesEventEnd":samples.last().unwrap().frame>=last,"samples":Samples(samples),"timing":Timing::new(samples),"inputRuns":input_runs}));
        covered[indices].fill(true);
        if windows.len() == 6 {
            break;
        }
    }
    if windows.is_empty() {
        return Err("No observed HP losses, Bursts or KOs. Use Export full data instead.".into());
    }
    Ok(
        json!({"kind":"Roundcheck coach slices","schema":1,"basis":full.basis,
        "context":full.context,"brief":full.brief,"inputGuide":full.input_guide,"sampleGuide":obs.guide,
        "matchCoverage":obs.coverage,
        "scope":"Selected moments only. Up to 90 game frames per moment. Windows shift to include the final drop of each cluster. Check includesEventEnd and coverage before drawing conclusions. Keep repeated samples. Limit 300 samples per window. Input runs are clipped to each window. Indices refer to the full log. Do not infer activity across gaps.",
        "windows":windows}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_loss_windows_include_the_whole_exchange_and_stop_at_round_changes() {
        let mut log = log::Log::default();
        for frame in 0..200 {
            log.samples.push(log::Sample {
                frame,
                round: if frame < 175 { 1 } else { 2 },
                seconds: frame as f64 / 60.,
                observed: None,
                hp: None,
                masks: [None, None],
                action: Default::default(),
            });
        }
        assert_eq!(range(&log, 90, 165), 76..166);
        assert_eq!(range(&log, 161, 170), 101..175);
        assert_eq!(range(&log, 178, 180), 175..200);
    }

    pub(super) fn observed() -> log::Log {
        let csv = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs
1,7,0,0,0,4,-55,0,0,0,5,50,5,1,10,20,30,40,420,420,Stand,Stand
1,8,1,1,24,7,-50,0,0,4,5,45,5,1,10,20,30,40,420,420,NmlAtk5A,Stand
1,8,1,1,24,7,-45,0,0,4,5,45,5,1,10,20,30,40,420,420,NmlAtk5A,Stand
1,9,2,2,0,7,-40,0,0,4,9,40,5,1,10,20,30,40,420,390,NmlAtk5A,NmlAtk2C
1,10,2,3,0,7,-35,0,0,66,9,40,5,1,10,20,30,40,420,390,NmlAtk5A,NmlAtk2C";
        let mut log = log::parse(csv.as_bytes(), true).unwrap();
        log.replay_id = Some("a".repeat(64));
        log.coverage = Some(std::array::from_fn(|_| log::Coverage {
            conflicts: 0,
            missing: 0,
            different: 0,
        }));
        log.stream = Some(json!({"private": "RAW_PAYLOAD"}));
        log
    }

    fn export(log: Option<&log::Log>) -> Value {
        let entry = json!({
            "id": "a".repeat(64), "name": "PRIVATE_PLAYER.sav",
            "replay": {"p1Character": 1, "p2Character": 20, "frames": 3,
                "battleVersion": 41, "stage": 7}
        });
        let mut slot = Slot::from_entry(&entry, None).unwrap();
        slot.path = Some("C:/PRIVATE_PATH/PRIVATE_PLAYER.sav".into());
        slot.choose_side(Some(1)).unwrap();
        slot.review.result = 2;
        slot.review.notes.push((1, "PRIVATE_NOTE".into()));
        slot.review.profiles[1] = Some("https://puddle.farm/PRIVATE_PROFILE".into());
        slot.seat_frames = [2, 3];
        let meter = log.map(usage::Meter::new).unwrap_or_default();
        let selected = brief::Match {
            slot: &slot,
            runs: &[vec![(0, 1, 0x16), (1, 2, 5)], vec![(0, 2, 4), (2, 3, 0x42)]],
            reference: &Default::default(),
            meter: &meter,
            log,
        };
        assert!(brief::render(&selected, true).contains("PRIVATE_NOTE"));
        if selected.observations().is_some() && meter.data.health[1].lost > 0 {
            let compact = slices(&selected, report(&selected)).unwrap();
            assert!(compact["windows"][0]["samples"].is_array());
            assert!(compact["windows"][0]["inputRuns"].is_array());
            assert!(!compact.to_string().contains("PRIVATE_"));
        } else if selected.observations().is_none() {
            assert!(slices(&selected, report(&selected)).is_err());
        }
        let encoded = serde_json::to_string(&report(&selected)).unwrap();
        for secret in ["PRIVATE_", "puddle.farm", &slot.id, "RAW_PAYLOAD"] {
            assert!(!encoded.contains(secret), "Leaked {secret}");
        }
        let data: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(data["brief"], brief::render(&selected, false));
        data
    }

    #[test]
    fn full_report_separates_move_families_from_block_references() {
        let mut log = observed();
        log.samples.truncate(4);
        log.capture = Some([3; 32]);
        log.characters = Some([1, 20]);
        for s in &mut log.samples[1..3] {
            s.action = ["CmnActMidGuardLoop".into(), "NmlAtk6A".into()];
        }
        log.samples[3].action[0] = "NmlAtkThrow".into();
        let data = export(Some(&log));
        let obs = &data["observations"];
        assert_eq!(obs["guardExchanges"][0]["reference"]["command"], "6P");
        assert!(obs["guardExchanges"][0]["reference"]["listedAttackerAdvantage"].is_null());
        assert_eq!(obs["variantEvidence"][0][0]["sampleIndex"], 3);
        assert_eq!(obs["variantEvidence"][0][0]["unresolved"], true);
    }

    #[test]
    fn timing_stays_aligned_without_changing_legacy_sample_columns() {
        let mut log = observed();
        let old = export(Some(&log));
        assert!(old["observations"].get("timing").is_none());
        let csv = format!(
            "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs{}\n1,7,7,7,0,0,1,0,0,0,1,2,0,1,0,0,0,0,420,420,,,1,7,0,4,0,9,0,4096,0,0",
            roundcheck::strive::TIMING_COLUMNS
        );
        let timed = log::parse(csv.as_bytes(), true).unwrap();
        for s in &mut log.samples {
            s.observed.as_mut().unwrap().timing =
                timed.samples[0].observed.as_ref().unwrap().timing;
        }
        let new = export(Some(&log));
        let obs = &new["observations"];
        assert_eq!(obs["samples"], old["observations"]["samples"]);
        assert_eq!(obs["timing"].as_array().unwrap().len(), log.samples.len());
        assert_eq!(obs["timing"][1][0]["hitstop"], 7);
        assert_eq!(obs["timing"][1][1]["enable_flags"], 4096);
    }

    #[test]
    fn unknown_side_is_a_viewpoint_only() {
        let slot = crate::model::preview().unwrap().remove(0);
        let selected = brief::Match {
            slot: &slot,
            runs: &Default::default(),
            reference: &Default::default(),
            meter: &Default::default(),
            log: None,
        };
        let report = report(&selected);
        assert!(report.context["mySeat"].is_null());
        assert_eq!(report.context["reviewSeat"], 1);
        assert!(!report.brief.contains("I am P1"));
    }

    #[test]
    fn private_fields_excluded_and_both_tracks_and_all_snapshots_preserved() {
        let log = observed();
        let data = export(Some(&log));
        assert_eq!(data["schema"], 1);
        assert_eq!(data["basis"], "paired");
        assert_eq!(data["context"]["mySeat"], 2);
        assert_eq!(data["context"]["manualResult"], "Loss");
        assert_eq!(data["context"]["seatFrames"], json!([2, 3]));
        assert_eq!(
            data["inputRuns"],
            json!([
                [[0, 1, 22, "6P"], [1, 2, 5, "5"]],
                [[0, 2, 4, "4"], [2, 3, 66, "2S"]]
            ])
        );
        let obs = &data["observations"];
        assert_eq!(obs["coverage"]["observedInputFrames"], json!([2, 3]));
        assert_eq!(obs["coverage"]["conflictingInputFrames0"], json!([[], []]));
        let rows = obs["samples"].as_array().unwrap();
        assert_eq!(rows.len(), log.samples.len());
        assert_eq!(rows[0][2], json!([0, 0]));
        assert_eq!(
            rows[1],
            json!([
                1,
                8,
                [1, 1],
                [24, 4],
                [420, 420],
                [7, 5],
                ["NmlAtk5A", "Stand"],
                [-50, 45],
                [0, 5],
                [0, 1],
                [10, 30],
                [20, 40],
                0.0
            ])
        );
        assert_eq!(rows[2][7], json!([-45, 45]));
        assert_eq!(rows[4][2], json!([2, 3]));
        assert_eq!(
            obs["guide"]["columns"].as_array().unwrap().len(),
            rows[1].as_array().unwrap().len()
        );
        for (seat, label, index) in [(0, "5P", 1), (1, "2S", 3)] {
            assert_eq!(
                obs["recognizedMoves"][seat]["rows"],
                json!([{"label":label,"indices":[index]}])
            );
        }
    }

    #[test]
    fn missing_unlinked_and_wrong_logs_leave_identical_input_only_reports() {
        let plain = export(None);
        assert_eq!(plain["basis"], "input-only");
        assert!(plain["observations"].is_null());
        assert!(
            plain["brief"]
                .as_str()
                .unwrap()
                .contains("Input-only review")
        );
        let mut log = observed();
        for id in [None, Some("b".repeat(64))] {
            log.replay_id = id;
            assert_eq!(export(Some(&log)), plain);
        }
    }

    #[test]
    fn partial_reports_keep_uncertainty_and_conflicting_rows() {
        let mut log = observed();
        log.samples[2].masks[0] = Some(8);
        log.coverage.as_mut().unwrap()[0].conflicts = 1;
        let data = export(Some(&log));
        assert_eq!(data["basis"], "paired-partial");
        let obs = &data["observations"];
        assert_eq!(obs["coverage"]["inputClockComparison"][0]["conflicts"], 1);
        assert_eq!(obs["coverage"]["conflictingInputFrames0"], json!([[0], []]));
        assert_eq!(obs["samples"][2][3], json!([8, 4]));
        log.coverage = None;
        let unknown = export(Some(&log));
        assert_eq!(unknown["basis"], "paired-partial");
        assert!(unknown["observations"]["coverage"]["inputClockComparison"].is_null());
        let mut log = observed();
        log.samples[1].hp = None;
        let data = export(Some(&log));
        assert_eq!(data["basis"], "paired-partial");
        assert_eq!(data["observations"]["coverage"]["hpSamples"], 4);
        assert!(data["observations"]["samples"][1][4].is_null());
    }

    #[test]
    fn short_log_cannot_claim_full_coverage_even_with_clean_comparison() {
        let mut log = observed();
        log.samples.pop();
        let data = export(Some(&log));
        assert_eq!(data["basis"], "paired-partial");
        assert_eq!(
            data["observations"]["coverage"]["observedInputFrames"],
            json!([2, 2])
        );
    }
}
