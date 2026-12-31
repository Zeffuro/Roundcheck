use super::super::{Action, Canvas, DIM, LILAC, LIME, LINE, PANEL, TEXT, menu};
use super::{App, Change, Limit, Mode, Policy};

impl Limit {
    pub(in crate::ui) fn options(self) -> &'static [u16] {
        match self {
            Self::Size => &[0, 1, 2, 5, 10, 20, 50, 100, 250],
            Self::Videos => &[0, 5, 10, 20, 50, 100, 250, 500],
            Self::Copies => &[0, 10, 25, 50, 100, 250, 500],
        }
    }

    pub(in crate::ui) fn title(self, n: u16) -> String {
        match (self, n) {
            (Self::Copies, 0) => "No copies".into(),
            (Self::Videos, 0) => "No count limit".into(),
            (Self::Size, 0) => "No size limit".into(),
            (Self::Size, _) => format!("{n} GB"),
            (Self::Videos, _) => format!("{n} videos"),
            (Self::Copies, _) => format!("{n} copies"),
        }
    }
}

impl Policy {
    pub(super) fn set(&mut self, limit: Limit, n: u16) {
        match limit {
            Limit::Size => self.gb = n,
            Limit::Videos => self.videos = n,
            Limit::Copies => self.copies = n,
        }
    }
}

impl super::Automatic {
    pub(in crate::ui) fn value(&self, limit: Limit) -> u16 {
        match limit {
            Limit::Size => self.policy.gb,
            Limit::Videos => self.policy.videos,
            Limit::Copies => self.policy.copies,
        }
    }
}

pub(in crate::ui) fn paint(a: &App, c: &mut Canvas, width: i32) {
    let w = width - 60;
    let auto = &a.auto;
    let mode = auto.policy.mode;
    c.panel([30, 122, w, 143], PANEL, LINE);
    c.label(48, 137, 156, "Auto record", -16, TEXT);
    for (i, (m, text)) in [
        (Mode::Off, "Off"),
        (Mode::Live, "Live matches"),
        (Mode::After, "After playing"),
    ]
    .into_iter()
    .enumerate()
    {
        c.segment(
            [212 + i as i32 * 148, 132, 140, 32],
            text,
            Action::Auto(Change::Mode(m)),
            m == mode && !auto.paused,
        );
    }
    let (line, hint) = match mode {
        Mode::Off => (
            "Choose how to record new matches while Roundcheck is open.",
            "Live watches the game window. After playing uses the offline player and adds frame logs.",
        ),
        Mode::Live => (
            "Experimental. Detects the match HUD in Strive only. The short buffer can include menus.",
            "Matches by time and length or logged health. Review links in Export & files.",
        ),
        Mode::After => (
            "New saves queue while you play. After Strive closes, Direct DLL replays them offscreen.",
            "Keep Roundcheck open. Starts after a 12 second delay. Stop cancels the rest of the queue.",
        ),
    };
    c.label(48, 174, w - 36, line, 15, TEXT);
    c.label(48, 201, w - 36, hint, 15, DIM);
    let sound = if a.options.game_audio {
        "game audio on"
    } else {
        "silent"
    };
    c.label(
        48,
        228,
        w - 36,
        &format!(
            "Uses Recording settings    {}p    {} fps    {sound}    {}",
            a.options.height as u32,
            a.options.fps as u32,
            a.options.size(3600).trim().to_owned() + " per minute"
        ),
        14,
        DIM,
    );

    c.panel([30, 278, w, 168], PANEL, LINE);
    c.label(48, 294, 155, "Video limits", -16, TEXT);
    for (x, y, limit) in [
        (212, 288, Limit::Videos),
        (383, 288, Limit::Size),
        (212, 334, Limit::Copies),
    ] {
        c.dropdown(
            [x, y, 161, 32],
            &limit.title(auto.value(limit)),
            Action::Menu(menu::Kind::Limit(limit)),
        );
    }
    c.label(48, 340, 155, "Replay archive", -16, TEXT);
    c.label(
        388,
        341,
        w - 382,
        "Copies new saves while automatic recording is on.",
        14,
        DIM,
    );
    c.label(
        48, 377, w-36,
        "Limits remove the oldest automatic files in this folder first. The newest video and all logs stay.",
        14, DIM,
    );
    c.label(
        48,
        404,
        w - 36,
        "Strive saves and manual videos stay untouched. Protect a match in Export & files.",
        14,
        DIM,
    );

    c.panel([30, 459, w, 107], PANEL, LINE);
    let root = a.storage.output(super::settings::Mode::Record, None).ok();
    let (n, bytes, count) = auto
        .stores
        .iter()
        .find(|s| Some(&s.root) == root.as_ref())
        .map_or((0, 0, 0), |s| s.stats());
    c.label(
        48,
        475,
        w - 227,
        &format!(
            "{n} automatic videos    {:.2} GB    {count} replay copies",
            bytes as f64 / 1e9
        ),
        -16,
        TEXT,
    );
    c.button(
        [width - 203, 469, 154, 32],
        "Open folder",
        Action::Auto(Change::Folder),
        false,
    );
    c.label(48, 505, w - 36, &a.storage.label(), 14, DIM);
    let status = if !auto.status.is_empty() {
        &auto.status
    } else if mode == Mode::Off {
        "Automatic recording is off."
    } else {
        "Waiting for Strive."
    };
    c.label(
        48,
        532,
        w - 36,
        status,
        14,
        if auto.paused { LILAC } else { LIME },
    );
}
