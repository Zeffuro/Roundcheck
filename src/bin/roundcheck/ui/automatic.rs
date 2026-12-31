use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
mod live;
mod store;
pub(super) use store::identify::expected;
#[cfg(test)]
mod tests;
mod view;
pub(super) use store::links::ClipRef;
pub(super) use view::paint;

pub(super) fn closing() -> bool {
    APP.with(|cell| {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(a) = state.as_mut() else {
            return false;
        };
        if !a.auto.capturing() || a.auto.close_ready() {
            return false;
        }
        a.auto.closing.get_or_insert_with(Instant::now);
        a.auto.stop();
        a.status = "Finishing the current clip before closing.".into();
        true
    })
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Mode {
    #[default]
    Off,
    Live,
    After,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    mode: Mode,
    videos: u16,
    gb: u16,
    copies: u16,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Limit {
    Videos,
    Size,
    Copies,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    Mode(Mode),
    Limit(Limit, u16),
    Keep,
    Open,
    Preview(ClipRef),
    Link(ClipRef),
    Unlink,
    Folder,
}

#[derive(Default)]
pub(super) struct Automatic {
    policy: Policy,
    stores: Vec<store::Store>,
    identification: store::identify::Search,
    lock: Option<File>,
    live: Option<live::Live>,
    pairing: live::Pairing,
    session: Option<u32>,
    paused: bool,
    closing: Option<Instant>,
    last_seen: Option<Instant>,
    queue: VecDeque<Slot>,
    active: Option<Slot>,
    seen: HashSet<String>,
    since: u64,
    status: String,
}

fn config() -> Outcome<PathBuf> {
    let dir = local()?.join("Roundcheck");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Automatic {
    pub fn load(storage: &storage::Storage) -> Self {
        let mut a = Self {
            since: now_ms(),
            ..Default::default()
        };
        let Ok(dir) = config() else {
            return a;
        };
        a.policy = read(&dir.join("automatic.json"), 1024)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for root in storage.roots() {
            if let Ok(store) = store::Store::load(&dir, root) {
                a.stores.push(store);
            }
        }
        if a.policy.mode != Mode::Off
            && let Err(e) = a.acquire()
        {
            a.policy.mode = Mode::Off;
            a.status = e;
        }
        a
    }

    fn acquire(&mut self) -> Outcome<()> {
        if self.lock.is_none() {
            let dir = config()?;
            let lock = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join("automatic.lock"))
                .map_err(|e| e.to_string())?;
            lock.try_lock()
                .map_err(|_| "Another Roundcheck window manages automatic recording.")?;
            for store in &self.stores {
                store.check_current(&dir).map_err(|e| e.to_string())?;
            }
            self.lock = Some(lock);
        }
        Ok(())
    }

    pub fn check_direct(&mut self) {
        if self.policy.mode == Mode::After {
            self.stop();
        }
    }
    pub fn locked(&self) -> bool {
        self.live.is_some() || !self.queue.is_empty() || self.active.is_some()
    }
    pub fn capturing(&self) -> bool {
        self.live.is_some()
    }
    pub fn recording(&self) -> bool {
        self.pairing.recording() && self.capturing()
    }
    pub fn pending(&self) -> bool {
        !self.queue.is_empty()
    }
    pub fn close_ready(&self) -> bool {
        self.closing
            .is_some_and(|since| !self.capturing() || since.elapsed() >= Duration::from_secs(20))
    }
    pub fn keep(&self, id: &str) -> Option<bool> {
        let mut flags = self.stores.iter().filter_map(|s| s.protected(id));
        Some(flags.next()? && flags.all(|keep| keep))
    }
    pub fn offline(&self) -> Option<&Slot> {
        self.active.as_ref()
    }

    fn store(&mut self, root: PathBuf) -> Outcome<&mut store::Store> {
        if let Some(i) = self.stores.iter().position(|s| s.root == root) {
            return Ok(&mut self.stores[i]);
        }
        let store = store::Store::load(&config()?, root)
            .map_err(|e| format!("Cannot read recording index. {e}"))?;
        self.stores.insert(0, store);
        Ok(&mut self.stores[0])
    }

    pub fn fail(&mut self, error: String) {
        self.stop();
        self.status = error;
    }

    pub fn offline_failed(&mut self, error: &str) {
        if self.active.take().is_some() {
            self.fail(error.into());
        }
    }

    pub fn stop(&mut self) {
        if let Some(live) = &mut self.live {
            live.stop();
        }
        self.queue.clear();
        self.paused = true;
        self.status = "Automatic recording paused. Select a mode to resume.".into();
    }

    pub fn disable(&mut self) -> Outcome<()> {
        self.stop();
        self.policy.mode = Mode::Off;
        self.paused = false;
        self.status = "Automatic recording is off.".into();
        let persisted = (|| -> Outcome<()> {
            self.acquire()?;
            store::write_json(&config()?.join("automatic.json"), &self.policy)
                .map_err(|e| e.to_string())
        })();
        persisted.map_err(|e| format!("Stopped now. Could not save Off for next launch. {e}"))
    }

    fn arrivals<'a>(
        &mut self,
        old: &[Slot],
        rows: &'a [Slot],
        now: Instant,
        ms: u64,
    ) -> Vec<&'a Slot> {
        if self.policy.mode == Mode::Off
            || self.paused
            || self
                .last_seen
                .is_none_or(|t| now.duration_since(t) > Duration::from_secs(12))
        {
            return Vec::new();
        }
        let known = old.iter().map(|s| s.id.as_str()).collect::<HashSet<_>>();
        rows.iter()
            .rev()
            .filter(|s| {
                s.date >= self.since
                    && s.date <= ms + 2000
                    && ms.saturating_sub(s.date) <= 30_000
                    && !known.contains(s.id.as_str())
                    && self.seen.insert(s.id.clone())
            })
            .collect()
    }
}

impl App {
    fn auto_root(&self) -> Outcome<PathBuf> {
        let root = self.storage.output(settings::Mode::Record, None)?;
        store::prepare(&root)
            .map_err(|e| format!("Automatic recording folder unavailable. {e}"))?;
        Ok(root)
    }
    pub(super) fn set_auto(&mut self, hwnd: HWND, change: Change) -> Outcome<()> {
        if self.preview {
            return Err("Automatic capture is disabled in preview.".into());
        }
        let mut policy = self.auto.policy;
        match change {
            Change::Preview(_) | Change::Link(_) | Change::Unlink | Change::Open => {
                return self.live_link(hwnd, change);
            }
            Change::Mode(Mode::Off) => {
                if self.auto.offline().is_some() {
                    self.playback.stop();
                }
                self.auto.disable()?;
                self.status = self.auto.status.clone();
                return Ok(());
            }
            Change::Folder => {
                let root = self.auto_root()?;
                return Self::open_media(hwnd, &root, false);
            }
            Change::Keep => {
                let id = &self.slots.get(self.selected).ok_or("Select a replay.")?.id;
                self.auto.acquire()?;
                let keep = !self.auto.keep(id).ok_or("No automatic files to protect.")?;
                for store in &mut self.auto.stores {
                    if store.protected(id).is_some() {
                        store.protect(id, keep).map_err(|e| e.to_string())?;
                    }
                }
                self.status = if keep {
                    "Automatic files for this match are protected."
                } else {
                    "Automatic files will follow your limits."
                }
                .into();
                return Ok(());
            }
            Change::Mode(mode) => {
                if self.playback.running() || self.auto.locked() {
                    return Err("Stop the current capture or queue before changing modes.".into());
                }
                if mode == Mode::After && !self.options.direct {
                    return Err("Enable Direct DLL in Recording for offscreen playback after you quit Strive.".into());
                }
                if roundcheck::ffmpeg::find().is_none() {
                    return Err("Run Install FFmpeg.cmd first.".into());
                }
                let root = self.auto_root()?;
                self.auto.store(root)?;
                policy.mode = mode;
            }
            Change::Limit(which, n) => policy.set(which, n),
        }
        self.auto.acquire()?;
        store::write_json(&config()?.join("automatic.json"), &policy).map_err(|e| e.to_string())?;
        self.auto.policy = policy;
        if matches!(change, Change::Mode(_)) {
            self.auto.stop();
            self.auto.since = now_ms();
            self.auto.paused = false;
            self.auto.last_seen = None;
            self.auto.session = None;
            self.auto.seen.clear();
        }
        self.auto.status = if policy.mode == Mode::Off {
            "Automatic recording is off."
        } else {
            "Watching for new matches. Limits apply after the next save."
        }
        .into();
        self.status = self.auto.status.clone();
        Ok(())
    }

    pub(super) fn auto_arrivals(&mut self, rows: &[Slot]) -> Outcome<()> {
        let added = self
            .auto
            .arrivals(&self.slots, rows, Instant::now(), now_ms());
        if added.is_empty() {
            return Ok(());
        }
        if self.auto.pairing.observe(added.iter().map(|s| s.date))
            && let Some(live) = &mut self.auto.live
        {
            live.finish_match();
        }
        let root = self.auto_root()?;
        let mut warning = None;
        for slot in added {
            let mut item = slot.clone();
            if self.auto.policy.copies != 0 {
                match self.auto.store(root.clone())?.archive(slot) {
                    Ok(path) => item.path = Some(path),
                    Err(e) => warning = Some(format!("Replay copy skipped. {e}")),
                }
            }
            if self.auto.policy.mode == Mode::After
                && !self.facts.get(&item.id).is_some_and(|f| f.video)
            {
                self.auto.queue.push_back(item);
            }
        }
        if self.auto.pending() {
            self.auto.status = format!("{} queued for after Strive closes.", self.auto.queue.len());
        }
        if self.auto.policy.copies != 0 {
            self.rotate_auto(root)?;
        }
        warning.map_or(Ok(()), Err)
    }

    fn rotate_auto(&mut self, root: PathBuf) -> Outcome<()> {
        let policy = self.auto.policy;
        let ids = self
            .auto
            .queue
            .iter()
            .chain(self.auto.active.iter())
            .map(|s| s.id.clone())
            .chain(
                self.slots
                    .get(self.selected)
                    .filter(|_| self.player.visible())
                    .map(|s| s.id.clone()),
            )
            .collect::<Vec<_>>();
        let busy = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let (removed, blocked) = self
            .auto
            .store(root)?
            .rotate(policy, &busy)
            .map_err(|e| e.to_string())?;
        for id in removed {
            if let Some(fact) = self.facts.get_mut(&id) {
                fact.video = self.observations.get(&id).is_some_and(|list| {
                    list.iter()
                        .any(|csv| csv.with_file_name("replay.mp4").is_file())
                });
            }
            if self.slots.get(self.selected).is_some_and(|s| s.id == id) {
                self.refresh_recording();
            }
        }
        if blocked {
            self.auto.status =
                "Protected a busy, changed or newest file. Space limit may be exceeded.".into();
        }
        Ok(())
    }

    pub(super) fn auto_done(&mut self, path: &std::path::Path) -> Outcome<()> {
        let Some(slot) = self.auto.active.as_ref() else {
            return Ok(());
        };
        let id = slot.id.clone();
        let root = self.auto_root()?;
        self.auto
            .store(root.clone())?
            .offline(path, &id)
            .map_err(|e| e.to_string())?;
        let slot = self.auto.active.take().unwrap();
        self.auto.status = format!("Saved {}. {} left.", slot.name, self.auto.queue.len());
        self.rotate_auto(root)
    }

    fn save_live(&mut self, key: String) -> Outcome<()> {
        self.auto.pairing.saved(&key);
        let root = self.auto_root()?;
        self.auto
            .store(root.clone())?
            .clip(key, None)
            .map_err(|e| e.to_string())?;
        self.auto.status = "Live clip saved. Review unpaired clips in Export & files.".into();
        self.rotate_auto(root)?;
        self.status = self.auto.status.clone();
        self.identify_clips();
        Ok(())
    }

    fn handle_live(&mut self) -> Outcome<bool> {
        use live::Message;
        let mut changed = false;
        if let Some(live) = &mut self.auto.live {
            let events = match live.poll() {
                Ok(events) => events,
                Err(e) => {
                    live.stop();
                    self.auto.live = None;
                    self.auto.pairing.ended();
                    return Err(e.to_string());
                }
            };
            for event in events {
                changed = true;
                match event {
                    Message::Stage(s) => {
                        if !self.auto.paused && self.auto.policy.mode != Mode::Off {
                            self.auto.status = s
                        }
                    }
                    Message::Start(id) => {
                        self.auto.pairing.start(id, now_ms());
                        self.auto.status = "Recording the Strive window.".into();
                    }
                    Message::Saved(id) => self.save_live(id)?,
                    Message::End(result) => {
                        self.auto.live = None;
                        self.auto.pairing.ended();
                        result?;
                    }
                }
            }
        }
        Ok(changed)
    }

    pub(super) fn tick_auto(&mut self, hwnd: HWND) -> Outcome<bool> {
        let changed = self.handle_live()? | self.poll_identification();
        if self.auto.policy.mode == Mode::Off
            || self.auto.paused
            || self.playback.running()
            || self.preview
        {
            return Ok(changed);
        }
        let now = Instant::now();
        if let Some(pid) = live::game().map_err(|e| e.to_string())? {
            self.auto.last_seen = Some(now);
            if self.auto.live.as_ref().is_some_and(|l| l.pid != pid) {
                self.auto.live.as_mut().unwrap().stop();
            } else if self.auto.session != Some(pid) && !self.auto.capturing() {
                self.auto.session = Some(pid);
                if self.auto.policy.mode == Mode::Live {
                    let root = self.auto_root()?;
                    self.auto.live = Some(
                        live::Live::start(pid, &root, self.options).map_err(|e| e.to_string())?,
                    );
                    self.auto.status = "Watching the Strive window for a match.".into();
                    return Ok(true);
                }
            }
            return Ok(changed);
        }
        self.auto.session = None;
        if self.auto.policy.mode != Mode::After
            || !self.auto.pending()
            || self.scan.is_some()
            || self.drag.is_some()
            || self.pressed.is_some()
        {
            return Ok(changed);
        }
        if let Some(t) = self.auto.last_seen {
            let elapsed = now.duration_since(t).as_secs();
            if elapsed < 12 {
                self.status = format!(
                    "{} queued. Offscreen recording starts in {}s.",
                    self.auto.queue.len(),
                    12 - elapsed
                );
                return Ok(true);
            }
        }
        if !self.options.direct {
            return Err("Direct DLL disabled. Queue paused.".into());
        }
        let root = self.auto_root()?;
        let slot = self.auto.queue.pop_front().unwrap();
        let options = settings::Options {
            mode: settings::Mode::Record,
            ..self.options
        };
        let output = root.join("automatic");
        store::prepare(&output).map_err(|e| e.to_string())?;
        self.status = self.playback.start(hwnd, &slot, options, output)?;
        self.auto.active = Some(slot);
        Ok(true)
    }
}
