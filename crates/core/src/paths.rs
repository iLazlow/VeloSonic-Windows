use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentPackageFamilyName(length: *mut u32, name: *mut u16) -> i32;
}

/// The family name of the package if the app comes from the Microsoft Store.
pub fn package() -> Option<&'static str> {
    static NAME: LazyLock<Option<String>> = LazyLock::new(|| {
        // Longer than any such name.
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        let result = unsafe { GetCurrentPackageFamilyName(&mut length, name.as_mut_ptr()) };
        // The length counts the final zero.
        (result == 0).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
    });
    NAME.as_deref()
}

/// Separate from the C# app's `%LOCALAPPDATA%\VeloSonic` so the two never touch each other's data.
/// The app from the Store has the folder Windows gives it: elsewhere in `AppData` it would write
/// to a hidden copy, half mixed with the data of an app that was installed by the setup.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("VELOSONIC_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let local =
                PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into()));
            match package() {
                Some(name) => local.join("Packages").join(name).join("LocalState"),
                None => local.join("VeloSonicRust"),
            }
        });
    ensure(base)
}

pub fn artwork_dir() -> PathBuf {
    ensure(data_dir().join("artwork"))
}

pub fn stream_dir() -> PathBuf {
    ensure(data_dir().join("stream"))
}

pub fn downloads_dir() -> PathBuf {
    ensure(data_dir().join("downloads"))
}

/// Creates the folder at the first call only: long lists ask for thousands of paths at once.
fn ensure(path: PathBuf) -> PathBuf {
    static KNOWN: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if !known.contains(&path) && std::fs::create_dir_all(&path).is_ok() {
        known.insert(path.clone());
    }
    path
}

/// Turns a server-provided id into a safe file name.
pub fn file_key(server: i64, id: &str) -> String {
    format!("{server}-{:x}", md5::compute(id.as_bytes()))
}
