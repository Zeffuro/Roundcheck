use super::super::{Action, Canvas, DIM, LILAC, LINE, PANEL, TEXT, menu};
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
    c.panel([30, 122, w, 112], PANEL, LINE);
    c.label(48, 137, 142, "Auto record", -16, TEXT);
    for (i, (m, text)) in [
        (Mode::Off, "Off"),
        (Mode::Live, "Live matches"),
        (Mode::After, "After playing"),
    ]
    .into_iter()
    .enumerate()
    {
        c.segment(
            [196 + i as i32 * 146, 132, 138, 32],
            text,
            Action::Auto(Change::Mode(m)),
            m == mode,
        );
    }
    if auto.paused && mode != Mode::Off {
        c.label(width - 190, 137, 142, "Paused", -16, LILAC);
    }
    let (line, hint) = match mode {
        Mode::Off => (
            "Live mode records the game window. After playing replays new saves offscreen with frame logs.",
            "Keep the app open while you play. Pending jobs stay in the queue when you quit.",
        ),
        Mode::Live => (
            "Experimental. The HUD detector can miss or split matches and include five seconds of menus.",
            "Clip links are estimates. Check each link before sharing. No frame logs or subtitles.",
        ),
        Mode::After => (
            "Direct DLL opens Strive 12 seconds after you quit. Each replay takes about its match length plus startup.",
            "Stop pauses the queue. Resume after restart with saved settings. Enable copies to survive reused slots.",
        ),
    };
    c.label(48, 172, w - 36, line, 15, TEXT);
    c.label(48, 198, w - 36, hint, 14, DIM);

    c.panel([30, 244, w, 111], PANEL, LINE);
    if let Some(job) = auto.queue.jobs.front() {
        let paused = auto.paused || mode != Mode::After;
        let heading = if paused { "Paused" } else { job.phase.label() };
        c.label(
            48,
            259,
            w - 427,
            &format!(
                "{heading}    {}    {} left",
                job.name(),
                auto.queue.jobs.len()
            ),
            -16,
            if paused { LILAC } else { TEXT },
        );
        if paused && !a.playback.running() && !auto.locked() {
            c.button(
                [width - 419, 254, 128, 32],
                "Resume queue",
                Action::Auto(Change::Mode(Mode::After)),
                true,
            );
            c.button(
                [width - 283, 254, 108, 32],
                "Skip first",
                Action::Auto(Change::Skip),
                false,
            );
        } else if mode == Mode::After && !paused {
            c.button([width - 283, 254, 108, 32], "Pause", Action::Stop, false);
        }
        c.button(
            [width - 167, 254, 118, 32],
            "View files",
            Action::Auto(Change::Inspect),
            false,
        );
        let o = job.options;
        let need = super::space::required(o, job.frames);
        let peak = super::space::peak(
            auto.queue
                .jobs
                .iter()
                .filter(|j| j.root == job.root)
                .map(|j| (j.options, j.frames)),
        );
        let state = if paused {
            job.error.as_deref().unwrap_or(&auto.status)
        } else {
            &auto.status
        };
        c.label(
            48,
            293,
            w - 36,
            state,
            15,
            if paused { LILAC } else { TEXT },
        );
        c.label(
            48,
            320,
            w - 36,
            &format!(
                "{}p    {} fps    {}    {} MB next    ~{:.2} GB peak on drive    {}    Retries {}    Skip keeps files.",
                o.height as u32,
                o.fps as u32,
                sound(o.game_audio),
                need.div_ceil(1_000_000),
                peak as f64/1e9,
                free(&job.root),
                job.retries
            ),
            14,
            DIM,
        );
    } else {
        let status = if !auto.status.is_empty() {
            auto.status.as_str()
        } else if mode == Mode::Off {
            "Automatic recording is off."
        } else {
            "Waiting for Strive."
        };
        c.label(
            48,
            257,
            w - 36,
            status,
            -16,
            if auto.paused { LILAC } else { TEXT },
        );
        let o = a.options;
        c.label(
            48,
            287,
            w - 36,
            &format!(
                "{}p    {} fps    {}    {} per minute",
                o.height as u32,
                o.fps as u32,
                sound(o.game_audio),
                o.size(3600).trim()
            ),
            15,
            TEXT,
        );
        let mb = super::space::minute(o, mode == Mode::Live).div_ceil(1_000_000);
        let forecast = format!(
            "Allow about {mb} MB for one minute including temporary files. Longer matches need more space."
        );
        c.label(48, 316, w - 36, &forecast, 14, DIM);
    }

    c.panel([30, 365, w, 201], PANEL, LINE);
    let root = a.storage.output(super::settings::Mode::Record, None).ok();
    let (n, bytes, count) = auto
        .stores
        .iter()
        .find(|s| Some(&s.root) == root.as_ref())
        .map_or((0, 0, 0), |s| s.stats());
    let space = root
        .as_deref()
        .map(free)
        .unwrap_or_else(|| "Folder unavailable".into());
    c.label(
        48,
        381,
        w - 195,
        &format!(
            "{n} automatic videos    {:.2} GB    {count} replay copies    {space}",
            bytes as f64 / 1e9
        ),
        -16,
        TEXT,
    );
    c.button(
        [width - 189, 375, 140, 32],
        "Open folder",
        Action::Auto(Change::Folder),
        false,
    );
    c.label(48, 410, w - 36, &a.storage.label(), 14, DIM);
    c.button(
        [48, 443, 165, 32],
        if auto.advanced {
            "Hide retention"
        } else {
            "Advanced retention"
        },
        Action::Auto(Change::Advanced),
        false,
    );
    let limits = [Limit::Videos, Limit::Size, Limit::Copies];
    let (rule, hint) = if auto.advanced {
        for (i, limit) in limits.into_iter().enumerate() {
            c.dropdown(
                [229 + 177 * i as i32, 443, 165, 32],
                &limit.title(auto.value(limit)),
                Action::Menu(menu::Kind::Limit(limit)),
            );
        }
        (
            "Limits remove the oldest unprotected automatic files first. Replay copies preserve new saves.",
            "Busy, protected or newest files can exceed limits. Strive saves, manual videos and frame logs stay.",
        )
    } else {
        let summary = limits
            .map(|limit| limit.title(auto.value(limit)))
            .join("    ");
        c.label(229, 448, w - 219, &summary, 15, TEXT);
        (
            "Automatic limits apply after saving. Protect a match to keep its files outside these limits.",
            "Changing folders leaves earlier files in place. Pending jobs keep their original folder.",
        )
    };
    c.label(48, 486, w - 36, rule, 14, TEXT);
    c.label(48, 515, w - 36, hint, 14, DIM);
}

fn sound(enabled: bool) -> &'static str {
    if enabled {
        "Game audio requested"
    } else {
        "Silent"
    }
}

fn free(root: &std::path::Path) -> String {
    super::space::available(root).map_or_else(
        |_| "Space unknown".into(),
        |n| format!("{:.2} GB free", n as f64 / 1e9),
    )
}
