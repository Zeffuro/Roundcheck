mod automatic;
pub(super) fn closing() -> bool {
    automatic::closing()
}
mod batch;
mod brief;
mod clipboard;
mod coach;
mod draw;
mod events;
pub use events::event;
mod feedback;
mod files;
mod filters;
mod inspector;
mod landmarks;
mod menu;
mod observations;
mod patterns;
mod playback;
mod player;
mod portraits;
mod reference;
mod settings;
mod settings_view;
mod storage;
mod sync;
mod timeline;
mod units;
mod watch;
use timeline::Preferences;
mod usage;
mod view;

use super::{library, log, model::*};
use draw::*;
use std::{
    cell::RefCell,
    path::PathBuf,
    ptr::null_mut,
    sync::mpsc::{self, Receiver},
};
use view::Section;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    w,
};

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Pattern(patterns::Change),
    Menu(menu::Kind),
    Speed,
    ClearChecks,
    Range(usize),
    SetNotation(timeline::Notation),
    SetResult(usize),
    FullData,
    Evidence,
    Slices,
    Filter(filters::Key),
    Storage(bool),
    Video,
    TogglePlay,
    ToggleMask,
    SettingsPage(u8),
    Auto(automatic::Change),
    Check(usize),
    CheckAll,
    CheckVersion,
    Mode(settings::Mode),
    ToggleDirect,
    Encoder(settings::Encoder),
    Height(settings::Height),
    Quality(settings::Quality),
    Fps(settings::Fps),
    ToggleAudio,
    Overlay(settings::Overlay),
    RecordingFolder,
    Profile(settings::ProfileAction, usize),
    CopyFeedback(bool),
    LoadMatchup,
    Link(settings::Link),
    RefreshIcons,
    Tab(Section),
    PageUsage(usize, i32),
    UsageSource(usage::Source),
    LogJump(u32),
    Select(usize),
    Side(usize),
    Open,
    Folder,
    Refresh,
    Launch,
    Stop,
    Seek,
    Jump(u32),
    Icons,
    NotationMenu,
    Moves(usize, bool),
    Step(i32),
    Add,
    Note(usize),
    History,
    Log,
    Latest,
    CloseLog,
    Export,
    Scroll(i32),
    Preview,
}
type Scan = Receiver<Outcome<(Vec<Slot>, usize, (observations::Index, filters::Facts))>>;
struct App {
    landmarks: landmarks::Cache,
    watcher: watch::Watcher,
    player: player::Player,
    video_times: Vec<f64>,
    storage: storage::Storage,
    filters: filters::Filters,
    facts: filters::Facts,
    settings_page: u8,
    patterns: patterns::Panel,
    auto: automatic::Automatic,
    batch: batch::Batch,
    observations: observations::Index,
    preview: bool,
    root: Option<PathBuf>,
    scan: Option<Scan>,
    slots: Vec<Slot>,
    selected: usize,
    first: usize,
    visible: usize,
    tab: Section,
    frame: u32,
    positioned: bool,
    runs: [Runs; 2],
    input_error: Option<String>,
    notes_at: usize,
    history: Vec<[String; 4]>,
    history_at: usize,
    log: Option<log::Log>,
    log_path: Option<PathBuf>,
    recording_csv: Option<PathBuf>,
    options: settings::Options,
    meter: usage::Meter,
    sample: usize,
    status: String,
    hits: Vec<(Box2, Action)>,
    hover: (i32, i32),
    show_tip: bool,
    drag: Option<Box2>,
    pressed: Option<Action>,
    notation: timeline::Notation,
    portraits: portraits::Portraits,
    reference: reference::Reference,
    playback: playback::Playback,
    editor: HWND,
    drafts: std::collections::HashMap<String, Vec<u16>>,
    font: HFONT,
    brush: HBRUSH,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}

pub fn init(hwnd: HWND, preview: bool) -> std::io::Result<()> {
    let (editor, font, brush) = unsafe {
        let edit = CreateWindowExW(
            0,
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            hwnd,
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        if edit.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let font = CreateFontW(
            -px(16, dpi(hwnd)),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            w!("Segoe UI"),
        );
        SendMessageW(edit, WM_SETFONT, font as usize, 0);
        SendMessageW(edit, 0xc5, 600, 0);
        (edit, font, CreateSolidBrush(color(BG)))
    };
    let mut a = App {
        landmarks: Default::default(),
        watcher: Default::default(),
        player: Default::default(),
        video_times: Vec::new(),
        storage: storage::Storage::load(),
        filters: Default::default(),
        facts: Default::default(),
        settings_page: 0,
        patterns: Default::default(),
        auto: Default::default(),
        batch: Default::default(),
        options: settings::load(),
        recording_csv: None,
        log_path: None,
        observations: Default::default(),
        preview,
        root: None,
        scan: None,
        slots: vec![],
        selected: 0,
        first: 0,
        visible: 1,
        tab: Section::Replays,
        frame: 0,
        positioned: false,
        runs: Default::default(),
        input_error: None,
        notes_at: 0,
        history: vec![],
        history_at: 0,
        log: None,
        meter: Default::default(),
        sample: 0,
        status: String::new(),
        hits: vec![],
        hover: (-1, -1),
        show_tip: false,
        drag: None,
        pressed: None,
        notation: timeline::Notation::load(),
        portraits: portraits::Portraits::new(hwnd),
        reference: Default::default(),
        playback: Default::default(),
        editor,
        drafts: Default::default(),
        font,
        brush,
    };
    if preview {
        match super::model::preview() {
            Ok(slots) => {
                a.slots = slots;
                a.select(0);
                a.status = "Synthetic matches    Changes stay in memory".into();
            }
            Err(e) => a.status = e,
        }
    } else {
        a.auto = automatic::Automatic::load(&a.storage);
        a.root = local().ok().map(|p| p.join("GGST/Saved/SaveGames"));
        a.refresh(hwnd);
    }
    if let Some(path) = std::env::args_os().skip_while(|v| v != "--log").nth(1)
        && let Err(e) = a.open_log(path.into())
    {
        a.status = e;
    }
    APP.with_borrow_mut(|state| *state = Some(a));
    Ok(())
}

impl App {
    fn keep_draft(&mut self) {
        if let Some(slot) = self.slots.get(self.selected) {
            let mut buf = vec![0; 601];
            let len = unsafe { GetWindowTextW(self.editor, buf.as_mut_ptr(), 601) };
            if len > 0 {
                buf.truncate(len as usize + 1);
                self.drafts.insert(slot.id.clone(), buf);
            } else {
                self.drafts.remove(&slot.id);
            }
        }
    }

    fn select(&mut self, i: usize) {
        let Some(slot) = self.slots.get_mut(i) else {
            return;
        };
        self.selected = i;
        self.frame = 0;
        self.positioned = false;
        self.notes_at = 0;

        self.reference.prime(&slot.chars);
        self.input_error = None;
        self.runs = slot.inputs().unwrap_or_else(|e| {
            self.input_error = Some(e.clone());
            self.status = e;
            Default::default()
        });
        let draft = self.drafts.remove(&slot.id).unwrap_or_else(|| vec![0]);
        unsafe {
            SetWindowTextW(self.editor, draft.as_ptr());
        }
        self.link_observation();
        self.reveal();
    }

    fn click(&mut self, hwnd: HWND, action: Action) -> Outcome<()> {
        use Action::*;
        if self.scan.is_some() && action != Stop {
            return Ok(());
        }
        if self.auto.locked()
            && matches!(
                action,
                Storage(_)
                    | Folder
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
        if action == Add && self.tab == Section::FrameLog {
            self.frame = self
                .cursor_frame()
                .ok_or("No matching replay frame for a note.")?;
        }
        match action {
            Pattern(change) => return self.change_pattern(hwnd, change),
            Menu(_) | NotationMenu => unreachable!(),
            Speed => self.player.toggle_speed(),
            SetNotation(n) => self.notation.set(n, self.preview)?,
            FullData => self.export_coach()?,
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
            Slices => self.export_slices()?,
            Filter(key) => self.change_filter(key),
            SettingsPage(page) => self.settings_page = page,
            Auto(change) => self.set_auto(hwnd, change)?,
            Storage(reset) => self.choose_storage(hwnd, reset)?,
            Video => self.video(hwnd)?,
            TogglePlay => self.player.toggle(),
            Check(_) | Range(_) | ClearChecks | CheckAll | CheckVersion => {
                self.mark_matches(action)
            }
            Mode(_) | ToggleDirect | Encoder(_) | Height(_) | Fps(_) | ToggleAudio | ToggleMask
            | Quality(_) | Overlay(_) => self.configure(action)?,
            RecordingFolder => self.open_recording_folder(hwnd)?,
            Profile(action, seat) => self.profile(hwnd, action, seat)?,
            CopyFeedback(notes) => self.copy_feedback(hwnd, notes)?,
            LoadMatchup => {
                self.reference.matchup(hwnd)?;
                self.status =
                    "Looking up move lists on Dustloop. Only character names are sent.".into();
            }
            Link(site) => site.open(hwnd)?,
            RefreshIcons => self.portraits.refresh(hwnd, true, true),
            Tab(i) => {
                if i == Section::FrameLog
                    && self.tab != i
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
                self.tab = i;
            }
            UsageSource(source) => self.choose_usage(source),
            LogJump(index) => self.jump_log(index)?,
            PageUsage(seat, delta) => self.reference.pages[seat].scroll(delta),
            Moves(id, force) => self.reference.load(hwnd, id, force)?,
            Select(i) => {
                self.keep_draft();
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
                    Section::Feedback | Section::Settings | Section::Patterns => return Ok(()),
                };
            }
            Icons => self.portraits.refresh(hwnd, true, false),

            _ => {
                let max = self.last_frame();
                let Some(slot) = self.slots.get_mut(self.selected) else {
                    return Ok(());
                };
                match action {
                    Side(seat) => slot.update(|r| {
                        r.select_side(seat);
                        r.manual_side = true;
                    })?,
                    SetResult(value) => {
                        slot.update(|r| {
                            r.hide_result = value == 4;
                            r.result = if r.hide_result { 0 } else { value };
                        })?;
                        self.status = "Result updated for your side.".into();
                    }
                    Jump(frame) => {
                        self.tab = Section::Replays;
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
                        slot.update(|r| r.notes.push((self.frame, text)))?;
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
        if matches!(action, SetResult(_) | Side(_)) && self.tab == Section::Replays {
            self.refilter();
        }
        if self.tab != Section::FrameLog {
            self.close_player();
        } else {
            if matches!(action, LogJump(_) | Scroll(_) | Tab(Section::FrameLog))
                && self.player.visible()
            {
                self.seek_player();
            }
            if matches!(action, Tab(_) | LogJump(_) | Log | Latest)
                && !self.player.visible()
                && self.recording_csv.is_some()
            {
                self.auto_video(hwnd);
            }
            self.positioned = true;
            self.sync_cursor();
        }
        Ok(())
    }
}
