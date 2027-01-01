use super::{Log, Sample, moves, retail::Timing};
use roundcheck::strive::attack;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FollowUp {
    pub player: usize,
    pub from_sample: usize,
    pub to_sample: usize,
    pub from_move: String,
    pub to_move: String,
    pub preceding_flags: Vec<&'static str>,
}

fn aligned(group: &[Sample], seat: usize) -> Option<Timing> {
    let last = group.last()?;
    let state = last.observed.as_ref()?;
    let t = state.timing?[seat];
    if state.clocks != [last.frame; 2] || last.hp?.contains(&0) {
        return None;
    }
    for s in group {
        let o = s.observed.as_ref()?;
        let p = o.timing?[seat];
        if s.round != last.round
            || s.frame.abs_diff(last.frame) > 1
            || o.clocks != state.clocks
            || s.action[seat] != last.action[seat]
            || s.masks[seat] != last.masks[seat]
            || s.hp?[seat] != last.hp?[seat]
            || p.enable_flags != t.enable_flags
            || p.cancel != t.cancel
            || p.hitstop != t.hitstop
            || (p.action_time <= 1) != (t.action_time <= 1)
            || p.blockstun != 0
        {
            return None;
        }
    }
    Some(t)
}

fn transition(
    log: &Log,
    seat: usize,
    prev: &[Sample],
    next: &[Sample],
    index: usize,
) -> Option<FollowUp> {
    let a = prev.last()?;
    let b = next.last()?;
    if a.round != b.round
        || a.frame.checked_add(1) != Some(b.frame)
        || a.action[seat] == b.action[seat]
        || a.hp?[seat] != b.hp?[seat]
    {
        return None;
    }
    let old = aligned(prev, seat)?;
    let new = aligned(next, seat)?;
    let cancel = old.cancel?;
    if old.normals()
        || new.normals()
        || new.cancel?.contact
        || new.action_time > 1
        || new.hitstop != 0
    {
        return None;
    }
    let id = Some(log.characters?[seat]);
    let from_move = moves::label(id, &a.action[seat])?;
    let to_move = moves::label(id, &b.action[seat])?;
    if b.action[seat].starts_with("NmlAtk") {
        if cancel.matched_routes? == 0 {
            return None;
        }
    } else if !cancel.contact || cancel.attack_flags & (attack::SPECIAL | attack::OVERDRIVE) == 0 {
        return None;
    }
    Some(FollowUp {
        player: seat + 1,
        from_sample: index - 1,
        to_sample: index + next.len() - 1,
        from_move,
        to_move,
        preceding_flags: cancel.flags(),
    })
}

pub(crate) fn analyze(log: &Log) -> Vec<FollowUp> {
    let mut out = Vec::new();
    if log.replay_id.is_none()
        || !log.samples.first().is_some_and(|s| {
            s.observed
                .as_ref()
                .and_then(|o| o.timing)
                .is_some_and(|t| t[0].cancel.is_some())
        })
    {
        return out;
    }
    let clock = |s: &Sample| s.observed.as_ref().map(|o| o.clocks[0]);
    let mut prev = &[][..];
    let mut index = 0;
    for group in log.samples.chunk_by(|a, b| clock(a) == clock(b)) {
        for seat in 0..2 {
            if let Some(row) = transition(log, seat, prev, group, index) {
                out.push(row);
            }
        }
        index += group.len();
        prev = group;
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    use roundcheck::strive::{CANCEL_COLUMNS, TIMING_COLUMNS};

    fn fixture(bits: &str) -> Result<Log, String> {
        let header = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs";
        let csv = format!(
            "{header}{TIMING_COLUMNS}{CANCEL_COLUMNS}\n1,6,6,6,0,9,0,0,0,0,3,7,0,1,1,2,3,4,300,300,NmlAtk5A,CmnActMidGuardLoop,8,1,8388608,0,0,1,1,0,9,0,{bits}\n1,7,7,7,0,10,0,0,0,0,3,7,0,1,1,2,3,4,300,300,NmlAtk2A,CmnActMidGuardLoop,1,0,8388608,0,0,2,0,0,8,0,5,0,0,0,0,0"
        );
        let mut log = crate::log::parse(csv.as_bytes(), true)?;
        log.replay_id = Some("test".into());
        log.characters = Some([1, 20]);
        Ok(log)
    }

    #[test]
    fn accept_consistent_transition_with_a_matching_entry() {
        let log = fixture("7,1,0,0,3,0").unwrap();
        let data = analyze(&log);
        assert_eq!(data.len(), 1);
        let row = &data[0];
        assert_eq!((row.player, row.from_sample, row.to_sample), (1, 0, 1));
        assert_eq!((row.from_move.as_str(), row.to_move.as_str()), ("5P", "2P"));
        assert_eq!(row.preceding_flags, ["Chain", "Flex", "Special"]);
        assert_eq!(
            analyze(&fixture("6,0,0,0,2,0").unwrap())[0].preceding_flags,
            ["Flex", "Special"]
        );
        let unknown = fixture("7,1,0,0,,0").unwrap();
        assert_eq!(
            unknown.samples[0]
                .observed
                .as_ref()
                .unwrap()
                .timing
                .unwrap()[0]
                .cancel
                .unwrap()
                .flags(),
            ["Routes unknown", "Special"]
        );
        for bits in ["1,1,0,0,0,0", "1,0,0,0,0,0", "7,1,0,0,,0"] {
            assert!(analyze(&fixture(bits).unwrap()).is_empty());
        }
        for bits in [
            "7,1,0,0,0",
            "7,2,0,0,0,0",
            "1,0,0,0,1,0",
            "4,1,0,0,1,0",
            "7,1,0,0,4,0",
        ] {
            assert!(fixture(bits).is_err());
        }
    }

    #[test]
    fn ignore_missing_or_conflicting_transitions() {
        for case in 0..8 {
            let mut log = fixture("5,1,0,0,1,0").unwrap();
            let b = &mut log.samples[1];
            match case {
                0 => b.frame += 1,
                1 => b.round += 1,
                2 => b.observed.as_mut().unwrap().clocks[1] += 1,
                3 => b.hp = Some([0, 300]),
                4 => log.replay_id = None,
                5 | 6 => {
                    let mut duplicate = fixture("5,1,0,0,1,0").unwrap().samples.remove(1);
                    let t = &mut duplicate
                        .observed
                        .as_mut()
                        .unwrap()
                        .timing
                        .as_mut()
                        .unwrap()[0];
                    if case == 5 {
                        t.hitstop = 1;
                    } else {
                        t.action_time = 2;
                    }
                    log.samples.insert(1, duplicate);
                }
                _ => log
                    .samples
                    .insert(0, fixture("5,0,0,0,0,0").unwrap().samples.remove(0)),
            }
            assert!(analyze(&log).is_empty(), "case {case}");
        }
    }
}
