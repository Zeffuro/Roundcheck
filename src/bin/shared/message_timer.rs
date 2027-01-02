use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    time::Duration,
};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};

use windows_sys::Win32::{
    Foundation::WAIT_FAILED,
    UI::WindowsAndMessaging::{MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT},
};

pub(crate) struct MessageTimer(Option<OwnedHandle>);

impl MessageTimer {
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

    pub(crate) fn wait(&self, delay: Duration) {
        // Wait for input or a short deadline without changing the system timer resolution.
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
