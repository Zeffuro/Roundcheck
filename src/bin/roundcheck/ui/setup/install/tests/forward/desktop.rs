use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Graphics::Gdi::DEVMODEW,
    Security::SECURITY_ATTRIBUTES,
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};
use windows_sys::w;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(thread: u32) -> HANDLE;
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: *const DEVMODEW,
        flags: u32,
        access: u32,
        security: *const SECURITY_ATTRIBUTES,
    ) -> HANDLE;
    fn SetThreadDesktop(desktop: HANDLE) -> i32;
    fn CloseDesktop(desktop: HANDLE) -> i32;
}

pub(super) struct Preview {
    previous: HANDLE,
    desktop: HANDLE,
    child: PROCESS_INFORMATION,
}

impl Preview {
    pub(super) fn start(command: &Command, data: &Path) -> io::Result<Self> {
        let wide = |s: String| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut name = wide(format!("Roundcheck-update-{}", std::process::id()));
        let path = command
            .get_program()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let root = data
            .parent()
            .unwrap()
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let args = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect::<Vec<_>>();
        let mut line = wide(format!(
            "roundcheck-desktop.exe {} --preview --tray",
            args.join(" ")
        ));
        let env = wide(format!(
            "LOCALAPPDATA={}\0SystemRoot={}\0",
            data.to_str().unwrap(),
            std::env::var("SystemRoot").unwrap()
        ));
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId());
            if previous.is_null() {
                return Err(io::Error::last_os_error());
            }
            // Name the desktop explicitly so the single-instance check cannot find a user's preview.
            let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
            if desktop.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut preview = Self {
                previous,
                desktop,
                child: Default::default(),
            };
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: name.as_mut_ptr(),
                ..Default::default()
            };
            if SetThreadDesktop(desktop) == 0
                || CreateProcessW(
                    path.as_ptr(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    CREATE_UNICODE_ENVIRONMENT,
                    env.as_ptr().cast(),
                    root.as_ptr(),
                    &startup,
                    &mut preview.child,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(preview)
        }
    }

    pub(super) fn check_and_close(self) {
        unsafe {
            let process = self.child.hProcess;
            assert_eq!(WaitForInputIdle(process, 10000), 0);
            assert_eq!(WaitForSingleObject(process, 0), WAIT_TIMEOUT);
            let hwnd = FindWindowW(w!("Roundcheck.Preview"), null());
            let mut pid = 0;
            assert_ne!(GetWindowThreadProcessId(hwnd, &mut pid), 0);
            assert_eq!(pid, self.child.dwProcessId);
            assert!(!FindWindowExW(hwnd, null_mut(), w!("EDIT"), null()).is_null());
            assert_ne!(
                SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 5000, null_mut()),
                0
            );
            assert_ne!(PostMessageW(hwnd, WM_CLOSE, 0, 0), 0);
            assert_eq!(WaitForSingleObject(process, 10000), WAIT_OBJECT_0);
            let mut code = 0;
            assert_ne!(GetExitCodeProcess(process, &mut code), 0);
            assert_eq!(code, 0);
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            let process = self.child.hProcess;
            if !process.is_null() {
                if WaitForSingleObject(process, 0) == WAIT_TIMEOUT {
                    TerminateProcess(process, 1);
                    WaitForSingleObject(process, 5000);
                }
                CloseHandle(self.child.hThread);
                CloseHandle(process);
            }
            SetThreadDesktop(self.previous);
            CloseDesktop(self.desktop);
        }
    }
}
