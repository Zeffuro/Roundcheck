use super::*;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Trace {
    pub sample_index: u32,
    pub family: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_sample_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press_ticks_before_start: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_ticks_before_start: Option<usize>,
    pub evidence: String,
    pub unresolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_pattern: Option<String>,
    pub relative_inputs: String,
}

pub(super) fn history(log: &Log, ticks: &[Tick<'_>], index: usize) -> Vec<u16> {
    let mut keys = Vec::new();
    for i in (index.saturating_sub(15)..=index).rev() {
        let t = &ticks[i];
        if t.facing != ticks[index].facing || (i < index && !connected(log, t, &ticks[i + 1])) {
            break;
        }
        let Some(input) = t.input() else { break };
        keys.push(input);
    }
    keys.reverse();
    keys
}

fn input_pattern(family: &Family, keys: &[u16]) -> Option<String> {
    if keys.len() != 16 {
        return None;
    }
    if let Family::Press(["4D", "6D"]) = family {
        let direction_and_dust = 15 | DUST;
        let last = *keys.last()?;
        if !matches!(last & 15, 4 | 6) || last & DUST == 0 || last & !(15 | ATTACKS | DASH) != 0 {
            return None;
        }
        let mut edges = keys
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[1] & !pair[0] & DUST != 0);
        let (i, _) = edges.next()?;
        if edges.next().is_some()
            || !keys[i + 1..].iter().all(|v| {
                v & direction_and_dust == last & direction_and_dust
                    && v & !(15 | ATTACKS | DASH) == 0
            })
        {
            return None;
        }
        return Some(Notation::Numpad.describe(last));
    }
    let mut edges = keys
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[1] & !pair[0] & ATTACKS != 0);
    let (i, pair) = edges.next()?;
    let button = pair[1] & ATTACKS;
    if edges.next().is_some()
        || !button.is_power_of_two()
        || keys.iter().any(|k| k & !(15 | button) != 0)
    {
        return None;
    }
    let press = i + 1;
    match family {
        Family::QuarterCircle(allowed) => {
            for end in press..keys.len() {
                if keys[end] & button == 0 {
                    break;
                }
                let digit = keys[end] & 15;
                let diagonal = match digit {
                    6 => 3,
                    4 => 1,
                    _ => continue,
                };
                let full = Notation::Numpad.describe(keys[end]);
                if !allowed.contains(&full.as_str()) {
                    continue;
                }
                let mut start = end;
                while start > 0 && keys[start - 1] & 15 == digit {
                    start -= 1;
                }
                let mut down = start;
                while down > 0 && keys[down - 1] & 15 == diagonal {
                    down -= 1;
                }
                if down == start || down == 0 || keys[down - 1] & 15 != 2 {
                    continue;
                }
                while down > 0 && keys[down - 1] & 15 == 2 {
                    down -= 1;
                }
                if down <= press {
                    return Some(format!("2{diagonal}{full}"));
                }
            }
            None
        }
        Family::Press(allowed) if allowed.iter().all(|k| k.starts_with('2')) => {
            let mut moves: Vec<_> = keys[..=press].iter().map(|k| k & 15).collect();
            moves.dedup();
            let input = Notation::Numpad.describe(2 | button);
            if press + 1 == keys.len()
                && keys[i] == 2
                && keys[press] & 15 == 5
                && moves.ends_with(&[2, 5, 2, 5])
                && allowed.contains(&input.as_str())
            {
                return Some(format!("2 5 2 {}", Notation::Numpad.describe(keys[press])));
            }
            None
        }
        _ => None,
    }
}

pub(super) fn pattern(
    log: &Log,
    family: &Family,
    ticks: &[Tick<'_>],
    index: usize,
) -> Option<String> {
    input_pattern(family, &history(log, ticks, index))
}

pub(super) fn double_down(
    log: &Log,
    seat: usize,
    family: &Family,
    ticks: &[Tick<'_>],
    index: usize,
) -> Option<String> {
    let keys = history(log, ticks, index);
    input_pattern(family, &keys)?;
    let (&press, before) = keys.split_last()?;
    let mut path = before.to_vec();
    path.dedup();
    if path != [5, 2, 5, 2] {
        return None;
    }
    let down = index - before.len() + before.iter().position(|&key| key == 2)?;
    log.samples[ticks[down].index..ticks[index].index]
        .iter()
        .all(|s| crate::log::guard::movement(&s.action[seat]))
        .then(|| Notation::Numpad.describe(press))
}

pub(super) fn draw_after_movement(
    log: &Log,
    seat: usize,
    family: &Family,
    ticks: &[Tick<'_>],
    index: usize,
) -> Option<String> {
    let keys = history(log, ticks, index);
    input_pattern(family, &keys)?;
    let (&press, before) = keys.split_last()?;
    let rows = &log.samples[ticks[index - before.len()].index..ticks[index].index];
    (before.iter().all(|key| key & !15 == 0)
        && rows
            .iter()
            .all(|s| crate::log::guard::movement(&s.action[seat])))
    .then(|| Notation::Numpad.describe(press))
}

pub(super) fn earlier_chant<'a>(
    log: &Log,
    family: &Family,
    ticks: &[Tick<'_>],
    index: usize,
    details: &mut Details<'a>,
) -> Option<Evidence<'a>> {
    let keys = history(log, ticks, index);
    input_pattern(family, &keys)?;
    let end = keys.len() - 1;
    let prior = &ticks[index - end..index];
    let normal = prior.first()?.action?;
    if !matches!(normal, "NmlAtk2C" | "NmlAtk2D")
        || prior.iter().any(|tick| tick.action != Some(normal))
        || keys[0] != 2
        || keys[end] & !15 != 0
    {
        return None;
    }
    let mut path: Vec<_> = keys.iter().map(|key| key & 15).collect();
    path.dedup();
    if !matches!(path.as_slice(), [2, 3, 6] | [2, 3, 6, 5]) {
        return None;
    }
    let press = keys.iter().position(|key| key & ATTACKS != 0)?;
    let matched = keys.iter().position(|key| key & 15 == 6)?;
    if end - press <= BUFFER || press >= matched {
        return None;
    }
    details.offsets = Some(vec![end - press]);
    details.matched_offset = Some(end - matched);
    Some(Evidence::Edge(
        Notation::Numpad.describe(keys[press]),
        Notation::Numpad.describe(keys[matched]),
    ))
}

fn describe(evidence: &Evidence, details: &Details, id: Option<u8>) -> String {
    match evidence {
        Evidence::Previous { name, shared, .. } => {
            let command = name.split("  ").next().unwrap_or(name);
            if *shared {
                format!("From {command} during previous tick")
            } else {
                format!("After {command}")
            }
        }
        Evidence::DoubleDown(key) => format!("Two down taps into {key}"),
        Evidence::Input(key) => format!("Fresh {key} at start"),
        Evidence::Diagonal(a, b) => format!("Held {a} into {b}"),
        Evidence::Edge(a, b) => {
            let offset = details
                .offsets
                .as_deref()
                .and_then(|v| v.first())
                .copied()
                .unwrap_or_default();
            let when = |key: &str, n: usize| match n {
                0 => format!("{key} at start"),
                1 => format!("{key} one tick earlier"),
                _ => format!("{key} {n} ticks earlier"),
            };
            if let Some(n) = details.matched_offset
                && n != offset
            {
                format!("{a} (−{offset})    {b} (−{n}) ticks")
            } else {
                when(a, offset)
            }
        }
        Evidence::Unresolved(reason) => details.competing.and_then(|s| label(id, s)).map_or_else(
            || reason.to_string(),
            |m| format!("{} in between", m.split("  ").next().unwrap_or(&m)),
        ),
    }
}

pub(crate) fn timeline(log: &Log, seat: usize, actions: &usage::Meter) -> Vec<Trace> {
    let Some(id) = log.characters.map(|ids| ids[seat]) else {
        return vec![];
    };
    if log.replay_id.is_none() || log.samples.first().is_none_or(|s| s.observed.is_none()) {
        return vec![];
    }
    let fighter = fighter_name(Some(id));
    let mut events = vec![];
    let mut track = None;
    for row in &actions.rows {
        let Some(kind) = family(fighter, &row.label) else {
            continue;
        };
        let Some(name) = label(Some(id), &row.label) else {
            continue;
        };
        let ticks = track.get_or_insert_with(|| super::super::ticks(log, seat));
        for &sample_index in &row.indices {
            let i = ticks.partition_point(|t| t.index <= sample_index as usize) - 1;
            let mut details = Details::default();
            let evidence = identify(log, seat, &kind, ticks, i, &mut details);
            let unresolved = matches!(evidence, Evidence::Unresolved(_));
            let mut keys = history(log, ticks, i);
            let observed_pattern = if unresolved {
                input_pattern(&kind, &keys)
            } else {
                None
            };
            keys.dedup();
            events.push(Trace {
                sample_index,
                family: name.clone(),
                transition_sample_index: details.transition,
                press_ticks_before_start: details
                    .offsets
                    .as_deref()
                    .and_then(|offsets| if let [v] = offsets { Some(*v) } else { None }),
                match_ticks_before_start: details.matched_offset,
                evidence: describe(&evidence, &details, Some(id)),
                unresolved,
                observed_pattern,
                relative_inputs: keys
                    .iter()
                    .map(|&v| Notation::Numpad.describe(v))
                    .collect::<Vec<_>>()
                    .join(" "),
            });
        }
    }
    events.sort_by_key(|e| e.sample_index);
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_direction_path_stays_secondary_to_an_intervening_normal() {
        let mut rows = (1..=16).map(|t| (t, 0, "CmnActStand")).collect::<Vec<_>>();
        rows[12].1 = 2;
        rows[13].1 = 2;
        rows[14] = (15, 70, "NmlAtk2C");
        rows[15] = (16, 68, "Magic");
        let mut log = super::super::super::tests::observed(&rows);
        log.characters = Some([1, 23]);
        log.replay_id = Some("paired".into());
        let data = usage::analyze(&log);
        let events = timeline(&log, 1, &data.actions[1]);
        assert_eq!(events.len(), 1);
        assert!(events[0].unresolved);
        assert_eq!(events[0].observed_pattern.as_deref(), Some("236S"));
        assert_eq!(events[0].relative_inputs, "5 2 3S 6S");
        assert!(events[0].evidence.contains("2S"));
        let report = super::super::super::extract(&log, [None, None]);
        let g = &report["seats"][1]["variantGroups"][0];
        assert_eq!(g["basis"], "unresolved");
        assert_eq!(g["examples"][0]["observedPattern"], "236S");
        log.samples[13].observed.as_mut().unwrap().facing[1] = 0;
        assert!(
            timeline(&log, 1, &data.actions[1])[0]
                .observed_pattern
                .is_none()
        );
        log.replay_id = None;
        assert!(timeline(&log, 1, &data.actions[1]).is_empty());
    }
    #[test]
    fn pattern_requires_contiguous_directions_one_press_and_matching_button() {
        let family = Family::QuarterCircle(&["4K"]);
        let mut keys = [5; 16];
        keys[12..].copy_from_slice(&[2, 1, 33, 36]);
        assert_eq!(input_pattern(&family, &keys).as_deref(), Some("214K"));
        for (i, key) in [
            (12, 5),
            (13, 6),
            (15, 4),
            (14, 65),
            (11, 37),
            (15, 38),
            (11, 1029),
        ] {
            let mut bad = keys;
            bad[i] = key;
            assert_eq!(input_pattern(&family, &bad), None);
        }
        let family = Family::Press(&["4D", "6D"]);
        keys[12..].copy_from_slice(&[4, 4, 388, 388]);
        assert_eq!(input_pattern(&family, &keys).as_deref(), Some("4H+D"));
        keys[14] = 390;
        assert_eq!(input_pattern(&family, &keys), None);
        let family = Family::Press(&["2K"]);
        keys[12..].copy_from_slice(&[2, 5, 2, 37]);
        assert_eq!(input_pattern(&family, &keys).as_deref(), Some("2 5 2 5K"));
        keys[12] = 5;
        assert_eq!(input_pattern(&family, &keys), None);
    }
}
