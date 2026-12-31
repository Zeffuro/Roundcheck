use super::move_offscreen;
use std::{
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::*,
    },
};

thread_local! { static OWNER: std::cell::Cell<u32> = const {std::cell::Cell::new(0)}; }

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
                while running.load(Ordering::Acquire) {
                    let mut msg = MSG::default();
                    unsafe {
                        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 50, QS_ALLINPUT);
                        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                            DispatchMessageW(&msg);
                        }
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
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    if pid != 0 && OWNER.get() == pid {
        move_offscreen(pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::{
        Win32::{Foundation::RECT, System::LibraryLoader::GetModuleHandleW},
        w,
    };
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
            let guard = Guard::watch(std::process::id()).unwrap();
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
                while PeekMessageW(&mut msg, w, 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                GetWindowRect(w, &mut bounds);
                if bounds.left >= crate::desktop_right() {
                    break;
                }
                thread::sleep(Duration::from_millis(3));
            }
            drop(guard);
            assert_eq!(IsWindowVisible(w), 0);
            DestroyWindow(w);
            UnregisterClassW(class.lpszClassName, instance);
            assert!(
                bounds.left >= crate::desktop_right(),
                "Hidden window stayed at {}",
                bounds.left
            );
        }
    }
}
