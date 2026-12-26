//! Puts text on the clipboard.
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::core::{Error, Result};

const CF_UNICODETEXT: u32 = 13;

/// Another program may be holding the clipboard for a moment.
fn open(window: HWND) -> Result<()> {
    for _ in 0..5 {
        if unsafe { OpenClipboard(Some(window)) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    unsafe { OpenClipboard(Some(window)) }
}

/// Windows only accepts the text from a program that names a window of its own.
pub fn set_text(window: usize, text: &str) -> Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
        let target = GlobalLock(memory).cast::<u16>();
        if target.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        target.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
        let _ = GlobalUnlock(memory);
        let put = || {
            open(HWND(window as *mut _))?;
            let result = EmptyClipboard()
                .and_then(|()| SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))));
            let _ = CloseClipboard();
            result
        };
        // From here on the memory belongs to Windows, unless that failed.
        if let Err(error) = put() {
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
    }
    Ok(())
}
