use super::super::{
    log::{self, Sample, review},
    units,
};

#[derive(Default)]
pub(in crate::ui) struct Match {
    pub(super) first: u32,
    pub(super) capture: Option<[u8; 32]>,
    pub(super) hits: [Vec<Hit>; 2],
    pub(super) losses: [Vec<Loss>; 2],
}

pub(super) struct Hit {
    pub index: usize,
    pub frame: u32,
    pub label: String,
    pub damage: u16,
    pub follow: Option<bool>,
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
            }
        }
        result
    }
}
