use super::*;
use std::collections::{HashSet, VecDeque};

#[derive(Default)]
pub(super) struct Batch {
    checked: HashSet<String>,
    pending: VecDeque<Slot>,
    total: usize,
    silent: usize,
    options: settings::Options,
}

fn range(shown: &[usize], anchor: usize, end: usize) -> Option<&[usize]> {
    let b = shown.iter().position(|&i| i == end)?;
    let a = shown.iter().position(|&i| i == anchor).unwrap_or(b);
    Some(&shown[a.min(b)..=a.max(b)])
}
#[test]
fn shift_selection_only_includes_visible_rows() {
    let rows = [0, 3, 7, 10];
    assert_eq!(range(&rows, 7, 0), Some(&rows[..3]));
    assert_eq!(range(&rows, 1, 7), Some(&rows[2..3]));
}
impl Batch {
    pub fn checked(&self, slot: &Slot) -> bool {
        self.checked.contains(&slot.id)
    }
    pub fn count(&self) -> usize {
        self.checked.len()
    }
    pub fn current(&self) -> Option<&Slot> {
        self.pending.front()
    }
    pub fn recording(&self) -> bool {
        self.options.mode == settings::Mode::Record
    }

    pub fn retain(&mut self, slots: &[Slot]) {
        let present: HashSet<_> = slots.iter().map(|s| &s.id).collect();
        self.checked.retain(|id| present.contains(id));
    }

    fn set<'a>(&mut self, slots: impl IntoIterator<Item = &'a Slot>, version: Option<i64>) {
        self.checked = slots
            .into_iter()
            .filter(|s| s.path.is_some() && version.is_none_or(|v| s.version == v))
            .map(|s| s.id.clone())
            .collect();
    }

    fn toggle(&mut self, s: &Slot) {
        if s.path.is_some() && !self.checked.remove(&s.id) {
            self.checked.insert(s.id.clone());
        }
    }

    fn selected<'a>(&'a self, slots: &'a [Slot]) -> impl Iterator<Item = &'a Slot> {
        let mut seen = HashSet::new();
        slots
            .iter()
            .filter(move |s| s.path.is_some() && self.checked(s) && seen.insert(&s.id))
    }

    fn estimate(&self, slots: &[Slot], options: settings::Options) -> String {
        let mut frames = 0u64;
        let mut versions = HashSet::new();
        for slot in self.selected(slots) {
            frames += u64::from(slot.frames);
            versions.insert(slot.version);
        }
        let seconds = frames.div_ceil(60);
        let hint = if versions.len() > 1 {
            "Mixed versions may fail"
        } else if self.count() > 1 && !options.direct {
            "Enable Direct DLL for a queue"
        } else {
            "plus loading"
        };
        let size = if options.mode == settings::Mode::Record {
            options.size(frames)
        } else {
            String::new()
        };
        format!(
            "Queue    {} checked    {}h {:02}m {:02}s at 1x    {hint}{size}",
            self.count(),
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60
        )
    }

    fn begin(&mut self, slots: &[Slot], options: settings::Options) -> Outcome<()> {
        if self.count() > 1 && !options.direct {
            return Err(
                "Enable Direct DLL in Settings for multiple matches. Close Strive first.".into(),
            );
        }
        let queue: VecDeque<_> = self.selected(slots).cloned().collect();
        if queue.is_empty() || queue.len() != self.count() {
            return Err("Checked saves changed. Refresh the library.".into());
        }
        self.options = options;
        self.total = queue.len();
        self.silent = 0;
        self.pending = queue;
        Ok(())
    }

    fn progress(&self, message: &str) -> String {
        if self.pending.is_empty() {
            return message.to_owned();
        }
        let warning = if self.silent > 0 {
            format!("    {} silent", self.silent)
        } else {
            String::new()
        };
        format!(
            "{} of {}{warning}    {message}",
            self.total - self.pending.len() + 1,
            self.total
        )
    }

    fn finish_one(&mut self) {
        if let Some(slot) = self.pending.pop_front() {
            self.checked.remove(&slot.id);
        }
    }

    fn halt(&mut self, message: &str) -> String {
        let status = self.progress(message);
        self.pending.clear();
        status
    }
}

impl App {
    pub(super) fn queue_status(&self) -> String {
        let mut text = self.batch.estimate(&self.slots, self.options);
        let shown = self.filtered();
        let hidden = self
            .batch
            .selected(&self.slots)
            .filter(|s| !shown.iter().any(|&i| self.slots[i].id == s.id))
            .count();
        if hidden > 0 {
            text.push_str(&format!("    {hidden} hidden"));
        }
        text
    }
    pub(super) fn mark_matches(&mut self, action: Action) {
        let Some(slot) = self.slots.get(self.selected) else {
            return;
        };
        let indices = self.filtered();
        let shown = indices.iter().map(|&i| &self.slots[i]);
        match action {
            Action::Check(i) => {
                if let Some(row) = self.slots.get(i) {
                    self.batch.toggle(row)
                }
            }
            Action::CheckVersion => self.batch.set(shown, Some(slot.version)),
            Action::ClearChecks => self.batch.checked.clear(),
            Action::Range(i) => {
                let Some(range) = range(&indices, self.selected, i) else {
                    return;
                };
                self.batch.checked.extend(
                    range
                        .iter()
                        .map(|&j| &self.slots[j])
                        .filter(|s| s.path.is_some())
                        .map(|s| s.id.clone()),
                );
            }
            Action::CheckAll => self.batch.set(shown, None),
            _ => return,
        }
        self.status = if self.batch.count() == 0 {
            "Selection cleared.".into()
        } else {
            self.queue_status()
        };
    }

    pub(super) fn start_checked(&mut self, hwnd: HWND) -> Outcome<()> {
        self.batch.begin(&self.slots, self.options)?;
        self.status = self.start_next(hwnd)?;
        Ok(())
    }

    fn start_next(&mut self, hwnd: HWND) -> Outcome<String> {
        let slot = self.batch.current().ok_or("No pending replays.")?;
        let root = self
            .storage
            .output(self.batch.options.mode, self.observations.get(&slot.id));
        match root.and_then(|root| self.playback.start(hwnd, slot, self.batch.options, root)) {
            Ok(msg) => Ok(self.batch.progress(&msg)),
            Err(e) => Err(self.batch.halt(&e)),
        }
    }

    pub(super) fn poll_checked(&mut self, hwnd: HWND) -> Option<String> {
        let message = self.playback.poll(hwnd)?;
        if self.playback.running() {
            return Some(self.batch.progress(&message));
        }
        let Some(path) = self.playback.take_completed() else {
            self.auto.offline_failed(&message);
            return Some(self.batch.halt(&message));
        };
        if let Err(e) = self
            .completed_log(path.clone())
            .and_then(|_| self.auto_done(&path))
        {
            self.auto.offline_failed(&e);
            return Some(self.batch.halt(&e));
        }
        if message.starts_with("Could not close the offline window.") && self.auto.pending() {
            self.auto.stop();
        }
        if self.batch.current().is_none() {
            return Some(message);
        }
        if message.ends_with(playback::SILENT) {
            self.batch.silent += 1;
        }
        self.batch.finish_one();
        if message.starts_with("Could not close the offline window.") {
            let count = self.batch.silent;
            self.batch.pending.clear();
            return Some(if count > 0 {
                format!("Saved {count} without audio.    {message}")
            } else {
                message
            });
        }
        if self.batch.current().is_none() {
            if self.batch.silent > 0 {
                return Some(format!(
                    "Finished {} of {}. Saved {} without game audio. Check Strive sound settings.",
                    self.batch.total, self.batch.total, self.batch.silent
                ));
            }
            return Some(format!(
                "Finished {} of {}. Select a match to review its saved log.",
                self.batch.total, self.batch.total
            ));
        }
        Some(self.start_next(hwnd).unwrap_or_else(|e| e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn library() -> Vec<Slot> {
        let mut slots = crate::model::preview().unwrap();
        for (i, s) in slots.iter_mut().enumerate() {
            s.path = Some(PathBuf::from(&s.name));
            s.version = if i < 2 { 41 } else { 22 };
        }
        slots.push(slots[0].clone());
        slots
    }
    #[test]
    fn a_later_failure_preserves_the_silent_count() {
        let slots = library();
        let mut batch = Batch::default();
        batch.set(&slots, Some(41));
        batch
            .begin(
                &slots,
                settings::Options {
                    direct: true,
                    ..Default::default()
                },
            )
            .unwrap();
        batch.silent = 1;
        batch.finish_one();
        assert_eq!(batch.halt("Stopped"), "2 of 2    1 silent    Stopped");
        batch.begin(&slots, Default::default()).unwrap();
        assert_eq!(batch.silent, 0);
    }

    #[test]
    fn run_uses_a_snapshot_and_keeps_unfinished_matches_checked() {
        let mut slots = library();
        let mut batch = Batch::default();
        batch.set(&slots, Some(41));
        assert_eq!(batch.count(), 2);
        assert!(batch.begin(&slots, Default::default()).is_err());
        let options = settings::Options {
            direct: true,
            mode: settings::Mode::Record,
            ..Default::default()
        };
        batch.begin(&slots, options).unwrap();
        assert!(batch.recording());
        assert_eq!(batch.current().unwrap().id, slots[0].id);
        slots[1].id = "rotated".into();
        batch.finish_one();
        assert_ne!(batch.current().unwrap().id, slots[1].id);
        assert_eq!(batch.halt("Stopped"), "2 of 2    Stopped");
        assert_eq!(batch.count(), 1);
        assert!(batch.current().is_none());
        batch.retain(&slots);
        assert_eq!(batch.count(), 0);
    }
    #[test]
    fn all_deduplicates_by_fingerprint_and_respects_single_selection() {
        let slots = library();
        let mut batch = Batch::default();
        batch.set(&slots, None);
        assert_eq!(batch.count(), 8);
        assert!(
            batch
                .estimate(&slots, Default::default())
                .contains("Mixed versions")
        );
        batch.toggle(&slots[0]);
        assert!(!batch.checked(slots.last().unwrap()));
        batch.checked.clear();
        batch.toggle(&slots[2]);
        batch.begin(&slots, Default::default()).unwrap();
        assert_eq!(batch.current().unwrap().id, slots[2].id);
        batch.finish_one();
        assert_eq!(batch.count(), 0);
        assert!(batch.current().is_none());
    }
}
