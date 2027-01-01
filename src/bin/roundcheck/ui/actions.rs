use super::*;
impl App {
    pub(super) fn click(&mut self, hwnd: HWND, action: Action) -> Outcome<()> {
        use Action::*;
        if self.scan.is_some() && action != Stop {
            return Ok(());
        }
        if self.auto.locked()
            && matches!(
                action,
                Storage(_)
                    | Folder
                    | Setup(setup::Change::Recommended)
                    | ToggleDirect
                    | Encoder(_)
                    | Height(_)
                    | Fps(_)
                    | ToggleAudio
                    | ToggleMask
                    | Quality(_)
                    | Overlay(_)
            )
        {
            return Err("Turn off automatic recording before changing capture settings.".into());
        }
        if self.playback.running()
            && matches!(
                action,
                Check(_)
                    | Range(_)
                    | ClearChecks
                    | CheckAll
                    | CheckVersion
                    | Open
                    | Folder
                    | Refresh
            )
        {
            return Err("Stop playback before changing the queue or library.".into());
        }
        if action == Add && self.log.is_some() && self.tab == Section::FrameLog {
            self.frame = self
                .cursor_frame()
                .ok_or("No matching replay frame for a note.")?;
        }
        let previous = self.tab;
        let jump = match action {
            Jump(_) | Note(_) if self.log.is_some() && self.linked_log().is_none() => {
                return Err("Close the external log before jumping into replay inputs.".into());
            }
            Jump(f) => Some(f),
            Note(i) => self
                .slots
                .get(self.selected)
                .and_then(|s| s.review.notes.get(i))
                .map(|r| r.0),
            _ => None,
        };
        if let Some(f) = jump
            && let Some(log) = self.linked_log()
        {
            self.sample = log
                .clock_sample(&self.slots[self.selected].id, f, self.sample)
                .ok_or("Input frame missing from this capture.")?;
        }
        match action {
            Practice(change) => return self.practice_action(hwnd, change),
            SearchItem(i) => {
                self.search.at = i;
                return search::input(self, hwnd, WM_KEYDOWN, VK_RETURN);
            }
            Search(mode) => {
                if self.search.active() {
                    self.search.mode = None;
                } else {
                    let text = match mode {
                        search::Mode::Question => self.search.question.clone(),
                        search::Mode::Reference => self.search.reference.clone(),
                        _ => String::new(),
                    };
                    self.search.begin(mode, text);
                }
                return Ok(());
            }
            Review(change) => return self.review_action(hwnd, change),
            Pattern(change) => {
                self.change_pattern(hwnd, change)?;
                if matches!(change, patterns::Change::LatestSession) {
                    self.watcher.new_session = false;
                }
                if self.tab == Section::FrameLog {
                    self.review.exchange(self.sample, Section::Patterns)
                }
                return Ok(());
            }
            Menu(_) | NotationMenu => unreachable!(),
            Speed => self.player.toggle_speed(),
            SetNotation(n) => self.notation.set(n, self.preview)?,
            ClipAt(index) => {
                let old = self.sample;
                self.sample = index as usize;
                let result = self.clip_action(hwnd, clip::Change::Save);
                self.sample = old;
                result?;
            }
            Clip(change) => self.clip_action(hwnd, change)?,
            FullData => self.export_coach(hwnd, coach::Scope::Full)?,
            Evidence => {
                let log = self
                    .linked_log()
                    .ok_or("Select a replay with a verified frame log.")?;
                let report = log::moves::evidence::extract(
                    log,
                    [self.reference.rows(0), self.reference.rows(1)],
                );
                self.status = files::export(&report, "unmapped-moves")?;
            }
            Slices | SliceNotes => self.export_coach(
                hwnd,
                coach::Scope::Moments {
                    notes: action == SliceNotes,
                },
            )?,
            Filter(key) => self.change_filter(key),
            SettingsPage(page) => {
                self.tab = Section::Settings;
                self.settings_page = page;
                if matches!(page, 3 | 4) {
                    self.probe();
                }
            }
            Setup(change) => self.setup_change(hwnd, change)?,
            Auto(change) => self.set_auto(hwnd, change)?,
            Storage(reset) => self.choose_storage(hwnd, reset)?,
            Video => self.video()?,
            PreviewAudio => self.player.toggle_audio(),
            TogglePlay => {
                if !self.player.playing()
                    && let Some((start, Some(end))) = self.review.looping
                    && !(start..end).contains(&self.sample)
                {
                    self.sample = start;
                    self.seek_player();
                }
                self.player.toggle()
            }
            Check(_) | Range(_) | ClearChecks | CheckAll | CheckVersion => {
                self.mark_matches(action)
            }
            Mode(_) | ToggleDirect | Encoder(_) | Height(_) | Fps(_) | ToggleAudio | ToggleMask
            | Quality(_) | Overlay(_) => self.configure(action)?,
            RecordingFolder => self.open_recording_folder(hwnd)?,
            ExportFolder => {
                let folder = files::exports()?;
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                Self::open_media(hwnd, &folder, false)?;
            }
            Profile(action, seat) => self.profile(hwnd, action, seat)?,
            CopyFeedback(notes) => self.copy_feedback(hwnd, notes)?,
            LoadMatchup => {
                self.reference.matchup(hwnd)?;
                self.status =
                    "Looking up move lists on Dustloop. Only character names are sent.".into();
            }
            Link(site) => site.open(hwnd)?,
            RefreshIcons => self.portraits.refresh(hwnd, true, true),
            Tab(i) | ReturnTo(i) => {
                if i == Section::Settings && self.settings_page == 3 && !self.setup.available() {
                    self.probe();
                }
                if i == Section::FrameLog
                    && matches!(
                        self.tab,
                        Section::Replays | Section::Practice | Section::Patterns
                    )
                {
                    self.review.enter(self.tab);
                }
                if i == Section::Replays {
                    self.reveal()
                }
                if i == Section::FrameLog
                    && self.tab == Section::Replays
                    && let Some(log) = self.linked_log()
                {
                    let id = &self.slots[self.selected].id;
                    if let Some(idx) = log.clock_sample(id, self.frame, self.sample) {
                        self.sample = idx;
                    } else if self.frame != 0 {
                        return Err(
                            "No logged sample at this input frame. Choose a nearby frame.".into(),
                        );
                    }
                }
                if i == Section::Settings && self.setup.available() {
                    self.settings_page = 3;
                    self.probe();
                }
                if i == Section::Patterns && self.watcher.new_session {
                    self.show_latest_session();
                    self.watcher.new_session = false;
                } else {
                    self.tab = i;
                }
            }
            UsageSource(source) => self.choose_usage(source),
            LogJump(index) => self.jump_log(index)?,
            SortReference(i) => self.reference.sort_by(i),
            Moves(id, force) => self.reference.load(hwnd, id, force)?,
            Select(i) => {
                if self.selected == i && self.log.as_ref().is_none_or(|l| l.replay_id.is_some()) {
                    return Ok(());
                }
                self.keep_draft();
                if self.log.as_ref().is_some_and(|l| l.replay_id.is_none()) {
                    self.click(hwnd, CloseLog)?;
                }
                self.select(i);
            }
            Refresh => self.refresh(hwnd),
            Preview => {
                std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                    .arg("--preview")
                    .spawn()
                    .map_err(|e| e.to_string())?;
            }
            Folder | Open => {
                if let Some(path) = files::choose(
                    hwnd,
                    if action == Open {
                        files::Kind::Replay
                    } else {
                        files::Kind::Folder
                    },
                ) {
                    if action == Folder {
                        self.watcher = Default::default();
                        self.root = path.parent().map(|p| p.to_owned());
                        self.refresh(hwnd);
                    } else {
                        let slot = Slot::from_entry(&library::single(&path)?, Some(path))?;
                        self.keep_draft();
                        self.slots.retain(|s| s.id != slot.id);
                        self.watcher.external = Some(slot.id.clone());
                        self.slots.insert(0, slot);
                        self.identify_clips();
                        self.filters = Default::default();
                        self.status = "Replay opened. Refresh reloads the linked folder.".into();
                        self.select(0);
                    }
                }
            }
            Stop if self.auto.capturing() => {
                self.auto.disable()?;
                self.status = "Live recording turned off.".into();
            }
            Stop if self.auto.pending() && !self.playback.running() => {
                self.auto.stop();
                self.status =
                    "Automatic recording paused. Select a mode in Settings to resume.".into();
            }
            Stop if self.playback.running() => {
                if self.auto.offline().is_some() {
                    self.auto.stop();
                }
                self.playback.stop();
                self.status = "Stopping playback. Waiting for the companion to exit.".into();
            }
            Stop => return Ok(()),
            Launch if self.auto.locked() => return Err("Stop automatic recording first.".into()),
            Launch if self.playback.running() => return Ok(()),
            Launch if !self.preview && self.batch.count() > 0 => self.start_checked(hwnd)?,
            Launch
                if !self.preview
                    && let Some(slot) = self.slots.get(self.selected)
                    && self.playback.available(Some(slot)) =>
            {
                let root = self
                    .storage
                    .output(self.options.mode, self.observations.get(&slot.id))?;
                self.status = self.playback.start(hwnd, slot, self.options, root)?;
            }
            Launch if !self.preview && self.options.direct => {
                return Err(
                    "Direct DLL needs a selected local replay and the Roundcheck companion.".into(),
                );
            }
            Launch if !self.preview => {
                let steam = PathBuf::from(
                    std::env::var_os("ProgramFiles(x86)").ok_or("Steam unavailable")?,
                )
                .join("Steam/steam.exe");
                std::process::Command::new(steam)
                    .args(["-applaunch", "1384160"])
                    .spawn()
                    .map_err(|e| e.to_string())?;
                self.status =
                    "Steam launch requested. Choose Collection → Replay → Saved Replays in Strive."
                        .into()
            }
            History => {
                if let Some(path) = files::choose(hwnd, files::Kind::History) {
                    self.history = files::history(&path)?;
                    self.history_at = 0;
                    self.status =
                        "Imported catalogue results. No replay assignments changed.".into();
                }
            }
            Log => {
                if let Some(path) = files::choose(hwnd, files::Kind::Log) {
                    self.open_log(path)?;
                    self.tab = Section::FrameLog;
                }
            }
            Latest => {
                self.open_log(self.playback.latest.clone().ok_or("No check available.")?)?;
                self.tab = Section::FrameLog;
            }
            CloseLog => {
                self.close_player();
                self.log_path = None;
                self.recording_csv = None;
                self.log = None;
                self.meter = Default::default();
                self.reference.reset_motions();
                self.sample = 0;
                self.status = "Frame log closed.".into();
            }
            Scroll(d) => self.scroll(d, false),
            Export => {
                self.status = match self.tab {
                    Section::Replays => files::export(
                        &self
                            .slots
                            .get(self.selected)
                            .ok_or("Select a replay first")?
                            .export(),
                        "review",
                    )?,
                    Section::FrameLog => {
                        files::export(self.log.as_ref().ok_or("Open a log first")?, "observations")?
                    }
                    Section::Usage => usage::export(self)?,
                    Section::History => files::export(&self.history, "history")?,
                    Section::Moves => return Ok(()),
                    Section::Practice
                    | Section::Feedback
                    | Section::Settings
                    | Section::Patterns => return Ok(()),
                };
            }
            Icons => self.portraits.refresh(hwnd, true, false),

            _ => {
                let max = self.last_frame();
                let Some(slot) = self.slots.get_mut(self.selected) else {
                    return Ok(());
                };
                match action {
                    Side(seat) => {
                        slot.choose_side(Some(seat))?;
                        self.review.choose_player(seat);
                        self.status = format!(
                            "You play P{} in this replay. Reset your side in the result menu.",
                            seat + 1
                        );
                    }
                    AutoSide => {
                        slot.choose_side(None)?;
                        self.review.choose_player(slot.review.side);
                        self.status = match slot.local_side() {
                            Some(i) => format!("Detected you on P{}.", i + 1),
                            None => "Side unknown. Pick your character above the timeline.".into(),
                        };
                    }
                    SetResult(value) => {
                        slot.update(|r| {
                            r.hide_result = value == 4;
                            r.result = if r.hide_result { 0 } else { value };
                        })?;
                        self.status = "Result updated for your side.".into();
                    }
                    Jump(frame) => {
                        self.tab = Section::FrameLog;
                        self.frame = frame.min(max);
                    }
                    Step(d) => self.frame = self.frame.saturating_add_signed(d).min(max),
                    Add => {
                        if slot.frames == 0 || self.runs.iter().all(Vec::is_empty) {
                            return Err("No recorded frames available for notes.".into());
                        }
                        let mut buf = [0u16; 601];
                        let len = unsafe { GetWindowTextW(self.editor, buf.as_mut_ptr(), 601) };
                        let text = String::from_utf16_lossy(&buf[..len as usize])
                            .trim()
                            .to_owned();
                        if text.is_empty() {
                            return Err("Type a note first.".into());
                        }
                        let frame = self.note_frame.unwrap_or(self.frame);
                        slot.update(|r| r.notes.push((frame, text)))?;
                        self.note_frame = None;
                        unsafe {
                            SetWindowTextW(self.editor, w!(""));
                        }
                        self.notes_at = 0;
                        self.status = if self.preview {
                            "Preview note added in memory."
                        } else {
                            "Note saved locally."
                        }
                        .into();
                    }
                    Note(i) => {
                        if let Some((frame, _)) = slot.review.notes.get(i) {
                            self.tab = Section::FrameLog;
                            self.frame = (*frame).min(max);
                        }
                    }
                    _ => {}
                }
            }
        }
        if matches!(action, Jump(_) | LogJump(_) | Note(_) | Step(_))
            || self.tab == Section::FrameLog && matches!(action, Scroll(_))
        {
            self.positioned = true;
        }
        if matches!(action, SetResult(_) | Side(_) | AutoSide) && self.tab == Section::Replays {
            self.refilter();
        }
        if view::parent(self.tab) != Section::FrameLog {
            self.close_player();
        } else if self.tab != Section::FrameLog {
            if !matches!(action, ReturnTo(_)) {
                self.review.remember_origin(previous);
            }
            if self.player.playing() {
                self.player.toggle();
            }
            self.resume_on_resize = false;
        } else {
            if matches!(action, Jump(_) | Note(_) | LogJump(_) | Scroll(_)) && self.player.visible()
            {
                self.seek_player();
            }
            if matches!(
                action,
                Tab(_) | ReturnTo(_) | Jump(_) | LogJump(_) | Log | Latest
            ) && !self.player.visible()
                && self.recording_csv.is_some()
            {
                self.auto_video();
            }
            if let Some(log) = &self.log {
                self.review.follow(log, self.sample);
            }
            self.positioned = true;
            self.sync_cursor();
        }
        Ok(())
    }
}
