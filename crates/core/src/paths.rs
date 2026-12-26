use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

/// Separate from the C# app's `%LOCALAPPDATA%\VeloSonic` so the two never touch each other's data.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("VELOSONIC_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into()))
                .join("VeloSonicRust")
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
