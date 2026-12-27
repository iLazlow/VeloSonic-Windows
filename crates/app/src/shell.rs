//! Taskbar thumbnail buttons and the identity Windows shows next to the media controls.
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use souvlaki::MediaControlEvent;
use velosonic_core::l10n::{right_to_left, t};
use velosonic_core::{links, paths};
use windows::Media::SystemMediaTransportControls;
use windows::Win32::Foundation::{
    HANDLE, HWND, LPARAM, LRESULT, PROPERTYKEY, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DefSubclassProc, IShellLinkW, ITaskbarList3, SetCurrentProcessExplicitAppUserModelID,
    SetWindowSubclass, ShellExecuteW, ShellLink, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED,
    THBF_ENABLED, THBF_HIDDEN, THBN_CLICKED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, EnumWindows, GWL_EXSTYLE, GetPropW, GetWindowLongPtrW, HICON, ICON_BIG, ICON_SMALL,
    IMAGE_ICON, IsIconic, LR_DEFAULTCOLOR, LoadImageW, PostMessageW, RegisterWindowMessageW,
    RemovePropW, SM_CXICON, SM_CXSMICON, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOWNORMAL,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW,
    SendMessageW, SetForegroundWindow, SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindowAsync,
    WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_ENDSESSION, WM_SETICON, WS_EX_LAYOUTRTL,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, w};

use crate::state::External;

const APP_ID: &str = "VeloSonic.Rust";
const PREVIOUS: u32 = 1;
const PLAY_PAUSE: u32 = 2;
const NEXT: u32 = 3;

/// Without this Windows calls the media controls' source "unknown app". Call before the
/// window exists.
pub fn register_app() {
    // A package brings its identity along, and its entry in the Start menu.
    if paths::package().is_some() {
        return;
    }
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID));
        let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{APP_ID}"));
        let name: Vec<u16> = "VeloSonic".encode_utf16().chain([0]).collect();
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            (name.len() * 2) as u32,
        );
    }
}

/// Tells our message from those of other programs.
const LINK: usize = 0x5653_4C4B;

/// The `velosonic://` link this program was started with.
pub fn launch_link() -> Option<String> {
    let text = std::env::args_os().nth(1)?.into_string().ok()?;
    links::is_link(&text).then_some(text)
}

/// Marks the window of an app that uses the same data as this one.
fn mark() -> HSTRING {
    let folder = paths::data_dir().to_string_lossy().to_lowercase();
    HSTRING::from(format!("VeloSonic.{}", paths::file_key(0, &folder)))
}

/// Whether an app with the same data runs; it then comes to the front and opens the link.
/// Otherwise this one counts as running until it ends.
pub fn runs_already(link: Option<&str>) -> bool {
    let link = link.unwrap_or_default();
    // Never closed: Windows frees it with the process, however that ends.
    let running = unsafe { CreateMutexW(None, false, &mark()) };
    let start = Instant::now();
    loop {
        if hand_over(link) {
            return true;
        }
        let Ok(running) = running else {
            return false;
        };
        // Without a window the other one is just starting or ending.
        let turn = unsafe { WaitForSingleObject(running, 100) };
        // One that hangs must not keep the user from the music.
        if turn != WAIT_TIMEOUT || start.elapsed() > Duration::from_secs(10) {
            return false;
        }
    }
}

/// `false` if there is no window or it does not answer. The link may be empty.
fn hand_over(link: &str) -> bool {
    struct Search {
        mark: HSTRING,
        found: HWND,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        if unsafe { GetPropW(window, &search.mark) }.is_invalid() {
            return true.into();
        }
        search.found = window;
        false.into()
    }
    let mut search = Search {
        mark: mark(),
        found: HWND::default(),
    };
    unsafe {
        // Stopping early counts as an error.
        let _ = EnumWindows(Some(look), LPARAM(&raw mut search as isize));
        let window = search.found;
        if window.is_invalid() {
            return false;
        }
        // This program was started by the user, so it may hand the foreground on.
        if IsIconic(window).as_bool() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
        let data = COPYDATASTRUCT {
            dwData: LINK,
            cbData: link.len() as u32,
            lpData: link.as_ptr() as *mut _,
        };
        let mut taken = 0;
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const data as isize),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&mut taken),
        );
        taken == 1
    }
}

/// The link in a `WM_COPYDATA` message, which any program may send. Empty if the app was only
/// started once more.
unsafe fn received_link(lparam: LPARAM) -> Option<String> {
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }?;
    let length = data.cbData as usize;
    if data.dwData != LINK || length > links::MAX_LENGTH {
        return None;
    }
    // Windows passes no address along if there is nothing to pass.
    if length == 0 {
        return Some(String::new());
    }
    if data.lpData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), length) };
    let text = std::str::from_utf8(bytes).ok()?;
    links::is_link(text).then(|| text.to_string())
}

/// The media flyout takes the name from a Start menu entry carrying the same identity.
/// Needs COM, so call it on the UI thread.
pub fn create_start_menu_entry() {
    if paths::package().is_some() {
        return;
    }
    let Some(roaming) = std::env::var_os("APPDATA") else {
        return;
    };
    let link = std::path::PathBuf::from(roaming)
        .join("Microsoft\\Windows\\Start Menu\\Programs\\VeloSonic.lnk");
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    // Development builds with their own data directory leave the Start menu alone.
    if std::env::var_os("VELOSONIC_DATA_DIR").is_some() && link.exists() {
        return;
    }
    // Someone else's shortcut stays as it is, and so does ours while its program exists:
    // a development build must not take over the entry of the installed app.
    if let Ok(existing) = std::fs::read(&link) {
        let id: Vec<u8> = APP_ID.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let ours = existing.windows(id.len()).any(|w| w == id);
        if !ours || link_target(&link).is_some_and(|target| target.exists()) {
            return;
        }
    }
    let write = || -> windows::core::Result<()> {
        unsafe {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(&HSTRING::from(exe.as_os_str()))?;
            let store: IPropertyStore = shortcut.cast()?;
            // PKEY_AppUserModel_ID
            let id = PROPERTYKEY {
                fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
                pid: 5,
            };
            store.SetValue(&id, &PROPVARIANT::from(APP_ID))?;
            store.Commit()?;
            let file: IPersistFile = shortcut.cast()?;
            file.Save(&HSTRING::from(link.as_os_str()), true)
        }
    };
    let _ = write();
}

/// The program a shortcut starts.
fn link_target(link: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut path = [0u16; 1024];
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shortcut.cast().ok()?;
        file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        shortcut.GetPath(&mut path, std::ptr::null_mut(), 0).ok()?;
    }
    let length = path.iter().position(|unit| *unit == 0)?;
    (length > 0).then(|| String::from_utf16_lossy(&path[..length]).into())
}

/// Gives the window the executable's icon; a WinUI window starts without one.
fn set_window_icon(window: HWND) {
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    for (kind, size) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        unsafe {
            let size = GetSystemMetricsForDpi(size, GetDpiForWindow(window));
            // Resource 1 is the icon `build.rs` embeds.
            let Ok(icon) = LoadImageW(
                Some(module.into()),
                PCWSTR(std::ptr::without_provenance(1)),
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            ) else {
                continue;
            };
            SendMessageW(
                window,
                WM_SETICON,
                Some(WPARAM(kind as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
}

/// Moves the window's buttons to the left, where the mirrored content leaves room for them.
fn mirror_frame(window: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYOUTRTL.0 as isize);
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        _ = SetWindowPos(window, None, 0, 0, 0, 0, keep);
    }
}

/// White 32×32 transport symbols, drawn here so no icon files are needed.
fn icon(inside: impl Fn(f32, f32) -> bool) -> HICON {
    const SIZE: usize = 32;
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            // 4×4 samples per pixel smooth the edges.
            let covered = (0..16)
                .filter(|s| {
                    inside(
                        x as f32 + (s % 4) as f32 / 4.0 + 0.125,
                        y as f32 + (s / 4) as f32 / 4.0 + 0.125,
                    )
                })
                .count();
            let alpha = (covered * 255 / 16) as u8;
            pixels[(y * SIZE + x) * 4..][..4].copy_from_slice(&[255, 255, 255, alpha]);
        }
    }
    let mask = [0u8; SIZE * SIZE / 8];
    unsafe {
        CreateIcon(
            None,
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
        .unwrap_or_default()
    }
}

/// A triangle from the edge `left` to the tip `tip`, centered vertically.
fn triangle(x: f32, y: f32, left: f32, tip: f32) -> bool {
    let along = (x - left) / (tip - left);
    (0.0..=1.0).contains(&along) && (y - 16.0).abs() <= 10.0 * (1.0 - along)
}

fn bar(x: f32, y: f32, left: f32, width: f32) -> bool {
    x >= left && x < left + width && (6.0..26.0).contains(&y)
}

struct Buttons {
    taskbar: ITaskbarList3,
    window: HWND,
    events: Sender<External>,
    /// Sent when the taskbar button appears, also after Explorer restarted.
    created: u32,
    previous: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
    playing: bool,
    enabled: bool,
    /// A live stream has nothing to skip to.
    radio: bool,
}

thread_local! {
    static BUTTONS: RefCell<Option<Buttons>> = const { RefCell::new(None) };
}

impl Buttons {
    fn describe(&self) -> [THUMBBUTTON; 3] {
        let button = |id: u32, icon: HICON, tip: &str| {
            let mut name = [0u16; 260];
            for (slot, unit) in name.iter_mut().take(259).zip(tip.encode_utf16()) {
                *slot = unit;
            }
            THUMBBUTTON {
                dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
                iId: id,
                iBitmap: 0,
                hIcon: icon,
                szTip: name,
                dwFlags: if self.radio && id != PLAY_PAUSE {
                    THBF_HIDDEN
                } else if self.enabled {
                    THBF_ENABLED
                } else {
                    THBF_DISABLED
                },
            }
        };
        [
            button(PREVIOUS, self.previous, t("windows.previous")),
            button(
                PLAY_PAUSE,
                if self.playing { self.pause } else { self.play },
                t("windows.play_pause"),
            ),
            button(NEXT, self.next, t("windows.next")),
        ]
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if [WM_CLOSE, WM_ENDSESSION, WM_DESTROY].contains(&message) {
        crate::resume::save();
    }
    // Only data is taken out while borrowed: taskbar calls may re-enter this procedure.
    let state = BUTTONS.with(|b| {
        b.try_borrow().ok().and_then(|b| {
            b.as_ref()
                .map(|b| (b.created, b.events.clone(), b.taskbar.clone(), b.describe()))
        })
    });
    if message == WM_DESTROY {
        let _ = unsafe { RemovePropW(window, &mark()) };
    }
    if let Some((created, events, taskbar, buttons)) = state {
        if message == WM_COPYDATA
            && let Some(link) = unsafe { received_link(lparam) }
        {
            if !link.is_empty() {
                let _ = events.send(External::Link(link));
            }
            return LRESULT(1);
        }
        if message == created {
            let _ = unsafe { taskbar.ThumbBarAddButtons(window, &buttons) };
        } else if message == WM_COMMAND && ((wparam.0 >> 16) as u32 & 0xFFFF) == THBN_CLICKED {
            let event = match wparam.0 as u32 & 0xFFFF {
                PREVIOUS => Some(MediaControlEvent::Previous),
                PLAY_PAUSE => Some(MediaControlEvent::Toggle),
                NEXT => Some(MediaControlEvent::Next),
                _ => None,
            };
            if let Some(event) = event {
                let _ = events.send(External::Media(event));
                return LRESULT(0);
            }
        }
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Adds Previous, Play/Pause and Next below the taskbar preview. UI thread only.
pub fn attach(hwnd: usize, events: Sender<External>) {
    let window = HWND(hwnd as *mut std::ffi::c_void);
    set_window_icon(window);
    if right_to_left() {
        mirror_frame(window);
    }
    let Ok(taskbar) =
        (unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) })
    else {
        return;
    };
    if unsafe { taskbar.HrInit() }.is_err() {
        return;
    }
    let buttons = Buttons {
        taskbar: taskbar.clone(),
        window,
        events,
        created: unsafe { RegisterWindowMessageW(PCWSTR(w!("TaskbarButtonCreated").0)) },
        previous: icon(|x, y| bar(x, y, 7.0, 3.0) || triangle(x, y, 25.0, 11.0)),
        play: icon(|x, y| triangle(x, y, 9.0, 26.0)),
        pause: icon(|x, y| bar(x, y, 9.0, 5.0) || bar(x, y, 18.0, 5.0)),
        next: icon(|x, y| triangle(x, y, 7.0, 21.0) || bar(x, y, 22.0, 3.0)),
        playing: false,
        enabled: false,
        radio: false,
    };
    let first = buttons.describe();
    BUTTONS.with(|b| *b.borrow_mut() = Some(buttons));
    unsafe {
        let _ = SetWindowSubclass(window, Some(procedure), 1, 0);
        let _ = taskbar.ThumbBarAddButtons(window, &first);
        // Links find the window by it. The value only has to differ from nothing.
        let _ = SetPropW(
            window,
            &mark(),
            Some(HANDLE(std::ptr::without_provenance_mut(1))),
        );
    }
}

/// Keeps the buttons in step with the player.
pub fn update(playing: bool, enabled: bool, radio: bool) {
    let change = BUTTONS.with(|b| {
        let mut b = b.try_borrow_mut().ok()?;
        let b = b.as_mut()?;
        if b.playing == playing && b.enabled == enabled && b.radio == radio {
            return None;
        }
        let skipping = (b.radio != radio).then_some(!radio);
        b.playing = playing;
        b.enabled = enabled;
        b.radio = radio;
        Some((b.taskbar.clone(), b.window, b.describe(), skipping))
    });
    if let Some((taskbar, window, buttons, skipping)) = change {
        let _ = unsafe { taskbar.ThumbBarUpdateButtons(window, &buttons) };
        if let Some(skipping) = skipping {
            let _ = allow_skipping(window, skipping);
        }
    }
}

/// Shows or hides Previous and Next in the Windows media controls.
fn allow_skipping(window: HWND, on: bool) -> windows::core::Result<()> {
    let interop = windows::core::factory::<
        SystemMediaTransportControls,
        ISystemMediaTransportControlsInterop,
    >()?;
    let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window)? };
    controls.SetIsNextEnabled(on)?;
    controls.SetIsPreviousEnabled(on)
}

/// Closes the app as its own button would.
pub fn close(window: usize) {
    let window = HWND(window as *mut _);
    let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Shows a web page in the default browser.
pub fn open_web(address: &str) {
    if address.starts_with("https://") {
        let address = HSTRING::from(address);
        unsafe {
            ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL);
        }
    }
}
