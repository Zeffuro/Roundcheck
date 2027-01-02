use super::{Game, Result};
use std::{io, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::{GetExitCodeProcess, GetProcessId},
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW, SetForegroundWindow, WM_KEYDOWN, WM_KEYUP,
    },
};

pub struct Window(pub(super) HWND);

fn matches_game(window: HWND, pid: u32) -> bool {
    belongs_to_game(window, pid) && unsafe { IsWindowVisible(window) } != 0
}

pub(super) fn belongs_to_game(window: HWND, pid: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    if pid == 0 || owner != pid {
        return false;
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(window, buf.as_mut_ptr(), buf.len() as i32) };
    len > 0
        && buf[..len as usize]
            .iter()
            .copied()
            .eq("UnrealWindow".encode_utf16())
}

fn key_message(key: u8, scan: u8, released: bool) -> (u32, usize, isize) {
    let flags = (u32::from(scan) << 16) | 1u32 | if released { 0xc0000000 } else { 0 };
    (
        if released { WM_KEYUP } else { WM_KEYDOWN },
        key as usize,
        flags as isize,
    )
}

impl Window {
    pub fn find(game: &Game) -> Result<Self> {
        Self::for_pid(unsafe { GetProcessId(game.handle.0) })
    }

    pub(super) fn for_pid(pid: u32) -> Result<Self> {
        struct Search {
            pid: u32,
            found: Vec<HWND>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
            // The search lives for the synchronous EnumWindows call.
            let search = unsafe { &mut *(data as *mut Search) };
            if matches_game(hwnd, search.pid) {
                search.found.push(hwnd)
            }
            1
        }
        let mut search = Search {
            pid,
            found: Vec::new(),
        };
        unsafe { EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as LPARAM) };
        let [hwnd] = search.found.as_slice() else {
            return Err("Expected exactly one visible GGST game window".into());
        };
        Ok(Self(*hwnd))
    }

    pub fn background(&self) -> bool {
        unsafe { GetForegroundWindow() != self.0 }
    }

    pub fn foreground(&self) -> Result<()> {
        if self.background() {
            unsafe { SetForegroundWindow(self.0) };
            thread::sleep(Duration::from_millis(400));
        }
        if self.background() {
            return Err("Bring Strive to the foreground to play this replay.".into());
        }
        Ok(())
    }

    pub fn next_tab(&self, game: &Game) -> Result<()> {
        self.menu_key(game, b'D', 0x20)
    }

    pub fn menu_key(&self, game: &Game, key: u8, scan: u8) -> Result<()> {
        for released in [false, true] {
            let mut status = 0;
            if unsafe { GetExitCodeProcess(game.handle.0, &mut status) } == 0
                || status != 259
                || !matches_game(self.0, unsafe { GetProcessId(game.handle.0) })
            {
                return Err("GGST window changed. Stopping.".into());
            }
            let (msg, vk, bits) = key_message(key, scan, released);
            if unsafe { PostMessageW(self.0, msg, vk, bits) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            if !released {
                thread::sleep(Duration::from_millis(80))
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn next_tab_has_paired_window_messages() {
        assert_eq!(key_message(b'D', 0x20, false), (WM_KEYDOWN, 68, 0x00200001));
        assert_eq!(key_message(b'D', 0x20, true), (WM_KEYUP, 68, 0xc0200001));
    }
}
