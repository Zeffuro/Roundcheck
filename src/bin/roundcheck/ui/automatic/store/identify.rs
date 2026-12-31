use super::*;
use crate::ui::{App, log};
use roundcheck::health;
use std::sync::mpsc::{self, Receiver};

pub(in crate::ui) fn expected(log: &log::Log) -> Vec<[u8; 2]> {
    let mut result = Vec::new();
    for sample in &log.samples {
        let Some(pair) = sample.hp else {
            continue;
        };
        let index = (sample.seconds * 5.).floor() as usize;
        if index >= 3200 {
            break;
        }
        result.resize(result.len().max(index + 1), [255; 2]);
        result[index] = pair.map(|hp| ((hp.min(420) * 100 + 210) / 420) as u8);
    }
    result
}

struct Video {
    path: PathBuf,
    key: String,
    time: u64,
    seconds: u32,
}

struct Replay {
    id: String,
    time: u64,
    seconds: u32,
    hp: Vec<[u8; 2]>,
}

struct Proposal {
    key: String,
    replay: String,
    health: bool,
}

fn trace(path: &Path) -> Option<Vec<[u8; 2]>> {
    let bytes = crate::model::read(&path.with_file_name("health.json"), 64 << 10).ok()?;
    let data: Vec<[u8; 2]> = serde_json::from_slice(&bytes).ok()?;
    (data.len() <= 3100
        && data.iter().any(|p| *p != [255; 2])
        && data
            .iter()
            .all(|p| *p == [255, 255] || p.iter().all(|v| *v <= 100)))
    .then_some(data)
}

fn choose(video: &Video, rows: &[Replay], bars: &[[u8; 2]]) -> Option<Proposal> {
    let mut by_time = vec![];
    let mut by_health = vec![];
    for row in rows {
        if row.seconds < 12 || row.seconds.abs_diff(video.seconds) > 10 {
            continue;
        }
        if !bars.is_empty() && !row.hp.is_empty() {
            if health::matches(bars, &row.hp).is_some() {
                by_health.push(row);
            }
        } else if row.time.abs_diff(video.time) <= 45_000 {
            by_time.push(row);
        }
    }
    let (row, health) = match (by_health.as_slice(), by_time.as_slice()) {
        ([row], _) => (*row, true),
        ([], [row]) => (*row, false),
        _ => return None,
    };
    Some(Proposal {
        key: video.key.clone(),
        replay: row.id.clone(),
        health,
    })
}

fn search(videos: Vec<Video>, rows: Vec<Replay>) -> Vec<Proposal> {
    let candidates = videos
        .into_iter()
        .filter_map(|v| {
            let bars = trace(&v.path).unwrap_or_default();
            choose(&v, &rows, &bars)
        })
        .collect::<Vec<_>>();
    let mut counts = std::collections::HashMap::new();
    for p in &candidates {
        *counts.entry(p.replay.clone()).or_insert(0) += 1;
    }
    candidates
        .into_iter()
        .filter(|p| counts[&p.replay] == 1)
        .collect()
}

#[derive(Default)]
pub(in crate::ui::automatic) struct Search {
    work: Option<Receiver<Vec<Proposal>>>,
    rescan: bool,
}

impl App {
    pub(in crate::ui) fn identify_clips(&mut self) {
        if self.preview {
            return;
        }
        if self.auto.identification.work.is_some() {
            self.auto.identification.rescan = true;
            return;
        }
        let mut videos = vec![];
        for store in &self.auto.stores {
            for item in &store.items {
                if item.kind == Kind::Live
                    && !item.confirmed
                    && item.replay.is_none()
                    && let Some(seconds) = item.seconds
                    && let Ok(path) = item.path(&store.root)
                {
                    videos.push(Video {
                        path,
                        key: item.key.clone(),
                        time: item.time(),
                        seconds,
                    });
                }
            }
        }
        if videos.is_empty() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let rows = self
            .slots
            .iter()
            .filter(|s| seen.insert(&s.id))
            .map(|s| Replay {
                id: s.id.clone(),
                time: s.date,
                seconds: s.frames.div_ceil(60),
                hp: self
                    .facts
                    .get(&s.id)
                    .map(|f| f.bars.clone())
                    .unwrap_or_default(),
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(search(videos, rows));
            })
            .is_ok()
        {
            self.auto.identification.work = Some(rx);
        }
    }

    pub(in crate::ui::automatic) fn poll_identification(&mut self) -> bool {
        let state = &mut self.auto.identification;
        let Some(rx) = &state.work else {
            return false;
        };
        let proposals = match rx.try_recv() {
            Ok(found) => found,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Vec::new(),
        };
        state.work = None;
        if std::mem::take(&mut state.rescan) {
            self.identify_clips();
            return false;
        }
        if proposals.is_empty() || self.auto.acquire().is_err() {
            return false;
        }
        let mut count = 0;
        for proposal in proposals {
            if self.auto.has_clip(&proposal.replay) {
                continue;
            }
            for store in &mut self.auto.stores {
                if let Some(i) = store
                    .items
                    .iter()
                    .position(|item| item.key == proposal.key && item.kind == Kind::Live)
                    && store
                        .link(i, Some(&proposal.replay), false, proposal.health)
                        .is_ok()
                {
                    count += 1;
                    break;
                }
            }
        }
        if count > 0 {
            if !self.playback.running() {
                self.auto.status = format!(
                    "Automatically linked {count} live {}. Review in Export & files.",
                    if count == 1 { "clip" } else { "clips" }
                );
                self.status = self.auto.status.clone();
            }
            self.refilter();
        }
        count > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, t: u64, seconds: u32) -> Replay {
        Replay {
            id: id.into(),
            time: t,
            seconds,
            hp: vec![],
        }
    }
    fn clip(id: &str) -> Video {
        Video {
            key: id.into(),
            path: PathBuf::new(),
            time: 1_000_000,
            seconds: 106,
        }
    }

    #[test]
    #[ignore = "requires a paired unmasked match and FFmpeg"]
    fn identifies_saved_match_without_file_dates() {
        let path = PathBuf::from(std::env::var_os("ROUNDCHECK_PREVIEW_VIDEO").unwrap());
        let csv = std::env::var_os("ROUNDCHECK_OBSERVED_CSV").unwrap();
        let log = log::parse(&fs::read(csv).unwrap(), true).unwrap();
        let mut v = clip("clip");
        v.seconds = links::duration(&File::open(&path).unwrap()).unwrap();
        let mut replay = row("match", 0, log.samples.last().unwrap().frame.div_ceil(60));
        replay.hp = expected(&log);
        let output = std::process::Command::new(roundcheck::ffmpeg::find().unwrap())
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args([
                "-vf",
                "fps=5,scale=480:270,crop=480:60:0:0,format=rgb24",
                "-an",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let hp = output
            .stdout
            .as_chunks::<{ 480 * 60 * 3 }>()
            .0
            .iter()
            .map(|rgb| health::read_bars(rgb).unwrap_or([255; 2]))
            .collect::<Vec<_>>();
        println!(
            "{}s video vs {}s log, {} readings, score {:?}",
            v.seconds,
            replay.seconds,
            hp.len(),
            health::matches(&hp, &replay.hp)
        );
        assert!(
            choose(&v, std::slice::from_ref(&replay), &hp)
                .unwrap()
                .health
        );
        let other = Replay {
            id: "duplicate".into(),
            hp: replay.hp.clone(),
            ..replay
        };
        assert!(choose(&v, &[replay, other], &hp).is_none());
    }

    #[test]
    fn late_unambiguous_match_needs_time_and_duration() {
        let v = clip("clip");
        assert!(choose(&v, &[row("wrong time", 950_000, 106)], &[]).is_none());
        assert!(choose(&v, &[row("wrong length", 999_000, 51)], &[]).is_none());
        assert!(
            choose(
                &v,
                &[row("one", 999_000, 107), row("two", 1_020_000, 104)],
                &[]
            )
            .is_none()
        );
        let matched = choose(&v, &[row("replay", 995_000, 106)], &[]).unwrap();
        assert_eq!(matched.replay, "replay");
        assert!(!matched.health);
        assert!(search(vec![clip("a"), clip("b")], vec![row("one", 995_000, 106)]).is_empty());
    }
}
