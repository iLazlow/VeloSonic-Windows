//! The Windows dialogs for opening and saving files.
use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, FileSaveDialog, IFileDialog, SIGDN_FILESYSPATH};
use windows::core::{GUID, HSTRING, PCWSTR, w};

/// Blocks until the dialog closes. It runs on a thread of its own, as it needs a
/// single-threaded apartment and must not stall the window.
fn pick(owner: usize, filter: fn() -> (PCWSTR, PCWSTR)) -> Option<PathBuf> {
    run(owner, filter, None)
}

/// With a `name` the dialog asks where to save a file, else which one to open.
fn run(owner: usize, filter: fn() -> (PCWSTR, PCWSTR), name: Option<String>) -> Option<PathBuf> {
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let path = show(HWND(owner as *mut _), filter(), name).ok();
        CoUninitialize();
        path
    })
    .join()
    .ok()
    .flatten()
}

pub fn pick_image(owner: usize) -> Option<PathBuf> {
    pick(owner, || {
        (
            w!("JPEG, PNG, WebP, GIF"),
            w!("*.jpg;*.jpeg;*.png;*.webp;*.gif"),
        )
    })
}

pub fn pick_csv(owner: usize) -> Option<PathBuf> {
    pick(owner, || (w!("CSV"), w!("*.csv;*.txt")))
}

fn backups() -> (PCWSTR, PCWSTR) {
    (w!("VeloSonic Backup"), w!("*.db"))
}

pub fn pick_backup(owner: usize) -> Option<PathBuf> {
    pick(owner, backups)
}

/// Asks before an existing file is replaced.
pub fn save_backup(owner: usize, name: String) -> Option<PathBuf> {
    run(owner, backups, Some(name))
}

unsafe fn show(
    owner: HWND,
    filter: (PCWSTR, PCWSTR),
    name: Option<String>,
) -> windows::core::Result<PathBuf> {
    unsafe {
        let kind: &GUID = if name.is_some() {
            &FileSaveDialog
        } else {
            &FileOpenDialog
        };
        let dialog: IFileDialog = CoCreateInstance(kind, None, CLSCTX_INPROC_SERVER)?;
        if let Some(name) = name {
            dialog.SetFileName(&HSTRING::from(name))?;
            dialog.SetDefaultExtension(w!("db"))?;
        }
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: filter.0,
            pszSpec: filter.1,
        }])?;
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const _));
        Ok(PathBuf::from(path?))
    }
}
