use super::{Exit, Log, ending, holding, movement};
use crate::log::Sample;

fn clock(s: &Sample) -> Option<u32> {
    Some(s.observed.as_ref()?.clocks[0])
}

fn agrees(a: &Sample, b: &Sample, locked_defender: Option<usize>) -> bool {
    let (Some(x), Some(y)) = (&a.observed, &b.observed) else {
        return false;
    };
    let status = |o: &crate::log::retail::State| {
        o.timing.map(|ts| {
            [0, 1].map(|i| {
                let t = ts[i];
                let hitstop = (locked_defender != Some(i)).then_some(t.hitstop);
                (hitstop, t.blockstun, t.normals())
            })
        })
    };
    a.round == b.round
        && a.action == b.action
        && a.hp == b.hp
        && a.masks == b.masks
        && x.clocks == y.clocks
        && x.y.map(|v| v == 0) == y.y.map(|v| v == 0)
        && status(x) == status(y)
}

fn consistent(group: &[Sample], locked_defender: Option<usize>) -> bool {
    let last = &group[group.len() - 1];
    last.observed
        .as_ref()
        .is_some_and(|o| o.clocks == [last.frame; 2])
        && group
            .iter()
            .all(|s| last.frame.abs_diff(s.frame) <= 1 && agrees(s, last, locked_defender))
}

// Input cursors sometimes advance before game_frame. Keep the aligned reading only
// when all observations of that clock agree on the signals used here.
pub(super) fn aligned(log: &Log, drops: &mut [[u16; 2]]) -> (Vec<usize>, Vec<bool>) {
    let mut points = Vec::new();
    let mut clean = vec![false; log.samples.len()];
    let mut start = 0;
    for group in log.samples.chunk_by(|a, b| clock(a) == clock(b)) {
        let i = start + group.len() - 1;
        points.push(i);
        clean[i] = consistent(group, None);
        for j in start..i {
            let earlier = std::mem::take(&mut drops[j]);
            for (amount, extra) in drops[i].iter_mut().zip(earlier) {
                *amount = amount.saturating_add(extra);
            }
        }
        start = i + 1;
    }
    (points, clean)
}

pub(super) fn normals(
    log: &Log,
    exit: &Exit,
    def: usize,
    points: &[usize],
    index: usize,
    clean: &[bool],
) -> Option<[u32; 2]> {
    let base = &log.samples[exit.last];
    let last = base.frame;
    let release = last + 1;
    let atk = 1 - def;
    if exit.through == 0
        || base.observed.as_ref()?.timing?[def].blockstun != 1
        || exit
            .loss
            .is_some_and(|(i, _)| log.samples[i].frame <= release)
    {
        return None;
    }
    let tick = |n: usize| {
        let i = *points.get(n)?;
        let s = &log.samples[i];
        let o = s.observed.as_ref()?;
        let timing = o.timing?;
        if !clean[i] {
            // Hitstop can start partway through a guard tick while neither player can act.
            if n >= index || timing[def].blockstun <= 1 || timing.iter().any(|t| t.normals()) {
                return None;
            }
            let start = if n == 0 { 0 } else { points[n - 1] + 1 };
            if !consistent(&log.samples[start..=i], Some(def)) {
                return None;
            }
        }
        if s.round != base.round
            || s.hp != base.hp
            || o.y != [0, 0]
            || s.frame.abs_diff(last) as usize != n.abs_diff(index)
        {
            return None;
        }
        Some((s, timing))
    };
    let (end, p) = tick(index + 1)?;
    if !ending(&end.action[def])
        || !p[def].normals()
        || p.iter().any(|t| t.hitstop != 0 || t.blockstun != 0)
    {
        return None;
    }

    let mut enabled = [release; 2];
    let mut earlier = None;
    let mut locked_action = None;
    let mut saw_start = false;
    let mut previous = 0;
    for n in (0..=index).rev() {
        let i = points[n];
        let preceding = &log.samples[i];
        if preceding.observed.as_ref()?.timing?[def].blockstun == 0 {
            if preceding.round == base.round && last - preceding.frame == (index - n) as u32 {
                saw_start = true;
            }
            break;
        }
        let (s, t) = tick(n)?;
        let block = t[def].blockstun;
        if !holding(&s.action[def])
            || t[def].normals()
            || t[atk].blockstun != 0
            || block < previous
            || block > previous + 1
        {
            return None;
        }
        previous = block;
        if t[atk].normals() {
            if locked_action.is_some() || t.iter().any(|x| x.hitstop != 0) || !p[atk].normals() {
                return None;
            }
            earlier = Some(s.frame);
        } else {
            if s.action[atk] != base.action[atk]
                && !(earlier.is_some() && movement(&base.action[atk]))
            {
                return None;
            }
            if locked_action
                .replace(&s.action[atk])
                .is_some_and(|name| name != &s.action[atk])
            {
                return None;
            }
        }
    }
    locked_action?;
    if !saw_start {
        return None;
    }
    if let Some(frame) = earlier {
        enabled[atk] = frame;
        return Some(enabled);
    }
    for n in index + 1..=index + exit.through as usize {
        let (s, t) = tick(n)?;
        if !t[def].normals()
            || holding(&s.action[def])
            || t.iter().any(|t| t.hitstop != 0 || t.blockstun != 0)
        {
            return None;
        }
        let action = &s.action[atk];
        if t[atk].normals() {
            if action != &base.action[atk] && !movement(action) {
                return None;
            }
            enabled[atk] = s.frame;
            return Some(enabled);
        }
        if action != &base.action[atk] {
            return None;
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{guard, health};
    use roundcheck::strive::TIMING_COLUMNS;

    fn example() -> Log {
        let header = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs";
        let mut csv = format!("{header}{TIMING_COLUMNS}\n");
        for (frame, clock, action, block) in [
            (9, 9, "Stand", 0),
            (10, 10, "MidGuardLoop", 3),
            (11, 11, "MidGuardLoop", 2),
            (12, 12, "MidGuardLoop", 1),
            (12, 13, "MidGuardEnd", 0),
            (13, 13, "MidGuardEnd", 0),
            (14, 14, "BWalk", 0),
            (15, 15, "BWalk", 0),
        ] {
            let one = if block == 0 { 4096 } else { 0 };
            let two = if clock >= 15 { 4096 } else { 0 };
            csv.push_str(&format!("1,{frame},{clock},{clock},0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnAct{action},NmlAtk2A,1,0,{one},{block},9990,1,0,{two},0,9980\n"));
        }
        let mut log = crate::log::parse(csv.as_bytes(), true).unwrap();
        log.replay_id = Some("test".into());
        log
    }
    fn result(log: &Log) -> Option<[u32; 2]> {
        let history = guard::analyze(log, &health::analyze(log));
        history[0].exits.first()?.normal_frames
    }

    #[test]
    fn normal_flags_can_precede_walking_and_overlap_stale_hitstun() {
        let mut log = example();
        assert_eq!(result(&log), Some([13, 15]));
        for s in &mut log.samples[4..] {
            s.observed.as_mut().unwrap().timing.as_mut().unwrap()[1].enable_flags = 4096;
        }
        assert_eq!(result(&log), Some([13, 13]));
        log.samples[3]
            .observed
            .as_mut()
            .unwrap()
            .timing
            .as_mut()
            .unwrap()[1]
            .enable_flags = 4096;
        assert_eq!(result(&log), Some([13, 12]));
    }

    #[test]
    fn hitstop_can_change_during_locked_blockstun_only() {
        for case in 0..6 {
            let mut log = example();
            let index = if case == 4 { 3 } else { 1 };
            let mut earlier = example().samples.remove(index);
            earlier.frame -= 1;
            let state = earlier.observed.as_mut().unwrap();
            let t = state.timing.as_mut().unwrap();
            t[0].hitstop = 6;
            match case {
                0 | 4 => (),
                1 => t[1].hitstop = 1,
                2 => t[0].blockstun += 1,
                3 => t[1].enable_flags = 4096,
                _ => state.clocks[1] += 1,
            }
            log.samples.insert(index, earlier);
            assert_eq!(result(&log), (case == 0).then_some([13, 15]), "case {case}");
        }
    }

    #[test]
    fn skips_conflicting_flags_gaps_damage_and_cancels() {
        for case in 0..10 {
            let mut log = example();
            let samples = &mut log.samples;
            match case {
                0 => {
                    samples[4]
                        .observed
                        .as_mut()
                        .unwrap()
                        .timing
                        .as_mut()
                        .unwrap()[0]
                        .enable_flags = 0
                }
                1 => {
                    samples[6]
                        .observed
                        .as_mut()
                        .unwrap()
                        .timing
                        .as_mut()
                        .unwrap()[1]
                        .hitstop = 1
                }
                2 => samples[6].hp = Some([280, 314]),
                3 => samples[1].action[1] = "NmlAtk5A".into(),
                4 => samples[6].action[1] = "NmlAtk5A".into(),
                5 => {
                    samples.remove(6);
                }
                6 => samples[6].observed.as_mut().unwrap().clocks[1] = 13,
                7 => samples[6].observed.as_mut().unwrap().y[1] = 10,
                8 => samples[7].round = 2,
                _ => samples[6].action[0] = "CmnActMidGuardLoop".into(),
            }
            assert_eq!(result(&log), None, "case {case}");
        }
    }
}
