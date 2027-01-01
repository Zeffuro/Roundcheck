use super::*;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};

pub(crate) struct Pacer(Option<OwnedHandle>);

impl Pacer {
    pub(crate) fn new() -> Self {
        let handle = unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        Self((!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    pub(crate) fn next(&self, hwnd: HWND, msg: &mut MSG) -> i32 {
        loop {
            let delay = APP.with_borrow(|a| a.as_ref()?.player.delay(Instant::now()));
            let Some(delay) = delay else {
                return unsafe { GetMessageW(msg, null_mut(), 0, 0) };
            };
            if delay.is_zero() {
                // A slow paint must not indefinitely outrank timers for exports and shutdown.
                if unsafe { PeekMessageW(msg, null_mut(), WM_TIMER, WM_TIMER, PM_REMOVE) } != 0 {
                    return i32::from(msg.message != WM_QUIT);
                }
                APP.with_borrow_mut(|state| {
                    if let Some(a) = state {
                        advance(a, hwnd);
                    }
                });
            }
            if unsafe { PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                return i32::from(msg.message != WM_QUIT);
            }
            if !delay.is_zero() {
                self.wait(delay);
            }
        }
    }

    fn wait(&self, delay: Duration) {
        // Wait for input or a single video deadline without changing the system timer resolution.
        let timeout = delay.as_millis() as u32 + 1;
        unsafe {
            if let Some(timer) = &self.0 {
                let handle = timer.as_raw_handle();
                let due = -(delay.as_nanos().div_ceil(100) as i64);
                if SetWaitableTimer(handle, &due, 0, None, null(), 0) != 0
                    && MsgWaitForMultipleObjectsEx(
                        1,
                        &handle,
                        timeout + 16,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    ) != WAIT_FAILED
                {
                    return;
                }
            }
            MsgWaitForMultipleObjectsEx(0, null(), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

fn advance(a: &mut App, hwnd: HWND) {
    let before = a.player.presentation();
    let linked = a.cursor_frame().is_some();
    a.tick_player();
    if before == a.player.presentation() {
        return;
    }
    a.sync_cursor();
    if linked != a.cursor_frame().is_some() {
        view::editor(a, hwnd);
    }
    unsafe {
        InvalidateRect(hwnd, null(), 0);
    }
}
