use super::*;
use std::path::Path;

impl Automatic {
    pub(super) fn recover(&mut self) {
        self.notice = true;
        self.status = match self.queue.reconcile(&mut self.stores) {
            Ok(done) if self.queue.jobs.is_empty() => {
                format!("Verified {done} finished recordings after restart.")
            }
            Ok(done) => {
                self.paused = self.policy.mode == Mode::After;
                format!(
                    "After playing paused. {} pending, {done} finished. Resume in Automatic.",
                    self.queue.jobs.len()
                )
            }
            Err(error) => {
                self.paused = self.policy.mode == Mode::After;
                format!("Queue paused. {error}")
            }
        };
    }
}

impl App {
    pub(in crate::ui) fn auto_arrivals(&mut self, rows: &[Slot]) -> Outcome<()> {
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
        if self.auto.policy.mode == Mode::After {
            let root = self
                .storage
                .output(settings::Mode::Record, None)
                .or_else(|e| self.storage.roots().into_iter().next().ok_or(e))?;
            self.enqueue(&added, &root)?;
        }
        let root = self.auto_root()?;
        let mut warning = None;
        for slot in added {
            if self.auto.policy.copies != 0
                && let Err(e) = self.auto.store(root.clone())?.archive(slot)
            {
                warning = Some(format!("Replay copy skipped. {e}"));
            }
        }
        if self.auto.pending() {
            self.auto.status = format!(
                "{} queued for after Strive closes.",
                self.auto.queue.jobs.len()
            );
        }
        if self.auto.policy.copies != 0 {
            self.rotate_auto(root)?;
        }
        warning.map_or(Ok(()), Err)
    }

    pub(in crate::ui) fn auto_done(&mut self, path: &Path) -> Outcome<()> {
        let Some(slot) = self.auto.active.as_ref() else {
            return Ok(());
        };
        let id = slot.id.clone();
        let root = self
            .auto
            .queue
            .jobs
            .front()
            .filter(|j| j.id == id)
            .ok_or("Verifying output. Missing job.")?
            .root
            .clone();
        let obs = path
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str());
        self.auto.queue.checkpoint(Phase::Verifying, obs)?;
        self.auto
            .store(root.clone())?
            .offline(path, &id)
            .map_err(|e| format!("Verifying output. Cannot index saved video. {e}"))?;
        self.auto.queue.finish()?;
        let slot = self.auto.active.take().unwrap();
        self.auto.status = format!("Saved {}. {} left.", slot.name, self.auto.queue.jobs.len());
        if let Err(e) = self.rotate_auto(root) {
            self.auto.stop();
            self.auto.status = format!("Video saved. Could not apply retention. {e}");
            return Err(self.auto.status.clone());
        }
        Ok(())
    }

    fn enqueue(&mut self, added: &[&Slot], root: &Path) -> Outcome<()> {
        for slot in added {
            if self.facts.get(&slot.id).is_some_and(|f| f.video)
                || self.auto.queue.jobs.iter().any(|j| j.id == slot.id)
            {
                continue;
            }
            let job = journal::Job::new(slot, root, self.options, self.auto.policy.copies != 0)?;
            self.auto.queue.jobs.push_back(job);
        }
        if let Err(e) = self.auto.queue.save() {
            self.auto.stop();
            self.auto.status = e.clone();
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn skip_job(&mut self) -> Outcome<()> {
        if self.playback.running() || self.auto.locked() {
            return Err("Pause automatic recording before skipping a job.".into());
        }
        self.auto.acquire()?;
        self.auto.queue.finish()?;
        self.auto.status = format!(
            "Job skipped. Files kept. {} pending.",
            self.auto.queue.jobs.len()
        );
        self.status = self.auto.status.clone();
        Ok(())
    }

    pub(super) fn inspect_job(&self, hwnd: HWND) -> Outcome<()> {
        let job = self.auto.queue.jobs.front().ok_or("Queue empty.")?;
        let root = job
            .folder()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| job.root.clone());
        library::check_folder(&root)?;
        if !storage::local_directory(&root) {
            return Err("Reconnect the recording drive.".into());
        }
        Self::open_media(hwnd, &root, false)
    }

    pub(super) fn start_after(&mut self, hwnd: HWND) -> Outcome<bool> {
        let job = self.auto.queue.jobs.front_mut().ok_or("Queue empty.")?;
        let slot = job.slot()?;
        let options = job.options;
        let output = job.root.join("automatic");
        store::prepare(&job.root)
            .and_then(|_| store::prepare(&output))
            .map_err(|e| format!("Preparing recording folder. {e}"))?;
        job.begin();
        self.auto.queue.save()?;
        self.status = self.playback.start(hwnd, &slot, options, output)?;
        self.auto.status = "Using the queued save and its original recording settings.".into();
        self.auto.active = Some(slot);
        Ok(true)
    }
}
