mod access;
mod actions;
mod automatic;
pub(super) fn closing() -> bool {
    APP.with(|cell| {
        cell.try_borrow_mut().ok().is_some_and(|mut state| {
            if let Some(a) = state.as_mut()
                && a.clip.busy()
            {
                a.finish_clip = true;
                a.status = "Finishing export before closing.".into();
                return true;
            }
            false
        })
    }) || automatic::closing()
}
mod batch;
mod brief;
mod clip;
mod clipboard;
mod coach;
mod draw;
mod events;
pub use events::event;
pub(super) fn save_note(hwnd: HWND) {
    APP.with_borrow_mut(|state| {
        if let Some(a) = state.as_mut() {
            if let Err(e) = a.click(hwnd, Action::Add) {
                a.status = e;
            }
            unsafe {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
        }
    })
}
mod feedback;
mod files;
mod filters;
mod inspector;
mod landmarks;
mod menu;
mod observations;
pub(super) mod pacing;
mod patterns;
mod playback;
mod player;
mod portraits;
mod practice;
mod reference;
mod review;
mod search;
mod settings;
mod settings_view;
mod setup;
pub(crate) fn ready() -> bool {
    setup::startup()
}
mod storage;
mod sync;
mod timeline;
mod tokens;
mod units;
mod watch;
use timeline::Preferences;
mod usage;
mod view;

use super::{library, log, model::*};
use draw::*;
pub(super) const MIN_CLIENT: (i32, i32) = (940, 620);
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
    Clip(clip::Change),
    ClipAt(u32),
    SliceNotes,
    Practice(practice::Change),
    Review(review::Change),
    Search(search::Mode),
    SearchItem(usize),
    Setup(setup::Change),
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
    PreviewAudio,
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
    ExportFolder,
    Profile(settings::ProfileAction, usize),
    CopyFeedback(bool),
    LoadMatchup,
    Link(settings::Link),
    RefreshIcons,
    Tab(Section),
    ReturnTo(Section),
    SortReference(usize),
    UsageSource(usage::Source),
    LogJump(u32),
    Select(usize),
    Side(usize),
    AutoSide,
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
    clip: clip::Export,
    finish_clip: bool,
    practice: practice::Practice,
    review: review::Session,
    search: search::Search,
    focus: Option<(Box2, Action)>,
    commands: Vec<(String, Action, bool)>,
    landmarks: landmarks::Cache,
    watcher: watch::Watcher,
    player: player::Player,
    video_surface: Option<Surface>,
    resume_on_resize: bool,
    video_times: Vec<f64>,
    storage: storage::Storage,
    filters: filters::Filters,
    facts: filters::Facts,
    settings_page: u8,
    setup: setup::Setup,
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
    on_start: Option<PathBuf>,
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
    drafts: std::collections::HashMap<String, (u32, Vec<u16>)>,
    note_frame: Option<u32>,
    font: HFONT,
    font_dpi: i32,
    brush: HBRUSH,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}

pub fn init(hwnd: HWND, preview: bool) -> std::io::Result<()> {
    let (editor, brush) = unsafe {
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
        SendMessageW(edit, 0xc5, 600, 0);
        (edit, CreateSolidBrush(color(BG)))
    };
    let mut a = App {
        clip: Default::default(),
        finish_clip: false,
        practice: Default::default(),
        review: Default::default(),
        search: Default::default(),
        focus: None,
        commands: vec![],
        landmarks: Default::default(),
        watcher: Default::default(),
        player: Default::default(),
        video_surface: None,
        resume_on_resize: false,
        video_times: Vec::new(),
        storage: storage::Storage::load(),
        filters: Default::default(),
        facts: Default::default(),
        settings_page: 0,
        setup: Default::default(),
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
        on_start: None,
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
        note_frame: None,
        font: null_mut(),
        font_dpi: 0,
        brush,
    };
    a.resize_editor(dpi(hwnd));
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
        let guide = setup::Setup::first_launch();
        a.setup.init();
        a.practice = practice::Practice::load();
        a.auto = automatic::Automatic::load(&a.storage);
        a.root = local().ok().map(|p| p.join("GGST/Saved/SaveGames"));
        a.refresh(hwnd);
        if guide {
            a.tab = Section::Settings;
            a.settings_page = 4;
            a.probe();
        }
    }
    if let Some(path) = std::env::args_os().skip_while(|v| v != "--log").nth(1) {
        a.on_start = Some(path.into());
        if a.scan.is_none() {
            a.open_startup_log();
        }
    }
    if preview || a.root.is_none() {
        unsafe {
            SetTimer(hwnd, 6, 750, None);
        }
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
                self.drafts.insert(
                    slot.id.clone(),
                    (self.note_frame.unwrap_or(self.frame), buf),
                );
            } else {
                self.drafts.remove(&slot.id);
            }
        }
    }

    fn resize_editor(&mut self, scale: i32) {
        if self.font_dpi == scale {
            return;
        }
        let font = ui_font(16, scale, false);
        if font.is_null() {
            return;
        }
        unsafe {
            SendMessageW(self.editor, WM_SETFONT, font as usize, 1);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
        self.font = font;
        self.font_dpi = scale;
    }

    fn select(&mut self, i: usize) {
        let Some(slot) = self.slots.get_mut(i) else {
            return;
        };
        self.review.reset(slot.review.side);
        self.search.question.clear();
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
        let draft = self.drafts.remove(&slot.id);
        self.note_frame = draft.as_ref().map(|(f, _)| *f);
        let draft = draft.map_or_else(|| vec![0], |(_, text)| text);
        unsafe {
            SetWindowTextW(self.editor, draft.as_ptr());
        }
        self.link_observation();
        if let Some(f) = self.note_frame {
            self.frame = f.min(self.last_frame());
            self.positioned = true;
            if let Some(log) = self.linked_log()
                && let Some(i) = log.clock_sample(&self.slots[i].id, self.frame, self.sample)
            {
                self.sample = i;
            }
        }
        self.reveal();
    }
}
