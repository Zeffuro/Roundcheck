use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
pub(crate) mod followups;
pub mod guard;
pub mod health;
pub(crate) mod moves;
pub(crate) mod retail;
pub mod review;
pub mod usage;

const MAX_SAFE: i64 = 9_007_199_254_740_991;
const MAX_SAMPLES: usize = 100_000;

#[derive(Debug, Default, Serialize)]
pub struct Log {
    #[serde(skip)]
    pub capture: Option<[u8; 32]>,
    #[serde(skip)]
    pub coverage: Option<[Coverage; 2]>,
    #[serde(skip)]
    pub source: &'static str,
    pub clock: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characters: Option<[u8; 2]>,
    #[serde(skip)]
    pub tension_chart: bool,
    pub samples: Vec<Sample>,
    pub missing: u64,
    pub stream: Option<Value>,
}

#[derive(Debug, serde::Deserialize)]
pub struct Coverage {
    pub conflicts: u32,
    pub different: u32,
    pub missing: u32,
}

#[derive(Debug, Serialize)]
pub struct Sample {
    pub frame: u32,
    pub hp: Option<[u16; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<retail::State>,
    pub action: [String; 2],
    pub masks: [Option<u16>; 2],
    pub seconds: f64,
    pub round: u32,
}

impl Log {
    fn push(&mut self, sample: Sample) -> Result<(), &'static str> {
        if self.samples.len() >= MAX_SAMPLES {
            return Err("Capture exceeds 100,000 samples.");
        }
        if sample.hp.iter().flatten().any(|&hp| hp > 420) {
            return Err("Expected HP between 0 and 420.");
        }
        if let Some(last) = self.samples.last() {
            if sample.round < last.round {
                return Err("Round rewind.");
            }
            if last.round == sample.round {
                if sample.frame <= last.frame {
                    return Err("Duplicate frame or rewind.");
                }
                self.missing += u64::from(sample.frame - last.frame - 1);
            }
        }
        self.samples.push(sample);
        Ok(())
    }
}

pub fn parse(bytes: &[u8], csv: bool) -> Result<Log, String> {
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("Capture exceeds 64 MiB.".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "Expected UTF-8 frame data.")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut log, source) = if csv && text.starts_with("round,game_frame,p1_clock,") {
        (retail::parse(text.trim())?, "Roundcheck observed CSV")
    } else if csv {
        (logger(text.trim())?, "Spaghetti Lab CSV")
    } else {
        (afterimage(text)?, "Afterimage JSONL")
    };
    log.source = source;
    Ok(log)
}

fn integer(cell: &str) -> Option<i64> {
    let n = cell.parse::<i64>().ok()?;
    (!cell.starts_with('+') && (-MAX_SAFE..=MAX_SAFE).contains(&n)).then_some(n)
}

fn action(cell: &str) -> Result<String, &'static str> {
    let text = cell.trim();
    if text.is_empty() || text.encode_utf16().count() > 256 {
        return Err("Invalid action.");
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(format!(
            "action {}",
            integer(text).ok_or("Invalid action number.")?
        ));
    }
    Ok(text.to_owned())
}

fn logger(text: &str) -> Result<Log, String> {
    const REQUIRED: [&str; 8] = [
        "qpc",
        "qpc_freq",
        "round",
        "game_frame",
        "p1_hp",
        "p2_hp",
        "p1_act",
        "p2_act",
    ];
    let mut lines = text.lines();
    let header = lines.next().ok_or("Empty frame log.")?;
    let mut columns = HashMap::new();
    for (i, key) in header.split(',').enumerate() {
        if (REQUIRED.contains(&key) || matches!(key, "p1_rec" | "p2_rec"))
            && columns.insert(key, i).is_some()
        {
            return Err("Duplicate frame CSV column.".into());
        }
    }
    if !REQUIRED.iter().all(|key| columns.contains_key(key)) {
        return Err("Expected a frame CSV with QPC, round, frame, actions and HP.".into());
    }
    let mut log = Log {
        clock: "QPC timestamps",
        ..Default::default()
    };
    let mut clock = None;
    for (index, line) in lines.enumerate() {
        let read = |key: &str| columns.get(key).and_then(|&i| line.split(',').nth(i));
        let number = |key: &str| {
            read(key)
                .and_then(integer)
                .ok_or_else(|| format!("Invalid {key}."))
        };
        let mask = |key: &str| {
            if !columns.contains_key(key) || read(key) == Some("") {
                return Ok(None);
            }
            match number(key)? {
                -1 => Ok(None),
                n => u16::try_from(n)
                    .map(Some)
                    .map_err(|_| "Invalid input flags.".to_string()),
            }
        };
        let mut row = || -> Result<(), String> {
            let tick = number("qpc")?;
            let hz = number("qpc_freq")?;
            let (origin, freq, last) = clock.unwrap_or((tick, hz, tick));
            if hz <= 0 || freq != hz || (clock.is_some() && tick <= last) {
                return Err("Invalid frequency or clock rewind.".into());
            }
            clock = Some((origin, hz, tick));
            log.push(Sample {
                frame: number("game_frame")?
                    .try_into()
                    .map_err(|_| "Invalid frame.")?,
                round: number("round")?.try_into().map_err(|_| "Invalid round.")?,
                observed: None,
                hp: Some([
                    number("p1_hp")?.try_into().map_err(|_| "Invalid HP.")?,
                    number("p2_hp")?.try_into().map_err(|_| "Invalid HP.")?,
                ]),
                masks: [mask("p1_rec")?, mask("p2_rec")?],
                action: [
                    action(read("p1_act").unwrap_or_default())?,
                    action(read("p2_act").unwrap_or_default())?,
                ],
                seconds: (tick - origin) as f64 / hz as f64,
            })?;
            Ok(())
        };
        row().map_err(|e| format!("Line {}: {e}", index + 2))?;
    }
    if log.samples.is_empty() {
        return Err("Empty frame log.".into());
    }
    if log.missing == 0 {
        log.stream = csv_stream(&log.samples);
    }
    Ok(log)
}

fn csv_stream(samples: &[Sample]) -> Option<Value> {
    let mut seats: [Vec<[usize; 3]>; 2] = Default::default();
    for (i, sample) in samples.iter().enumerate() {
        for (seat, mask) in seats.iter_mut().zip(sample.masks) {
            let flags = usize::from(mask?);
            if let Some(last) = seat.last_mut()
                && last[2] == flags
                && samples[i - 1].round == sample.round
            {
                last[1] += 1;
            } else {
                seat.push([i, 1, flags]);
            }
        }
    }
    Some(json!({
        "origin":"CSV row order", "frames":[samples.len(),samples.len()], "seats":seats,
        "columns":["startFrame0","heldFrames","rawFlags"]
    }))
}

fn state(player: &Value) -> Result<String, &'static str> {
    for key in ["bbs", "spr"] {
        if player[key].is_null() {
            continue;
        }
        let name = player[key].as_str().ok_or("Invalid player state.")?;
        if name.encode_utf16().count() > 256 {
            return Err("Invalid player state.");
        }
        if !name.trim().is_empty() {
            return Ok(name.trim().to_owned());
        }
    }
    Ok(String::new())
}

fn afterimage(text: &str) -> Result<Log, String> {
    let mut log = Log::default();
    let (mut header, mut footer, mut inputs) = (false, false, false);
    let (mut origin, mut previous, mut frame_clock) = (None, None, false);
    for (index, line) in text.lines().enumerate() {
        let fail = |reason: &str| format!("Line {}: {reason}", index + 1);
        if index >= 500_000 {
            return Err(fail("Capture exceeds 500,000 lines."));
        }
        if line.len() > 1024 * 1024 {
            return Err(fail("Record exceeds 1 MiB."));
        }
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let row: Value = serde_json::from_str(raw).map_err(|_| fail("Invalid JSON."))?;
        let kind = row["type"].as_str();
        if !header {
            if kind != Some("header") || row["schema"] != 1 {
                return Err(fail("Expected an Afterimage schema 1 header."));
            }
            header = true;
            continue;
        }
        if footer {
            return Err(fail("Unexpected data after footer."));
        }
        match kind {
            Some("footer") => {
                footer = true;
                continue;
            }
            Some("inputs") => {
                if inputs {
                    return Err(fail("Multiple input streams."));
                }
                inputs = true;
                log.stream = roundcheck::decode_inputs(raw.as_bytes())
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok());
                continue;
            }
            Some("frame") => {}
            _ => return Err(fail("Unexpected capture record.")),
        }
        let seconds = if row["t"].is_null() {
            frame_clock = true;
            0.0
        } else {
            let t = row["t"]
                .as_u64()
                .filter(|&t| t <= MAX_SAFE as u64)
                .ok_or_else(|| fail("Invalid timestamp."))?;
            if previous.is_some_and(|last| t < last) {
                return Err(fail("Timestamp rewind."));
            }
            frame_clock |= previous == Some(t);
            previous = Some(t);
            (t - *origin.get_or_insert(t)) as f64 / 1_000_000.0
        };
        let [a, b] = row["p"].as_array().map(Vec::as_slice).unwrap_or_default() else {
            return Err(fail("Expected two players."));
        };
        let hp = |p: &Value| {
            p["hp"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or_else(|| fail("Invalid HP."))
        };
        let masks = <Option<[Option<u16>; 2]> as serde::Deserialize>::deserialize(&row["in"])
            .map_err(|_| fail("Invalid input masks."))?
            .unwrap_or_default();
        log.push(Sample {
            frame: row["f"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| fail("Invalid frame."))?,
            round: 0,
            hp: Some([hp(a)?, hp(b)?]),
            observed: None,
            action: [state(a).map_err(fail)?, state(b).map_err(fail)?],
            masks,
            seconds,
        })
        .map_err(fail)?;
    }
    if let Some(first) = log.samples.first().map(|s| s.frame) {
        log.clock = if frame_clock {
            "60 fps estimate"
        } else {
            "Capture timestamps"
        };
        if frame_clock {
            for sample in &mut log.samples {
                sample.seconds = f64::from(sample.frame - first) / 60.0;
            }
        }
    } else if log.stream.is_none() {
        return Err("No Afterimage frame samples or usable input stream.".into());
    } else {
        log.clock = "Input frames only";
    }
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(rows: &str) -> Result<Log, String> {
        let header = "qpc,qpc_freq,round,game_frame,p1_hp,p2_hp,p1_act,p2_act,p1_rec,p2_rec,extra";
        parse(format!("{header}\r\n{rows}").as_bytes(), true)
    }

    fn capture(records: &[Value]) -> Result<Log, String> {
        let mut text = String::from("\u{feff}{\"type\":\"header\",\"schema\":1}\r\n");
        for record in records {
            text.push_str(&record.to_string());
            text.push('\n');
        }
        parse(text.as_bytes(), false)
    }

    fn frame(f: u32, t: Option<u64>) -> Value {
        json!({"type":"frame","f":f,"t":t,"in":[null,0],
            "p":[{"hp":420,"bbs":"Jump"},{"hp":0,"bbs":"","spr":"Down"}]})
    }

    #[test]
    fn csv_runs_split_at_round_boundaries() {
        let log = csv("10,100,1,7,420,410,3,Jump,0,7,x\n20,100,1,8,400,410,3,Jump,0,8,x\n30,100,2,0,420,420,0,0,0,8,x").unwrap();
        assert_eq!(log.samples[0].action, ["action 3", "Jump"]);
        assert_eq!(log.samples[2].seconds, 0.2);
        assert_eq!(log.missing, 0);
        assert_eq!(
            log.stream.unwrap()["seats"][0],
            json!([[0, 2, 0], [2, 1, 0]])
        );
    }

    #[test]
    fn csv_gaps_and_unknown_flags_keep_samples_only() {
        for (frame, flag, missing) in [(5, "1", 2), (3, "-1", 0), (3, "", 0)] {
            let log = csv(&format!(
                "1,60,1,2,1,2,A,B,1,0,x\n2,60,1,{frame},1,2,A,B,{flag},0,x"
            ))
            .unwrap();
            assert_eq!(log.missing, missing);
            assert_eq!(log.samples[1].masks, [(flag == "1").then_some(1), Some(0)]);
            assert!(log.stream.is_none());
        }
    }

    #[test]
    fn csv_checks_clocks_frames_and_ranges() {
        for next in ["1,60,1,3", "2,61,1,3", "2,60,0,3", "2,60,1,2"] {
            assert!(csv(&format!("1,60,1,2,1,2,A,B,1,0,x\n{next},1,2,A,B,1,0,x")).is_err());
        }
        assert!(csv("1,60,1,2,421,2,A,B,0,0,x").is_err());
        assert!(csv("1,60,1,2,1,2,A,B,65536,0,x").is_err());
    }

    #[test]
    fn json_clock_fallback_applies_to_the_entire_capture() {
        let first = frame(10, Some(100));
        let next = frame(13, Some(500100));
        let log = capture(&[first.clone(), next.clone()]).unwrap();
        assert_eq!(log.samples[1].seconds, 0.5);
        assert_eq!(log.clock, "Capture timestamps");
        assert_eq!(log.missing, 2);
        assert_eq!(log.samples[0].action, ["Jump", "Down"]);
        for t in [None, Some(500100)] {
            let log = capture(&[first.clone(), next.clone(), frame(70, t)]).unwrap();
            assert_eq!(log.samples[1].seconds, 0.05);
            assert_eq!(
                serde_json::to_value(&log).unwrap()["clock"],
                "60 fps estimate"
            );
            assert_eq!(log.samples[2].seconds, 1.0);
            assert_eq!(log.samples[2].masks, [None, Some(0)]);
        }
        assert!(capture(&[first, frame(11, None), frame(12, Some(99))]).is_err());
    }

    #[test]
    fn json_inputs_are_independent_and_unique() {
        let inputs =
            json!({"type":"inputs","source":"observed","frames":[1,2],"seats":[[65537],[131072]]});
        let log = capture(std::slice::from_ref(&inputs)).unwrap();
        assert!(log.samples.is_empty());
        assert_eq!(log.stream.unwrap()["origin"], "observed segment");
        let bad = json!({"type":"inputs","error":"private"});
        assert!(
            capture(&[frame(1, None), bad.clone()])
                .unwrap()
                .stream
                .is_none()
        );
        assert!(capture(&[bad, inputs]).is_err());
        assert!(capture(&[frame(1, None), json!({"type":"footer"}), frame(2, None)]).is_err());
        assert!(capture(&[frame(1, None), frame(1, None)]).is_err());
        let mut invalid = frame(1, None);
        invalid["in"] = json!([0, 65536]);
        assert!(capture(&[invalid]).is_err());
    }
}
