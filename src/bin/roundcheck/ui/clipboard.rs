use super::*;
use windows_sys::Win32::System::{DataExchange::*, Memory::*};
const UNICODE: u32 = 13;

struct Clipboard;
impl Clipboard {
    fn open(hwnd: HWND) -> Outcome<Self> {
        if hwnd.is_null() || unsafe { OpenClipboard(hwnd) } == 0 {
            return Err("Clipboard busy. Try again.".into());
        }
        Ok(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

pub(super) fn write(hwnd: HWND, text: &str) -> Outcome<()> {
    let utf: Vec<_> = text.encode_utf16().chain([0]).collect();
    let _clipboard = Clipboard::open(hwnd)?;
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, utf.len() * 2);
        if handle.is_null() {
            return Err("Could not allocate clipboard text.".into());
        }
        let dest = GlobalLock(handle).cast::<u16>();
        if !dest.is_null() {
            std::ptr::copy_nonoverlapping(utf.as_ptr(), dest, utf.len());
            GlobalUnlock(handle);
            if EmptyClipboard() != 0 && !SetClipboardData(UNICODE, handle).is_null() {
                return Ok(());
            }
        }
        GlobalFree(handle);
    }
    Err("Could not copy feedback.".into())
}

pub(super) fn read_link(hwnd: HWND) -> Outcome<String> {
    let _clipboard = Clipboard::open(hwnd)?;
    let error = "Copy a Puddle Farm player URL first.";
    unsafe {
        let handle = GetClipboardData(UNICODE);
        if handle.is_null() {
            return Err(error.into());
        }
        let len = (GlobalSize(handle) / 2).min(512);
        let src = GlobalLock(handle).cast::<u16>();
        if src.is_null() {
            return Err(error.into());
        }
        let text = std::slice::from_raw_parts(src, len);
        let result = text
            .iter()
            .position(|c| *c == 0)
            .and_then(|n| String::from_utf16(&text[..n]).ok());
        GlobalUnlock(handle);
        result.ok_or_else(|| error.to_owned())
    }
}
