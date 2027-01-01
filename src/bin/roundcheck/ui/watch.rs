use super::*;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Watcher {
    updates: Option<Receiver<Vec<Slot>>>,
    _stop: Option<mpsc::Sender<()>>,
    pub external: Option<String>,
    rescan: bool,
    pub new_session: bool,
}

impl Watcher {
    pub fn start(hwnd: HWND, root: PathBuf) -> (Self, mpsc::Sender<Option<library::Stamp>>) {
        let (tx, rx) = mpsc::channel();
        unsafe {
            SetTimer(hwnd, 6, 750, None);
        }
        (Self::spawn(root, rx, Duration::from_secs(2)), tx)
    }
    fn spawn(
        root: PathBuf,
        baseline: Receiver<Option<library::Stamp>>,
        interval: Duration,
    ) -> Self {
        let (send, updates) = mpsc::sync_channel(1);
        let (stop, shutdown) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok(mut last) = baseline.recv() else {
                return;
            };
            let mut pending = None;
            let mut retries = 0;
            while shutdown.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
                let Ok(stamp) = library::stamp(&root) else {
                    continue;
                };
                if last.as_ref() == Some(&stamp) {
                    pending = None;
                    continue;
                }
                // Wait for two equal snapshots before parsing a rotating save slot.
                if pending.as_ref() != Some(&stamp) {
                    pending = Some(stamp);
                    retries = 0;
                    continue;
                }
                let Ok((slots, skipped)) = files::folder(&root) else {
                    continue;
                };
                if library::stamp(&root).as_ref() != Ok(&stamp) {
                    continue;
                }
                if skipped > 0 && retries < 2 {
                    retries += 1;
                    continue;
                }
                if send.send(slots).is_err() {
                    break;
                }
                last = Some(stamp);
                pending = None;
            }
        });
        Self {
            updates: Some(updates),
            _stop: Some(stop),
            external: None,
            rescan: false,
            new_session: false,
        }
    }
}
fn merge(rows: &mut [Slot], previous: &[Slot]) -> usize {
    let old = previous
        .iter()
        .map(|s| (&s.id, s))
        .collect::<std::collections::HashMap<_, _>>();
    let mut added = 0;
    for row in rows {
        if let Some(prev) = old.get(&row.id) {
            row.review = prev.review.clone();
            row.review.apply_detection(row.detected_side);
            row.frames = prev.frames;
            row.seat_frames = prev.seat_frames;
        } else {
            added += 1;
        }
    }
    added
}

impl App {
    pub(super) fn refresh(&mut self, hwnd: HWND) {
        if self.scan.is_some() || self.preview {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let (watcher, baseline) = watch::Watcher::start(hwnd, root.clone());
        let rescan = self.watcher.updates.is_some();
        let new_session = self.watcher.new_session;
        self.watcher = watcher;
        self.watcher.new_session = new_session;
        self.watcher.rescan = rescan;
        let (tx, rx) = mpsc::channel();
        self.scan = Some(rx);
        self.status = "Reading replay library…".into();
        let roots = self.storage.roots();
        std::thread::spawn(move || {
            let _ = baseline.send(library::stamp(&root).ok());
            let _ = tx.send(
                files::folder(&root).map(|(slots, n)| (slots, n, observations::index(roots))),
            );
        });
        unsafe {
            SetTimer(hwnd, 1, 80, None);
        }
    }

    pub(super) fn open_startup_log(&mut self) {
        if let Some(path) = self.on_start.take() {
            match self.open_log(path) {
                Ok(()) => self.tab = Section::FrameLog,
                Err(e) => self.status = e,
            }
        }
    }
    pub(super) fn poll(&mut self, hwnd: HWND) {
        let Some(rx) = &self.scan else { return };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Library scan stopped.".into()),
        };
        unsafe {
            KillTimer(hwnd, 1);
        }
        self.scan = None;
        match result {
            Ok((mut slots, n, (index, facts))) => {
                let added = merge(&mut slots, &self.slots);
                self.watcher.new_session |= self.watcher.rescan && added > 0;
                self.facts = facts;
                self.observations = index;
                let warning = if self.watcher.rescan {
                    self.auto_arrivals(&slots).err()
                } else {
                    None
                };
                self.keep_draft();
                let old = self.slots.get(self.selected);
                let idx = slots
                    .iter()
                    .position(|s| old.is_some_and(|o| o.id == s.id))
                    .or_else(|| {
                        slots.iter().position(|s| {
                            self.log.as_ref().and_then(|l| l.replay_id.as_ref()) == Some(&s.id)
                        })
                    })
                    .unwrap_or_default();
                let same = old.zip(slots.get(idx)).is_some_and(|(o, s)| o.id == s.id);
                self.slots = slots;
                self.identify_clips();
                self.batch.retain(&self.slots);
                let count = self.slots.len();
                if count == 0 {
                    self.clear_selection();
                    self.status = "Watching the linked folder for new saves.".into();
                    return;
                }
                let noun = if count == 1 { "replay" } else { "replays" };
                self.status = format!(
                    "{count} {noun}    {n} skipped    Use ↑ and ↓ to select. Space checks a replay."
                );
                let old_frame = self.frame;
                let positioned = self.positioned;
                self.select(idx);
                if same {
                    self.frame = old_frame.min(self.last_frame());
                    self.positioned = positioned;
                }
                if self.tab == Section::FrameLog {
                    self.auto_video();
                    self.sync_cursor();
                }
                self.refilter();
                if let Some(message) = warning {
                    self.status = message;
                }
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = 0;
        self.runs = Default::default();
        self.frame = 0;
        self.positioned = false;
        self.input_error = None;
        self.reference.reset_motions();
        if self.log.as_ref().is_some_and(|log| log.replay_id.is_some()) {
            self.close_player();
            self.log = None;
            self.sample = 0;
            self.log_path = None;
            self.recording_csv = None;
            self.landmarks = Default::default();
            self.meter = Default::default();
        }
    }
    pub(super) fn watch_changes(&mut self) -> bool {
        if self.scan.is_some()
            || self.playback.running()
            || self.drag.is_some()
            || self.pressed.is_some()
        {
            return false;
        }
        let Some(mut rows) = self
            .watcher
            .updates
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        else {
            return false;
        };
        if let Some(extra) = self
            .slots
            .iter()
            .find(|s| Some(&s.id) == self.watcher.external.as_ref())
            && !rows
                .iter()
                .any(|s| s.id == extra.id || s.path == extra.path)
        {
            rows.push(extra.clone());
        }
        let warning = self.auto_arrivals(&rows).err();
        let selected = self.slots.get(self.selected);
        let added = merge(&mut rows, &self.slots);
        self.watcher.new_session |= added > 0;
        let index = rows
            .iter()
            .position(|row| selected.is_some_and(|s| s.id == row.id));
        if index.is_none() {
            self.keep_draft();
        }
        if index.is_none() && view::parent(self.tab) == Section::FrameLog {
            self.tab = Section::Replays;
        }
        let old_side = self.slots.get(self.selected).map(Slot::local_side);
        self.slots = rows;
        self.identify_clips();
        self.batch.retain(&self.slots);
        if self.slots.is_empty() {
            self.clear_selection();
        } else if let Some(i) = index {
            let slot = &self.slots[i];
            if let Some(previous) = old_side
                && slot.local_side() != previous
            {
                self.review.choose_player(slot.review.side);
            }
            self.selected = i;
        } else {
            self.select(0);
            self.refilter();
        }
        self.status = match added {
            0 if self.slots.is_empty() => {
                "No replays. Watching the linked folder for new saves.".to_owned()
            }
            0 => "Replay library updated.".to_owned(),
            1 => "One new replay saved. Check your filters if it is hidden.".to_owned(),
            n => format!("{n} new replays saved. Check your filters if they are hidden."),
        };
        if let Some(message) = warning {
            self.status = message;
        }
        true
    }
}

#[test]
fn discovery_waits_for_completed_new_and_reused_slots() {
    let root = std::env::temp_dir().join(format!("roundcheck-watch-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(library::stamp(&root).ok()).unwrap();
    let watcher = Watcher::spawn(root.clone(), rx, Duration::from_millis(25));
    let updates = watcher.updates.as_ref().unwrap();
    let path = root.join("REP002.sav");
    std::fs::write(&path, b"REPL").unwrap();
    assert!(matches!(
        updates.recv_timeout(Duration::from_millis(150)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let mut bytes = vec![0; 16 + roundcheck::strive::replay::REPLAY_SIZE];
    bytes[..4].copy_from_slice(b"REPL");
    std::fs::write(&path, &bytes).unwrap();
    let first = updates.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(first.len(), 1);
    bytes[17] = 3;
    std::fs::write(&path, bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    let next = updates.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(first[0].id, next[0].id);
    assert_eq!(next[0].stage, 3);
    let mut before = next.clone();
    before[0].seat_frames = [555, 554];
    before[0].review.side = 1;
    before[0].review.pinned = true;
    let mut updated = next;
    assert_eq!(merge(&mut updated, &before), 0);
    assert_eq!(updated[0].seat_frames, [555, 554]);
    assert!(updated[0].review.pinned);
    assert_eq!(updated[0].review.side, 1);
    updated[0].detected_side = Some(0);
    before[0].review.result = 1;
    merge(&mut updated, &before);
    assert_eq!(updated[0].review.side, 0);
    assert_eq!(updated[0].review.result, 2);
    before[0].review.manual_side = true;
    merge(&mut updated, &before);
    assert_eq!(updated[0].review.side, 1);
    assert_eq!(updated[0].review.result, 1);
    std::fs::remove_file(path).unwrap();
    assert!(
        updates
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .is_empty()
    );
    drop(watcher);
    std::fs::remove_dir(root).unwrap();
}
