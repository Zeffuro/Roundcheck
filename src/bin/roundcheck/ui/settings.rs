use super::*;
#[path = "../../companion/retail/video/quality.rs"]
mod quality;
pub(super) use quality::Quality;
use windows_sys::Win32::UI::Shell::ShellExecuteW;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Link {
    Dustloop,
    Spaghetti,
    StriveLabs,
    Puddle,
    Roster,
    Theater,
}
impl Link {
    pub fn open(self, hwnd: HWND) -> Outcome<()> {
        open_url(
            hwnd,
            match self {
                Self::Dustloop => "https://www.dustloop.com/w/GGST",
                Self::Spaghetti => "https://github.com/TimesUp94/spaghettilab",
                Self::StriveLabs => "https://github.com/ENVYFGC/StriveLabs",
                Self::Puddle => "https://puddle.farm/ggst/search",
                Self::Roster => "https://www.guiltygear.com/ggst/en/character/",
                Self::Theater => "https://github.com/ENVYFGC/GGSTheater",
            },
        )
    }
}

pub(super) fn open_url(hwnd: HWND, url: &str) -> Outcome<()> {
    let path: Vec<_> = url.encode_utf16().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err("Could not open your browser.".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProfileAction {
    Paste,
    Open,
    Clear,
}
pub(super) const PREFIX: &str = "https://puddle.farm/ggst/player/";
pub(super) fn profile_url(text: &str) -> Outcome<String> {
    let error = "Copy the player URL from Puddle Farm, including the character code.";
    let rest = text.trim().strip_prefix(PREFIX).ok_or(error)?;
    let (id, code) = rest
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .split_once('/')
        .ok_or(error)?;
    if !id.bytes().all(|b| b.is_ascii_digit())
        || !id.parse::<i64>().is_ok_and(|n| n > 0)
        || !(1..=8).contains(&code.len())
        || !code.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(error.into());
    }
    Ok(format!("{PREFIX}{id}/{code}"))
}

impl App {
    pub(super) fn profile(
        &mut self,
        hwnd: HWND,
        action: ProfileAction,
        seat: usize,
    ) -> Outcome<()> {
        let slot = self
            .slots
            .get_mut(self.selected)
            .ok_or("Select a replay first.")?;
        let url = match action {
            ProfileAction::Paste => Some(profile_url(&clipboard::read_link(hwnd)?)?),
            ProfileAction::Clear => None,
            ProfileAction::Open => {
                let text = slot.review.profiles[seat]
                    .as_deref()
                    .ok_or("No linked profile.")?;
                return open_url(hwnd, &profile_url(text)?);
            }
        };
        slot.update(|r| r.profiles[seat] = url)?;
        self.status = format!("Updated P{} profile for this replay only.", seat + 1);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Mode {
    #[default]
    Normal,
    Record,
    Fast,
}

impl Mode {
    pub fn progress(self) -> &'static str {
        match self {
            Self::Normal => "Normal 1x",
            Self::Record => "Record video 1x",
            Self::Fast => "Reuse log",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Overlay {
    Off,
    Inputs,
    Stats,
    #[default]
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Encoder {
    #[default]
    Auto,
    H264,
    NvidiaH264,
    AmdH264,
    IntelH264,
    CpuH264,
    Av1,
    NvidiaAv1,
    AmdAv1,
    IntelAv1,
}

type Choice<T> = (T, &'static str, Option<&'static str>);

pub(super) fn selected<T: Copy + PartialEq>(choices: &[Choice<T>], value: T) -> Choice<T> {
    *choices
        .iter()
        .find(|row| row.0 == value)
        .expect("recording choice")
}

pub(super) const SUBTITLES: [Choice<Overlay>; 4] = [
    (Overlay::Off, "Off", None),
    (Overlay::Inputs, "Inputs", Some("inputs")),
    (Overlay::Stats, "Stats", Some("stats")),
    (Overlay::Both, "Inputs and stats", Some("both")),
];

pub(super) const ENCODERS: [Choice<Encoder>; 10] = [
    (Encoder::Auto, "Auto", None),
    (Encoder::H264, "Auto H.264", Some("h264")),
    (Encoder::NvidiaH264, "NVIDIA H.264", Some("h264_nvenc")),
    (Encoder::AmdH264, "AMD H.264", Some("h264_amf")),
    (Encoder::IntelH264, "Intel H.264", Some("h264_qsv")),
    (Encoder::CpuH264, "CPU H.264", Some("libx264")),
    (Encoder::Av1, "Auto AV1", Some("av1")),
    (Encoder::NvidiaAv1, "NVIDIA AV1", Some("av1_nvenc")),
    (Encoder::AmdAv1, "AMD AV1", Some("av1_amf")),
    (Encoder::IntelAv1, "Intel AV1", Some("av1_qsv")),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Height {
    P480 = 480,
    #[default]
    P720 = 720,
    P1080 = 1080,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Fps {
    F30 = 30,
    #[default]
    F60 = 60,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Options {
    pub mode: Mode,
    pub overlay: Overlay,
    // Older settings are a two-element JSON array in this field order.
    #[serde(default)]
    pub encoder: Encoder,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub height: Height,
    #[serde(default)]
    pub fps: Fps,
    #[serde(default)]
    pub game_audio: bool,
    #[serde(default)]
    pub mask_hud: bool,
    #[serde(default)]
    pub quality: Quality,
}

impl Options {
    fn recommended_video(self) -> Self {
        Self {
            height: Height::P1080,
            fps: Fps::F60,
            quality: Quality::High,
            encoder: Encoder::Auto,
            ..self
        }
    }

    pub fn size(self, frames: u64) -> String {
        use Encoder::*;
        let rates = self
            .quality
            .rates(self.height as u32, self.fps as u32)
            .expect("supported recording format");
        let (min, max) = match self.encoder {
            Auto => (rates.av1, rates.h264),
            H264 => (rates.x264, rates.h264),
            NvidiaH264 | IntelH264 | AmdH264 => (rates.h264, rates.h264),
            CpuH264 => (rates.x264, rates.x264),
            _ => (rates.av1, rates.av1),
        };
        let mb = |kbps: u32| {
            let total = kbps + if self.game_audio { 128 } else { 0 };
            (u128::from(frames) * u128::from(total)).div_ceil(480_000)
        };
        if min == max {
            format!("    About {} MB", mb(min))
        } else {
            format!("    About {} to {} MB", mb(min), mb(max))
        }
    }
    pub fn flags(self) -> Vec<&'static str> {
        let mut args = Vec::new();
        match self.mode {
            Mode::Normal => {}
            Mode::Fast => args.push("--fast"),
            Mode::Record => {
                let height = match self.height {
                    Height::P480 => "480",
                    Height::P720 => "720",
                    Height::P1080 => "1080",
                };
                let fps = match self.fps {
                    Fps::F30 => "30",
                    Fps::F60 => "60",
                };
                args.extend(["--record", "--height", height, "--fps", fps]);
                args.extend(["--quality", self.quality.name()]);
                if self.mask_hud {
                    args.push("--mask-hud");
                }
                if self.game_audio {
                    args.push("--game-audio");
                }
                if let Some(name) = selected(&SUBTITLES, self.overlay).2 {
                    args.extend(["--overlay", name]);
                }
                if let Some(name) = selected(&ENCODERS, self.encoder).2 {
                    args.extend(["--encoder", name]);
                }
            }
        }
        if self.direct {
            args.push("--direct");
        }
        args
    }
}

fn load_from(dir: &std::path::Path) -> Options {
    read(&dir.join("playback.json"), 256)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn load() -> Options {
    local()
        .map(|root| load_from(&root.join("Roundcheck")))
        .unwrap_or_default()
}

fn save(dir: &std::path::Path, options: Options) -> Outcome<()> {
    let bytes = serde_json::to_vec(&options).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(dir.join("playback.json"), bytes))
        .map_err(|e| format!("Could not save playback settings. {e}"))
}

impl App {
    pub(super) fn configure(&mut self, action: Action) -> Outcome<()> {
        if self.playback.running() {
            return Err("Playback settings are locked until the queue stops.".into());
        }
        let mut options = self.options;
        match action {
            Action::Mode(mode) => {
                options.mode = mode;
                if mode == Mode::Record {
                    self.settings_page = 1;
                }
            }
            Action::Setup(setup::Change::Recommended) => options = options.recommended_video(),
            Action::ToggleMask => options.mask_hud = !options.mask_hud,
            Action::ToggleDirect => options.direct = !options.direct,
            Action::Encoder(encoder) => options.encoder = encoder,
            Action::Height(height) => options.height = height,
            Action::Fps(fps) => options.fps = fps,
            Action::Quality(quality) => options.quality = quality,
            Action::ToggleAudio => options.game_audio = !options.game_audio,
            Action::Overlay(value) => options.overlay = value,
            _ => return Ok(()),
        }
        if !self.preview {
            save(&local()?.join("Roundcheck"), options)?;
        }
        self.options = options;
        if !self.options.direct {
            self.auto.check_direct();
        }
        if self.batch.count() > 0 && !self.playback.running() {
            self.status = self.queue_status();
            return Ok(());
        }
        self.status = if self.preview {
            "Preview changes stay in memory."
        } else {
            "Saved for the next replay in Strive."
        }
        .into();
        Ok(())
    }
}

pub(super) const FORMAT: [(Box2, &str, Action); 5] = [
    ([196, 298, 80, 30], "480p", Action::Height(Height::P480)),
    ([284, 298, 80, 30], "720p", Action::Height(Height::P720)),
    ([372, 298, 80, 30], "1080p", Action::Height(Height::P1080)),
    ([476, 298, 80, 30], "30 fps", Action::Fps(Fps::F30)),
    ([564, 298, 80, 30], "60 fps", Action::Fps(Fps::F60)),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_and_mask_follow_encoder_and_audio() {
        let mut o = Options {
            mode: Mode::Record,
            mask_hud: true,
            ..Default::default()
        };
        assert!(o.flags().contains(&"--mask-hud"));
        assert_eq!(o.size(3600), "    About 45 to 90 MB");
        o.quality = Quality::Compact;
        assert_eq!(o.size(3600), "    About 9 to 18 MB");
        o.game_audio = true;
        o.encoder = Encoder::AmdH264;
        assert_eq!(o.size(3600), "    About 19 MB");
        o.quality = Quality::Max;
        assert_eq!(o.size(3600), "    About 181 MB");
        o.height = Height::P1080;
        o.encoder = Encoder::H264;
        assert_eq!(o.size(3600), "    About 276 to 331 MB");
        o.encoder = Encoder::IntelAv1;
        assert_eq!(o.size(3600), "    About 166 MB");
        o.mode = Mode::Normal;
        assert!(o.flags().is_empty());
    }
    #[test]
    fn recommended_video_keeps_opt_ins_and_mode() {
        let options = Options {
            mode: Mode::Fast,
            game_audio: true,
            mask_hud: true,
            direct: false,
            encoder: Encoder::IntelH264,
            height: Height::P480,
            fps: Fps::F30,
            quality: Quality::Compact,
            ..Default::default()
        };
        let updated = options.recommended_video();
        assert_eq!(
            updated,
            Options {
                height: Height::P1080,
                quality: Quality::High,
                fps: Fps::F60,
                encoder: Encoder::Auto,
                ..options
            }
        );
        assert_eq!(updated.recommended_video(), updated);
    }
    #[test]
    fn playback_options_round_trip_and_fail_closed() {
        let dir = std::env::temp_dir().join(format!("roundcheck-mode-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let defaults = Options::default();
        assert_eq!(defaults.mode, Mode::Normal);
        assert_eq!(defaults.overlay, Overlay::Both);
        assert_eq!(defaults.encoder, Encoder::Auto);
        assert_eq!(defaults.height, Height::P720);
        assert_eq!(defaults.fps, Fps::F60);
        assert_eq!(defaults.quality, Quality::High);
        assert!(!defaults.direct);
        assert!(!defaults.game_audio);
        let mut audio = Options {
            game_audio: true,
            mode: Mode::Record,
            ..defaults
        };
        save(&dir, audio).unwrap();
        assert_eq!(load_from(&dir), audio);
        assert!(audio.flags().contains(&"--game-audio"));
        for mode in [Mode::Normal, Mode::Fast] {
            audio.mode = mode;
            assert!(!audio.flags().contains(&"--game-audio"));
        }
        save(&dir, defaults).unwrap();
        assert_eq!(load_from(&dir), defaults);
        assert_eq!(
            SUBTITLES.map(|(overlay, label, _)| (overlay, label)),
            [
                (Overlay::Off, "Off"),
                (Overlay::Inputs, "Inputs"),
                (Overlay::Stats, "Stats"),
                (Overlay::Both, "Inputs and stats"),
            ]
        );
        let flags = [None, Some("inputs"), Some("stats"), Some("both")];
        for ((overlay, _, _), value) in SUBTITLES.into_iter().zip(flags) {
            let mut options = Options {
                overlay,
                ..defaults
            };
            assert!(options.flags().is_empty());
            options.mode = Mode::Fast;
            assert_eq!(options.flags(), ["--fast"]);
            let mut flags = vec!["--record", "--height", "720", "--fps", "60"];
            flags.extend(["--quality", "high"]);
            if let Some(value) = value {
                flags.extend(["--overlay", value]);
            }
            options.mode = Mode::Record;
            assert_eq!(options.flags(), flags);
            for mode in [Mode::Record, Mode::Fast, Mode::Normal] {
                options.mode = mode;
                for direct in [false, true] {
                    options.direct = direct;
                    options.encoder = Encoder::IntelAv1;
                    options.height = Height::P1080;
                    options.fps = Fps::F30;
                    for quality in Quality::ALL {
                        options.quality = quality;
                        save(&dir, options).unwrap();
                        assert_eq!(load_from(&dir), options);
                    }
                }
            }
        }
        let file = dir.join("playback.json");
        std::fs::write(&file, br#"["Record","Inputs"]"#).unwrap();
        assert_eq!(
            load_from(&dir),
            Options {
                mode: Mode::Record,
                overlay: Overlay::Inputs,
                ..defaults
            }
        );
        std::fs::write(
            &file,
            br#"{"mode":"Record","overlay":"Off","encoder":"AmdAv1","direct":true}"#,
        )
        .unwrap();
        assert_eq!(
            load_from(&dir),
            Options {
                mode: Mode::Record,
                overlay: Overlay::Off,
                encoder: Encoder::AmdAv1,
                direct: true,
                ..defaults
            }
        );
        std::fs::write(&file, br#"["Record","Fast"]"#).unwrap();
        assert_eq!(load_from(&dir), defaults);
        std::fs::write(
            &file,
            br#"{"mode":"Record","overlay":"Off","quality":"bad"}"#,
        )
        .unwrap();
        assert_eq!(load_from(&dir), defaults);
        std::fs::write(
            &file,
            br#"{"mode":"Record","overlay":"Both","encoder":"bad","direct":true}"#,
        )
        .unwrap();
        assert_eq!(load_from(&dir), defaults);
        assert!(save(&file, defaults).is_err());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn encoder_is_record_only_and_direct_is_independent() {
        let choices = [
            ("Auto", None),
            ("Auto H.264", Some("h264")),
            ("Auto AV1", Some("av1")),
            ("NVIDIA AV1", Some("av1_nvenc")),
            ("AMD AV1", Some("av1_amf")),
            ("Intel AV1", Some("av1_qsv")),
            ("NVIDIA H.264", Some("h264_nvenc")),
            ("AMD H.264", Some("h264_amf")),
            ("Intel H.264", Some("h264_qsv")),
            ("CPU H.264", Some("libx264")),
        ];
        assert_eq!(choices.len(), ENCODERS.len());
        for (title, codec) in choices {
            let encoder = ENCODERS.iter().find(|e| e.1 == title).unwrap().0;
            for mode in [Mode::Normal, Mode::Record, Mode::Fast] {
                let mut expected = match mode {
                    Mode::Normal => vec![],
                    Mode::Fast => vec!["--fast"],
                    Mode::Record => vec![
                        "--record",
                        "--height",
                        "720",
                        "--fps",
                        "60",
                        "--quality",
                        "high",
                        "--overlay",
                        "both",
                    ],
                };
                if mode == Mode::Record
                    && let Some(codec) = codec
                {
                    expected.extend(["--encoder", codec]);
                }
                let mut options = Options {
                    mode,
                    encoder,
                    ..Default::default()
                };
                assert_eq!(options.flags(), expected);
                options.direct = true;
                expected.push("--direct");
                assert_eq!(options.flags(), expected);
            }
        }
    }

    #[test]
    fn quality_buttons_fit_and_pass_independent_recording_flags() {
        let mut edge = 48 + 146;
        for ([x, y, w, h], _, _) in FORMAT {
            assert!(x >= edge && y > 289 && y + h < 338);
            edge = x + w;
        }
        assert!(edge <= 940 - 268);
        for (height, h) in [
            (Height::P480, "480"),
            (Height::P720, "720"),
            (Height::P1080, "1080"),
        ] {
            assert!(
                FORMAT
                    .iter()
                    .any(|(_, label, action)| *action == Action::Height(height)
                        && *label == format!("{h}p"))
            );
            for (fps, f) in [(Fps::F30, "30"), (Fps::F60, "60")] {
                assert!(
                    FORMAT
                        .iter()
                        .any(|(_, label, action)| *action == Action::Fps(fps)
                            && *label == format!("{f} fps"))
                );
                let mut options = Options {
                    mode: Mode::Record,
                    overlay: Overlay::Off,
                    height,
                    fps,
                    ..Default::default()
                };
                for (quality, name) in Quality::ALL.into_iter().zip(["compact", "high", "max"]) {
                    options.quality = quality;
                    assert_eq!(
                        options.flags(),
                        ["--record", "--height", h, "--fps", f, "--quality", name]
                    );
                }
                options.mode = Mode::Normal;
                assert!(options.flags().is_empty());
                options.mode = Mode::Fast;
                assert_eq!(options.flags(), ["--fast"]);
            }
        }
    }

    #[test]
    fn only_puddle_player_links_can_launch() {
        let url = format!("{PREFIX}220625022736355866/PO");
        assert_eq!(profile_url(&format!(" {url}/?x=1 ")).unwrap(), url);
        for bad in [
            "https://puddle.farm.example/ggst/player/1/PO",
            "file:///tmp/x",
            "https://puddle.farm/ggst/player/0/PO",
            "https://puddle.farm/ggst/player/5/PO/../X",
            "https://puddle.farm/ggst/player/5/PO%00",
        ] {
            assert!(profile_url(bad).is_err());
        }
    }
}
