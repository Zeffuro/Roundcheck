#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod http;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod matching;
#[cfg(windows)]
#[path = "../shared/message_timer.rs"]
mod message_timer;
#[cfg(windows)]
mod model;
#[cfg(windows)]
mod move_data;
#[cfg(windows)]
mod moves;
#[cfg(windows)]
mod roster;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
fn main() {
    eprintln!("The Roundcheck desktop app requires Windows.");
    std::process::exit(1)
}

#[cfg(windows)]
fn main() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let has = |flag: &str| std::env::args_os().skip(1).any(|s| s == flag);
    if let Some(pid) = std::env::args()
        .skip_while(|v| v != "--after-update")
        .nth(1)
        .and_then(|s| s.parse().ok())
    {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !handle.is_null() {
                let wait = WaitForSingleObject(handle, 30000);
                CloseHandle(handle);
                if wait != windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
                    MessageBoxW(
                        std::ptr::null_mut(),
                        windows_sys::w!(
                            "Update installed. Close the previous Roundcheck window and reopen Roundcheck to finish."
                        ),
                        windows_sys::w!("Restart pending"),
                        MB_ICONERROR,
                    );
                    return;
                }
            }
        }
    }
    let preview = has("--preview");
    if !preview && !ui::ready() {
        return;
    }
    roster::init(preview);
    move_data::init(preview);
    if let Err(err) = window::run(preview, has("--tray")) {
        let text: Vec<_> = err.to_string().encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                windows_sys::w!("Roundcheck"),
                MB_ICONERROR,
            );
        }
        std::process::exit(1)
    }
}
