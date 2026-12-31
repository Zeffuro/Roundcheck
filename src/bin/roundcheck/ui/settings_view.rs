use super::*;
use settings::{ENCODERS, FORMAT, Link, Mode, PREFIX, ProfileAction, Quality, profile_url};

pub(super) fn paint(a: &App, c: &mut Canvas) {
    let width = c.w.min(1160);
    let w = width - 60;
    let o = a.options;
    c.label(30, 75, 165, "Settings", -27, TEXT);
    for (x, label, page) in [
        (196, "General", 0),
        (320, "Recording", 1),
        (444, "Automatic", 2),
    ] {
        c.segment(
            [x, 76, 116, 34],
            label,
            Action::SettingsPage(page),
            a.settings_page == page,
        );
    }
    c.label(
        width - 191,
        81,
        161,
        concat!("Roundcheck   ", env!("CARGO_PKG_VERSION")),
        -14,
        DIM,
    );
    if a.settings_page == 2 {
        return automatic::paint(a, c, width);
    }
    c.panel([30, 122, w, 79], PANEL, LINE);
    c.label(48, 133, 145, "Playback", -16, TEXT);
    for (mode, label, offset, width) in [
        (Mode::Normal, "Analyze", 0, 108),
        (Mode::Record, "Record video", 118, 140),
        (Mode::Fast, "Reuse log", 268, 116),
    ] {
        c.segment(
            [196 + offset, 130, width, 32],
            label,
            Action::Mode(mode),
            o.mode == mode,
        );
    }
    c.segment(
        [width - 220, 130, 172, 32],
        if o.direct {
            "Direct DLL   On"
        } else {
            "Direct DLL   Off"
        },
        Action::ToggleDirect,
        o.direct,
    );
    if a.playback.running() {
        c.label(
            48,
            168,
            w - 36,
            "Playback settings are locked while the player is running.",
            14,
            LILAC,
        );
    } else {
        let hint = match o.mode {
            Mode::Normal => "Collect fresh frame data at normal speed.",
            Mode::Record => "Save an MP4 and log. Run Install FFmpeg.cmd if needed.",
            Mode::Fast => "Recheck saved logs. Play at 1x if needed.",
        };
        c.label(
            48,
            168,
            w - 36,
            &format!(
                "{hint}    {}",
                if o.direct {
                    "Offscreen playback closes Strive after the match."
                } else {
                    "Choose Direct DLL for a queue."
                }
            ),
            14,
            DIM,
        );
    }
    if a.settings_page == 1 {
        recording(a, c, width);
        return;
    }
    c.panel([30, 217, w, 128], PANEL, LINE);
    c.label(48, 231, 142, "Character art", -16, TEXT);
    c.segment(
        [196, 226, 125, 34],
        a.portraits.label(),
        Action::Icons,
        false,
    );
    c.button([331, 226, 110, 34], "Refresh", Action::RefreshIcons, false);
    c.label(width - 325, 231, 146, "Input notation", -16, TEXT);
    c.dropdown(
        [width - 175, 226, 127, 34],
        a.notation.label(),
        Action::NotationMenu,
    );
    c.fill([48, 272, w - 36, 1], LINE);
    c.label(48, 293, 145, "Recordings", -16, TEXT);
    c.label(196, 294, width - 246, &a.storage.label(), 14, DIM);

    c.label(30, 363, 150, "Player links", -20, TEXT);
    c.label(
        196,
        367,
        width - 425,
        "Profiles stay on this replay and are excluded from feedback.",
        14,
        DIM,
    );
    c.button(
        [width - 211, 361, 181, 34],
        "Find on Puddle Farm",
        Action::Link(Link::Puddle),
        false,
    );
    if let Some(slot) = a.slots.get(a.selected) {
        for seat in 0..2 {
            let y = 402 + seat as i32 * 40;
            let name = format!(
                "P{}    {}    {}",
                seat + 1,
                slot.chars[seat],
                slot.name.trim_end_matches(".sav")
            );
            c.label(
                40,
                y + 5,
                297,
                &name,
                -15,
                if seat == 0 { LIME } else { LILAC },
            );
            if let Some(url) = slot.review.profiles[seat]
                .as_deref()
                .and_then(|u| profile_url(u).ok())
            {
                c.label(343, y + 6, width - 725, &url[PREFIX.len()..], 14, DIM);
                c.button(
                    [width - 379, y, 108, 34],
                    "Open profile",
                    Action::Profile(ProfileAction::Open, seat),
                    false,
                );
                c.button(
                    [width - 262, y, 80, 34],
                    "Clear",
                    Action::Profile(ProfileAction::Clear, seat),
                    false,
                );
            } else {
                c.label(343, y + 6, width - 575, "No profile linked", 14, DIM);
            }
            c.button(
                [width - 173, y, 143, 34],
                "Paste profile URL",
                Action::Profile(ProfileAction::Paste, seat),
                false,
            );
        }
    } else {
        c.label(30, 408, w, "Choose a replay to link profiles.", 16, DIM);
    }
    c.label(30, 482, 205, "Sources and tools", -20, TEXT);
    c.label(
        245,
        486,
        w - 215,
        "Roster checked daily. Dustloop cached for 7 days. Artwork refreshes after 30 days.",
        14,
        DIM,
    );
    let links = [
        ("Dustloop", Link::Dustloop),
        ("Spaghetti Lab", Link::Spaghetti),
        ("StriveLabs", Link::StriveLabs),
        ("Official roster", Link::Roster),
        ("GGSTheater", Link::Theater),
    ];
    let gap = (w + 10) / 5;
    for (i, (name, link)) in links.into_iter().enumerate() {
        c.button(
            [30 + i as i32 * gap, 516, gap - 10, 34],
            name,
            Action::Link(link),
            false,
        );
    }
    c.label(
        30,
        554,
        w,
        "Replays and feedback stay on this PC. Source links open in your browser.",
        15,
        DIM,
    );
}

fn recording(a: &App, c: &mut Canvas, width: i32) {
    let w = width - 60;
    let o = a.options;
    c.panel([30, 214, w, 204], PANEL, LINE);
    c.label(48, 225, 140, "Encoder", -16, TEXT);
    let title = ENCODERS
        .iter()
        .find(|row| row.0 == o.encoder)
        .map_or("Auto", |e| e.1);
    c.dropdown(
        [196, 221, 207, 32],
        title,
        Action::Menu(menu::Kind::Encoder),
    );
    c.label(
        420,
        226,
        width - 470,
        "Auto tries hardware first, then CPU H.264.",
        14,
        DIM,
    );
    c.label(48, 263, 140, "Subtitles", -16, TEXT);
    c.dropdown(
        [196, 259, 207, 32],
        &format!("{:?}", o.overlay),
        Action::Menu(menu::Kind::Subtitles),
    );
    c.label(
        420,
        264,
        width - 470,
        "Optional input and health tracks in the MP4.",
        14,
        DIM,
    );
    c.label(48, 301, 143, "Video format", -16, TEXT);
    for (rect, label, action) in FORMAT {
        c.segment(
            rect,
            label,
            action,
            action == Action::Height(o.height) || action == Action::Fps(o.fps),
        );
    }
    c.label(48, 341, 143, "Quality", -16, TEXT);
    for (i, quality) in Quality::ALL.into_iter().enumerate() {
        c.segment(
            [196 + i as i32 * 104, 338, 96, 30],
            &format!("{quality:?}"),
            Action::Quality(quality),
            o.quality == quality,
        );
    }
    c.label(
        524,
        342,
        width - 572,
        &format!("{} per minute", o.size(3600).trim()),
        -14,
        LIME,
    );
    c.label(48, 381, 146, "Game audio", -16, TEXT);
    c.segment(
        [196, 378, 80, 30],
        if o.game_audio { "On" } else { "Off" },
        Action::ToggleAudio,
        o.game_audio,
    );
    c.label(
        292,
        382,
        width - 595,
        if o.game_audio {
            "Check Strive in Volume Mixer. No microphone."
        } else {
            "Silent MP4. Turn on for Strive audio only."
        },
        14,
        DIM,
    );
    c.segment(
        [width - 277, 378, 229, 30],
        if o.mask_hud {
            "Hide player names   On"
        } else {
            "Hide player names   Off"
        },
        Action::ToggleMask,
        o.mask_hud,
    );
    c.panel([30, 430, w, 78], PANEL, LINE);
    c.label(48, 441, 184, "New recordings", -17, TEXT);
    c.label(
        245,
        443,
        w - 515,
        "Existing recordings stay in place.",
        14,
        DIM,
    );
    c.button(
        [width - 323, 438, 145, 33],
        "Choose folder",
        Action::Storage(false),
        false,
    );
    c.button(
        [width - 169, 438, 120, 33],
        "Use default",
        Action::Storage(true),
        false,
    );
    let path = a.storage.label();
    let limit = ((w - 55) / 8) as usize;
    let text = if path.chars().count() > limit {
        format!(
            "…{}",
            path.chars()
                .skip(path.chars().count() - limit)
                .collect::<String>()
        )
    } else {
        path
    };
    c.label(48, 476, w - 36, &text, 15, DIM);
    let info = if o.mask_hud {
        "The top 22% is covered, including health. Check for other names before sharing."
    } else {
        "Hiding names covers the top 22%, including health bars. Check for names elsewhere before sharing."
    };
    c.label(31, 518, w, info, 15, if o.mask_hud { LILAC } else { DIM });
    let status = if o.mode != Mode::Record {
        "Select Record video above to use these settings.".into()
    } else if a.batch.count() > 0 {
        a.queue_status()
    } else {
        match o.quality {
            Quality::Compact => "Compact saves space. Fast motion may lose detail.",
            Quality::High => {
                "High is recommended for frame review. Choose 60 fps to keep more frames."
            }
            Quality::Max => "Max doubles the High bitrate for more detail in fast motion.",
        }
        .into()
    };
    c.label(31, 548, w, &status, -15, LIME);
}
