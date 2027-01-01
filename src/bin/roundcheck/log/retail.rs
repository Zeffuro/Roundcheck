use super::{Log, MAX_SAMPLES, Sample, Serialize};

use roundcheck::strive::{CANCEL_COLUMNS, TIMING_COLUMNS, attack, player};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cancel {
    pub attack_flags: u32,
    pub contact: bool,
    pub matched_routes: Option<u32>,
}

impl Cancel {
    pub fn flags(self) -> Vec<&'static str> {
        let mut result = Vec::new();
        if let Some(matches) = self.matched_routes {
            if matches & attack::CHAIN != 0 {
                result.push("Chain");
            }
            if matches & attack::FLEX != 0 {
                result.push("Flex");
            }
        } else {
            result.push("Routes unknown");
        }
        for (bit, label) in [
            (attack::SPECIAL, "Special"),
            (attack::JUMP, "Jump"),
            (attack::DASH, "Dash"),
            (attack::OVERDRIVE, "Super"),
            (attack::AIR_DASH, "Air dash"),
            (attack::AIR_BACK_DASH, "Air backdash"),
        ] {
            if self.attack_flags & bit != 0 {
                result.push(label);
            }
        }
        result
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Timing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel: Option<Cancel>,
    pub action_time: u32,
    pub hitstop: u32,
    pub enable_flags: u32,
    pub blockstun: u32,
    pub hitstun_raw: i32,
}

impl Timing {
    pub fn normals(self) -> bool {
        self.enable_flags & player::NORMAL_ATTACK != 0
    }

    fn read<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Option<Self> {
        let t = Self {
            cancel: None,
            action_time: fields.next()?.parse().ok()?,
            hitstop: fields.next()?.parse().ok()?,
            enable_flags: fields.next()?.parse().ok()?,
            blockstun: fields.next()?.parse().ok()?,
            hitstun_raw: fields.next()?.parse().ok()?,
        };
        (t.action_time <= 100_000 && t.hitstop <= 1000 && t.blockstun <= 1000).then_some(t)
    }
}

const HEADER: &str = "round,game_frame,p1_clock,p2_clock,p1_rec,p1_action_id,p1_x,p1_y,p1_face,p2_rec,p2_action_id,p2_x,p2_y,p2_face,p1_tension_raw,p1_burst_raw,p2_tension_raw,p2_burst_raw";

#[derive(Debug, Serialize)]
pub struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<[Timing; 2]>,
    pub action_ids: [Option<u32>; 2],
    pub clocks: [u32; 2],
    pub x: [i32; 2],
    pub y: [i32; 2],
    pub facing: [u8; 2],
    pub tension_raw: [u32; 2],
    pub burst_raw: [u32; 2],
}

impl State {
    pub fn gap(&self) -> [u32; 2] {
        [self.x[0].abs_diff(self.x[1]), self.y[0].abs_diff(self.y[1])]
    }
}

impl Log {
    pub fn spacing(&self, index: usize) -> Option<String> {
        let current = self.samples.get(index)?;
        let [x, y] = current.observed.as_ref()?.gap();
        let mut text = format!("X gap {x}    Y gap {y}");
        if let Some(frame) = current.frame.checked_sub(10) {
            let target = (current.round, frame);
            let start = self.samples[..index].partition_point(|s| (s.round, s.frame) < target);
            let previous = &self.samples[start..index];
            let readings = previous.iter().take_while(|s| (s.round, s.frame) == target);
            let mut gaps = readings.filter_map(|s| Some(s.observed.as_ref()?.gap()[0]));
            if let Some(before) = gaps.next()
                && gaps.all(|gap| gap == before)
            {
                let delta = i64::from(x) - i64::from(before);
                text.push_str(&format!("    X change {delta:+} in 10f"));
            }
        }
        Some(text)
    }

    pub fn clock_sample(&self, id: &str, frame: u32, selected: usize) -> Option<usize> {
        if self.replay_id.as_deref() != Some(id) {
            return None;
        }
        if self.input_frame(id, selected) == Some(frame) {
            return Some(selected);
        }
        let target = frame.checked_add(1)?;
        let index = self
            .samples
            .partition_point(|s| s.observed.as_ref().is_some_and(|o| o.clocks[0] <= target))
            .checked_sub(1)?;
        (self.samples[index].observed.as_ref()?.clocks == [target; 2]).then_some(index)
    }

    pub fn input_frame(&self, id: &str, index: usize) -> Option<u32> {
        let [a, b] = self.samples.get(index)?.observed.as_ref()?.clocks;
        if self.replay_id.as_deref() != Some(id) || a != b {
            return None;
        }
        a.checked_sub(1)
    }

    pub fn facing(&self, id: &str, seat: usize, press: u32) -> Option<u8> {
        if self.replay_id.as_deref() != Some(id) {
            return None;
        }
        let target = press.checked_add(1)?;
        let index = self
            .samples
            .partition_point(|s| s.observed.as_ref().is_some_and(|o| o.clocks[seat] < target));
        let mut facing = None;
        let mut mask = None;
        for sample in &self.samples[index..] {
            let state = sample.observed.as_ref()?;
            if state.clocks[seat] != target {
                break;
            }
            if state.clocks[1 - seat] != target
                || facing.is_some_and(|v| v != state.facing[seat])
                || mask.is_some_and(|v| Some(v) != sample.masks[seat])
            {
                return None;
            }
            facing = Some(state.facing[seat]);
            mask = sample.masks[seat];
        }
        facing
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Resources,
    Health,
    Actions,
    Timing,
    Cancels,
}

fn sample(line: &str, format: Format) -> Option<Sample> {
    let mut fields = line.split(',');
    let mut values = [0i64; 18];
    for cell in &mut values {
        *cell = fields.next()?.parse().ok()?;
    }
    let hp = if format != Format::Resources {
        match (fields.next()?, fields.next()?) {
            ("", "") => None,
            (a, b) => {
                let pair = [a.parse::<u16>().ok()?, b.parse::<u16>().ok()?];
                if pair.iter().any(|&v| v > 420) {
                    return None;
                }
                Some(pair)
            }
        }
    } else {
        None
    };
    let names = if !matches!(format, Format::Resources | Format::Health) {
        [fields.next()?, fields.next()?]
    } else {
        ["", ""]
    };
    let timing = if matches!(format, Format::Timing | Format::Cancels) {
        let mut pair = [Timing::read(&mut fields)?, Timing::read(&mut fields)?];
        if format == Format::Cancels {
            for t in &mut pair {
                t.cancel = Some(Cancel {
                    matched_routes: None,
                    attack_flags: fields.next()?.parse().ok()?,
                    contact: match fields.next()? {
                        "1" => true,
                        "0" => false,
                        _ => return None,
                    },
                });
            }
            for t in &mut pair {
                let cancel = t.cancel.as_mut()?;
                let value = fields.next()?;
                if !value.is_empty() {
                    let bits: u32 = value.parse().ok()?;
                    if bits & !(attack::CHAIN | attack::FLEX) != 0
                        || bits & !cancel.attack_flags != 0
                        || (!cancel.contact && bits & attack::CHAIN != 0)
                    {
                        return None;
                    }
                    cancel.matched_routes = Some(bits);
                }
            }
        }
        Some(pair)
    } else {
        None
    };
    if fields.next().is_some()
        || names.iter().any(|name| {
            name.len() > 32 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    {
        return None;
    }
    let unsigned = |i: usize| u32::try_from(values[i]).ok();
    let pair = |a, b| Some([unsigned(a)?, unsigned(b)?]);
    let frame = unsigned(1)?;
    let round = unsigned(0)?;
    let clocks = pair(2, 3)?;
    let facing = [values[8].try_into().ok()?, values[13].try_into().ok()?];
    if round > 32
        || frame > 100_000
        || clocks.iter().any(|&v| v > 100_000)
        || facing.iter().any(|&v| v > 1)
    {
        return None;
    }
    let action_ids = pair(5, 10)?.map(|id| (id != u32::MAX).then_some(id));
    let action = std::array::from_fn(|seat| match (names[seat], action_ids[seat]) {
        ("", None) => "Unknown action".into(),
        ("", Some(id)) => format!("Action {id}"),
        (name, _) => name.to_owned(),
    });
    Some(Sample {
        round,
        frame,
        action,
        hp,
        seconds: f64::from(clocks[0].saturating_sub(1)) / 60.,
        masks: [
            Some(values[4].try_into().ok()?),
            Some(values[9].try_into().ok()?),
        ],
        observed: Some(State {
            timing,
            action_ids,
            clocks,
            facing,
            x: [values[6].try_into().ok()?, values[11].try_into().ok()?],
            y: [values[7].try_into().ok()?, values[12].try_into().ok()?],
            tension_raw: pair(14, 16)?,
            burst_raw: pair(15, 17)?,
        }),
    })
}

pub(super) fn parse(text: &str) -> Result<Log, String> {
    let mut lines = text.lines();
    let header = lines.next().unwrap_or_default();
    const ACTIONS: &str = ",p1_hp,p2_hp,p1_bbs,p2_bbs";
    let format = match header.strip_prefix(HEADER) {
        Some("") => Format::Resources,
        Some(",p1_hp,p2_hp") => Format::Health,
        Some(ACTIONS) => Format::Actions,
        Some(s) if s.strip_prefix(ACTIONS) == Some(TIMING_COLUMNS) => Format::Timing,
        Some(s)
            if s.strip_prefix(ACTIONS)
                .and_then(|s| s.strip_prefix(TIMING_COLUMNS))
                == Some(CANCEL_COLUMNS) =>
        {
            Format::Cancels
        }
        _ => return Err("Unsupported Roundcheck observation header.".into()),
    };
    let health = format != Format::Resources;
    let mut log = Log {
        tension_chart: !health,
        clock: if health {
            "P1 clock at 60 fps    HP    Repeated samples retained"
        } else {
            "P1 clock at 60 fps    Raw tension    Repeated samples retained"
        },
        ..Default::default()
    };
    for (i, line) in lines.enumerate() {
        if i >= MAX_SAMPLES {
            return Err("Too many observed samples.".into());
        }
        let next = sample(line, format)
            .ok_or_else(|| format!("Invalid observation at line {}.", i + 2))?;
        if let Some(last) = log.samples.last() {
            if (next.round, next.frame) < (last.round, last.frame)
                || (0..2).any(|s| {
                    next.observed.as_ref().unwrap().clocks[s]
                        < last.observed.as_ref().unwrap().clocks[s]
                })
            {
                return Err("Observation rewind.".into());
            }
            if next.round == last.round {
                log.missing += u64::from((next.frame - last.frame).saturating_sub(1));
            }
        }
        log.samples.push(next);
    }
    if log.samples.is_empty() {
        return Err("No observed samples.".into());
    }
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spacing_uses_exact_frames_and_handles_negative_coordinates() {
        let row = "1,8,9,9,16,107,-400,0,1,0,4294967295,22,10,0,100,200,300,400";
        let later = row.replace("1,8,", "1,18,").replace("-400", "-300");
        let log = parse(&format!("{HEADER}\n{row}\n{later}")).unwrap();
        assert_eq!(
            log.spacing(1).unwrap(),
            "X gap 322    Y gap 10    X change -100 in 10f"
        );
        let other = row
            .replace("-400", "-2147483648")
            .replace(",22,", ",2147483647,");
        let log = parse(&format!("{HEADER}\n{row}\n{other}\n{later}")).unwrap();
        assert!(log.spacing(1).unwrap().contains("4294967295"));
        assert!(!log.spacing(2).unwrap().contains("change"));
        let log = parse(&format!(
            "{HEADER}\n{row}\n{}",
            later.replacen("1,18", "2,18", 1)
        ))
        .unwrap();
        assert!(!log.spacing(1).unwrap().contains("change"));
    }
    #[test]
    fn named_actions_keep_common_ids_and_allow_missing_names() {
        let header = format!("{HEADER},p1_hp,p2_hp,p1_bbs,p2_bbs");
        let row = "1,8,9,9,16,107,-400,0,1,0,4294967295,22,10,0,100,200,300,400,54,0";
        let log = parse(&format!("{header}\n{row},,NmlAtk5CNear")).unwrap();
        let sample = &log.samples[0];
        assert_eq!(sample.action, ["Action 107", "NmlAtk5CNear"]);
        assert_eq!(
            sample.observed.as_ref().unwrap().action_ids,
            [Some(107), None]
        );
        for extra in [",", ",bad name,", ",,A,B", ",,=cmd"] {
            assert!(parse(&format!("{header}\n{row}{extra}")).is_err());
        }
    }
    #[test]
    fn timing_requires_the_full_extension_and_preserves_raw_counters() {
        let header = format!("{HEADER},p1_hp,p2_hp,p1_bbs,p2_bbs");
        let row = "1,8,8,8,16,107,-400,0,1,0,9,22,10,0,100,200,300,400,54,10,,NmlAtk5CNear";
        let old = parse(&format!("{header}\n{row}")).unwrap();
        assert!(old.samples[0].observed.as_ref().unwrap().timing.is_none());
        let parse_extra = |extra: &str| parse(&format!("{header}{TIMING_COLUMNS}\n{row},{extra}"));
        let new = parse_extra("1,8,3271622656,14,10001,15,0,4096,0,0").unwrap();
        let [a, b] = new.samples[0].observed.as_ref().unwrap().timing.unwrap();
        assert_eq!((a.hitstop, a.blockstun, a.hitstun_raw), (8, 14, 10001));
        assert!(!a.normals() && b.normals());
        assert_eq!(b.action_time, 15);
        for bad in [
            "1,8,0,14,10",
            "1,-1,0,14,10,15,0,0,0,0",
            "1,0,0,14,10,15,0,0,0,0,1",
        ] {
            assert!(parse_extra(bad).is_err());
        }
    }

    #[test]
    fn preserves_distinct_snapshots_and_unknown_health() {
        let row = "1,8,9,9,16,107,-400,0,1,0,4294967295,22,10,0,100,200,300,400";
        let other = row.replace(",-400,", ",-402,");
        let mut log =
            super::super::parse(format!("{HEADER}\r\n{row}\r\n{other}").as_bytes(), true).unwrap();
        let with_hp = parse(&format!("{HEADER},p1_hp,p2_hp\n{row},54,0")).unwrap();
        assert_eq!(with_hp.samples[0].hp, Some([54, 0]));
        assert!(parse(&format!("{HEADER},p1_hp,p2_hp\n{row},80,421")).is_err());
        assert_eq!(log.samples.len(), 2);
        log.replay_id = Some("abc".into());
        assert_eq!(log.clock_sample("abc", 8, 0), Some(0));
        assert_eq!(log.clock_sample("abc", 8, 1), Some(1));
        assert_eq!(log.clock_sample("abc", 8, 2), Some(1));
        assert_eq!(log.clock_sample("abc", 7, 0), None);
        assert_eq!(log.clock_sample("def", 8, 0), None);
        assert_eq!(log.input_frame("abc", 0), Some(8));
        assert_eq!(log.input_frame("def", 0), None);
        assert_eq!(log.facing("abc", 0, 8), Some(1));
        assert_eq!(log.facing("other", 0, 8), None);
        assert_eq!(log.facing("abc", 1, 7), None);
        log.samples[1].observed.as_mut().unwrap().facing[0] = 0;
        assert_eq!(log.facing("abc", 0, 8), None);
        assert_eq!(log.samples[1].hp, None);
        let state = log.samples[1].observed.as_ref().unwrap();
        assert_eq!(state.x, [-402, 22]);
        assert_eq!(state.burst_raw, [200, 400]);
        log.samples[1].observed.as_mut().unwrap().clocks = [9, 10];
        assert_eq!(log.clock_sample("abc", 8, 1), None);
        assert_eq!(log.input_frame("abc", 1), None);
        log.samples[0].observed.as_mut().unwrap().clocks = [0, 0];
        assert_eq!(log.input_frame("abc", 0), None);
        assert!(parse(&format!("{HEADER}\n{row},4")).is_err());
        assert!(parse(&format!("{HEADER}\n{row}\n{}", row.replace("1,8,", "1,7,"))).is_err());
    }
}
