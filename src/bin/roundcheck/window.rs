use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
};
use windows_sys::core::{PCWSTR, w};

const TRAY_EVENT: u32 = WM_APP + 0x100;
const ACTIVATE: u32 = WM_APP + 0x101;
const HIDE_MINIMIZED: u32 = WM_APP + 0x102;
const MINIMIZE_TO_TRAY: usize = 0x1000;
const RESTORE: usize = 1;
const EXIT: usize = 2;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;

// Window extra bytes hold native values only. A zero message gates callbacks during setup.
const ICON_OFFSET: i32 = 0;
const TASKBAR_MESSAGE: i32 = size_of::<HICON>() as i32;

pub fn run(preview: bool, tray: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (name, title) = if preview {
        (w!("Roundcheck.Preview"), w!("Roundcheck Preview"))
    } else {
        (w!("Roundcheck.Main"), w!("Roundcheck"))
    };
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let existing = FindWindowW(name, null());
        if !existing.is_null() {
            if tray {
                return Ok(());
            }
            let mut pid = 0;
            GetWindowThreadProcessId(existing, &mut pid);
            if pid != 0 {
                AllowSetForegroundWindow(pid);
            }
            if PostMessageW(existing, ACTIVATE, 0, 0) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            return Ok(());
        }

        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let class = WindowClass::register(name)?;
        let hwnd = CreateWindowExW(
            0,
            name,
            title,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            null_mut(),
            null_mut(),
            class.instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error().into());
        }

        let dark = 1i32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast(),
            size_of::<i32>() as u32,
        );
        let menu = GetSystemMenu(hwnd, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, MINIMIZE_TO_TRAY, w!("Minimize to &tray"));
        if let Err(error) = super::ui::init(hwnd, preview) {
            DestroyWindow(hwnd);
            return Err(error.into());
        }
        if IsWindow(hwnd) == 0 {
            return Ok(());
        }
        SetWindowLongPtrW(hwnd, ICON_OFFSET, class.icon as _);
        SetWindowLongW(hwnd, TASKBAR_MESSAGE, taskbar as i32);
        position_window(hwnd);
        if ensure_tray(hwnd) && tray {
            // Consume a launcher's initial show state before the first tray restore.
            ShowWindow(hwnd, SW_HIDE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }

        let pacer = super::ui::pacing::Pacer::new();
        let mut msg = MSG::default();
        loop {
            match pacer.next(hwnd, &mut msg) {
                -1 => {
                    let error = io::Error::last_os_error();
                    DestroyWindow(hwnd);
                    return Err(error.into());
                }
                0 => break,
                _ => {
                    if msg.message == WM_KEYDOWN && msg.hwnd != hwnd && GetParent(msg.hwnd) == hwnd
                    {
                        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
                        match msg.wParam as u16 {
                            VK_RETURN | VK_ESCAPE | VK_TAB | VK_F10 => {
                                SetFocus(hwnd);
                                if msg.wParam as u16 == VK_RETURN {
                                    super::ui::save_note(hwnd);
                                }
                                if matches!(msg.wParam as u16, VK_TAB | VK_F10) {
                                    PostMessageW(hwnd, WM_KEYDOWN, msg.wParam, msg.lParam);
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
    Ok(())
}

struct WindowClass {
    name: PCWSTR,
    instance: HINSTANCE,
    icon: HICON,
}

impl WindowClass {
    fn register(name: PCWSTR) -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            if instance.is_null() {
                return Err(io::Error::last_os_error());
            }
            let icon = bars_icon(instance);
            if icon.is_null() {
                return Err(io::Error::last_os_error());
            }
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(window_proc),
                cbWndExtra: TASKBAR_MESSAGE + size_of::<u32>() as i32,
                hInstance: instance,
                hIcon: icon,
                hIconSm: icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: name,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                let error = io::Error::last_os_error();
                DestroyIcon(icon);
                return Err(error);
            }
            Ok(Self {
                name,
                instance,
                icon,
            })
        }
    }
}

impl Drop for WindowClass {
    fn drop(&mut self) {
        unsafe {
            if UnregisterClassW(self.name, self.instance) != 0 {
                DestroyIcon(self.icon);
            }
        }
    }
}

fn bars_icon(instance: HINSTANCE) -> HICON {
    let embedded = unsafe {
        LoadImageW(
            instance,
            std::ptr::without_provenance(1),
            IMAGE_ICON,
            32,
            32,
            LR_DEFAULTCOLOR,
        )
    };
    if !embedded.is_null() {
        return embedded;
    }
    let mut pixels = [0xff101b20u32; 32 * 32];
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let x = index % 32;
        let y = index / 32;
        if (6..26).contains(&y) && matches!(x + y / 4, 9..=13 | 17..=21 | 25..=29) {
            *pixel = 0xff55ef99;
        }
    }
    unsafe {
        CreateIcon(
            instance,
            32,
            32,
            1,
            32,
            [0; 128].as_ptr(),
            pixels.as_ptr().cast(),
        )
    }
}

fn outer_size(hwnd: HWND, width: i32, height: i32) -> POINT {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let scale = |value| (value * dpi as i32 + 48) / 96;
        let mut rect = RECT {
            right: scale(width),
            bottom: scale(height),
            ..Default::default()
        };
        AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
        POINT {
            x: rect.right - rect.left,
            y: rect.bottom - rect.top,
        }
    }
}

fn position_window(hwnd: HWND) {
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let size = outer_size(hwnd, 1160, 760);
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let (mut width, mut height) = (size.x, size.y);
        let (mut x, mut y) = (0, 0);
        if GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            let work = monitor.rcWork;
            let min = outer_size(hwnd, 940, 620);
            width = width.min(work.right - work.left).max(min.x);
            height = height.min(work.bottom - work.top).max(min.y);
            x = work.left + ((work.right - work.left - width) / 2).max(0);
            y = work.top + ((work.bottom - work.top - height) / 2).max(0);
        } else {
            flags |= SWP_NOMOVE;
        }
        SetWindowPos(hwnd, null_mut(), x, y, width, height, flags);
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn ensure_tray(hwnd: HWND) -> bool {
    unsafe {
        let mut tip = [0; 128];
        GetWindowTextW(hwnd, tip.as_mut_ptr(), tip.len() as i32);
        let mut data = NOTIFYICONDATAW {
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY_EVENT,
            hIcon: GetWindowLongPtrW(hwnd, ICON_OFFSET) as HICON,
            szTip: tip,
            ..tray_data(hwnd)
        };
        if Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
            return true;
        }
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &data);
        true
    }
}

fn restore(hwnd: HWND) {
    unsafe {
        let show = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, show);
        SetForegroundWindow(hwnd);
    }
}

fn tray_menu(hwnd: HWND, point: POINT) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            restore(hwnd);
            return;
        }
        AppendMenuW(menu, MF_STRING, RESTORE, w!("&Restore"));
        if IsWindowVisible(hwnd) != 0 {
            AppendMenuW(menu, MF_STRING, MINIMIZE_TO_TRAY, w!("Minimize to &tray"));
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, EXIT, w!("E&xit"));
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        if IsWindow(hwnd) == 0 {
            return;
        }
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice as usize {
            RESTORE => restore(hwnd),
            MINIMIZE_TO_TRAY => {
                ShowWindow(hwnd, SW_MINIMIZE);
            }
            EXIT => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let taskbar = GetWindowLongW(hwnd, TASKBAR_MESSAGE) as u32;
        match msg {
            WM_ERASEBKGND => return 1,
            WM_GETMINMAXINFO if lparam != 0 => {
                (*(lparam as *mut MINMAXINFO)).ptMinTrackSize = outer_size(hwnd, 940, 620);
                return 0;
            }
            WM_DPICHANGED if lparam != 0 => {
                let rect = *(lparam as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return 0;
            }
            _ if taskbar == 0 => return DefWindowProcW(hwnd, msg, wparam, lparam),
            _ if msg == taskbar => {
                if !ensure_tray(hwnd) && IsWindowVisible(hwnd) == 0 {
                    restore(hwnd);
                }
                return 0;
            }
            ACTIVATE => {
                restore(hwnd);
                return 0;
            }
            WM_SYSCOMMAND if wparam & 0xfff0 == MINIMIZE_TO_TRAY => {
                ShowWindow(hwnd, SW_MINIMIZE);
                return 0;
            }
            WM_SIZE if wparam == SIZE_MINIMIZED as usize => {
                PostMessageW(hwnd, HIDE_MINIMIZED, 0, 0);
            }
            HIDE_MINIMIZED => {
                if IsIconic(hwnd) != 0 && ensure_tray(hwnd) {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return 0;
            }
            TRAY_EVENT => {
                // Version 4 puts the icon ID in the high word and sends selection events.
                let legacy = lparam as u32 >> 16 == 0;
                match lparam as u32 & 0xffff {
                    NIN_SELECT | KEY_SELECT => restore(hwnd),
                    WM_LBUTTONUP if legacy => restore(hwnd),
                    WM_CONTEXTMENU => tray_menu(
                        hwnd,
                        POINT {
                            x: wparam as i16 as i32,
                            y: (wparam >> 16) as i16 as i32,
                        },
                    ),
                    WM_RBUTTONUP if legacy => {
                        let mut point = POINT::default();
                        GetCursorPos(&mut point);
                        tray_menu(hwnd, point);
                    }
                    _ => {}
                }
                return 0;
            }
            WM_CLOSE => {
                if super::ui::closing() {
                    return 0;
                }
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                SetWindowLongW(hwnd, TASKBAR_MESSAGE, 0);
                Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
                super::ui::event(hwnd, msg, wparam, lparam);
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        super::ui::event(hwnd, msg, wparam, lparam)
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}
