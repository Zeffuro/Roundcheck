use super::*;
use crate::message_timer::MessageTimer;
use std::time::Instant;

pub(crate) struct Pacer(MessageTimer);

impl Pacer {
    pub(crate) fn new() -> Self {
        Self(MessageTimer::new())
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
                self.0.wait(delay);
            }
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
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}
