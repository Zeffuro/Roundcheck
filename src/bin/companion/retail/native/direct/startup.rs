use super::{Result, Window, placement};
use crate::message_timer::MessageTimer;
use crate::retail::{Handle, target::belongs_to_game};
use std::{
    io,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Graphics::Gdi::{
        CreateRectRgn, DeleteObject, GetWindowRgn, NULLREGION, RGN_ERROR, SetWindowRgn,
    },
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            DispatchMessageW, EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EnumWindows, GA_ROOT,
            GetAncestor, MSG, OBJID_WINDOW, PM_REMOVE, PeekMessageW, WINEVENT_OUTOFCONTEXT,
        },
    },
};

thread_local! { static NEW_WINDOW: std::cell::Cell<HWND> = const { std::cell::Cell::new(null_mut()) }; }

pub(super) struct Startup {
    pid: u32,
    _process: Handle,
    created: HWINEVENTHOOK,
    timer: MessageTimer,
    clipped: Vec<HWND>,
    last_clock: Option<[u32; 2]>,
    stable_since: Option<Instant>,
    deadline: Option<Instant>,
}

impl Startup {
    pub fn new(pid: u32, process: Handle) -> Self {
        unsafe extern "system" fn wake(
            _: HWINEVENTHOOK,
            _: u32,
            window: HWND,
            object: i32,
            child: i32,
            _: u32,
            _: u32,
        ) {
            if object == OBJID_WINDOW && child == 0 {
                NEW_WINDOW.set(window);
            }
        }
        let created = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_SHOW,
                null_mut(),
                Some(wake),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        Self {
            pid,
            created,
            timer: MessageTimer::new(),
            _process: process,
            clipped: Vec::new(),
            last_clock: None,
            stable_since: None,
            deadline: None,
        }
    }

    pub fn wait(&self) {
        unsafe {
            let mut msg = MSG::default();
            if self.clipped.is_empty() {
                self.timer.wait(Duration::from_micros(500));
            } else {
                self.timer.wait(Duration::from_millis(10));
            }
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn poll(&mut self) -> Result<()> {
        let new_window = NEW_WINDOW.replace(null_mut());
        if !new_window.is_null() {
            self.clip(new_window)?;
        }
        struct Search<'a> {
            startup: &'a mut Startup,
            result: Result<()>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search<'_>) };
            search.result = search.startup.clip(hwnd);
            i32::from(search.result.is_ok())
        }
        let mut search = Search {
            startup: self,
            result: Ok(()),
        };
        if unsafe { EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as LPARAM) } == 0 {
            search.result?;
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    fn clip(&mut self, hwnd: HWND) -> Result<()> {
        if !self.owns(hwnd) {
            return Ok(());
        }
        match region(hwnd)? {
            NULLREGION => return Ok(()),
            RGN_ERROR => (),
            _ => {
                self.clipped.retain(|&w| w != hwnd);
                return Ok(());
            }
        }
        unsafe {
            let empty = CreateRectRgn(0, 0, 0, 0);
            if empty.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            // Windows takes ownership only on success.
            if SetWindowRgn(hwnd, empty, 0) == 0 {
                let err = io::Error::last_os_error();
                DeleteObject(empty);
                if self.owns(hwnd) {
                    return Err(err.into());
                }
                return Ok(());
            }
        }
        if !self.clipped.contains(&hwnd) {
            self.clipped.push(hwnd);
        }
        Ok(())
    }

    fn owns(&self, hwnd: HWND) -> bool {
        belongs_to_game(hwnd, self.pid) && unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd
    }

    pub fn advance(&mut self, window: &Window, clock: [u32; 2]) -> Result<bool> {
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            return Err("Strive did not stay offscreen during startup.".into());
        }
        if self.last_clock == Some(clock) {
            return Ok(false);
        }
        self.last_clock = Some(clock);
        self.poll()?;
        let now = Instant::now();
        // Strive can recenter the window during the opening ticks.
        let opening = clock.iter().any(|&value| value < 15);
        if !opening {
            self.deadline.get_or_insert(now + Duration::from_secs(2));
        }
        if !placement::offscreen(window)? {
            self.stable_since = None;
            return Ok(false);
        }
        let since = self.stable_since.get_or_insert(now);
        if opening || now.duration_since(*since) < Duration::from_millis(100) {
            return Ok(false);
        }
        if !self.owns(window.0) || Window::for_pid(self.pid)?.0 != window.0 {
            return Err("The offline replay window changed during startup.".into());
        }
        self.restore()?;
        if Window::for_pid(self.pid)?.0 != window.0 || !placement::offscreen(window)? {
            return Err("The offline replay window moved during startup.".into());
        }
        if region(window.0)? == NULLREGION {
            return Err("The game window is still clipped. Stopped before capture.".into());
        }
        Ok(true)
    }

    fn restore(&mut self) -> Result<()> {
        let pid = self.pid;
        self.clipped.retain(|&hwnd| {
            if !belongs_to_game(hwnd, pid) || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
                return false;
            }
            match region(hwnd) {
                Ok(NULLREGION) => unsafe { SetWindowRgn(hwnd, null_mut(), 1) == 0 },
                Ok(_) => false,
                Err(_) => true,
            }
        });
        if !self.clipped.is_empty() {
            return Err("Could not restore the offline window region.".into());
        }
        Ok(())
    }
}

impl Drop for Startup {
    fn drop(&mut self) {
        if !self.created.is_null() {
            unsafe {
                UnhookWinEvent(self.created);
            }
        }
        if let Err(error) = self.restore() {
            eprintln!("{error}");
        }
    }
}

fn region(hwnd: HWND) -> io::Result<i32> {
    unsafe {
        let copy = CreateRectRgn(0, 0, 0, 0);
        if copy.is_null() {
            return Err(io::Error::last_os_error());
        }
        let kind = GetWindowRgn(hwnd, copy);
        DeleteObject(copy);
        Ok(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use windows_sys::{
        Win32::{
            Graphics::Gdi::SIMPLEREGION, System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::*,
        },
        w,
    };

    fn register() -> WNDCLASSW {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: w!("UnrealWindow"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            class
        }
    }

    #[test]
    fn restores_offscreen_window_in_another_process() {
        use std::{
            env,
            process::{self, Command},
        };
        const FIXTURE: &str = "ROUNDCHECK_WINDOW_FIXTURE";
        if env::var_os(FIXTURE).is_some() {
            unsafe {
                let class = register();
                let right =
                    GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN);
                let handle = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.lpszClassName,
                    w!("Offscreen test"),
                    WS_POPUP,
                    right + 64,
                    0,
                    160,
                    90,
                    null_mut(),
                    null_mut(),
                    class.hInstance,
                    std::ptr::null(),
                );
                assert!(!handle.is_null());
                assert!(placement::offscreen(&Window(handle)).unwrap());
                println!("\nOffline startup process {}", process::id());
                let start = Instant::now();
                let mut ready = false;
                while start.elapsed() < Duration::from_secs(12) {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                    }
                    if !ready && region(handle).unwrap() == NULLREGION {
                        ShowWindow(handle, SW_SHOWNOACTIVATE);
                        println!("Offline replay process {}", process::id());
                        ready = true;
                    }
                    thread::sleep(Duration::from_millis(2));
                }
                DestroyWindow(handle);
            }
            return;
        }
        let exe = env::current_exe().unwrap().canonicalize().unwrap();
        let mut command = Command::new(&exe);
        let module = module_path!().split_once("::").unwrap().1;
        command.env(FIXTURE, "1").args([
            "--exact",
            &format!("{module}::restores_offscreen_window_in_another_process"),
            "--nocapture",
        ]);
        let (pid, mut launcher) =
            super::super::launch(&mut command, Duration::from_secs(8), |pid| {
                super::super::Game::open_process(pid, &exe)
            })
            .unwrap();
        assert_eq!(pid, launcher.0.id());
        let window = Window::for_pid(pid).unwrap();
        assert_eq!(region(window.0).unwrap(), NULLREGION);
        launcher.advance(&window, [1; 2]).unwrap();
        thread::sleep(Duration::from_millis(105));
        launcher.advance(&window, [14, 15]).unwrap();
        assert_eq!(region(window.0).unwrap(), NULLREGION);
        launcher.advance(&window, [15; 2]).unwrap();
        assert_eq!(region(window.0).unwrap(), RGN_ERROR);
        assert!(placement::offscreen(&window).unwrap());
    }

    #[test]
    fn protects_replacement_windows_and_restores_only_owned_clips() {
        unsafe {
            let class = register();
            let instance = class.hInstance;
            let create = || {
                let w = CreateWindowExW(
                    0,
                    class.lpszClassName,
                    w!("Startup test"),
                    WS_POPUP,
                    12,
                    10,
                    160,
                    90,
                    null_mut(),
                    null_mut(),
                    instance,
                    std::ptr::null(),
                );
                assert!(!w.is_null());
                w
            };
            let first = create();
            let custom = create();
            let empty = create();
            assert_ne!(SetWindowRgn(custom, CreateRectRgn(0, 0, 45, 33), 0), 0);
            assert_ne!(SetWindowRgn(empty, CreateRectRgn(0, 0, 0, 0), 0), 0);
            assert_eq!(region(first).unwrap(), RGN_ERROR);
            let pid = std::process::id();
            let process = || {
                super::super::Game::open_process(
                    pid,
                    &std::env::current_exe().unwrap().canonicalize().unwrap(),
                )
                .unwrap()
            };
            Startup::new(pid + 1, process()).clip(first).unwrap();
            assert_eq!(region(first).unwrap(), RGN_ERROR);
            let mut guard = Startup::new(pid, process());
            guard.poll().unwrap();
            assert_eq!(region(first).unwrap(), NULLREGION);
            let replacement = create();
            guard.poll().unwrap();
            assert_eq!(region(replacement).unwrap(), NULLREGION);
            assert_ne!(SetWindowRgn(first, CreateRectRgn(0, 0, 60, 55), 0), 0);
            drop(guard);
            assert_eq!(region(first).unwrap(), SIMPLEREGION);
            assert_eq!(region(replacement).unwrap(), RGN_ERROR);
            assert_eq!(region(custom).unwrap(), SIMPLEREGION);
            assert_eq!(region(empty).unwrap(), NULLREGION);
            for w in [first, custom, empty, replacement] {
                assert_eq!(IsWindowVisible(w), 0);
                DestroyWindow(w);
            }
            UnregisterClassW(class.lpszClassName, instance);
        }
    }
}
