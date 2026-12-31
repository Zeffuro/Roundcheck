use super::{Game, Result, target::Window};
use std::{
    io,
    mem::size_of,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
    UI::WindowsAndMessaging::{
        GetWindowRect, HWND_BOTTOM, IsIconic, MONITORINFOF_PRIMARY, SW_SHOWMINNOACTIVE,
        SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
        ShowWindowAsync,
    },
};

fn displays() -> Result<Vec<MONITORINFO>> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return 0;
        }
        unsafe { (*(data as *mut Vec<MONITORINFO>)).push(info) };
        1
    }
    let mut list = Vec::new();
    if unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            std::ptr::addr_of_mut!(list) as LPARAM,
        )
    } == 0
        || list.is_empty()
    {
        return Err("Display layout unavailable".into());
    }
    Ok(list)
}

fn destination(mode: &str, screens: &[MONITORINFO], rect: RECT) -> Result<(i32, i32)> {
    if mode == "headless" {
        let right = screens
            .iter()
            .map(|s| s.rcMonitor.right)
            .max()
            .ok_or("Missing display")?;
        return Ok((right + 64, 0));
    }
    let secondary = match mode {
        "secondary" => true,
        "normal" => false,
        _ => return Err("Expected status, secondary, normal, headless or minimized".into()),
    };
    let display = screens
        .iter()
        .filter(|s| (s.dwFlags & MONITORINFOF_PRIMARY == 0) == secondary)
        .max_by_key(|s| s.rcMonitor.left)
        .ok_or("Requested display unavailable")?;
    let screen = display.rcMonitor;
    let dx = screen.right - screen.left - (rect.right - rect.left);
    let dy = screen.bottom - screen.top - (rect.bottom - rect.top);
    Ok((screen.left + dx.max(0) / 2, screen.top + dy.max(0) / 2))
}

fn bounds(window: &Window) -> Result<RECT> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window.0, &mut rect) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(rect)
}

pub(super) fn offscreen(window: &Window) -> Result<bool> {
    let rect = bounds(window)?;
    Ok(displays()?.iter().all(|s| rect.left >= s.rcMonitor.right))
}

fn wait_iconic(window: &Window, minimized: bool) -> Result<()> {
    let start = Instant::now();
    while (unsafe { IsIconic(window.0) } != 0) != minimized {
        if start.elapsed() > Duration::from_secs(2) {
            return Err("GGST did not change window state".into());
        }
        thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

fn move_to(window: &Window, x: i32, y: i32) -> Result<()> {
    if unsafe {
        SetWindowPos(
            window.0,
            HWND_BOTTOM,
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub struct PlaybackWindow<'a> {
    game: &'a Game,
    window: Window,
    destination: (i32, i32),
    restore: Option<(i32, i32)>,
}

impl<'a> PlaybackWindow<'a> {
    pub fn prepare(game: &'a Game, mode: Option<&str>) -> Result<Option<Self>> {
        match mode {
            Some("secondary") => position(game, "secondary")?,
            Some("headless") => {
                let window = Window::find(game)?;
                let destination = destination("headless", &displays()?, bounds(&window)?)?;
                return Ok(Some(Self {
                    game,
                    window,
                    destination,
                    restore: None,
                }));
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn hide_if_background(&mut self) -> Result<()> {
        if self.restore.is_some()
            || !self.window.background()
            || unsafe { IsIconic(self.window.0) } != 0
        {
            return Ok(());
        }
        if Window::find(self.game)?.0 != self.window.0 {
            return Err("GGST window changed before playback".into());
        }
        let rect = bounds(&self.window)?;
        if self.window.background() {
            move_to(&self.window, self.destination.0, self.destination.1)?;
            self.restore = Some((rect.left, rect.top));
        }
        Ok(())
    }
}

fn restore_needed(current: (i32, i32), original: (i32, i32), target: (i32, i32)) -> bool {
    // The asynchronous hide can still be queued when playback stops.
    current == target || current == original
}

impl Drop for PlaybackWindow<'_> {
    fn drop(&mut self) {
        let Some((x, y)) = self.restore else { return };
        if Window::find(self.game).is_ok_and(|w| w.0 == self.window.0)
            && bounds(&self.window)
                .is_ok_and(|r| restore_needed((r.left, r.top), (x, y), self.destination))
            && move_to(&self.window, x, y).is_err()
        {
            eprintln!("Could not restore GGST. Use companion window normal.");
        }
    }
}

pub fn place(mode: &str) -> Result<()> {
    position(&Game::attach()?, mode)
}

fn position(game: &Game, mode: &str) -> Result<()> {
    let window = Window::find(game)?;
    let background = window.background();
    if mode == "minimized" {
        unsafe { ShowWindowAsync(window.0, SW_SHOWMINNOACTIVE) };
        wait_iconic(&window, true)?;
    } else if mode != "status" {
        let screens = displays()?;
        destination(mode, &screens, bounds(&window)?)?;
        if unsafe { IsIconic(window.0) } != 0 {
            unsafe { ShowWindowAsync(window.0, SW_SHOWNOACTIVATE) };
            wait_iconic(&window, false)?;
        }
        let (x, y) = destination(mode, &screens, bounds(&window)?)?;
        if Window::find(game)?.0 != window.0 {
            return Err("GGST window changed".into());
        }
        move_to(&window, x, y)?;
        let start = Instant::now();
        loop {
            let rect = bounds(&window)?;
            if (rect.left, rect.top) == (x, y) {
                break;
            }
            if start.elapsed() > Duration::from_secs(2) {
                return Err("GGST did not accept the requested position".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    let rect = bounds(&window)?;
    println!(
        "GGST at ({}, {}), {} x {}, minimized {}, background {}.",
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
        unsafe { IsIconic(window.0) } != 0,
        window.background()
    );
    if background && !window.background() {
        return Err("GGST became active during placement.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_covers_pending_moves_but_respects_manual_repositioning() {
        let start = (2560, 174);
        let target = (4544, 0);
        assert!(restore_needed(start, start, target));
        assert!(restore_needed(target, start, target));
        assert!(!restore_needed((100, 200), start, target));
    }

    #[test]
    fn uses_actual_desktop_edges_and_never_falls_back_to_primary() {
        let screen = |left, top, primary| MONITORINFO {
            rcMonitor: RECT {
                left,
                top,
                right: left + 1920,
                bottom: top + 1080,
            },
            dwFlags: primary,
            ..Default::default()
        };
        let screens = [screen(-1920, 330, 0), screen(0, 0, 1), screen(2560, 174, 0)];
        let game = RECT {
            left: 100,
            top: 200,
            right: 2020,
            bottom: 1280,
        };
        assert_eq!(destination("headless", &screens, game).unwrap(), (4544, 0));
        assert_eq!(
            destination("secondary", &screens, game).unwrap(),
            (2560, 174)
        );
        assert_eq!(destination("normal", &screens, game).unwrap(), (0, 0));
        assert!(destination("secondary", &screens[1..2], game).is_err());
    }
}
