use super::{Log, review};
mod timing;

pub(crate) fn movement(name: &str) -> bool {
    matches!(
        name,
        "CmnActStand"
            | "CmnActCrouch"
            | "CmnActBWalk"
            | "CmnActFWalk"
            | "CmnActStand2Crouch"
            | "CmnActCrouch2Stand"
    )
}

pub(crate) fn holding(name: &str) -> bool {
    matches!(
        name,
        "CmnActHighGuardLoop"
            | "CmnActMidGuardLoop"
            | "CmnActCrouchGuardLoop"
            | "CmnActAirGuardLoop"
    )
}

pub(crate) fn ending(name: &str) -> bool {
    matches!(
        name,
        "CmnActHighGuardEnd" | "CmnActMidGuardEnd" | "CmnActCrouchGuardEnd" | "CmnActAirGuardEnd"
    )
}

#[derive(Debug, PartialEq)]
pub(crate) struct Exit {
    pub last: usize,
    pub next: [Option<usize>; 2],
    pub loss: Option<(usize, [u16; 2])>,
    pub through: u32,
    pub normal_frames: Option<[u32; 2]>,
}

#[derive(Default)]
pub(crate) struct History {
    pub exits: Vec<Exit>,
    pub skipped: usize,
}

fn usable(log: &Log, from: usize, to: usize) -> bool {
    let a = &log.samples[from];
    let b = &log.samples[to];
    a.round == review::round(log, to)
        && review::adjacent(a, b)
        && a.hp.is_some_and(|hp| !hp.contains(&0))
        && b.hp.is_some()
        && !b
            .action
            .iter()
            .any(|name| name.is_empty() || name == "Unknown action" || name.starts_with("Action "))
}

pub(crate) fn analyze(log: &Log, health: &[super::health::Health; 2]) -> [History; 2] {
    if log.replay_id.is_none() {
        return Default::default();
    }
    let mut drops = vec![[0; 2]; log.samples.len()];
    for (seat, h) in health.iter().enumerate() {
        for drop in &h.drops {
            drops[drop.index as usize][seat] = drop.amount;
        }
    }

    let samples = &log.samples;
    if samples
        .first()
        .and_then(|s| s.observed.as_ref()?.timing)
        .is_some()
    {
        let (points, clean) = timing::aligned(log, &mut drops);
        return [0, 1].map(|seat| history(log, seat, &drops, &clean, &points));
    }
    // A frozen game frame may have multiple readings. Do not select one of two conflicting states.
    let mut clean = Vec::with_capacity(samples.len());
    for group in samples.chunk_by(|a, b| a.round == b.round && a.frame == b.frame) {
        let ok = group.windows(2).all(|p| {
            p[0].action == p[1].action
                && p[0].hp.is_some()
                && p[1].hp.is_some()
                && review::adjacent(&p[0], &p[1])
        });
        let start = clean.len();
        let readings = &mut drops[start..start + group.len()];
        if ok
            && group.len() > 1
            && let Some(first) = readings.iter().position(|&d| d != [0, 0])
        {
            // The two health bars can update on different readings of one game frame.
            let (total, later) = readings[first..].split_first_mut().unwrap();
            for drop in later {
                for p in 0..2 {
                    total[p] = total[p].saturating_add(drop[p]);
                }
            }
        }
        clean.resize(start + group.len(), ok);
    }
    let points: Vec<_> = (0..samples.len()).collect();
    [0, 1].map(|seat| history(log, seat, &drops, &clean, &points))
}

fn history(
    log: &Log,
    seat: usize,
    drops: &[[u16; 2]],
    clean: &[bool],
    points: &[usize],
) -> History {
    let mut result = History::default();
    let samples = &log.samples;
    for (index, pair) in points.windows(2).enumerate() {
        let (i, next) = (pair[0], pair[1]);
        let base = &samples[i];
        if !holding(&base.action[seat]) || holding(&samples[next].action[seat]) {
            continue;
        }
        if !clean[i]
            || !clean[next]
            || !usable(log, i, i)
            || !usable(log, i, next)
            || base.frame == samples[next].frame
        {
            result.skipped += 1;
            continue;
        }
        let mut exit = Exit {
            last: i,
            next: [None; 2],
            loss: None,
            through: 0,
            normal_frames: None,
        };
        // Health can fall on the last guard frame, before the reaction appears.
        let start =
            samples[..=i].partition_point(|s| (s.round, s.frame) < (base.round, base.frame));
        exit.loss = (start..=i)
            .find(|&j| drops[j] != [0, 0])
            .map(|j| (j, drops[j]));
        for window in points[index..].windows(2) {
            let j = window[1];
            let s = &samples[j];
            if !clean[j]
                || !usable(log, window[0], j)
                || s.frame - base.frame > 15
                || holding(&s.action[seat])
            {
                break;
            }
            exit.through = s.frame - base.frame;
            for (p, next) in exit.next.iter_mut().enumerate() {
                if next.is_none()
                    && s.action[p] != base.action[p]
                    && !(seat == p && ending(&s.action[p]))
                {
                    *next = Some(j);
                }
            }
            if exit.loss.is_some() {
                break;
            }
            if drops[j] != [0, 0] {
                exit.loss = Some((j, drops[j]));
                break;
            }
        }
        exit.normal_frames = timing::normals(log, &exit, seat, points, index, clean);
        result.exits.push(exit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn history(log: &Log, seat: usize) -> History {
        std::mem::take(&mut analyze(log, &super::super::health::analyze(log))[seat])
    }
    fn example() -> Log {
        let csv = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw,p1_hp,p2_hp,p1_bbs,p2_bbs
1,5,4,4,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActMidGuardLoop,NmlAtkAir5C
1,5,5,5,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActMidGuardLoop,NmlAtkAir5C
1,6,6,6,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,CmnActMidGuardEnd,NmlAtkAir5C
1,7,7,7,0,1,1,0,0,0,2,2,0,1,0,0,0,0,300,314,NmlAtk5A,NmlAtkAir5C
1,8,8,8,0,1,1,0,0,0,2,2,0,1,0,0,0,0,290,300,NmlAtk5A,CmnActLandingStiff";
        let mut log = super::super::parse(csv.as_bytes(), true).unwrap();
        log.replay_id = Some("paired".into());
        log
    }

    #[test]
    fn compares_observed_changes_and_keeps_simultaneous_losses() {
        let log = example();
        assert_eq!(
            history(&log, 0).exits,
            [Exit {
                last: 1,
                next: [Some(3), Some(4)],
                loss: Some((4, [10, 14])),
                through: 3,
                normal_frames: None,
            }]
        );
        assert!(history(&log, 1).exits.is_empty());
    }

    #[test]
    fn keeps_damage_on_the_final_guard_frame_without_inventing_a_second_drop() {
        let mut log = example();
        log.samples[1].hp = Some([294, 314]);
        let h = history(&log, 0);
        assert_eq!(h.exits[0].loss, Some((1, [6, 0])));
        assert_eq!(h.exits[0].through, 1);
        assert_eq!(h.exits[0].next, [None, None]);
    }

    #[test]
    fn skips_conflicting_duplicate_or_unpaired_exit() {
        let mut log = example();
        log.samples[0].action[1] = "CmnActStand".into();
        assert_eq!(history(&log, 0).skipped, 1);
        let mut log = example();
        log.samples[2].observed.as_mut().unwrap().clocks = [6, 5];
        assert!(history(&log, 0).exits.is_empty());
        log.replay_id = None;
        assert_eq!(history(&log, 0).skipped, 0);
    }

    #[test]
    fn combines_damage_across_readings_of_the_first_loss_frame() {
        let mut log = example();
        log.samples[3].hp = Some([294, 314]);
        log.samples[4].frame = 7;
        log.samples[4].action = log.samples[3].action.clone();
        let h = history(&log, 0);
        assert_eq!(h.exits[0].loss, Some((3, [10, 14])));
        assert_eq!(h.exits[0].through, 2);
    }

    #[test]
    fn keeps_the_finishing_hit_when_the_counter_increments_early() {
        let mut log = example();
        log.samples[4].round = 2;
        log.samples[4].hp = Some([0, 314]);
        let h = history(&log, 0);
        assert_eq!(h.exits[0].loss, Some((4, [300, 0])));
        assert_eq!(h.exits[0].through, 3);
    }

    #[test]
    fn stops_at_renewed_guard_round_boundary_or_missing_frame() {
        for case in 0..3 {
            let mut log = example();
            match case {
                0 => log.samples[4].round = 2,
                1 => log.samples[4].frame += 1,
                _ => log.samples[4].action[0] = "CmnActAirGuardLoop".into(),
            }
            let h = history(&log, 0);
            assert_eq!(h.exits[0].next, [Some(3), None]);
            assert_eq!(h.exits[0].through, 2);
            assert_eq!(h.exits[0].loss, None);
        }
    }
}
