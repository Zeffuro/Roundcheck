mod direct;
mod verification;
use super::{
    Game, Result,
    capture::{self, overlay},
    pad, placement, progress, queue, video,
};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Options {
    direct: bool,
    fast: bool,
    game_audio: bool,
    recording: Option<video::Prepared>,
    style: overlay::Style,
}

pub struct Recording {
    pub game_audio: bool,
    pub mask_hud: bool,
    pub quality: &'static str,
}
impl Options {
    pub fn new(
        direct: bool,
        fast: bool,
        record: Option<Recording>,
        size: (u32, u32),
        encoder: &str,
        overlay: Option<&str>,
    ) -> Result<Self> {
        let style = overlay::Style::parse(overlay)?;
        pad::listen_parent();
        pad::listen()?;
        Ok(Self {
            direct,
            fast,
            game_audio: record.as_ref().is_some_and(|r| r.game_audio),
            recording: record
                .map(|r| video::prepare(encoder, size, r.mask_hud, r.quality))
                .transpose()?,
            style,
        })
    }
}

struct Reference {
    streams: [Vec<u8>; 2],
    frames: [u32; 2],
    characters: [u8; 2],
    stage: u8,
    version: i32,
}

impl Reference {
    fn decode(bytes: &[u8]) -> Result<Self> {
        let decoded = roundcheck::decode_replay(bytes)?;
        let second = decoded.second_seat();
        let tracks = [decoded.runs, second];
        let frames = tracks
            .each_ref()
            .map(|runs| runs.iter().map(|run| u32::from(run.count)).sum::<u32>());
        if frames.iter().any(|&count| !(1..=100_000).contains(&count)) {
            return Err("Both seats need a supported input stream before playback.".into());
        }
        let streams = tracks.map(|runs| {
            let mut out = Vec::with_capacity((runs.len() + 1) * 4);
            for run in runs {
                out.extend(run.key.to_le_bytes());
                out.extend(run.count.to_le_bytes());
            }
            if out.len() < 144_000 {
                out.extend([0; 4]);
            }
            out
        });
        Ok(Self {
            streams,
            frames,
            characters: decoded.metadata.characters,
            stage: decoded.metadata.stage,
            version: decoded.metadata.battle_version,
        })
    }

    fn matches(&self, loaded: [&[u8]; 2]) -> bool {
        loaded[0] == self.streams[0] && loaded[1] == self.streams[1]
    }

    fn loaded(&self, game: &Game, battle: (usize, usize)) -> Result<bool> {
        if game.battle()? != Some(battle) || game.cursors()?.is_none() {
            return Ok(false);
        }
        let pointers = || -> Result<[usize; 2]> {
            let mut values = [0; 2];
            for (i, p) in values.iter_mut().enumerate() {
                *p = usize::from_le_bytes(
                    game.bytes(game.replay + i * roundcheck::strive::stream::STRIDE)?,
                );
                if !(65536..0x0000_8000_0000_0000usize).contains(p) || !p.is_multiple_of(4) {
                    return Err("Expected aligned replay data".into());
                }
            }
            Ok(values)
        };
        let before = pointers()?;
        if before.contains(&0) || before[0] == before[1] {
            return Ok(false);
        }
        let mut buffers = self.streams.each_ref().map(|s| vec![0; s.len()]);
        for i in 0..2 {
            game.read(before[i], &mut buffers[i])?;
        }
        Ok(self.matches([&buffers[0], &buffers[1]])
            && game.battle()? == Some(battle)
            && game.cursors()?.is_some()
            && pointers()? == before)
    }
}

pub(super) fn publish_video(output: &std::path::Path, destination: &std::path::Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let source = wide(output);
    let target = wide(destination);
    // Same-directory move with no replacement, including volumes without hard links.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileW(source.as_ptr(), target.as_ptr())
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn record(
    q: &queue::Queue,
    slot: &queue::Slot,
    (game, mut startup): (&Game, Option<direct::Playback<'_>>),
    battle: (usize, usize),
    reference: &Reference,
    timeout: Duration,
    options: &Options,
) -> Result<()> {
    slot.unchanged()?;
    let dir = q.root.join("observations").join(queue::id());
    fs::create_dir_all(&dir)?;
    println!(
        "Both loaded streams match {}. Diagnostic output: {}",
        slot.name(),
        dir.display()
    );
    println!(
        "Observation ID {}",
        dir.file_name().unwrap().to_string_lossy()
    );
    progress::stage("Both streams matched. Waiting for the first sample.");
    let first_clock = game.cursors()?.ok_or("Replay ended before capture")?;
    if options.recording.is_some() && first_clock != [0, 0] {
        return Err("Replay is already in progress. Restart it with recording enabled to include the opening.".into());
    }
    let mut recorder = options
        .recording
        .as_ref()
        .map(|plan| {
            plan.start(
                game,
                &dir,
                options.game_audio,
                startup.as_ref().map(|s| s.window),
            )
        })
        .transpose()?;
    let mut timeline = overlay::Timeline::new(options.style);
    let result = capture::diagnose(
        (game, |clock| {
            if let Some(session) = &mut startup {
                session.launcher.advance(session.window, clock)?;
            }
            Ok(())
        }),
        battle,
        &dir,
        reference.frames,
        timeout,
        &mut timeline,
        recorder.as_mut(),
    );
    let end_clock = game.cursors().ok().flatten();
    let video_result = recorder
        .map(|recorder| -> Result<bool> {
            let end = Instant::now();
            let saved = recorder.finish(result.is_ok());
            progress::stage("Recording stopped");
            let (start, output, sound) = saved?;
            if result.is_err() {
                return Err("Stopped before both input streams finished.".into());
            }
            slot.unchanged()?;
            timeline.save(&dir, start, end)?;
            let path = dir.join("replay.mp4");
            publish_video(&output, &path)?;
            println!("Video: {}", path.display());
            if options.game_audio && !sound {
                println!("Video saved without game audio.");
            }
            Ok(sound)
        })
        .transpose();
    progress::stage("Comparing recorded inputs with the replay.");
    slot.unchanged()?;
    let summary = verification::compare(&reference.streams, &dir.join("observed.csv"))?;
    queue::publish(
        &dir.join("verified-inputs.json"),
        &serde_json::json!({
            "roundcheck":env!("CARGO_PKG_VERSION"),"steamBuild":roundcheck::strive::STEAM_BUILD,
            "gameSha256":roundcheck::strive::SHA256,
            "version":1,"requested":slot.name(),"requestedSha256":slot.hash,"frames":reference.frames,
            "observedSha256":queue::digest(&queue::read(&dir.join("observed.csv"),queue::CSV_LIMIT)?),
            "bothInputStreamsMatched":true,"observationFinished":result.is_ok(),
            "recordingFinished":matches!(video_result,Ok(Some(_))),
            "gameAudioRequested":options.game_audio,
            "gameAudioRecorded":matches!(video_result,Ok(Some(true))),
            "encoder":options.recording.as_ref().map(|plan|plan.encoder),
            "video":options.recording.as_ref().map(|plan|plan.description()),
            "firstClock":first_clock,"lastClock":end_clock,
            "completeMatch":false,"battleVersion":reference.version,
            "characters":reference.characters,"stage":reference.stage,"clockComparison":summary,
        }),
    )?;
    println!(
        "{} matched both streams. P1 {} of {} clocks, P2 {} of {} clocks agree.",
        slot.name(),
        summary[0]["agreed"],
        reference.frames[0],
        summary[1]["agreed"],
        reference.frames[1]
    );
    result?;
    video_result?;
    Ok(())
}

fn read_slot(slot: &queue::Slot) -> Result<Reference> {
    let bytes = queue::read(&slot.path, 8 << 20)?;
    if queue::digest(&bytes) != slot.hash {
        return Err("Replay changed before launch".into());
    }
    Reference::decode(&bytes)
}

pub fn identify(q: &queue::Queue, timeout: Duration) -> Result<()> {
    let game = Game::attach()?;
    pad::listen()?;
    let battle = game.battle()?.ok_or("Start a local replay first")?;
    let mut matched = None;
    for slot in &q.slots {
        pad::check()?;
        let Ok(reference) = read_slot(slot) else {
            continue;
        };
        if reference.loaded(&game, battle)? {
            if matched.is_some() {
                return Err(
                    "Several saves have identical input tracks. Choose a slot explicitly.".into(),
                );
            }
            matched = Some((slot, reference));
        }
    }
    let (slot, reference) = matched.ok_or("No matching local slot found.")?;
    if !reference.loaded(&game, battle)? {
        return Err("Replay changed during identification.".into());
    }
    record(
        q,
        slot,
        (&game, None),
        battle,
        &reference,
        timeout,
        &Options::default(),
    )
}

pub fn play(
    q: &queue::Queue,
    timeout: Duration,
    mode: Option<&str>,
    automatic: bool,
    options: Options,
) -> Result<()> {
    let slot = &q.slots[0];
    let reference = read_slot(slot)?;
    let [a, b] = reference.characters.map(|id| {
        roundcheck::CHARACTERS
            .get(id as usize)
            .copied()
            .unwrap_or("Unknown")
    });
    println!(
        "{}: {a} vs {b}, stage {}, battle {}, P1 {} frames, P2 {} frames.",
        slot.name(),
        reference.stage,
        reference.version,
        reference.frames[0],
        reference.frames[1]
    );
    if options.fast {
        progress::stage("Rechecking saved observations against both input tracks.");
        if let Some(id) = verification::cached(&q.root, &slot.hash, &reference)? {
            slot.unchanged()?;
            println!("Observation ID {id}");
            println!(
                "{} matched both streams. Reused the verified log without launching Strive.",
                slot.name()
            );
            return Ok(());
        }
        progress::stage("No complete log found. Starting a fresh observation.");
    }
    progress::stage("Checking the Strive build.");
    let path = Game::verified_path()?;
    pad::check()?;
    let start = Instant::now();
    progress::stage("Connecting to Strive. Waiting for the game window.");
    let automatic = automatic && !options.direct;
    let height = options
        .recording
        .as_ref()
        .map_or(0, video::Prepared::height);
    let (game, mut launcher) = if options.direct {
        let (game, launcher) =
            direct::start(slot, &path, timeout, options.game_audio, height == 1080)?;
        (game, Some(launcher))
    } else {
        let game = Game::start(true, timeout, !automatic, options.game_audio, height)?;
        (game, None)
    };
    let _window = placement::PlaybackWindow::prepare(&game, mode)?;
    if automatic {
        if let Some(clocks) = game.cursors()?
            && clocks.iter().zip(reference.frames).any(|(&c, n)| c < n)
            && let Ok(Some(battle)) = game.battle()
            && reference.loaded(&game, battle)?
        {
            return record(
                q,
                slot,
                (&game, None),
                battle,
                &reference,
                timeout.saturating_sub(start.elapsed()),
                &options,
            );
        }
        let window = super::target::Window::find(&game)?;
        progress::stage("Selecting the saved replay. Keep Strive in focus.");
        super::menu::navigate(
            &game,
            &window,
            slot,
            timeout.saturating_sub(start.elapsed()),
        )?;
        progress::stage("Waiting for the replay and checking both input streams.");
    } else if options.direct {
        progress::stage("Waiting for the offline scene and checking both input streams.");
    } else {
        println!("Select Collection > Replay > Saved Replays and play this match at 1x.");
    }
    let wait = Instant::now();
    let mut unmatched = false;
    while start.elapsed() < timeout {
        pad::check()?;
        if let Some(launcher) = &mut launcher {
            launcher.protect()?;
        }
        if options.direct && wait.elapsed() > Duration::from_secs(90) {
            return Err("The offline replay failed to load. Check its battle version and close Strive before retrying.".into());
        }
        if automatic && wait.elapsed() > Duration::from_secs(60) {
            return Err("Strive did not load the requested replay. Check the game version and match time, or use --manual.".into());
        }
        // Replay menus can share the battle mode byte while the engine is absent.
        if let Some(clocks) = game.cursors()?
            && clocks.iter().zip(reference.frames).any(|(&c, n)| c < n)
            && let Ok(Some(battle)) = game.battle()
        {
            if reference.loaded(&game, battle)? {
                let owned = options
                    .direct
                    .then(|| super::target::Window::find(&game))
                    .transpose()?;
                let startup = launcher
                    .as_mut()
                    .zip(owned.as_ref())
                    .map(|(launcher, window)| direct::Playback { launcher, window });
                let result = record(
                    q,
                    slot,
                    (&game, startup),
                    battle,
                    &reference,
                    timeout.saturating_sub(start.elapsed()),
                    &options,
                );
                if let Some(window) = owned
                    && let Err(error) = direct::close(&game, battle, window)
                {
                    progress::stage(&format!("Could not close the offline window. {error}"));
                }
                return result;
            }
            if automatic && wait.elapsed() > Duration::from_secs(5) {
                return Err(
                    "Loaded inputs do not match the requested save. No samples assigned.".into(),
                );
            }
            if !unmatched {
                println!("Waiting for a matching replay. No samples assigned.");
                unmatched = true;
            }
        }
        thread::sleep(Duration::from_millis(if unmatched { 100 } else { 10 }));
    }
    Err("No matching offline replay started within the timeout.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_never_replaces_an_existing_recording() {
        let dir = std::env::temp_dir().join(queue::id());
        fs::create_dir(&dir).unwrap();
        let a = dir.join("partial.mp4");
        let b = dir.join("replay.mp4");
        fs::write(&a, b"first").unwrap();
        publish_video(&a, &b).unwrap();
        fs::write(&a, b"second").unwrap();
        assert!(publish_video(&a, &b).is_err());
        assert_eq!(fs::read(&b).unwrap(), b"first");
        assert_eq!(fs::read(&a).unwrap(), b"second");
        fs::remove_file(a).unwrap();
        fs::remove_file(b).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn requires_both_seats_and_terminators() {
        let mut bytes = vec![0; 16 + 0xd542c];
        bytes[..4].copy_from_slice(b"REPL");
        let start = 16 + 0x252c;
        bytes[start..start + 4].copy_from_slice(&[0x25, 0, 9, 0]);
        assert!(Reference::decode(&bytes).is_err());
        let second = start + 144000;
        bytes[second..second + 4].copy_from_slice(&[5, 0, 9, 0]);
        let reference = Reference::decode(&bytes).unwrap();
        let a = &bytes[start..start + 8];
        let b = &bytes[second..second + 8];
        assert!(reference.matches([a, b]));
        assert!(!reference.matches([b, a]));
        assert!(!reference.matches([a, a]));
        assert!(!reference.matches([a, &b[..4]]));
    }
}
