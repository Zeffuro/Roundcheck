mod playback;
use super::{Game, Result, game_pid, name, pad, queue, snapshot};
use playback::Playback;
use std::{
    fs::File,
    io::BufReader,
    mem::size_of,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    Diagnostics::ToolHelp::{MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE},
    Pipes::WaitNamedPipeW,
};

const EXE: &str = "GGSTheater.exe";
const DLL: &str = "GGSTheater.dll";
const RELEASE: [(&str, &str); 2] = [
    (
        EXE,
        "2a0cf5a8e834a1d5be42165f9c51d8120e4d3cab0bbe07ea536f52f339bc832e",
    ),
    (
        DLL,
        "7dd8d44aa0f73fb81876a2b47be51c2a6f7ef72c5d818ab85e7e66fe3969177f",
    ),
];

fn idle(mode: Option<(usize, u8)>) -> bool {
    matches!(mode, Some((_, 0xe)))
}

fn check_session(dir: &Path) -> Result<()> {
    let Some(pid) = game_pid()? else {
        return Ok(());
    };
    let modules = snapshot(TH32CS_SNAPMODULE, pid)?;
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Module32FirstW(modules.0, &mut entry) };
    while more != 0 {
        if name(&entry.szModule) == DLL
            && Path::new(&name(&entry.szExePath)).canonicalize()? == dir.join(DLL).canonicalize()?
        {
            let game = Game::attach()?;
            if !idle(game.mode()?) {
                return Err("Return to the main menu before starting another replay".into());
            }
            let pipe = windows_sys::w!(r"\\.\pipe\GGSTheater");
            if unsafe { WaitNamedPipeW(pipe, 100) } == 0
                || game_pid()? != Some(pid)
                || !idle(game.mode()?)
            {
                return Err("GGSTheater is not ready to accept a replay".into());
            }
            return Ok(());
        }
        more = unsafe { Module32NextW(modules.0, &mut entry) };
    }
    Err("GGST is already open without this GGSTheater installation. Close GGST normally and retry play.".into())
}

fn command(dir: &Path, save: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(dir.join(EXE));
    cmd.current_dir(dir)
        .arg(save)
        .args(["--no-record", "--window", mode])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    cmd
}

fn complete<T>(
    exit: Option<T>,
    reader: &thread::JoinHandle<std::io::Result<Playback>>,
) -> Option<T> {
    exit.filter(|_| reader.is_finished())
}

fn monitor(mut cmd: Command, timeout: Duration) -> Result<()> {
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().unwrap();
    let progress = thread::spawn(move || Playback::read(BufReader::new(stdout)));
    let start = Instant::now();
    loop {
        let exit = child.try_wait()?;
        if let Some(exit) = complete(exit, &progress) {
            let state = progress.join().map_err(|_| "Playback reader stopped")??;
            if state == Playback::Incompatible {
                return Err("GGSTheater could not initialize with this GGST session. Check the game version and restart from a closed game.".into());
            }
            if !exit.success() || !matches!(state, Playback::Finished(_)) {
                return Err(format!("GGSTheater {exit}, playback {state:?}. Check its latest work folder for details.").into());
            }
            return Ok(());
        }
        if pad::check().is_err() || start.elapsed() >= timeout {
            // The launcher only monitors the submitted job. GGST owns playback.
            if exit.is_none() {
                child.kill()?;
                child.wait()?;
            }
            return Err("Stopped waiting for GGSTheater. GGST may continue playback.".into());
        }
        thread::sleep(Duration::from_millis(40));
    }
}

pub fn play(slot: &queue::Slot, dir: &Path, mode: &str, timeout: Duration) -> Result<()> {
    let dir = dir.canonicalize().map_err(|_| "Install GGSTheater v1.1 in %LOCALAPPDATA%\\Roundcheck\\GGSTheater or set --theater DIR")?;
    for (file, hash) in RELEASE {
        if queue::digest(&queue::read(&dir.join(file), 4 * 1024 * 1024)?) != hash {
            return Err(format!("Expected the official GGSTheater v1.1 {file}").into());
        }
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".roundcheck-play"))?;
    lock.try_lock()
        .map_err(|_| "Another playback request is in progress")?;
    pad::listen()?;
    check_session(&dir)?;
    slot.unchanged()?;
    pad::check()?;
    println!("Playing {} with GGSTheater, recording off.", slot.name());
    let result = monitor(command(&dir, &slot.path, mode), timeout);
    slot.unchanged()?;
    result?;
    println!(
        "{} reached the replay end. No verified capture assigned.",
        slot.name()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_exit_with_open_output_keeps_polling() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = thread::spawn(move || {
            receiver.recv().unwrap();
            Ok(Playback::Waiting)
        });
        assert!(complete(Some(0), &reader).is_none());
        sender.send(()).unwrap();
        reader.join().unwrap().unwrap();
    }

    #[test]
    fn reuse_requires_main_menu_even_when_battle_state_is_missing() {
        assert!(idle(Some((1, 0xe))));
        for mode in [None, Some((1, 0x17)), Some((1, 0x16)), Some((1, 0x8))] {
            assert!(!idle(mode));
        }
    }

    #[test]
    fn exact_local_path_and_recording_disabled() {
        let path = r"C:\Saved Games\42\REP044.sav";
        let cmd = command(Path::new(r"C:\My Theater"), Path::new(path), "headless");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [path, "--no-record", "--window", "headless"]
        );
    }
}
