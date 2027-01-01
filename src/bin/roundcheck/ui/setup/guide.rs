use super::*;
use settings::{Encoder, Fps, Height, Quality};
use std::path::Path;

fn should_open(dir: &Path, args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    !args.into_iter().any(|arg| {
        arg == "--tray" || arg == "--log" || arg == "--after-update" || arg == "--preview"
    }) && [
        "guide.done",
        "playback.json",
        "recordings.json",
        "automatic.json",
        "notation.txt",
        "reviews",
    ]
    .iter()
    .all(|s| !dir.join(s).exists())
}

impl Setup {
    pub(in crate::ui) fn first_launch() -> bool {
        local().is_ok_and(|p| should_open(&p.join("Roundcheck"), std::env::args_os().skip(1)))
    }
}

impl App {
    pub(super) fn finish_guide(&mut self) -> Outcome<()> {
        self.tab = Section::Replays;
        self.settings_page = 0;
        self.reveal();
        if !self.preview {
            let path = flag("guide.done")?;
            std::fs::create_dir_all(path.parent().unwrap())
                .and_then(|_| std::fs::write(path, b"1"))
                .map_err(|e| format!("Could not remember Quick start. {e}"))?;
        }
        Ok(())
    }
}

pub(in crate::ui) fn paint(a: &App, c: &mut Canvas, w: i32) {
    let checks = &a.setup.diagnostics;
    c.label(30, 130, w - 60, "Review your first match", -25, TEXT);
    c.label(
        30,
        166,
        w - 60,
        "Start with a save. Strive is only needed to collect new frame data or record video.",
        16,
        DIM,
    );
    let saves = if a.scan.is_some() {
        "Looking for replays…".into()
    } else if a.slots.is_empty() {
        "Choose a REP save to link its folder, or play a match.".into()
    } else {
        format!(
            "{} saves found. New matches appear automatically.",
            a.slots.len()
        )
    };
    let (game, build) = checks.result("Steam build");
    let (files, direct) = checks.result("Offline playback");
    let (tools, ff) = checks.result("Video tools");
    let (disk, space) = checks.result("Recording drive");
    let video = if !ff {
        tools
    } else if !space {
        disk
    } else {
        "Video tools ready. Audio and automatic recording are optional."
    };
    let rows = [
        (
            "1    Library",
            saves.as_str(),
            !a.slots.is_empty(),
            "Link folder",
            Action::Folder,
        ),
        (
            "2    Frame data",
            if !build {
                game
            } else if !direct {
                files
            } else {
                "Ready. Close Strive before starting an offline replay."
            },
            build && direct,
            "Setup checks",
            Action::SettingsPage(3),
        ),
        (
            "3    Video",
            video,
            ff && space,
            "Recording settings",
            Action::SettingsPage(1),
        ),
    ];
    for (i, (title, detail, ready, button, action)) in rows.into_iter().enumerate() {
        let y = 211 + i as i32 * 70;
        c.fill([30, y, w - 60, 1], LINE);
        c.label(32, y + 21, 184, title, -17, TEXT);
        c.label(
            220,
            y + 22,
            w - 446,
            detail,
            15,
            if ready { LIME } else { DIM },
        );
        c.button([w - 208, y + 17, 178, 36], button, action, false);
    }
    let o = a.options;
    let preset = o.height == Height::P1080
        && o.fps == Fps::F60
        && o.quality == Quality::High
        && o.encoder == Encoder::Auto;
    c.fill([30, 421, w - 60, 1], LINE);
    c.label(32, 441, 184, "For frame review", -16, TEXT);
    c.label(
        220,
        441,
        w - 446,
        "1080p    60 fps    High quality    Auto encoder",
        15,
        TEXT,
    );
    if preset {
        c.label(w - 188, 441, 158, "Already selected", 15, LIME);
    } else if a.playback.running() || a.auto.locked() {
        c.label(w - 208, 441, 178, "Recording settings locked", 14, DIM);
    } else {
        c.button(
            [w - 208, 433, 178, 36],
            "Use these settings",
            Action::Setup(Change::Recommended),
            false,
        );
    }
    c.label(
        30,
        513,
        w - 266,
        "In Library, select a match and press Enter. Press F1 for shortcuts.",
        16,
        DIM,
    );
    c.button(
        [w - 208, 504, 178, 42],
        "Open Library",
        Action::Setup(Change::Finish),
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn welcome_is_only_for_an_interactive_new_profile() {
        let dir = std::env::temp_dir().join(format!("roundcheck-guide-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let show = |args: &[&str]| should_open(&dir, args.iter().map(Into::into));
        assert!(show(&[]));
        assert!(!show(&["--after-update", "1234"]));
        for arg in ["--tray", "--log", "--after-update", "--preview"] {
            assert!(!show(&[arg]));
        }
        for name in ["playback.json", "guide.done"] {
            std::fs::write(dir.join(name), b"1").unwrap();
            assert!(!show(&[]));
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
