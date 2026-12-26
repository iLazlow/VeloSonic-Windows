//! Files nothing refers to anymore.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Files of the last minutes may belong to a download that is just being entered.
const SETTLED: Duration = Duration::from_secs(10 * 60);

/// The server a file belongs to, by the number its name starts with.
fn server_of(name: &str) -> Option<i64> {
    name.split_once('-')?.0.parse().ok()
}

/// Whether a download was broken off while writing this.
fn unfinished(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.starts_with("part") || e == "mp4part")
        || name.ends_with(".part.mp4")
}

fn files(folder: &Path, settled: Duration) -> Vec<(String, PathBuf)> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .ok()
                        .and_then(|time| time.elapsed().ok())
                        .is_some_and(|age| age >= settled)
            })
        })
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect()
}

fn orphans(
    data: &Path,
    servers: &HashSet<i64>,
    downloads: &[String],
    settled: Duration,
) -> Vec<PathBuf> {
    let name = |path: &String| {
        let name = Path::new(path).file_name()?;
        Some(name.to_string_lossy().to_lowercase())
    };
    let known: HashSet<String> = downloads.iter().filter_map(name).collect();
    // Also older versions of a song that was downloaded again in another quality.
    let mut found: Vec<PathBuf> = files(&data.join("downloads"), settled)
        .into_iter()
        .filter(|(name, _)| server_of(name).is_some() && !known.contains(&name.to_lowercase()))
        .map(|f| f.1)
        .collect();
    let gone = |name: &str| server_of(name).is_some_and(|id| !servers.contains(&id));
    for folder in ["artwork", "radiant", "cache"] {
        found.extend(
            files(&data.join(folder), settled)
                .into_iter()
                .filter(|(name, _)| gone(name) || server_of(name).is_some() && unfinished(name))
                .map(|f| f.1),
        );
    }
    found.extend(
        files(data, settled)
            .into_iter()
            .filter(|(name, _)| name.strip_prefix("playlist-").is_some_and(gone))
            .map(|f| f.1),
    );
    found
}

/// Deletes what belongs to no download and no server, and returns how many files that were.
/// `downloads` are the paths of all entered downloads.
pub fn run(servers: &HashSet<i64>, downloads: &[String]) -> usize {
    orphans(&crate::paths::data_dir(), servers, downloads, SETTLED)
        .into_iter()
        .filter(|path| fs::remove_file(path).is_ok())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unreferenced_files_are_found() {
        let data = std::env::temp_dir().join(format!("velosonic-orphans-{}", std::process::id()));
        for folder in ["downloads", "artwork", "radiant", "cache"] {
            fs::create_dir_all(data.join(folder)).unwrap();
        }
        let keep = [
            "downloads/1-a.flac",
            "downloads/notes.txt",
            "artwork/1-c",
            "artwork/1-c.mp4",
            "artwork/1-c.bg",
            "radiant/1-a_plain.json",
            "playlist-1-p.json",
            "playlist_sort.json",
            "settings.json",
        ];
        let lost = [
            "downloads/1-a.mp3",
            "downloads/2-b.mp3",
            "artwork/2-c",
            "artwork/1-d.part.mp4",
            "artwork/1-d.partThreadId(3)",
            "artwork/1-d.mp4part",
            "radiant/2-a_plain.json",
            "cache/2-a.raw-0.mp3",
            "playlist-2-p.json",
        ];
        for name in keep.iter().chain(&lost) {
            fs::write(data.join(name), "x").unwrap();
        }
        let entered = ["C:\\somewhere\\downloads\\1-A.flac".to_string()];
        let servers = HashSet::from([1]);
        let find = |settled| {
            let mut found: Vec<String> = orphans(&data, &servers, &entered, settled)
                .iter()
                .map(|p| {
                    p.strip_prefix(&data)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect();
            found.sort();
            found
        };
        let mut expected = lost.map(str::to_string).to_vec();
        expected.sort();
        assert_eq!(find(Duration::ZERO), expected);
        assert!(find(SETTLED).is_empty());
        fs::remove_dir_all(&data).unwrap();
    }
}
