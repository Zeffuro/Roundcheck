use super::{Game, Result};
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use vigem_client::{Client, TargetId, XGamepad, Xbox360Wired};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};

static CANCEL: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn cancel(kind: u32) -> i32 {
    if matches!(kind, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        CANCEL.store(true, Ordering::Relaxed);
        return 1;
    }
    0
}

pub fn listen() -> Result<()> {
    if unsafe { SetConsoleCtrlHandler(Some(cancel), 1) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn listen_parent() {
    if std::env::var_os("ROUNDCHECK_PARENT_PIPE").is_some() {
        thread::spawn(|| {
            use std::io::Read;
            let _ = io::stdin().read_exact(&mut [0u8]);
            CANCEL.store(true, Ordering::Relaxed);
        });
    }
}

pub fn check() -> Result<()> {
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Stopped by user".into());
    }
    Ok(())
}

pub fn available() -> bool {
    Client::connect().is_ok()
}

fn pause(ms: u64) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        check()?;
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

pub struct Pad(Xbox360Wired<Client>);

impl Pad {
    pub fn check_right(game: &Game, window: &super::target::Window) -> Result<()> {
        let mut target = Xbox360Wired::new(Client::connect()?, TargetId::XBOX360_WIRED);
        target.plugin()?;
        let mut pad = Self(target);
        pad.0.wait_ready()?;
        listen()?;
        println!("System-wide D-pad Right in three seconds. Ctrl+C cancels.");
        pause(3000)?;
        if !window.background() || !matches!(game.mode()?, Some((_, 0xe))) {
            return Err("GGST left its background main menu. No buttons sent.".into());
        }
        check()?;
        pad.0.update(&XGamepad {
            buttons: vigem_client::XButtons!(RIGHT),
            ..Default::default()
        })?;
        pause(80)?;
        pad.0.update(&XGamepad::default())?;
        pause(400)
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        let _ = self.0.update(&XGamepad::default());
        let _ = self.0.unplug();
        unsafe { SetConsoleCtrlHandler(Some(cancel), 0) };
    }
}
