// The desktop can close both pipes while the companion still has cleanup to do.
fn report(mut output: impl std::io::Write, message: std::fmt::Arguments<'_>) {
    let _ = writeln!(output, "{message}").and_then(|_| output.flush());
}

macro_rules! println {
    ($($arg:tt)*) => {
        $crate::report(std::io::stdout().lock(), format_args!($($arg)*))
    };
}

macro_rules! eprintln {
    ($($arg:tt)*) => {
        $crate::report(std::io::stderr().lock(), format_args!($($arg)*))
    };
}

mod batch;
mod frames;
#[cfg(windows)]
#[path = "../shared/message_timer.rs"]
mod message_timer;
#[cfg(windows)]
#[path = "retail/video/quality.rs"]
mod quality;
mod queue;
#[cfg(windows)]
mod retail;
#[cfg(windows)]
mod windows;

use std::{env, path::PathBuf, process::ExitCode, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = r#"Roundcheck | replay companion

  companion plan   [--saves DIR] [--out DIR]
  companion play   [--slot N] [--saves DIR] [--out DIR] [--timeout SECONDS] [--manual]
                   [--sha256 EXPECTED] [--window normal|secondary]
                   [--direct] [--fast | --record [--encoder NAME] [--overlay inputs|stats|both]
                   [--height 480|720|1080] [--fps 30|60] [--quality compact|high|max]
                   [--game-audio] [--mask-hud]]
  companion encoders
  companion live   --out DIR --encoder NAME --height 480|720|1080 --fps 30|60
                   --quality compact|high|max [--mask-hud] [--game-audio]
  companion play   --theater DIR [--slot N] [--window normal|headless|minimized]
  companion identify [--saves DIR] [--out DIR] [--timeout SECONDS]
  companion probe
  companion mute
  companion window status|normal|secondary|headless|minimized
  companion check-navigation [--gamepad]
  companion observe --slot N [--launch] [--window secondary|headless]
                    [--limit N] [--timeout SECONDS] [--saves DIR] [--out DIR]
  companion run    [--saves DIR] [--out DIR] [--slot N] [--limit N]
                   [--speed auto|1|2|4|8] [--timeout SECONDS] [--launch]
  companion ingest --slot N --csv FILE [--saves DIR] [--out DIR]
  companion verify --csv FILE [--against FILE]

Plan indexes REP###.sav newest first. Defaults to the local GGST save folder
and %LOCALAPPDATA%\Roundcheck\roundcheck-data. Use a dedicated output folder.
Play validates the save and starts stock Strive through Steam when needed.
Automatic selection needs the English replay menu. Use --manual to select it yourself.
Direct uses the separate Roundcheck launcher and DLL for an offline game.
Fast rechecks saved observations first. Fresh observations still run at 1x.
Recording needs FFmpeg. Use auto, h264, av1 or a name listed by encoders.
Live watches the running game window in a prepared output folder. Send end on
stdin to finish a match. Closing stdin stops capture.
Quality defaults to high. Compact saves space. Max doubles the high bitrate.
Roundcheck checks both loaded streams before saving diagnostic observations.
Only explicit --theater DIR selects legacy GGSTheater playback.
Identify compares an already playing offline replay to the local library.
Observe waits for offline playback. --launch starts Steam GGST if absent.
Steam can take focus at startup. Headless hides only background playback.
The requested slot is a reference only. Observations remain unassigned.
Check-navigation requests one main-menu tab change. Its optional --gamepad
flag sends one system-wide D-pad Right via ViGEmBus. Other games can see it.
Run requires a cooperating offline replay host. Stock GGST cannot answer jobs.
--launch requests windowed GGST through Steam and lowers its window on Windows.
The first pending slot runs at 1x. A requested faster speed must match that
reference before use. Auto measures 2x, 4x and 8x on that slot and uses
the quickest matching pass. Default timeout is 900 seconds per pass.
Ingest manually pairs a finished frame CSV with the current slot contents."#;

fn local(path: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os("LOCALAPPDATA").ok_or("Pass explicit --saves and --out directories")?,
    )
    .join(path))
}

fn execute() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(cmd) = args.next() else {
        println!("{HELP}");
        return Ok(());
    };
    let cmd = cmd.to_str().ok_or("Invalid command")?;
    let allowed: &[&str] = match cmd {
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            return Ok(());
        }
        #[cfg(windows)]
        "probe" if args.len() == 0 => return retail::probe(),
        #[cfg(windows)]
        "encoders" if args.len() == 0 => return retail::encoders(),
        #[cfg(windows)]
        "mute" if args.len() == 0 => return retail::mute(),
        #[cfg(windows)]
        "window" if args.len() == 1 => {
            return retail::place(&args.next().unwrap().to_string_lossy());
        }
        #[cfg(windows)]
        "check-navigation" => match args.len() {
            0 => return retail::check_navigation(false),
            1 if args.next().is_some_and(|a| a == "--gamepad") => {
                return retail::check_navigation(true);
            }
            _ => return Err("Use check-navigation with optional --gamepad only".into()),
        },
        #[cfg(windows)]
        "live" => &[
            "--out",
            "--encoder",
            "--height",
            "--fps",
            "--quality",
            "--mask-hud",
            "--game-audio",
        ],
        #[cfg(windows)]
        "play" => &[
            "--slot",
            "--saves",
            "--out",
            "--timeout",
            "--window",
            "--theater",
            "--sha256",
            "--manual",
            "--record",
            "--game-audio",
            "--mask-hud",
            "--encoder",
            "--height",
            "--fps",
            "--quality",
            "--fast",
            "--direct",
            "--overlay",
        ],
        #[cfg(windows)]
        "observe" => &[
            "--slot",
            "--saves",
            "--out",
            "--timeout",
            "--limit",
            "--window",
            "--launch",
        ],
        #[cfg(windows)]
        "identify" => &["--saves", "--out", "--timeout"],
        "plan" => &["--saves", "--out"],
        "run" => &[
            "--saves",
            "--out",
            "--slot",
            "--limit",
            "--speed",
            "--timeout",
            "--launch",
        ],
        "ingest" => &["--saves", "--out", "--slot", "--csv"],
        "verify" => &["--csv", "--against"],
        _ => return Err(HELP.into()),
    };
    let mut values = std::collections::BTreeMap::new();
    while let Some(key) = args.next() {
        let name = key.to_str().ok_or("Invalid flag")?;
        if !allowed.contains(&name) || values.contains_key(name) {
            return Err(format!("Unexpected or duplicate option {name}").into());
        }
        let value = if matches!(
            name,
            "--launch"
                | "--manual"
                | "--record"
                | "--game-audio"
                | "--mask-hud"
                | "--fast"
                | "--direct"
        ) {
            "1".into()
        } else {
            args.next()
                .filter(|v| !v.to_string_lossy().starts_with("--"))
                .ok_or_else(|| format!("Missing value for {name}"))?
        };
        values.insert(name.to_owned(), value);
    }
    let record = values.contains_key("--record") || cmd == "live";
    let fast = values.contains_key("--fast");
    let direct = values.contains_key("--direct");
    if direct
        && ["--manual", "--window", "--theater"]
            .iter()
            .any(|key| values.contains_key(*key))
    {
        return Err(
            "Direct playback uses its own offline window. Omit --manual, --window and --theater."
                .into(),
        );
    }
    if (fast || record) && values.contains_key("--theater") {
        return Err("Recording and fast analysis require native playback.".into());
    }
    if fast && record {
        return Err("Recording needs normal speed. Choose --record or --fast.".into());
    }
    let game_audio = values.contains_key("--game-audio");
    if values.contains_key("--mask-hud") && !record {
        return Err("Use --mask-hud with --record.".into());
    }
    if game_audio && !record {
        return Err("Use --game-audio with --record.".into());
    }
    if values.contains_key("--overlay") && !record {
        return Err("Use --overlay with --record.".into());
    }
    if values.contains_key("--encoder") && !record {
        return Err("Use --encoder with --record.".into());
    }
    if values.contains_key("--quality") && !record {
        return Err("Use --quality with --record.".into());
    }
    if (values.contains_key("--height") || values.contains_key("--fps")) && !record {
        return Err("Video dimensions and frame rate require --record.".into());
    }
    let path = |key: &str| values.get(key).map(PathBuf::from);
    let number = |key: &str, default: u32| -> Result<u32> {
        match values.get(key) {
            None => Ok(default),
            Some(s) => Ok(s.to_str().ok_or("Invalid numeric option")?.parse()?),
        }
    };
    #[cfg(windows)]
    if cmd == "live" {
        let option = |key: &str| {
            values
                .get(key)
                .and_then(|v| v.to_str())
                .ok_or_else(|| format!("Specify {key}"))
        };
        return retail::live(
            &path("--out").ok_or("Specify --out DIR")?,
            option("--encoder")?,
            (number("--height", 0)?, number("--fps", 0)?),
            option("--quality")?,
            values.contains_key("--mask-hud"),
            game_audio,
        );
    }
    let load = || {
        queue::read(
            &path("--csv").ok_or("Specify --csv FILE")?,
            queue::CSV_LIMIT,
        )
    };
    if cmd == "verify" {
        let csv = load()?;
        let stats = frames::inspect(&csv)?;
        println!(
            "{} frames, {} through {}, {} rounds, {:.3}s capture time, end marker: {}",
            stats.rows, stats.first, stats.last, stats.rounds, stats.seconds, stats.match_end
        );
        if !stats.match_end {
            return Err("No match-win marker near the end".into());
        }
        if let Some(other) = path("--against") {
            frames::equivalent(&csv, &queue::read(&other, queue::CSV_LIMIT)?)?;
            println!("Gameplay columns match frame for frame.");
        }
        return Ok(());
    }
    let slot = if values.contains_key("--slot") {
        Some(number("--slot", 0)?)
    } else {
        None
    };
    if cmd == "ingest" && (slot.is_none() || path("--csv").is_none()) {
        return Err("Ingest requires --slot and --csv".into());
    }
    if cmd == "observe" && slot.is_none() {
        return Err("Specify the intended replay with --slot".into());
    }
    #[cfg(windows)]
    let window = match values.get("--window") {
        None => None,
        Some(mode) => Some(
            mode.to_str()
                .filter(|s| {
                    if cmd == "play" && !values.contains_key("--theater") {
                        matches!(*s, "normal" | "secondary")
                    } else if cmd == "play" {
                        matches!(*s, "normal" | "minimized" | "headless")
                    } else {
                        matches!(*s, "secondary" | "headless")
                    }
                })
                .ok_or("Invalid --window for this command. See companion help.")?,
        ),
    };
    let speed = if values.get("--speed").is_some_and(|s| s == "auto") {
        None
    } else {
        Some(number("--speed", 1)?)
    };
    let limit = number("--limit", 1000)?;
    let timeout = number("--timeout", 900)?;
    if speed.is_some_and(|s| !matches!(s, 1 | 2 | 4 | 8))
        || !(1..=1000).contains(&limit)
        || !(1..=86400).contains(&timeout)
        || slot.is_some_and(|s| s > 999)
    {
        return Err("Use speed auto/1/2/4/8, limit 1–1000, slot 0–999 and timeout 1–86400".into());
    }
    let saves = path("--saves").map_or_else(|| local("GGST/Saved/SaveGames"), Ok)?;
    let out = path("--out").map_or_else(|| local("Roundcheck/roundcheck-data"), Ok)?;
    let out = std::path::absolute(out)?;
    #[cfg(windows)]
    if cmd == "identify" {
        return retail::native::identify(
            &queue::Queue::open(&saves, &out)?,
            Duration::from_secs(timeout.into()),
        );
    }
    #[cfg(windows)]
    if cmd == "play" && !values.contains_key("--theater") {
        let quality = values
            .get("--quality")
            .map(|value| value.to_string_lossy().parse::<quality::Quality>())
            .transpose()?
            .unwrap_or_default();
        let options = retail::native::Options::new(
            direct,
            fast,
            record.then_some(retail::native::Recording {
                game_audio,
                mask_hud: values.contains_key("--mask-hud"),
                quality: quality.name(),
            }),
            (number("--height", 720)?, number("--fps", 60)?),
            values
                .get("--encoder")
                .map(|v| v.to_string_lossy())
                .as_deref()
                .unwrap_or("auto"),
            values
                .get("--overlay")
                .map(|v| v.to_string_lossy())
                .as_deref(),
        )?;
        let q = queue::Queue::open_filtered(&saves, &out, slot)?;
        if let Some(expected) = values.get("--sha256")
            && expected.to_str() != Some(q.slots[0].hash.as_str())
        {
            return Err("Selected replay changed on disk. Refresh your library.".into());
        }
        return retail::native::play(
            &q,
            Duration::from_secs(timeout.into()),
            window,
            !values.contains_key("--manual"),
            options,
        );
    }
    if values.contains_key("--manual") {
        return Err("Use --manual only with stock Strive".into());
    }
    if values.contains_key("--sha256") {
        return Err("--sha256 requires native playback".into());
    }
    let mut q = queue::Queue::open(&saves, &out)?;
    let indices: Vec<_> = q
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| slot.is_none_or(|n| s.number == n))
        .map(|(i, _)| i)
        .collect();
    if indices.is_empty() {
        return Err("Requested slot was not found".into());
    }
    let pending = q.slots.iter().filter(|s| !s.ready).count();
    println!(
        "{} slots, {pending} pending. {}",
        q.slots.len(),
        q.root.join("queue.json").display()
    );
    match cmd {
        #[cfg(windows)]
        "play" => retail::play(
            &q.slots[indices[0]],
            &path("--theater").ok_or("Specify --theater DIR for legacy playback")?,
            window.unwrap_or("normal"),
            Duration::from_secs(timeout.into()),
        ),
        #[cfg(windows)]
        "observe" => retail::observe(
            &q,
            indices[0],
            Duration::from_secs(timeout.into()),
            number("--limit", 1)? as usize,
            values.contains_key("--launch"),
            window,
        ),
        "plan" => Ok(()),
        "run" => batch::run(
            &mut q,
            indices,
            limit as usize,
            speed,
            Duration::from_secs(timeout.into()),
            values.contains_key("--launch"),
        ),
        "ingest" => {
            let index = indices[0];
            if q.slots[index].ready {
                return Err("This replay already has a verified CSV".into());
            }
            q.finish(index, &load()?, 0, "manual")
        }
        _ => unreachable!(),
    }
}
fn main() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Roundcheck: {e}");
            ExitCode::FAILURE
        }
    }
}
