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

mod startup;
use startup::Startup;

pub(super) struct Playback<'a> {
    pub launcher: &'a mut Launcher,
    pub window: &'a Window,
}

pub(super) struct Launcher(Child, Option<Startup>);

impl Launcher {
    pub(super) fn protect(&mut self) -> Result<()> {
        if let Some(startup) = &mut self.1 {
            startup.poll()?;
        }
        Ok(())
    }

    pub(super) fn advance(&mut self, window: &Window, clock: [u32; 2]) -> Result<()> {
        if let Some(startup) = &mut self.1
            && startup.advance(window, clock)?
        {
            self.1 = None;
        }
        Ok(())
    }
}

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
    path: &std::path::Path,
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
    let (pid, launcher) = launch(&mut command, timeout, |pid| {
        if game_pid()? != Some(pid) {
            return Err("Unexpected direct startup process.".into());
        }
        Game::open_process(pid, path)
    })?;
    let game = Game::attach()?;
    pad::check()?;
    if unsafe { windows_sys::Win32::System::Threading::GetProcessId(game.handle.0) } != pid {
        return Err("Direct playback process changed.".into());
    }
    Ok((game, launcher))
}

fn launch(
    command: &mut Command,
    timeout: Duration,
    verify: impl Fn(u32) -> Result<crate::retail::Handle>,
) -> Result<(u32, Launcher)> {
    pad::check()?;
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut launcher = Launcher(child, None);
    let stdout = launcher.0.stdout.take().ok_or("Missing launcher output")?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::Builder::new().spawn(move || {
        for line in BufReader::new(stdout)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Some(pid) = line.strip_prefix("Offline startup process ") {
                let _ = tx.send((false, pid.parse::<u32>()));
            } else if let Some(pid) = line.strip_prefix("Offline replay process ") {
                let _ = tx.send((true, pid.parse::<u32>()));
                break;
            }
        }
    })?;
    let start = Instant::now();
    loop {
        pad::check()?;
        if let Ok((ready, pid)) = rx.try_recv() {
            let pid = pid?;
            if ready {
                let startup = launcher.1.as_ref().ok_or("Update the direct launcher alongside the companion. Missing startup notification.")?;
                if startup.pid() != pid {
                    return Err("Direct playback process changed.".into());
                }
                return Ok((pid, launcher));
            }
            if launcher.1.is_some() || pid == 0 {
                return Err("Unexpected direct startup process.".into());
            }
            launcher.1 = Some(Startup::new(pid, verify(pid)?));
        }
        launcher.protect()?;
        if launcher.0.try_wait()?.is_some() {
            return Err(
                "Direct launcher failed. Check the launcher version, game build and Steam.".into(),
            );
        }
        if start.elapsed() >= timeout {
            return Err("Timed out waiting for direct playback. Strive may still be open.".into());
        }
        if let Some(startup) = &launcher.1 {
            startup.wait();
        } else {
            thread::sleep(Duration::from_millis(25));
        }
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
        let result = launch(&mut command, limit, |pid| {
            Game::open_process(pid, &env::current_exe()?.canonicalize()?)
        });
        let _launcher = if ready {
            let (pid, launcher) = result.unwrap();
            assert_eq!(pid, launcher.0.id());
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
                println!("\nOffline startup process {}", process::id());
                println!("Offline replay process {}", process::id());
                thread::sleep(Duration::from_secs(15));
            }
            Ok("legacy") => {
                println!("Offline replay process 42");
                thread::sleep(Duration::from_secs(8));
            }
            Ok(role) => {
                companion(role == "after");
                // The test runner also writes to the disconnected stdout.
                process::exit(0);
            }
            Err(_) => {
                let legacy = launch(
                    &mut fixture("legacy"),
                    Duration::from_secs(8),
                    |_| unreachable!(),
                );
                assert!(
                    legacy
                        .err()
                        .unwrap()
                        .to_string()
                        .contains("startup notification")
                );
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
