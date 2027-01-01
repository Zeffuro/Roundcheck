use super::*;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, Prefix};

mod mp4;

const LIMIT: u64 = 8 << 20;
const INVALID: &str = "Cannot read the After playing queue. Original journal preserved.";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    pub id: String,
    pub source: PathBuf,
    pub root: PathBuf,
    pub options: settings::Options,
    pub frames: u32,
    pub created: u64,
    pub started: Option<u64>,
    pub retries: u32,
    pub phase: Phase,
    pub error: Option<String>,
    pub observation: Option<String>,
    archive: bool,
}

fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && !path.components().any(|c| matches!(c, Component::ParentDir))
        && !path.as_os_str().as_encoded_bytes().contains(&0)
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Job {
    pub fn new(
        slot: &Slot,
        root: &Path,
        options: settings::Options,
        archive: bool,
    ) -> Outcome<Self> {
        let job = Self {
            id: slot.id.clone(),
            source: slot
                .path
                .clone()
                .ok_or("Preparing replay. Save file unavailable.")?,
            root: root.into(),
            options: settings::Options {
                mode: settings::Mode::Record,
                ..options
            },
            frames: space::frames(slot),
            created: now_ms(),
            started: None,
            retries: 0,
            phase: Phase::Waiting,
            error: None,
            observation: None,
            archive,
        };
        if !job.valid() {
            return Err("Preparing replay. Check the replay path and enable Direct DLL.".into());
        }
        Ok(job)
    }

    fn valid(&self) -> bool {
        self.options.direct
            && self.options.mode == settings::Mode::Record
            && self.phase != Phase::Done
            && local_path(&self.root)
            && local_path(&self.source)
            && playback::slot_number(self.name()).is_ok()
            && hex(&self.id, 64)
            && self
                .observation
                .as_ref()
                .is_none_or(|id| hex(id, 32) && self.started.is_some())
    }

    pub fn name(&self) -> &str {
        self.source
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
    }

    pub fn source(&self) -> Outcome<PathBuf> {
        let copy = self.root.join("archive").join(&self.id).join(self.name());
        for path in self
            .archive
            .then_some(&copy)
            .into_iter()
            .chain([&self.source])
        {
            if let Some(parent) = path.parent()
                && library::check_folder(parent).is_ok()
                && storage::local_directory(parent)
                && let Ok(data) = read(path, 8 << 20)
                && format!("{:x}", Sha256::digest(data)) == self.id
            {
                return Ok(path.clone());
            }
        }
        Err(format!(
            "Preparing {}. Save missing or replaced. Restore it or skip this job.",
            self.name()
        ))
    }

    pub fn slot(&self) -> Outcome<Slot> {
        let source = self.source()?;
        let entry = library::single(&source).map_err(|e| format!("Preparing replay. {e}"))?;
        if entry["id"] != self.id {
            return Err("Preparing replay. The save changed during verification.".into());
        }
        let mut slot = Slot::from_entry(&entry, None)?;
        slot.path = Some(source);
        Ok(slot)
    }

    fn observations(&self) -> PathBuf {
        self.root.join("automatic/observations")
    }

    pub fn folder(&self) -> Option<PathBuf> {
        Some(self.observations().join(self.observation.as_ref()?))
    }

    fn interrupted(&self) -> String {
        let detail = if self.folder().is_some_and(|dir| {
            ["partial.mp4", "game.pcm", "joined.mp4"]
                .iter()
                .any(|name| dir.join(name).is_file())
        }) {
            "Unfinished files kept. View files or resume to retry."
        } else {
            "No verified video found. Resume to retry."
        };
        format!("{} was interrupted. {detail}", self.phase.label())
    }

    pub fn begin(&mut self) {
        if self.started.is_some() {
            self.retries = self.retries.saturating_add(1);
        }
        self.started = Some(now_ms());
        self.phase = Phase::Preparing;
        self.error = None;
        self.observation = None;
    }

    fn verified(&self, dir: &Path) -> Option<(PathBuf, File)> {
        library::check_folder(dir).ok()?;
        let csv = dir.join("observed.csv");
        let bytes = read(&dir.join("verified-inputs.json"), 16384).ok()?;
        let meta = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
        let video = &meta["video"];
        if meta["requestedSha256"] != self.id
            || !meta["requested"]
                .as_str()?
                .eq_ignore_ascii_case(self.name())
            || meta["gameAudioRequested"] != self.options.game_audio
            || video["height"] != self.options.height as u32
            || video["fps"] != self.options.fps as u32
            || video["quality"] != self.options.quality.name()
            || video["maskHud"] != self.options.mask_hud
        {
            return None;
        }
        let file = mp4::open(&dir.join("replay.mp4"), self.options.height as u16)?;
        observations::recording_folder(&csv, &self.id)?;
        Some((csv, file))
    }

    fn completed(&self) -> Outcome<Option<(PathBuf, File)>> {
        let Some(started) = self.started else {
            return Ok(None);
        };
        if !storage::local_directory(&self.root) {
            return Err("Verifying output. Reconnect the recording drive.".into());
        }
        if let Some(dir) = self.folder() {
            return Ok(self.verified(&dir));
        }
        // A crash can precede the first timer tick carrying the companion's observation ID.
        let root = self.observations();
        if !root.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        library::check_folder(&root)?;
        let mut found = None;
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_name().to_str().is_some_and(|s| hex(s, 32)) {
                continue;
            }
            let dir = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && entry.metadata().and_then(|m| m.created()).is_ok_and(|t| {
                    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
                        >= u128::from(started)
                })
                && let Some(recording) = self.verified(&dir)
                && found.replace(recording).is_some()
            {
                return Err(
                    "Verifying output. Multiple recordings match. Review files before skipping."
                        .into(),
                );
            }
        }
        Ok(found)
    }
}

#[derive(Default)]
pub(super) struct Queue {
    pub jobs: VecDeque<Job>,
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal<T> {
    version: u8,
    jobs: T,
}

impl Queue {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("after-playing.json")
    }

    pub fn load(dir: &Path, roots: &[PathBuf]) -> Outcome<Self> {
        let path = Self::path(dir);
        let mut queue = Self {
            path,
            ..Default::default()
        };
        if queue
            .path
            .try_exists()
            .map_err(|e| format!("{INVALID} {e}"))?
        {
            let bytes = read(&queue.path, LIMIT).map_err(|_| INVALID)?;
            let journal: Journal<VecDeque<Job>> =
                serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            let mut ids = HashSet::new();
            if journal.version != 1
                || journal
                    .jobs
                    .iter()
                    .any(|job| !job.valid() || !roots.contains(&job.root) || !ids.insert(&job.id))
            {
                return Err(INVALID.into());
            }
            queue.jobs = journal.jobs;
        }
        Ok(queue)
    }

    pub fn save(&self) -> Outcome<()> {
        let journal = Journal {
            version: 1,
            jobs: &self.jobs,
        };
        let bytes = serde_json::to_vec(&journal).map_err(|e| format!("Saving queue. {e}"))?;
        if bytes.len() as u64 > LIMIT {
            return Err("Queue full. Skip or finish pending jobs before recording more.".into());
        }
        store::write_bytes(&self.path, &bytes)
            .map_err(|e| format!("Cannot save queue. Check local app storage. {e}"))
    }

    pub fn finish(&mut self) -> Outcome<()> {
        let job = self.jobs.pop_front().ok_or("No pending job.")?;
        if let Err(e) = self.save() {
            self.jobs.push_front(job);
            return Err(e);
        }
        Ok(())
    }

    pub fn checkpoint(&mut self, phase: Phase, observation: Option<&str>) -> Outcome<bool> {
        let job = self.jobs.front_mut().ok_or("No active job.")?;
        if phase == Phase::Done
            || observation.is_some_and(|id| !hex(id, 32) || job.started.is_none())
            || job.observation.is_some() && job.observation.as_deref() != observation
        {
            return Err("Verifying output. Observation identity changed.".into());
        }
        if job.phase == phase && job.observation.as_deref() == observation {
            return Ok(false);
        }
        job.phase = phase;
        job.observation = observation.map(str::to_owned);
        self.save()?;
        Ok(true)
    }

    pub fn reconcile(&mut self, stores: &mut [store::Store]) -> Outcome<usize> {
        let mut pending = self.jobs.clone();
        for job in &mut pending {
            if let Some((csv, _video)) = job.completed()? {
                let store = stores
                    .iter_mut()
                    .find(|s| s.root == job.root)
                    .ok_or("Verifying output. Recording index unavailable.")?;
                store
                    .offline(&csv, &job.id)
                    .map_err(|e| format!("Verifying output. Cannot index saved video. {e}"))?;
                job.phase = Phase::Done;
            } else if let Err(e) = job.source() {
                job.error = Some(e);
            } else if job.started.is_some() && job.error.is_none() {
                job.error = Some(job.interrupted());
            }
        }
        pending.retain(|job| job.phase != Phase::Done);
        let done = self.jobs.len() - pending.len();
        std::mem::swap(&mut self.jobs, &mut pending);
        if done > 0
            && let Err(error) = self.save()
        {
            self.jobs = pending;
            return Err(error);
        }
        Ok(done)
    }
}
