use super::{Band, Cache, Kind, Pin, log};
use log::{Log, Sample, review};

fn clock(s: &Sample) -> Option<u32> {
    let [a, b] = s.observed.as_ref()?.clocks;
    (a == b).then_some(a)
}

pub(super) fn adjacent(a: &Sample, b: &Sample) -> bool {
    matches!(b.frame.checked_sub(a.frame), Some(0 | 1))
        && match (clock(a), clock(b)) {
            (Some(x), Some(y)) => matches!(y.checked_sub(x), Some(0 | 1)),
            _ => a.observed.is_none() && b.observed.is_none(),
        }
}

pub(super) fn move_label(id: Option<u8>, name: &str) -> Option<String> {
    let mut label = log::moves::label(id, name)?;
    if name == "NmlAtk5CFar_2nd" {
        label = "Slash follow-up".into();
    }
    Some(label)
}

fn intro(log: &Log) -> Option<usize> {
    let mut end = None;
    for (i, s) in log.samples.iter().enumerate() {
        let Some(t) = clock(s) else { break };
        if s.round != 1
            || s.hp != Some([420; 2])
            || (i == 0 && t > 1)
            || (i > 0 && !adjacent(&log.samples[i - 1], s))
        {
            break;
        }
        if t == 0 {
            continue;
        }
        if s.action.iter().all(|a| a == "CmnActEntryWait") {
            end = Some(i);
        } else if end.is_some()
            || !s
                .action
                .iter()
                .all(|a| matches!(a.as_str(), "CmnActStand" | "CmnActEntryWait"))
        {
            break;
        }
    }
    end
}

fn wall(s: &Sample, seat: usize) -> bool {
    let Some(kind) = s.action[1 - seat].strip_prefix("WSB_Slave_") else {
        return false;
    };
    matches!(kind, "Slide" | "Up" | "Down" | "Bound")
        && s.action[seat]
            .strip_prefix("WSB_Master_")
            .is_some_and(|phase| phase == "Wait" || phase == kind)
}

// Only roster-matched states qualify. Command motions also match ordinary specials.
fn overdrive(action: &str) -> Option<Kind> {
    match action {
        "DragonInstall" => Some(Kind::Install),
        "ABA_ULT1"
        | "ABA_ULT2"
        | "LoopTheLoop"
        | "KillMachine_Land"
        | "SugoiNaNaNaNanigaDerukana"
        | "KachoFugetsu"
        | "Sai"
        | "ASK_Ultimate1"
        | "ASK_Ultimate2"
        | "ByakueRenshou"
        | "OneVision"
        | "KenjyuAir"
        | "KenjyuLand"
        | "TsuraneSanzuWatashi"
        | "Ultimate2"
        | "AirZanseiRouga"
        | "BankiMessai"
        | "ZanseiRouga"
        | "ELP_Ultimate1"
        | "NaNaNaNanigaDerukana"
        | "exciting"
        | "AirUltimate"
        | "LandUltimate"
        | "GLD_Ultimate1"
        | "GLD_Ultimate2"
        | "Routine_Super"
        | "Genkai_Air"
        | "Genkai_Land"
        | "Megalomania"
        | "ElysionDriver"
        | "UNI_ULT00_MDBuster"
        | "USG_ULT_02"
        | "AirRideTheLightning"
        | "RideTheLightning"
        | "SacredEdge"
        | "LeidenschaftDirigent"
        | "StahlWirbel"
        | "LUC_ULT_01"
        | "AirGoshogawara"
        | "Goshogawara"
        | "Yamada"
        | "SeptemVoices"
        | "Winger"
        | "Wasureyuki"
        | "Zansetsu"
        | "Giganter"
        | "HeavenlyPBuster"
        | "KAO_ULT01_CS"
        | "KAO_ULT02_BK"
        | "KAO_ULT03_DbD"
        | "Falstelo"
        | "Morutobato"
        | "RTL_Land"
        | "TyrantBarrel"
        | "sly_ULT_01"
        | "sly_ULT_02"
        | "HMC"
        | "TyrantRave"
        | "TST_Ultimate1"
        | "TST_Ultimate2"
        | "Amorphous"
        | "SunVoid"
        | "SunVoid_Air" => Some(Kind::Super),
        _ => None,
    }
}

fn persists(log: &Log, i: usize, active: impl Fn(&Sample) -> bool) -> bool {
    let s = &log.samples[i];
    let mut last = s;
    for next in &log.samples[i + 1..] {
        if next.round != s.round || !adjacent(last, next) || !active(next) {
            break;
        }
        if clock(next).unwrap_or(next.frame) != clock(s).unwrap_or(s.frame) {
            return true;
        }
        last = next;
    }
    false
}

fn confirmed(log: &Log, i: usize, seat: usize, kind: Kind) -> bool {
    let s = &log.samples[i];
    let active = |p: &Sample| match kind {
        Kind::Wall => wall(p, seat),
        _ => p.action[seat] == s.action[seat],
    };
    let Some(t) = clock(s) else { return false };
    let Some(prev) = i.checked_sub(1).map(|p| &log.samples[p]) else {
        return false;
    };
    if prev.round != s.round
        || !adjacent(prev, s)
        || active(prev)
        || prev.action[seat].starts_with("Action ")
        || matches!(prev.action[seat].as_str(), "Unknown action" | "")
    {
        return false;
    }
    let start = log.samples[..i]
        .partition_point(|p| p.observed.as_ref().is_some_and(|o| o.clocks[seat] < t));
    start > 0
        && adjacent(&log.samples[start - 1], &log.samples[start])
        && !log.samples[start - 1..i]
            .iter()
            .any(|p| p.round != s.round || active(p))
        && persists(log, i, active)
}

fn drops(log: &Log, pins: &mut Vec<Pin>) {
    for (seat, mut health) in log::health::analyze(log).into_iter().enumerate() {
        health
            .drops
            .sort_unstable_by_key(|d| (std::cmp::Reverse(d.amount), d.index));
        let mut count = 0;
        for d in health.drops {
            let i = d.index as usize;
            let s = &log.samples[i];
            let Some(hp) = s.hp else { continue };
            if hp.contains(&0) || !adjacent(&log.samples[i - 1], s) {
                continue;
            }
            if persists(log, i, |next| next.hp.is_some_and(|p| p[seat] <= hp[seat])) {
                pins.push(Pin {
                    index: i,
                    seat,
                    kind: Kind::Loss(d.amount),
                });
                count += 1;
            }
            if count == 3 {
                break;
            }
        }
    }
}

fn band(log: &Log, start: usize, end: usize, label: u32) -> Band {
    let frames = log.replay_id.as_deref().and_then(|id| {
        let mut range = (start..=end).filter_map(|i| log.input_frame(id, i));
        let first = range.next()?;
        Some([first as usize, range.next_back().unwrap_or(first) as usize])
    });
    Band {
        samples: [start, end],
        frames,
        label,
    }
}

pub(super) fn build(log: &Log) -> Cache {
    let mut cache = Cache {
        score: review::score(log),
        conflicts: review::conflicts(log),
        kos: review::kos(log),
        ..Default::default()
    };
    let samples = &log.samples;
    if let Some(end) = intro(log) {
        cache.shades.push(band(log, 0, end, 0));
    }
    for &i in &cache.kos {
        let Some(hp) = samples[i].hp else { continue };
        let mut end = i;
        while let Some(next) = samples.get(end + 1)
            && next.hp == Some(hp)
            && adjacent(&samples[end], next)
        {
            end += 1;
        }
        cache.shades.push(band(log, i, end, 1));
        cache.pins.push(Pin {
            index: i,
            seat: usize::from(hp[0] == 0),
            kind: Kind::Ko,
        });
    }
    let mut round = 0;
    let mut start = 0;
    for (i, s) in samples.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| &samples[p]);
        let next = if prev.is_none_or(|p| p.round != s.round) {
            review::round(log, i)
        } else if s.hp.is_some_and(|hp| hp.contains(&0)) {
            round
        } else {
            s.round
        };
        if next != round {
            if i > 0 && round > 0 {
                cache.rounds.push(band(log, start, i - 1, round));
            }
            start = i;
            round = next;
        }
        let reset = i == start || prev.is_some_and(|p| !adjacent(p, s));
        for seat in 0..2 {
            let action = &s.action[seat];
            if !reset && prev.is_some_and(|p| p.action[seat] == *action) {
                continue;
            }
            let label = move_label(log.characters.map(|c| c[seat]), action);
            if !reset {
                let kind = if wall(s, seat) {
                    Some(Kind::Wall)
                } else {
                    label.as_ref().and_then(|_| overdrive(action))
                };
                if review::burst_at(log, i, seat) {
                    cache.pins.push(Pin {
                        index: i,
                        seat,
                        kind: Kind::Burst,
                    });
                } else if let Some(kind) = kind
                    && confirmed(log, i, seat, kind)
                {
                    cache.pins.push(Pin {
                        index: i,
                        seat,
                        kind,
                    });
                }
            }
            if reset || label.is_some() {
                cache.moves[seat].push((i, label));
            }
        }
    }
    if round > 0 {
        cache
            .rounds
            .push(band(log, start, samples.len() - 1, round));
    }
    drops(log, &mut cache.pins);
    cache.pins.sort_by_key(|p| p.index);
    cache
}
