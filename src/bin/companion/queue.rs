use super::{Result, frames};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const CSV_LIMIT: u64 = 64 * 1024 * 1024;
const SAVE_LIMIT: u64 = 16 * 1024 * 1024;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(format!("Expected a regular file at {}", path.display()).into());
    }
    let mut bytes = vec![];
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(format!("Empty or oversized {}", path.display()).into());
    }
    Ok(bytes)
}

pub fn id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let key = format!("{}:{}", std::process::id(), now.as_nanos());
    digest(key.as_bytes())[..32].to_owned()
}

fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

pub fn publish(path: &Path, value: &Value) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", id()));
    write_new(&tmp, &serde_json::to_vec_pretty(value)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn number(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    let digits = upper.strip_prefix("REP")?.strip_suffix(".SAV")?;
    if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub struct Slot {
    pub number: u32,
    pub hash: String,
    pub(super) path: PathBuf,
    pub(super) modified: SystemTime,
    size: u64,
    pub ready: bool,
}

impl Slot {
    pub fn name(&self) -> String {
        format!("REP{:03}.sav", self.number)
    }
    pub fn unchanged(&self) -> Result<()> {
        if digest(&read(&self.path, SAVE_LIMIT)?) != self.hash {
            return Err(format!(
                "{} changed during the batch. Rescan the queue.",
                self.name()
            )
            .into());
        }
        Ok(())
    }
    fn cached(&self, root: &Path) -> Result<bool> {
        let dir = root.join("captures").join(&self.hash);
        if !dir.try_exists()? {
            return Ok(false);
        }
        let receipt: Value = serde_json::from_slice(&read(&dir.join("receipt.json"), 16384)?)?;
        let csv = read(&dir.join("inputs_match.csv"), CSV_LIMIT)?;
        let stats = frames::inspect(&csv)?;
        if receipt["version"] != 1
            || receipt["sha256"] != self.hash
            || receipt["csvSha256"] != digest(&csv)
            || receipt["rows"] != stats.rows
            || !stats.match_end
        {
            return Err(format!(
                "Invalid cached capture for {}. Inspect {} before resuming.",
                self.name(),
                dir.display()
            )
            .into());
        }
        Ok(true)
    }
}

fn slots(dir: &Path, only: Option<u32>) -> Result<Vec<Slot>> {
    let mut results = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(n) = number(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        if only.is_some_and(|required| required != n) || !entry.file_type()?.is_file() {
            continue;
        }
        let meta = entry.metadata()?;
        let data = read(&entry.path(), SAVE_LIMIT)?;
        let slot = Slot {
            number: n,
            hash: digest(&data),
            path: entry.path(),
            modified: meta.modified()?,
            size: meta.len(),
            ready: false,
        };
        if results.iter().any(|s: &Slot| s.number == n) {
            return Err("Duplicate slot numbers".into());
        }
        results.push(slot);
    }
    results.sort_by_key(|s| (std::cmp::Reverse(s.modified), s.number));
    Ok(results)
}

fn discover(root: &Path, only: Option<u32>) -> Result<Vec<Slot>> {
    let mut found = slots(root, only)?;
    for item in fs::read_dir(root)? {
        let item = item?;
        if !item.file_type()?.is_dir()
            || !item
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let other = slots(&item.path(), only)?;
        if other.is_empty() {
            continue;
        }
        if !found.is_empty() {
            return Err("Multiple replay folders. Choose one account folder with --saves.".into());
        }
        found = other;
    }
    if found.is_empty() {
        if only.is_some() {
            return Err("Requested slot was not found".into());
        }
        return Err("No REP###.sav files. Check --saves.".into());
    }
    Ok(found)
}

pub struct Queue {
    pub root: PathBuf,
    pub slots: Vec<Slot>,
    _lock: File,
}

impl Queue {
    pub fn open(saves: &Path, root: &Path) -> Result<Self> {
        Self::open_filtered(saves, root, None)
    }

    pub fn open_filtered(saves: &Path, root: &Path, only: Option<u32>) -> Result<Self> {
        let saves = saves.canonicalize()?;
        let mut entries = discover(&saves, only)?;
        let mut ancestor = root.to_owned();
        while !ancestor.try_exists()? {
            if !ancestor.pop() {
                return Err("Invalid output path".into());
            }
        }
        if ancestor.canonicalize()?.starts_with(&saves) {
            return Err("Keep output outside SaveGames".into());
        }
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        if saves.starts_with(&root) || root.starts_with(&saves) {
            return Err("Choose a separate output directory".into());
        }
        let marker = root.join(".roundcheck-v1");
        if !marker.try_exists()? && fs::read_dir(&root)?.next().is_some() {
            return Err(
                "Choose an empty output folder or an existing Roundcheck data folder".into(),
            );
        }
        let lock = File::options()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(marker)?;
        lock.try_lock()
            .map_err(|_| "Another companion is using this output folder")?;
        for slot in &mut entries {
            slot.ready = slot.cached(&root)?
        }
        let q = Self {
            root,
            slots: entries,
            _lock: lock,
        };
        if only.is_none() {
            q.save()?;
        }
        Ok(q)
    }

    fn save(&self) -> Result<()> {
        let slots: Vec<_> = self.slots.iter().map(|s| {
            json!({
                "name": s.name(),
                "sha256": s.hash,
                "bytes": s.size,
                "modifiedMs": s.modified.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
                "status": if s.ready { "captured" } else { "pending" }
            })
        }).collect();
        publish(
            &self.root.join("queue.json"),
            &json!({"version":1,"slots":slots}),
        )
    }

    pub fn finish(&mut self, index: usize, data: &[u8], speed: u32, source: &str) -> Result<()> {
        let slot = &self.slots[index];
        let stats = frames::inspect(data)?;
        if !stats.match_end {
            return Err("No final match-win action. Capture left pending.".into());
        }
        for other in self.slots.iter().filter(|s| s.hash == slot.hash) {
            other.unchanged()?;
        }
        let parent = self.root.join("captures");
        fs::create_dir_all(&parent)?;
        let pending = parent.join(format!(".pending-{}", id()));
        fs::create_dir(&pending)?;
        write_new(&pending.join("inputs_match.csv"), data)?;
        let receipt = json!({
            "version":1,"slot":slot.name(),"sha256":slot.hash,"csvSha256":digest(data),
            "source":source,"requestedSpeed":(speed>0).then_some(speed),"rows":stats.rows,"first":stats.first,
            "last":stats.last,"rounds":stats.rounds,"clockSeconds":stats.seconds,
            "endEvidence":"CmnActMatchWin"
        });
        publish(&pending.join("receipt.json"), &receipt)?;
        slot.unchanged()?;
        let dest = parent.join(&slot.hash);
        fs::rename(&pending, &dest)?;
        println!(
            "{}  {} frames  {} rounds  {}",
            slot.name(),
            stats.rows,
            stats.rounds,
            dest.display()
        );
        let hash = slot.hash.clone();
        for other in &mut self.slots {
            if other.hash == hash {
                other.ready = true
            }
        }
        self.save()
    }
}
