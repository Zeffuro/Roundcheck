use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Review {
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_offsets: Vec<([u8; 32], i32)>,
    #[serde(default)]
    pub profiles: [Option<String>; 2],
    pub side: usize,
    #[serde(default = "legacy_manual")]
    pub manual_side: bool,
    pub result: usize,
    #[serde(default)]
    pub hide_result: bool,
    pub notes: Vec<(u32, String)>,
}

// Older reviews did not distinguish a chosen side from the default.
fn legacy_manual() -> bool {
    true
}

pub fn video_offset(offsets: &[([u8; 32], i32)], capture: [u8; 32]) -> i32 {
    offsets
        .iter()
        .find(|(key, _)| *key == capture)
        .map_or(0, |(_, frames)| (*frames).clamp(-300, 300))
}

impl Review {
    pub fn set_offset(&mut self, capture: [u8; 32], frames: i32) {
        self.video_offsets.retain(|(key, _)| *key != capture);
        if frames != 0 {
            self.video_offsets.push((capture, frames.clamp(-300, 300)));
        }
    }

    pub fn select_side(&mut self, side: usize) {
        if self.side != side && matches!(self.result, 1 | 2) {
            self.result = 3 - self.result;
        }
        self.side = side;
    }

    pub fn apply_detection(&mut self, detected: Option<usize>) {
        if !self.manual_side
            && let Some(side) = detected
        {
            self.select_side(side);
        }
    }
}

#[derive(Clone)]
pub struct Slot {
    pub id: String,
    pub path: Option<PathBuf>,
    review_file: Option<PathBuf>,
    pub name: String,
    pub date: u64,
    pub chars: [String; 2],
    pub version: i64,
    pub stage: u64,
    pub frames: u32,
    pub seat_frames: [u32; 2],
    pub review: Review,
    pub detected_side: Option<usize>,
    pub rival: Option<u64>,
}

pub type Runs = Vec<(u32, u32, u16)>;
pub type Outcome<T> = Result<T, String>;

pub fn read(path: &Path, limit: u64) -> Outcome<Vec<u8>> {
    let mut data = Vec::new();
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("Choose a regular file.".into());
    }
    fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.is_empty() || data.len() as u64 > limit {
        return Err("File is empty or over the size limit.".into());
    }
    Ok(data)
}

pub fn local() -> Outcome<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("Local AppData is unavailable.".into())
}

fn review_path(root: &Path, id: &str) -> Outcome<PathBuf> {
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid replay identity.".into());
    }
    Ok(root.join("Roundcheck/reviews").join(format!("{id}.json")))
}

pub const RESULTS: [&str; 4] = ["Unset", "Win", "Loss", "Draw"];

impl Slot {
    pub fn local_side(&self) -> Option<usize> {
        if self.review.manual_side {
            Some(self.review.side)
        } else {
            self.detected_side
        }
    }

    pub fn choose_side(&mut self, choice: Option<usize>) -> Outcome<()> {
        let detected = self.detected_side;
        self.update(|r| {
            r.manual_side = choice.is_some();
            if let Some(side) = choice.or(detected) {
                r.select_side(side);
            }
        })
    }

    pub fn from_entry(v: &Value, path: Option<PathBuf>) -> Outcome<Self> {
        Self::load(v, path, local)
    }

    fn load(
        v: &Value,
        path: Option<PathBuf>,
        root: impl FnOnce() -> Outcome<PathBuf>,
    ) -> Outcome<Self> {
        let id = v["id"].as_str().ok_or("Missing identity")?.to_owned();
        let r = &v["replay"];
        let mut review = Review::default();
        let review_file = if path.is_some() {
            let file = review_path(&root()?, &id)?;
            if file.try_exists().map_err(|e| e.to_string())? {
                review = serde_json::from_slice(&read(&file, 2 << 20)?)
                    .map_err(|_| "Unreadable local review. Original preserved.")?;
                if review.side > 1 || review.result >= RESULTS.len() {
                    return Err("Invalid local review. Original preserved.".into());
                }
            }
            Some(file)
        } else {
            None
        };
        let detected_side = v["localSide"]
            .as_u64()
            .filter(|s| *s < 2)
            .map(|s| s as usize);
        review.apply_detection(detected_side);
        let chars = ["p1Character", "p2Character"].map(|k| {
            let n = r[k].as_u64();
            n.and_then(|id| usize::try_from(id).ok())
                .and_then(crate::roster::packed)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Character {}", n.unwrap_or(255)))
        });
        Ok(Self {
            id,
            path,
            review_file,
            name: v["name"].as_str().unwrap_or_default().into(),
            date: v["date"].as_u64().unwrap_or_default(),
            chars,
            version: r["battleVersion"].as_i64().unwrap_or_default(),
            stage: r["stage"].as_u64().unwrap_or_default(),
            frames: r["frames"].as_u64().unwrap_or_default() as u32,
            seat_frames: [r["frames"].as_u64().unwrap_or_default() as u32, 0],
            review,
            detected_side,
            rival: v["rival"].as_u64(),
        })
    }

    pub fn update(&mut self, change: impl FnOnce(&mut Review)) -> Outcome<()> {
        let mut next = self.review.clone();
        change(&mut next);
        if let Some(path) = &self.review_file {
            let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
            if bytes.len() > 2 << 20 {
                return Err("Review is full. Export before continuing.".into());
            }
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            let mut f = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
            f.write_all(&bytes)
                .and_then(|_| f.sync_all())
                .map_err(|e| e.to_string())?;
            drop(f);
            fs::rename(tmp, path).map_err(|e| e.to_string())?;
        }
        self.review = next;
        Ok(())
    }

    pub fn export(&self) -> Value {
        let source = if self.path.is_none() {
            "Synthetic preview"
        } else {
            "Local replay review"
        };
        json!({"schema":1,"source":source,"characters":self.chars,
            "stage":self.stage,"battleVersion":self.version,"frames":self.frames,"seatFrames":self.seat_frames,
            "side":self.review.side+1,"result":RESULTS[self.review.result],"notesByFrame":self.review.notes})
    }

    pub fn inputs(&mut self) -> Outcome<[Runs; 2]> {
        let bytes = match &self.path {
            Some(p) => read(p, 8 << 20)?,
            None => fixture(self.id.parse().map_err(|_| "Invalid preview")?),
        };
        if self.path.is_some() && format!("{:x}", Sha256::digest(&bytes)) != self.id {
            return Err("Replay changed on disk. Refresh your library.".into());
        }
        let decoded = roundcheck::decode_replay(&bytes).map_err(|e| e.to_string())?;
        let second = decoded.second_seat();
        let tracks: [Runs; 2] = [decoded.runs, second].map(|words| {
            let mut start = 0;
            words
                .into_iter()
                .filter(|r| r.count > 0)
                .map(|r| {
                    let end = start + u32::from(r.count);
                    let run = (start, end, r.key);
                    start = end;
                    run
                })
                .collect()
        });
        self.seat_frames = tracks
            .each_ref()
            .map(|runs| runs.last().map_or(0, |run| run.1));
        self.frames = self.seat_frames[0].max(self.seat_frames[1]);
        Ok(tracks)
    }
}

fn fixture(i: usize) -> Vec<u8> {
    let mut bytes = vec![0; 16 + 0xd542c];
    bytes[..4].copy_from_slice(b"REPL");
    let raw = &mut bytes[16..];
    raw[1] = (7 + i * 3) as u8 % 18;
    (raw[0x10], raw[0x58]) = [
        (1, 20),
        (9, 14),
        (0, 1),
        (3, 4),
        (24, 17),
        (25, 23),
        (17, 0),
        (7, 8),
    ][i];
    raw[0xa0] = 41;
    for n in 0..340 + i * 29 {
        let a = 0x252c + n * 4;
        let count = 1 + (n * 31 + n / 7 + i * 11) % 34;
        for seat in 0..2 {
            let mask =
                [5, 2, 3, 0x46, 0x22, 5, 0x105, 0x88, 0x406, 0x14, 1][(n + i + 5 * seat) % 11];
            let offset = a + seat * 36_000 * 4;
            raw[offset..offset + 4].copy_from_slice(&((count as u32) << 16 | mask).to_le_bytes());
        }
    }
    bytes
}

pub fn preview() -> Outcome<Vec<Slot>> {
    (0..8)
        .map(|i| {
            let data = fixture(i);
            let replay: Value = serde_json::from_slice(&roundcheck::replay_json(&data))
                .map_err(|e| e.to_string())?;
            let entry = json!({
                "id": i.to_string(),
                "name": format!("REP{:03}.sav", 44 - i),
                "date": 0,
                "replay": replay
            });
            Slot::from_entry(&entry, None)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_side_is_a_default_and_never_replaces_a_saved_choice() {
        let mut slot =
            Slot::from_entry(&json!({"id":"example","localSide":1,"rival":123}), None).unwrap();
        assert_eq!(slot.local_side(), Some(1));
        assert_eq!(slot.review.side, 1);
        assert_eq!(slot.export()["side"], 2);
        assert!(slot.export().get("localSide").is_none());
        assert_eq!(slot.rival, Some(123));
        assert!(slot.export().get("rival").is_none());
        slot.choose_side(Some(0)).unwrap();
        assert_eq!(slot.local_side(), Some(0));
        let mut saved: Review = serde_json::from_value(json!(slot.review)).unwrap();
        saved.apply_detection(Some(1));
        assert_eq!(saved.side, 0);
        slot.review.result = 1;
        slot.choose_side(None).unwrap();
        assert_eq!(slot.local_side(), Some(1));
        assert_eq!(slot.review.side, 1);
        assert_eq!(slot.review.result, 2);
        assert!(!slot.review.manual_side);
        let mut legacy: Review =
            serde_json::from_value(json!({"side":0,"result":1,"notes":[]})).unwrap();
        legacy.apply_detection(Some(1));
        assert_eq!(legacy.side, 0);
        assert_eq!(legacy.result, 1);
    }

    #[test]
    fn saved_review_survives_reload_and_slot_replacement() {
        let dir = env::temp_dir().join(format!("roundcheck-review-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("REP001.sav");
        let open = || {
            let entry = crate::library::single(&path).unwrap();
            Slot::load(&entry, Some(path.clone()), || Ok(dir.clone())).unwrap()
        };
        fs::File::create_new(&path)
            .unwrap()
            .write_all(&fixture(0))
            .unwrap();
        let mut slot = open();
        slot.update(|r| r.notes.push((35, "Check spacing".into())))
            .unwrap();
        slot.update(|r| {
            r.result = 1;
            r.pinned = true;
            r.set_offset([5; 32], -9);
            r.set_offset([6; 32], 4);
        })
        .unwrap();
        let mut reloaded = open();
        assert!(reloaded.review.pinned);
        assert_eq!(video_offset(&reloaded.review.video_offsets, [5; 32]), -9);
        assert_eq!(video_offset(&reloaded.review.video_offsets, [7; 32]), 0);
        assert!(reloaded.export().get("pinned").is_none());
        assert!(reloaded.export().get("video_offsets").is_none());
        reloaded.update(|r| r.set_offset([5; 32], 0)).unwrap();
        assert_eq!(open().review.video_offsets, vec![([6; 32], 4)]);
        assert_eq!(reloaded.review.result, 1);
        assert_eq!(reloaded.review.notes, [(35, "Check spacing".into())]);
        assert_eq!(fs::read(&path).unwrap(), fixture(0));
        fs::write(&path, fixture(1)).unwrap();
        assert!(slot.inputs().is_err());
        assert!(open().review.notes.is_empty());
        assert!(!open().review.pinned);
        assert!(open().review.video_offsets.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_build_and_unknown_character_preserve_both_seat_lengths() {
        let dir = env::temp_dir().join(format!("roundcheck-future-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut bytes = fixture(0);
        bytes[32] = 240;
        bytes[176..180].copy_from_slice(&1234i32.to_le_bytes());
        let first = 16 + 0x252c;
        let second = first + 144000;
        bytes[first..].fill(0);
        bytes[first..first + 4].copy_from_slice(&[0x46, 0, 3, 0]);
        bytes[second..second + 4].copy_from_slice(&[0x14, 0, 6, 0]);
        let file = dir.join("REP002.sav");
        fs::write(&file, bytes).unwrap();
        let entry = crate::library::single(&file).unwrap();
        let mut slot = Slot::load(&entry, Some(file), || Ok(dir.clone())).unwrap();
        assert_eq!(slot.version, 1234);
        assert_eq!(slot.chars[0], "Character 240");
        assert_eq!(
            slot.inputs().unwrap(),
            [vec![(0, 3, 0x46)], vec![(0, 6, 0x14)]]
        );
        assert_eq!(slot.export()["frames"], 6);
        assert_eq!(slot.export()["seatFrames"], json!([3, 6]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preview_timeline_and_private_export() {
        let mut s = preview().unwrap().remove(0);
        let [runs, second] = s.inputs().unwrap();
        assert_ne!(runs, second);
        assert_eq!(second.last().unwrap().1, s.frames);
        assert_eq!(runs.last().unwrap().1, s.frames);
        assert!(runs.windows(2).all(|p| p[0].1 == p[1].0));
        s.update(|r| r.notes.push((35, "Check spacing".into())))
            .unwrap();
        let report = s.export();
        assert_eq!(report["source"], "Synthetic preview");
        assert_eq!(report["notesByFrame"][0][0], 35);
        assert_eq!(report["characters"], json!(["Ky", "Bridget"]));
        assert!(!report.to_string().contains("REP044"));
        assert!(preview().unwrap()[0].review.notes.is_empty());
    }
}
