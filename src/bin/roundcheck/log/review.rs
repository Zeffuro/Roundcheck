use super::{Log, Sample};

const FULL: [u16; 2] = [420, 420];

fn clock(s: &Sample) -> Option<u32> {
    let [a, b] = s.observed.as_ref()?.clocks;
    (a == b).then_some(a)
}

pub(crate) fn adjacent(a: &Sample, b: &Sample) -> bool {
    matches!(b.frame.checked_sub(a.frame), Some(0 | 1))
        && matches!((clock(a), clock(b)), (Some(x), Some(y)) if matches!(y.checked_sub(x), Some(0 | 1)))
}

fn winner(hp: [u16; 2]) -> Option<usize> {
    match hp {
        [a, 0] if a > 0 => Some(0),
        [0, b] if b > 0 => Some(1),
        _ => None,
    }
}

pub fn round(log: &Log, index: usize) -> u32 {
    let Some(s) = log.samples.get(index) else {
        return 0;
    };
    if s.observed.is_none() || s.round <= 1 || !s.hp.is_some_and(|hp| hp.contains(&0)) {
        return s.round;
    }
    // A counter change on the finishing hit also labels the win pose with the next round.
    let start = log.samples[..=index].partition_point(|p| p.round < s.round);
    let first = &log.samples[start];
    if start > 0
        && log.samples[start - 1].round + 1 == s.round
        && first.hp.is_some_and(|hp| hp.contains(&0))
        && log.samples[start - 1].hp.is_some()
        && adjacent(&log.samples[start - 1], first)
        && log.samples[start..=index]
            .iter()
            .all(|p| p.hp.is_some_and(|hp| hp.contains(&0)))
    {
        s.round - 1
    } else {
        s.round
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Conflicts {
    pub intro: u32,
    pub uncertain: u32,
}

pub fn conflicts(log: &Log) -> Conflicts {
    // Standing alone can also mean neutral play. Require the opening entry wait.
    let mut intro_end = None;
    for (i, s) in log.samples.iter().enumerate() {
        let Some(t) = clock(s) else { break };
        if s.round != 1
            || s.hp != Some(FULL)
            || (i == 0 && t > 1)
            || (i > 0 && !adjacent(&log.samples[i - 1], s))
        {
            break;
        }
        if t == 0 {
            continue;
        }
        if s.action.iter().all(|a| a == "CmnActEntryWait") {
            intro_end = Some(i);
        } else if intro_end.is_some()
            || !s
                .action
                .iter()
                .all(|a| matches!(a.as_str(), "CmnActStand" | "CmnActEntryWait"))
        {
            break;
        }
    }

    let mut result = Conflicts::default();
    for seat in 0..2 {
        let cursor = |s: &Sample| s.observed.as_ref().map(|o| o.clocks[seat]);
        let mut end = 0;
        let mut count = 0;
        let mut intro = 0;
        for group in log.samples.chunk_by(|a, b| cursor(a) == cursor(b)) {
            end += group.len();
            if cursor(&group[0]).is_some_and(|t| t > 0)
                && group.iter().any(|s| s.masks[seat] != group[0].masks[seat])
            {
                count += 1;
                if intro_end.is_some_and(|last| end <= last + 1) {
                    intro += 1;
                }
            }
        }
        if let Some(pair) = &log.coverage
            && pair[seat].conflicts != count
        {
            count = count.max(pair[seat].conflicts);
            intro = 0;
        }
        result.intro += intro;
        result.uncertain = result.uncertain.saturating_add(count - intro);
    }
    result
}

pub fn kos(log: &Log) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut armed = true;
    for (i, s) in log.samples.iter().enumerate().skip(1) {
        let prev = &log.samples[i - 1];
        let (Some(before), Some(after)) = (prev.hp, s.hp) else {
            continue;
        };
        if !armed && before == FULL && !after.contains(&0) && clock(prev) != clock(s) {
            armed = true;
        }
        if !after.contains(&0) {
            continue;
        }
        let candidate = armed
            && !before.contains(&0)
            && winner(after).is_some()
            && matches!(s.round.checked_sub(prev.round), Some(0 | 1))
            && adjacent(prev, s);
        armed = false;
        if !candidate {
            continue;
        }
        // Confirm on a later clock so one torn snapshot cannot decide the round.
        let mut last = s;
        for next in &log.samples[i + 1..] {
            if next.hp != Some(after) || !adjacent(last, next) {
                break;
            }
            if clock(next) != clock(s) {
                indices.push(i);
                break;
            }
            last = next;
        }
    }
    indices
}

pub fn score(log: &Log) -> Option<[u32; 2]> {
    log.replay_id.as_ref()?;
    let first = log.samples.first()?;
    if first.round != 1
        || first.hp? != FULL
        || clock(first)? > 1
        || first.frame > 1
        || log.missing != 0
        || log
            .coverage
            .as_ref()?
            .iter()
            .any(|c| c.missing != 0 || c.different != 0)
        || conflicts(log).uncertain != 0
    {
        return None;
    }
    let indices = kos(log);
    let final_ko = *indices.last()?;
    let won = winner(log.samples.last()?.hp?)?;
    let mut wins = [0; 2];
    let mut seen = 0;
    let mut prior = first;
    let mut finished = false;
    for (i, s) in log.samples.iter().enumerate() {
        if !adjacent(prior, s)
            || s.masks.contains(&None)
            || !matches!(s.round.checked_sub(prior.round), Some(0 | 1))
            || s.action[1 - won] == "CmnActMatchWin"
            || (i < final_ko && s.action[won] == "CmnActMatchWin")
        {
            return None;
        }
        let hp = s.hp?;
        let before = prior.hp?;
        if finished && hp == FULL {
            finished = false;
        } else if finished {
            if hp != before {
                return None;
            }
        } else if hp.contains(&0) {
            if indices.get(seen) != Some(&i) || round(log, i) != seen as u32 + 1 {
                return None;
            }
            wins[winner(hp)?] += 1;
            seen += 1;
            finished = true;
        } else if hp == FULL && before != FULL {
            return None;
        }
        if s.round > seen as u32 + 1 || (!finished && s.round != seen as u32 + 1) {
            return None;
        }
        prior = s;
    }
    (wins[won] >= 2 && wins[won] > wins[1 - won] && prior.action[won] == "CmnActMatchWin")
        .then_some(wins)
}

fn named(action: &str) -> bool {
    !matches!(action, "Unknown action" | "") && !action.starts_with("Action ")
}

pub fn has_names(log: &Log, seat: usize) -> bool {
    log.samples.iter().any(|s| named(&s.action[seat]))
}

pub fn burst_at(log: &Log, index: usize, seat: usize) -> bool {
    let samples = &log.samples;
    let Some(s) = samples.get(index) else {
        return false;
    };
    if index == 0 || seat >= 2 || s.action[seat] != "CmnActBurst" {
        return false;
    }
    let prev = &samples[index - 1];
    if prev.round != s.round
        || !adjacent(prev, s)
        || !named(&prev.action[seat])
        || prev.action[seat] == "CmnActBurst"
    {
        return false;
    }
    let Some(t) = clock(s) else {
        return false;
    };
    let start = samples[..index]
        .partition_point(|p| p.observed.as_ref().is_some_and(|o| o.clocks[seat] < t));
    if start == 0
        || !adjacent(&samples[start - 1], &samples[start])
        || !named(&samples[start - 1].action[seat])
        || samples[start - 1..index]
            .iter()
            .any(|p| p.action[seat] == "CmnActBurst" || p.round != s.round)
    {
        return false;
    }
    // A state may start partway through a repeated clock. Require it to persist.
    let mut last = s;
    for next in &samples[index + 1..] {
        if !adjacent(last, next) || next.round != s.round || next.action[seat] != "CmnActBurst" {
            return false;
        }
        if clock(next) != clock(s) {
            return true;
        }
        last = next;
    }
    false
}

pub fn bursts(log: &Log) -> Vec<usize> {
    (1..log.samples.len())
        .filter(|&i| (0..2).any(|seat| burst_at(log, i, seat)))
        .collect()
}

#[cfg(test)]
mod tests;
