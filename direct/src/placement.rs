use super::desktop_right;
use std::{
    cell::Cell,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::*,
    },
};

pub(super) fn initial_position() -> (i32, i32) {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
    let bottom =
        unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    launch_point(desktop_right(), bottom, |rect| unsafe {
        !MonitorFromRect(rect, MONITOR_DEFAULTTONULL).is_null()
    })
}

fn launch_point(right: i32, bottom: i32, intersects: impl FnOnce(&RECT) -> bool) -> (i32, i32) {
    // Unreal can recenter positions outside the virtual desktop. Prefer a gap beyond the monitors.
    let corner = RECT {
        left: right - 112,
        top: bottom - 112,
        right,
        bottom,
    };
    if !intersects(&corner) {
        (right - 48, bottom - 48)
    } else {
        (right + 64, 0)
    }
}

thread_local! {
    static OWNER: Cell<u32> = const { Cell::new(0) };
    static DEFERRED: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn position(window: HWND, pid: u32, allow_hidden: bool) -> Option<bool> {
    let mut owner = 0;
    let mut class = [0; 64];
    let mut bounds = RECT::default();
    unsafe {
        GetWindowThreadProcessId(window, &mut owner);
        if pid == 0 || owner != pid || GetAncestor(window, GA_ROOT) != window {
            return None;
        }
        let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        if !class[..len as usize]
            .iter()
            .copied()
            .eq("UnrealWindow".encode_utf16())
        {
            return None;
        }
        let right = desktop_right();
        if GetWindowRect(window, &mut bounds) != 0 && bounds.left >= right {
            return Some(true);
        }
        // Give the companion time to clip the window before queuing position changes.
        if !allow_hidden && IsWindowVisible(window) == 0 {
            if OWNER.get() == pid && DEFERRED.get().is_none() {
                DEFERRED.set(Some(Instant::now()));
            }
            return Some(false);
        }
        SetWindowPos(
            window,
            HWND_BOTTOM,
            right + 64,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
        );
        Some(false)
    }
}

pub(super) fn move_offscreen(pid: u32) -> bool {
    place_windows(pid, false)
}

fn place_windows(pid: u32, allow_hidden: bool) -> bool {
    struct Search {
        pid: u32,
        allow_hidden: bool,
        found: bool,
        placed: bool,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        if let Some(ok) = position(window, search.pid, search.allow_hidden) {
            search.found = true;
            search.placed &= ok;
        }
        1
    }
    let mut search = Search {
        pid,
        allow_hidden,
        found: false,
        placed: true,
    };
    unsafe {
        EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as isize);
    }
    search.found && search.placed
}

pub(super) struct Guard {
    active: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Guard {
    pub fn watch(pid: u32) -> Option<Self> {
        if pid == 0 {
            return None;
        }
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        let worker = thread::Builder::new()
            .name("window placement".into())
            .spawn(move || {
                OWNER.set(pid);
                // Out-of-context events keep placement responsive while the launcher waits for the scene.
                let hooks = [
                    EVENT_OBJECT_CREATE,
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_LOCATIONCHANGE,
                ]
                .map(|event| unsafe {
                    SetWinEventHook(
                        event,
                        event,
                        null_mut(),
                        Some(changed),
                        pid,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    )
                });
                move_offscreen(pid);
                while running.load(Ordering::Acquire) {
                    let mut msg = MSG::default();
                    unsafe {
                        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 50, QS_ALLINPUT);
                        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                            DispatchMessageW(&msg);
                        }
                    }
                    if DEFERRED
                        .get()
                        .is_some_and(|start| start.elapsed() >= Duration::from_millis(40))
                    {
                        DEFERRED.set(None);
                        place_windows(pid, true);
                    }
                }
                for hook in hooks {
                    if !hook.is_null() {
                        unsafe {
                            UnhookWinEvent(hook);
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            active,
            worker: Some(worker),
        })
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if window.is_null() || object != OBJID_WINDOW || child != 0 {
        return;
    }
    // A replacement window can be created before the old one leaves the window list.
    position(window, OWNER.get(), false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::{Win32::System::LibraryLoader::GetModuleHandleW, w};
    #[test]
    fn uses_only_clear_corners_with_room_for_window_borders() {
        let point = |edge| launch_point(4480, 1440, |r| r.left < 2560 || r.top < edge);
        assert_eq!(point(1254), (4432, 1392));
        assert_eq!(point(1360), (4544, 0));
        assert_eq!(point(1440), (4544, 0));
        assert_eq!(launch_point(1920, 1080, |_| true), (1984, 0));
    }

    #[test]
    fn corrects_repositioning_of_hidden_owned_window() {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: w!("UnrealWindow"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let w = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("Placement test"),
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
            assert_eq!(IsWindowVisible(w), 0);
            let pid = std::process::id();
            assert_eq!(position(w, pid, false), Some(false));
            let mut initial = RECT::default();
            GetWindowRect(w, &mut initial);
            assert_eq!(initial.left, 12);
            let guard = Guard::watch(pid).unwrap();
            let other = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("Replacement"),
                WS_POPUP,
                30,
                30,
                160,
                90,
                null_mut(),
                null_mut(),
                instance,
                std::ptr::null(),
            );
            assert!(!other.is_null());
            assert!(position(other, 0, true).is_none());
            assert!(position(other, pid + 1, true).is_none());
            let mut other_bounds = RECT::default();
            let start = Instant::now();
            let mut last = Instant::now();
            let mut bounds = RECT::default();
            while start.elapsed() < Duration::from_secs(3) {
                if last.elapsed() >= Duration::from_millis(100) {
                    SetWindowPos(
                        w,
                        null_mut(),
                        20 + start.elapsed().as_millis() as i32 % 100,
                        10,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                    );
                    last = Instant::now();
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                GetWindowRect(w, &mut bounds);
                GetWindowRect(other, &mut other_bounds);
                if bounds.left >= crate::desktop_right() && other_bounds.left >= desktop_right() {
                    break;
                }
                thread::sleep(Duration::from_millis(3));
            }
            drop(guard);
            assert_eq!(IsWindowVisible(w), 0);
            assert_eq!(IsWindowVisible(other), 0);
            DestroyWindow(other);
            DestroyWindow(w);
            UnregisterClassW(class.lpszClassName, instance);
            assert!(other_bounds.left >= desktop_right());
            assert!(
                bounds.left >= crate::desktop_right(),
                "Hidden window stayed at {}",
                bounds.left
            );
        }
    }
}
