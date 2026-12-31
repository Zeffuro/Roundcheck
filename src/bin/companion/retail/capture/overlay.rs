use super::Step;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    time::Instant,
};

#[derive(Default, Clone, Copy)]
pub(in crate::retail) struct Style {
    inputs: bool,
    stats: bool,
}

impl Style {
    pub(in crate::retail) fn parse(value: Option<&str>) -> super::Result<Self> {
        match value {
            None => Ok(Self::default()),
            Some(kind @ ("inputs" | "stats" | "both")) => Ok(Self {
                inputs: kind != "stats",
                stats: kind != "inputs",
            }),
            _ => Err("Choose inputs, stats or both for --overlay.".into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Display {
    inputs: [u16; 2],
    hp: [u32; 2],
    round: u32,
}

pub(in crate::retail) struct Timeline {
    style: Style,
    changes: Vec<(Instant, Display)>,
    samples: Vec<Instant>,
    last: Option<Step>,
    ko_round: Option<u32>,
}

const HEADER: &str = "[Script Info]
Title: Roundcheck
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Review,Segoe UI,28,&H00FFFFFF,&H00FFFFFF,&H20131313,&H80000000,-1,0,0,0,100,100,0,0,3,6,0,2,20,20,85,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

fn time(cs: u64) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

impl Timeline {
    pub(in crate::retail) fn new(style: Style) -> Self {
        Self {
            style,
            changes: Vec::new(),
            samples: vec![],
            last: None,
            ko_round: None,
        }
    }

    pub(super) fn observe(&mut self, step: Step) {
        if self.last == Some(step) {
            return;
        }
        let now = Instant::now();
        self.samples.push(now);
        if step.players.iter().all(|p| p.hp > 0) {
            self.ko_round = None;
        } else if let Some(last) = self.last
            && last.round + 1 == step.round
            && last.players.iter().all(|p| p.hp > 0)
        {
            self.ko_round = Some(last.round);
        }
        self.last = Some(step);
        if !self.style.inputs && !self.style.stats {
            return;
        }
        let display = Display {
            inputs: if self.style.inputs {
                step.players.map(|p| p.mask)
            } else {
                [0; 2]
            },
            hp: if self.style.stats {
                step.players.map(|p| p.hp)
            } else {
                [0; 2]
            },
            round: if self.style.stats {
                self.ko_round.unwrap_or(step.round)
            } else {
                0
            },
        };
        if self.changes.last().is_none_or(|&(_, last)| last != display) {
            self.changes.push((now, display));
        }
    }

    pub(in crate::retail) fn save(
        &self,
        dir: &Path,
        start: Instant,
        end: Instant,
    ) -> io::Result<()> {
        let times: Vec<_> = self
            .samples
            .iter()
            .map(|t| t.saturating_duration_since(start).as_millis() as u64)
            .collect();
        let mut sync = BufWriter::new(File::create_new(dir.join("video-ms.json"))?);
        serde_json::to_writer(&mut sync, &times)?;
        sync.flush()?;
        if self.changes.is_empty() {
            return Ok(());
        }
        let mut out = BufWriter::new(File::create_new(dir.join("replay.ass"))?);
        self.write(&mut out, start, end)?;
        out.flush()
    }

    fn write(&self, out: &mut impl Write, start: Instant, end: Instant) -> io::Result<()> {
        let cs = |t: Instant| (t.saturating_duration_since(start).as_millis() as u64 + 5) / 10;
        writeln!(out, "{HEADER}")?;
        for (i, &(when, display)) in self.changes.iter().enumerate() {
            let from = cs(when);
            let until = cs(self.changes.get(i + 1).map_or(end, |c| c.0));
            if until <= from {
                continue;
            }
            let cue = |pos: &str, text: String| {
                format!(
                    "Dialogue: 0,{},{},Review,,0,0,0,,{{{pos}}}{text}",
                    time(from),
                    time(until)
                )
            };
            if self.style.inputs {
                for (seat, pos) in [
                    r"\an1\pos(45,625)\c&H81EEFD&",
                    r"\an3\pos(1235,625)\c&HFFE590&",
                ]
                .iter()
                .enumerate()
                {
                    let keys = roundcheck::Notation::Numpad.observed(display.inputs[seat]);
                    writeln!(out, "{}", cue(pos, format!("P{}   {keys}", seat + 1)))?;
                }
            }
            if self.style.stats {
                let [a, b] = display.hp;
                writeln!(
                    out,
                    "{}",
                    cue(
                        r"\an2\pos(640,625)",
                        format!("{a} HP     Round {}     {b} HP", display.round)
                    )
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn aligns_to_first_video_frame_and_skips_empty_intervals() {
        let start = Instant::now();
        let data = Display {
            inputs: [0x42, 0x809],
            hp: [420, 234],
            round: 2,
        };
        let changes = vec![
            (start - Duration::from_millis(100), data),
            (start, data),
            (start + Duration::from_millis(504), data),
        ];
        for kind in ["inputs", "stats", "both"] {
            let timeline = Timeline {
                style: Style::parse(Some(kind)).unwrap(),
                changes: changes.clone(),
                samples: vec![],
                last: None,
                ko_round: None,
            };
            let mut out = Vec::new();
            timeline
                .write(&mut out, start, start + Duration::from_secs(61))
                .unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.contains("0:00:00.00,0:00:00.50"));
            assert!(text.contains("0:00:00.50,0:01:01.00"));
            assert!(!text.contains("0:00:00.00,0:00:00.00"));
            assert_eq!(
                text.contains("P1   2S") && text.contains("P2   9+RC"),
                kind != "stats"
            );
            assert_eq!(
                text.contains("420 HP     Round 2     234 HP"),
                kind != "inputs"
            );
        }
        assert!(Style::parse(Some("other")).is_err());
    }
}
