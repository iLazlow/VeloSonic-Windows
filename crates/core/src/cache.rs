//! Streamed songs kept on disk, so playing them again needs no network.
//!
//! Files are named `<file key>.<quality>.<extension>`.
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::paths;

/// Size budget in bytes; the settings change it.
static LIMIT: AtomicU64 = AtomicU64::new(500 * 1024 * 1024);

/// File keys of the playing and the upcoming songs, which eviction leaves alone.
static PROTECTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn protect(keys: Vec<String>) {
    *PROTECTED.lock().unwrap() = keys;
}

pub fn set_limit(megabytes: u32) {
    LIMIT.store(u64::from(megabytes) * 1024 * 1024, Ordering::Relaxed);
}

/// Removes old songs until the cache fits its limit again.
pub fn trim() {
    evict(
        &dir(),
        LIMIT.load(Ordering::Relaxed),
        &PROTECTED.lock().unwrap(),
    );
}

/// Downloads a song into the cache ahead of playing it.
pub fn fetch(url: &str, target: &Path) -> Result<(), String> {
    if target.exists() {
        touch(target);
        return Ok(());
    }
    // Unfinished files must not show up in the cache folder.
    let buffer = paths::stream_dir().join(format!("{:016x}.part", rand::random::<u64>()));
    crate::net::download(url, &buffer)?;
    let kept = keep(&buffer, target).map_err(|e| e.to_string());
    let _ = fs::remove_file(buffer);
    kept
}

/// Number of files in a folder and their total size.
pub fn usage(folder: &Path) -> (usize, u64) {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(fs::Metadata::is_file)
        .fold((0, 0), |(count, size), meta| (count + 1, size + meta.len()))
}

/// Deletes every file in a folder. A file in use disappears once it is closed.
pub fn clear(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let _ = fs::remove_file(entry.path());
    }
}

pub fn dir() -> PathBuf {
    let path = paths::data_dir().join("cache");
    let _ = fs::create_dir_all(&path);
    path
}

/// Where one quality of a song is kept.
pub fn path(server: i64, id: &str, quality: &str, extension: &str) -> PathBuf {
    let extension: String = extension
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    dir().join(format!(
        "{}.{quality}.{extension}",
        paths::file_key(server, id)
    ))
}

fn files() -> impl Iterator<Item = (String, PathBuf)> {
    fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((name, entry.path()))
        })
}

fn key_of(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// File keys of all cached songs.
pub fn keys() -> HashSet<String> {
    files().map(|(name, _)| key_of(&name).to_string()).collect()
}

/// Any cached quality of a song, for playing without a server.
pub fn any(server: i64, id: &str) -> Option<PathBuf> {
    let key = paths::file_key(server, id);
    files()
        .find(|(name, _)| key_of(name) == key)
        .map(|(_, path)| path)
}

/// Marks a file as used, which keeps it away from eviction.
pub fn touch(path: &Path) {
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// Keeps a finished stream buffer under its cache name, unless it cannot be played: a server
/// may send formats the player lacks, and offline there is nothing else to turn to.
pub(crate) fn keep(buffer: &Path, target: &Path) -> io::Result<()> {
    if target.exists() {
        return Ok(());
    }
    crate::audio::check(buffer).map_err(io::Error::other)?;
    // A second name for the same file; the buffer itself is deleted by its reader.
    if fs::hard_link(buffer, target).is_err() {
        let temp = target.with_extension("part");
        fs::copy(buffer, &temp)?;
        fs::rename(&temp, target)?;
    }
    if let Some(folder) = target.parent() {
        evict(
            folder,
            LIMIT.load(Ordering::Relaxed),
            &PROTECTED.lock().unwrap(),
        );
    }
    Ok(())
}

/// Removes the least recently used files until the rest fits.
fn evict(folder: &Path, limit: u64, protected: &[String]) {
    let mut all: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), entry.path()))
        })
        .collect();
    all.sort_by_key(|file| file.0);
    let mut total: u64 = all.iter().map(|file| file.1).sum();
    for (_, size, path) in all {
        if total <= limit {
            break;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if protected.iter().any(|key| key == key_of(name)) {
            continue;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

pub fn remove_server(server: i64) {
    let prefix = format!("{server}-");
    for (name, path) in files() {
        if name.starts_with(&prefix) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplayable_songs_are_not_kept() {
        let folder = std::env::temp_dir().join(format!("velosonic-keep-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (buffer, target) = (folder.join("buffer"), folder.join("song.ogg"));
        fs::write(&buffer, [7u8; 5000]).unwrap();
        assert!(keep(&buffer, &target).is_err() && !target.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn eviction_drops_the_oldest_files_first() {
        let folder = std::env::temp_dir().join(format!("velosonic-evict-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for (name, age) in [("old", 300), ("middle", 200), ("new", 100)] {
            let path = folder.join(name);
            fs::write(&path, [0u8; 10]).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - std::time::Duration::from_secs(age))
                .unwrap();
        }
        evict(&folder, 20, &[]);
        assert!(!folder.join("old").exists());
        assert!(folder.join("middle").exists() && folder.join("new").exists());
        // A protected song stays, however old it is.
        evict(&folder, 10, &["middle".to_string()]);
        assert!(folder.join("middle").exists() && !folder.join("new").exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
