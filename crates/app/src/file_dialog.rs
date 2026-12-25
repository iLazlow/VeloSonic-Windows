//! The Windows "open file" dialog, used to choose a cover image.
use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::w;

/// Blocks until the dialog closes. It runs on a thread of its own, as it needs a
/// single-threaded apartment and must not stall the window.
pub fn pick_image(owner: usize) -> Option<PathBuf> {
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let path = show(HWND(owner as *mut _)).ok();
        CoUninitialize();
        path
    })
    .join()
    .ok()
    .flatten()
}

unsafe fn show(owner: HWND) -> windows::core::Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("JPEG, PNG, WebP, GIF"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.gif"),
        }])?;
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const _));
        Ok(PathBuf::from(path?))
    }
}
