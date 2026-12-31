use super::Result;
use std::{env, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, process::Command};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, HWND_BOTTOM, IsWindowVisible,
        SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    },
};

pub struct Launch {
    game: PathBuf,
    lowered: bool,
}

impl Launch {
    pub fn start() -> Result<Self> {
        Self::for_playback(false, 0)
    }

    pub fn for_playback(game_audio: bool, height: u32) -> Result<Self> {
        let root =
            PathBuf::from(env::var_os("ProgramFiles(x86)").ok_or("Steam directory unavailable")?)
                .join("Steam");
        let game = root
            .join(r"steamapps\common\GUILTY GEAR STRIVE\RED\Binaries\Win64\GGST-Win64-Shipping.exe")
            .canonicalize()?;
        let mut launch = Self {
            game,
            lowered: false,
        };
        if launch.window().is_some() {
            return Err("GGST is already open. Omit --launch to leave its window alone.".into());
        }
        Command::new(root.join("steam.exe"))
            .args(["-applaunch", "1384160", "-windowed"])
            .args(match height {
                1080 => ["-ResX=1920", "-ResY=1080"],
                720 => ["-ResX=1280", "-ResY=720"],
                _ => ["-ResX=960", "-ResY=540"],
            })
            .args((!game_audio).then_some("-nosound"))
            .spawn()?;
        Ok(launch)
    }

    pub fn ready(&mut self) -> bool {
        self.window().is_some()
    }
    fn window(&mut self) -> Option<HWND> {
        struct Search<'a> {
            game: &'a PathBuf,
            window: Option<HWND>,
        }
        unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
            // EnumWindows calls synchronously while the stack search is alive.
            let search = unsafe { &mut *(data as *mut Search<'_>) };
            if unsafe { IsWindowVisible(window) } == 0 {
                return 1;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            let mut class = [0u16; 64];
            let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
            if length <= 0
                || !class[..length as usize]
                    .iter()
                    .copied()
                    .eq("UnrealWindow".encode_utf16())
            {
                return 1;
            }
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                return 1;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
            unsafe { CloseHandle(handle) };
            if ok != 0 {
                let path = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                if path.file_name() == search.game.file_name()
                    && path.canonicalize().as_ref().ok() == Some(search.game)
                {
                    search.window = Some(window);
                    return 0;
                }
            }
            1
        }
        let mut search = Search {
            game: &self.game,
            window: None,
        };
        unsafe { EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as LPARAM) };
        search.window
    }
    pub fn background(&mut self) {
        if !self.lowered
            && let Some(hwnd) = self.window()
        {
            self.lowered = unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
                )
            } != 0;
            if self.lowered {
                println!("Requested background placement for the GGST window.")
            }
        }
    }
}
