use std::path::PathBuf;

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

fn ensure(path: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&path);
    path
}

/// Turns a server-provided id into a safe file name.
pub fn file_key(server: i64, id: &str) -> String {
    format!("{server}-{:x}", md5::compute(id.as_bytes()))
}
