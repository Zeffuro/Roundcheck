use super::{Game, Result, pad, progress, queue};
use crate::retail::{game_pid, placement, target::Window};
use std::{
    env,
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::Threading::CREATE_NO_WINDOW,
    UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
};

pub(super) struct Launcher(Child);

impl Drop for Launcher {
    fn drop(&mut self) {
        // Only the launcher belongs to us. Steam and the game can outlive it.
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            if let Err(error) = self.0.kill() {
                eprintln!("Could not stop the direct launcher. {error}");
                return;
            }
            if let Err(error) = self.0.wait() {
                eprintln!("Could not wait for the direct launcher. {error}");
            }
        }
    }
}

pub(super) fn start(
    slot: &queue::Slot,
    timeout: Duration,
    game_audio: bool,
    full_hd: bool,
) -> Result<(Game, Launcher)> {
    if game_pid()?.is_some() {
        return Err("Close Strive before direct playback or select the menu route.".into());
    }
    let exe = env::current_exe()?;
    let dir = exe.parent().ok_or("Missing companion directory")?;
    let launcher = dir.join("roundcheck-launcher.exe");
    let module = dir.join("roundcheck_direct.dll");
    for path in [&launcher, &module] {
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("Put the optional Roundcheck launcher and DLL beside companion.exe or select the menu route.".into());
        }
    }
    pad::check()?;
    slot.unchanged()?;
    progress::stage("Starting an offline replay through Roundcheck Direct.");
    let mut command = Command::new(launcher);
    command
        .arg(&slot.path)
        .arg(module)
        .args(game_audio.then_some("--game-audio"))
        .args(full_hd.then_some("--full-hd"))
        .current_dir(dir);
    let (pid, launcher) = launch(&mut command, timeout)?;
    let game = Game::attach()?;
    pad::check()?;
    if unsafe { windows_sys::Win32::System::Threading::GetProcessId(game.handle.0) } != pid {
        return Err("Direct playback process changed.".into());
    }
    Ok((game, launcher))
}

fn launch(command: &mut Command, timeout: Duration) -> Result<(u32, Launcher)> {
    pad::check()?;
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut launcher = Launcher(child);
    let stdout = launcher.0.stdout.take().ok_or("Missing launcher output")?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::Builder::new().spawn(move || {
        for line in BufReader::new(stdout)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Some(pid) = line
                .strip_prefix("Offline replay process ")
                .and_then(|n| n.parse::<u32>().ok())
            {
                let _ = tx.send(pid);
                break;
            }
        }
    })?;
    let start = Instant::now();
    loop {
        pad::check()?;
        if let Ok(pid) = rx.try_recv() {
            return Ok((pid, launcher));
        }
        if launcher.0.try_wait()?.is_some() {
            return Err(
                "Direct launcher failed. Check the launcher version, game build and Steam.".into(),
            );
        }
        if start.elapsed() >= timeout {
            return Err("Timed out waiting for direct playback. Strive may still be open.".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

pub(super) fn close(game: &Game, battle: (usize, usize), window: Window) -> Result<()> {
    if game.battle()? != Some(battle) {
        return Err("The replay scene changed. Leaving Strive open.".into());
    }
    if !placement::offscreen(&window)? || Window::find(game)?.0 != window.0 {
        return Err("The offline window moved. Leaving Strive open.".into());
    }
    if unsafe { PostMessageW(window.0, WM_CLOSE, 0, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    progress::stage("Waiting for the offline Strive window to close.");
    let start = Instant::now();
    while game_pid()?.is_some() {
        if start.elapsed() > Duration::from_secs(20) {
            return Err("Strive is still running.".into());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retail::Handle;
    use std::{io::Write, process};
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    fn fixture(role: &str) -> Command {
        let mut command = Command::new(env::current_exe().unwrap());
        let module = module_path!().split_once("::").unwrap().1;
        command
            .args([
                "--exact",
                &format!("{module}::desktop_disconnect_during_direct_startup"),
                "--nocapture",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .env("ROUNDCHECK_STARTUP_FIXTURE", role);
        command
    }

    fn companion(ready: bool) {
        pad::listen_parent();
        let mut command = fixture(if ready { "ready" } else { "waiting" });
        let start = Instant::now();
        let limit = Duration::from_secs(8);
        let result = launch(&mut command, limit);
        let _launcher = if ready {
            let (pid, launcher) = result.unwrap();
            assert_eq!(pid, 42);
            eprintln!("{}", launcher.0.id());
            while pad::check().is_ok() {
                assert!(start.elapsed() < limit);
                thread::sleep(Duration::from_millis(10));
            }
            Some(launcher)
        } else {
            assert_eq!(result.err().unwrap().to_string(), "Stopped by user");
            None
        };
        assert!(writeln!(std::io::stdout(), "probe").is_err());
        assert!(writeln!(std::io::stderr(), "probe").is_err());
        progress::stage("Recording stopped");
        println!("Observation ID test");
        eprintln!("Roundcheck: Stopped by user");
    }

    #[test]
    fn desktop_disconnect_during_direct_startup() {
        match env::var("ROUNDCHECK_STARTUP_FIXTURE").as_deref() {
            Ok("waiting") => {
                eprintln!("{}", process::id());
                thread::sleep(Duration::from_secs(15));
            }
            Ok("ready") => {
                println!("\nOffline replay process 42");
                thread::sleep(Duration::from_secs(15));
            }
            Ok(role) => {
                companion(role == "after");
                // The test runner also writes to the disconnected stdout.
                process::exit(0);
            }
            Err(_) => {
                for phase in ["before", "after"] {
                    let mut owner = fixture(phase)
                        .env("ROUNDCHECK_PARENT_PIPE", "1")
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .unwrap();
                    let mut pid = String::new();
                    BufReader::new(owner.stderr.take().unwrap())
                        .read_line(&mut pid)
                        .unwrap();
                    let pid = pid.trim().parse().unwrap();
                    let launcher = Handle(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) });
                    assert!(!launcher.0.is_null());
                    assert_eq!(unsafe { WaitForSingleObject(launcher.0, 0) }, WAIT_TIMEOUT);
                    drop(owner.stdout.take());
                    drop(owner.stdin.take());
                    assert!(owner.wait().unwrap().success(), "{phase} PID handoff");
                    assert_eq!(unsafe { WaitForSingleObject(launcher.0, 0) }, WAIT_OBJECT_0);
                }
            }
        }
    }
}
