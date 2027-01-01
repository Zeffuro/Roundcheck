use super::super::{
    log::{self, Sample, review},
    units,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(in crate::ui) struct Match {
    pub(super) first: u32,
    pub(super) capture: Option<[u8; 32]>,
    pub(super) hits: [Vec<Hit>; 2],
    pub(super) losses: [Vec<Loss>; 2],
    pub(super) missing_meter: [usize; 2],
    pub(super) drops: [usize; 2],
    pub(super) usage: [[Vec<Group>; 4]; 2],
    pub(super) context: BTreeMap<usize, Context>,
    pub(super) scaled: bool,
    pub(super) clean_clocks: bool,
}

pub(super) struct Group {
    pub label: String,
    pub events: Vec<(usize, u32)>,
}

#[derive(Default)]
pub(super) struct Context {
    pub start: u32,
    pub round: u32,
    pub gap: Option<f64>,
    pub moves: [String; 2],
    pub states: [String; 2],
    pub guard: [bool; 2],
}

pub(super) struct Hit {
    pub index: usize,
    pub frame: u32,
    pub label: String,
    pub damage: u16,
    pub before: String,
    pub follow: Option<bool>,
    pub ko: bool,
    pub range: Option<usize>,
    pub reply: Option<(usize, u32, String)>,
}

pub(super) struct Loss {
    pub frame: u32,
    pub index: usize,
    pub tension: u32,
    pub burst: u32,
}

fn hurt(action: &str) -> bool {
    action.strip_prefix("CmnAct").is_some_and(|s| {
        [
            "Nokezori",
            "BDown",
            "FDown",
            "Blowoff",
            "WallHaritsuki",
            "VDown",
            "QuickDown",
        ]
        .iter()
        .any(|prefix| s.starts_with(prefix))
    })
}

fn continuous(a: &Sample, b: &Sample) -> bool {
    a.round == b.round && review::adjacent(a, b) && a.hp.is_some() && b.hp.is_some()
}

fn reply(
    samples: &[Sample],
    i: usize,
    attacker: usize,
    starts: &[[Option<&str>; 2]],
) -> Option<(usize, u32, String)> {
    let me = 1 - attacker;
    let mut guarded = false;
    let mut attack = None;
    for j in (0..i).rev() {
        let s = &samples[j];
        if !continuous(s, &samples[j + 1]) || samples[i].frame - s.frame > 60 {
            break;
        }
        if attack.is_none() && starts[j + 1][attacker].is_some() {
            attack = Some(samples[j + 1].frame);
        }
        let action = &s.action[attacker];
        if hurt(action) {
            break;
        }
        if !guarded
            && action.starts_with("CmnAct")
            && action.contains("Guard")
            && action.ends_with("Loop")
            && attack.is_some_and(|t| t - s.frame <= 15)
        {
            guarded = true;
        }
        if let Some(label) = starts[j][me] {
            return (guarded && samples[j..i].iter().all(|p| p.action[me] == s.action[me]))
                .then(|| (j, s.frame, label.to_owned()));
        }
    }
    None
}

// HP can change before the corresponding reaction appears in the state stream.
fn reaction(samples: &[Sample], i: usize, victim: usize) -> Option<usize> {
    let first = &samples[i];
    for j in i..samples.len() {
        let s = &samples[j];
        if s.frame.saturating_sub(first.frame) > 2
            || (j > i && !continuous(&samples[j - 1], s))
            || s.hp != first.hp
        {
            break;
        }
        if hurt(&s.action[victim]) {
            return Some(j);
        }
        if s.action[victim].contains("Guard") {
            break;
        }
    }
    None
}

fn follow(
    samples: &[Sample],
    i: usize,
    seat: usize,
    starts: &[[Option<&str>; 2]],
    drops: &[u16],
    reaction: usize,
) -> Option<bool> {
    let victim = 1 - seat;
    let first = &samples[i];
    if first.hp?.contains(&0) {
        return None;
    }
    let mut next = false;
    for j in i + 1..samples.len() {
        let s = &samples[j];
        let last = &samples[j - 1];
        if !review::adjacent(last, s) || (s.round != last.round && s.hp?[victim] != 0) {
            return None;
        }
        if s.frame - first.frame > 60
            || s.hp?[seat] < first.hp?[seat]
            || (j >= reaction && !hurt(&s.action[victim]))
        {
            return Some(false);
        }
        if starts[j][seat].is_some() {
            next = true;
        }
        if next && drops[j] > 0 && s.frame > first.frame {
            return Some(true);
        }
        if s.hp?[victim] == 0 || s.frame - first.frame == 60 {
            return Some(false);
        }
    }
    None
}

pub(super) const RANGES: [&str; 5] = [
    "Under 25%",
    "25 to 49%",
    "50 to 74%",
    "75 to 99%",
    "100% or farther",
];

fn spacing(distance: u32, opening: u32) -> usize {
    ((u64::from(distance) * 4 / u64::from(opening)).min(4)) as usize
}

impl Match {
    pub(in crate::ui) fn read(log: &log::Log, usage: &log::usage::Summary) -> Self {
        let mut result = Self {
            capture: log.capture,
            first: log.samples.first().map_or(0, |s| s.frame),
            ..Default::default()
        };
        let kos = review::kos(log);
        let samples = &log.samples;
        let opening = units::opening(log);
        result.scaled = opening.is_some();
        result.clean_clocks = log.coverage.as_ref().is_some_and(|seats| {
            seats
                .iter()
                .all(|c| c.conflicts == 0 && c.different == 0 && c.missing == 0)
        });

        let mut starts = vec![[None; 2]; samples.len()];
        for (seat, meter) in usage.moves.iter().enumerate() {
            for row in &meter.rows {
                for &i in &row.indices {
                    starts[i as usize][seat] = Some(row.label.as_str());
                }
            }
        }
        for seat in 0..2 {
            let victim = 1 - seat;
            result.drops[seat] = usage.health[seat].drops.len();
            let mut drops = vec![0; samples.len()];
            for d in &usage.health[victim].drops {
                drops[d.index as usize] = d.amount;
            }
            let mut current = starts.first().and_then(|s| s[seat]);
            for (i, s) in samples.iter().enumerate().skip(1) {
                let prev = &samples[i - 1];
                let ko = s.hp.is_some_and(|hp| hp[victim] == 0);
                if (!continuous(prev, s) && !ko) || s.action[seat] != prev.action[seat] {
                    current = None;
                }
                current = starts[i][seat].or(current);
                let Some(label) = current else { continue };
                if drops[i] == 0
                    || !review::adjacent(prev, s)
                    || (ko && kos.binary_search(&i).is_err())
                    || hurt(&prev.action[victim])
                    || s.hp.map(|hp| hp[seat]) != prev.hp.map(|hp| hp[seat])
                {
                    continue;
                }
                let Some(reaction) = reaction(samples, i, victim) else {
                    continue;
                };
                result.hits[seat].push(Hit {
                    index: i,
                    frame: s.frame,
                    label: label.to_owned(),
                    damage: drops[i],
                    before: prev.action[victim].trim_start_matches("CmnAct").to_owned(),
                    ko,
                    follow: follow(samples, i, seat, &starts, &drops, reaction),
                    range: opening
                        .zip(s.observed.as_ref())
                        .map(|(o, p)| spacing(p.gap()[0], o)),
                    reply: reply(samples, i, seat, &starts),
                });
            }
        }
        for i in kos {
            let seat = usize::from(samples[i].hp.unwrap()[1] == 0);
            if let Some(state) = &samples[i - 1].observed {
                result.losses[seat].push(Loss {
                    frame: samples[i].frame,
                    index: i,
                    tension: state.tension_raw[seat],
                    burst: state.burst_raw[seat],
                });
            } else {
                result.missing_meter[seat] += 1;
            }
        }
        result.index_examples(log, usage, &starts, opening);
        result
    }

    fn index_examples(
        &mut self,
        log: &log::Log,
        usage: &log::usage::Summary,
        starts: &[[Option<&str>; 2]],
        opening: Option<u32>,
    ) {
        let samples = &log.samples;
        let mut wanted = vec![false; samples.len()];
        if let Some(first) = wanted.first_mut() {
            *first = true;
        }
        for seat in 0..2 {
            for h in &self.hits[seat] {
                wanted[h.index] = true;
                if let Some((j, ..)) = h.reply {
                    wanted[j] = true;
                }
            }
            for loss in &self.losses[seat] {
                wanted[loss.index] = true;
            }
            for (dst, meter) in self.usage[seat].iter_mut().zip([
                &usage.moves[seat],
                &usage.buttons[seat],
                &usage.actions[seat],
            ]) {
                for row in &meter.rows {
                    let events = row
                        .indices
                        .iter()
                        .filter_map(|&i| {
                            let index = i as usize;
                            let s = samples.get(index)?;
                            wanted[index] = true;
                            Some((index, s.frame))
                        })
                        .collect();
                    dst.push(Group {
                        label: row.label.clone(),
                        events,
                    });
                }
            }
            let mut lost = BTreeMap::<_, Vec<_>>::new();
            for d in &usage.health[seat].drops {
                wanted[d.index as usize] = true;
                lost.entry(d.amount)
                    .or_default()
                    .push((d.index as usize, d.frame));
            }
            for (hp, events) in lost {
                self.usage[seat][3].push(Group {
                    label: format!("{hp} HP"),
                    events,
                });
            }
        }
        let mut start = 0;
        for (i, s) in samples.iter().enumerate() {
            if i > 0
                && (!review::adjacent(&samples[i - 1], s)
                    || (samples[i - 1].round != s.round && review::round(log, i) == s.round)
                    || (samples[i - 1].hp.is_some_and(|hp| hp.contains(&0))
                        && s.hp.is_some_and(|hp| !hp.contains(&0))))
            {
                start = i;
            }
            if !wanted[i] {
                continue;
            }
            while s.frame.saturating_sub(samples[start].frame) > 60 {
                start += 1
            }
            let moves = [0, 1].map(|seat| {
                let mut recent = starts[start..=i]
                    .iter()
                    .rev()
                    .filter_map(|x| x[seat])
                    .map(|label| label.split("  ").next().unwrap_or(label))
                    .take(3)
                    .collect::<Vec<_>>();
                recent.reverse();
                recent.join(" > ")
            });
            self.context.insert(
                i,
                Context {
                    round: review::round(log, i),
                    start: samples[start].frame,
                    gap: opening
                        .zip(samples[start].observed.as_ref())
                        .map(|(width, p)| f64::from(p.gap()[0]) / f64::from(width)),
                    moves,
                    states: [0, 1]
                        .map(|seat| s.action[seat].trim_start_matches("CmnAct").to_owned()),
                    guard: [0, 1].map(|seat| {
                        samples[start..=i]
                            .iter()
                            .any(|p| p.action[seat].contains("Guard"))
                    }),
                },
            );
        }
    }
}
