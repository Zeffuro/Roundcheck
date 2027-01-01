use super::*;
use std::path::Path;

// State is sampled before the rendered HUD reaches the captured window.
const PRESENTATION_DELAY: f64 = 2.0 / 60.0;

pub(super) fn times(csv: &Path, log: &log::Log) -> Vec<f64> {
    mapping(csv, log).0
}
pub(super) fn mapping(csv: &Path, log: &log::Log) -> (Vec<f64>, &'static str) {
    if let Ok(bytes) = read(&csv.with_file_name("video-ms.json"), 2 << 20)
        && let Ok(ms) = serde_json::from_slice::<Vec<u64>>(&bytes)
        && ms.len() == log.samples.len()
        && ms.is_sorted()
        && ms.last().is_some_and(|&n| n <= 86_400_000)
    {
        return (
            ms.into_iter()
                .map(|t| t as f64 / 1000. + PRESENTATION_DELAY)
                .collect(),
            "Capture clock",
        );
    }
    let base: Vec<_> = log.samples.iter().map(|s| s.seconds).collect();
    if let Ok(bytes) = read(&csv.with_file_name("replay.ass"), 16 << 20)
        && let Ok(text) = std::str::from_utf8(&bytes)
        && let Some(adjusted) = from_subtitles(text, log, &base)
    {
        return (adjusted, "Subtitle clock");
    }
    (base, "Input clock")
}

fn cue(line: &str) -> Option<(f64, [u16; 2])> {
    let line = line.strip_prefix("Dialogue: 0,")?;
    let timestamp = line.split_once(',')?.0;
    let mut parts = timestamp.split(':');
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    let s = parts.next()?.parse::<f64>().ok()?;
    if h >= 24 || m >= 60 || !(0.0..60.0).contains(&s) || parts.next().is_some() {
        return None;
    }
    let mut fields = line.split_once('}')?.1.split_whitespace();
    let a = fields.next()?.parse().ok()?;
    if fields.next()? != "HP" || fields.next()? != "Round" {
        return None;
    }
    fields.next()?.parse::<u32>().ok()?;
    let b = fields.next()?.parse().ok()?;
    if fields.next()? != "HP" || fields.next().is_some() {
        return None;
    }
    Some((f64::from(h * 3600 + m * 60) + s, [a, b]))
}

fn from_subtitles(text: &str, log: &log::Log, base: &[f64]) -> Option<Vec<f64>> {
    if !text.lines().take(5).any(|s| s == "Title: Roundcheck") {
        return None;
    }
    let mut changes = log
        .samples
        .windows(2)
        .enumerate()
        .filter_map(|(i, p)| (p[0].hp != p[1].hp).then_some((base[i + 1], p[1].hp?)))
        .peekable();
    let mut last = None;
    let mut anchors = vec![];
    for (time, hp) in text.lines().filter_map(cue) {
        if last.replace(hp).is_none_or(|old| old == hp) {
            continue;
        }
        while changes.peek().is_some_and(|(t, _)| *t < time - 1.0) {
            changes.next();
        }
        let Some(&(t, expected)) = changes.peek() else {
            break;
        };
        if expected == hp && (t - time).abs() < 1.0 {
            changes.next();
            if anchors
                .last()
                .is_none_or(|&(prev, at)| prev < t && at < time)
            {
                anchors.push((t, time));
            }
        }
    }
    if anchors.len() < 2 {
        return None;
    }
    Some(
        base.iter()
            .map(|&t| {
                let i = anchors.partition_point(|&(x, _)| x <= t);
                let (x, a) = anchors[i.saturating_sub(1)];
                let rendered = if i == 0 || i == anchors.len() {
                    t + (a - x)
                } else {
                    let (y, b) = anchors[i];
                    a + (b - a) * (t - x) / (y - x)
                };
                (rendered + PRESENTATION_DELAY).max(0.)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sync_needs_two_matching_health_changes_and_interpolates_between_them() {
        let mut log = log::Log::default();
        let base = [0., 1., 2., 3.];
        for (i, hp) in [420, 400, 400, 390].into_iter().enumerate() {
            log.samples.push(log::Sample {
                frame: i as u32,
                round: 1,
                seconds: base[i],
                observed: None,
                hp: Some([hp, 420]),
                masks: [None, None],
                action: Default::default(),
            });
        }
        let text = "Title: Roundcheck
Dialogue: 0,0:00:00.00,{}420 HP Round 1 420 HP
Dialogue: 0,0:00:01.10,{}400 HP Round 1 420 HP
Dialogue: 0,0:00:03.30,{}390 HP Round 1 420 HP";
        let adjusted = from_subtitles(text, &log, &base).unwrap();
        assert!((adjusted[2] - 2.2 - PRESENTATION_DELAY).abs() < 1e-6);
        assert!(from_subtitles(&text.replace("390 HP", "391 HP"), &log, &base).is_none());
    }

    #[test]
    fn only_parses_timed_health_rows() {
        assert_eq!(
            cue("Dialogue: 0,0:01:06.50,0:01:06.51,Review,,0,0,0,,{}364 HP     Round 2     285 HP"),
            Some((66.5, [364, 285]))
        );
        for s in ["0:00:NaN", "0:60:00.0", "9:00:-1.0"] {
            assert!(cue(&format!("Dialogue: 0,{s},{{}}1 HP Round 2 0 HP")).is_none());
        }
        assert!(cue("Dialogue: 0,0:00:01.00,{}P1 5K").is_none());
    }
}
