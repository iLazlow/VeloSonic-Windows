//! Playlists that are to stay downloaded as a whole.
use std::collections::HashSet;

use crate::api::{ApiError, Client};
use crate::models::{Playlist, Track};

/// Server and id.
pub type Key = (i64, String);

/// What a check of all playlists found.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    /// These turned out to be complete already.
    pub completed: Vec<Key>,
    /// The server no longer has these.
    pub gone: Vec<Key>,
    /// Asked for just now, with their songs.
    pub playlists: Vec<Playlist>,
    /// Songs without a file, each once.
    pub missing: Vec<Track>,
    /// Why some could not be asked for.
    pub error: Option<String>,
}

/// Whether every song of a playlist is here. `known` is how the server listed it, `cached` how
/// it was when last opened, which may be long ago.
fn complete(known: &Playlist, cached: &Playlist, have: &HashSet<Key>) -> bool {
    !cached.entry.is_empty()
        && cached.entry.len() == known.song_count as usize
        && cached
            .entry
            .iter()
            .all(|t| have.contains(&(t.server, t.id.clone())))
}

/// `known` are the playlists of the servers, `cached` reads one as it was when last opened.
pub fn check(
    kept: &HashSet<Key>,
    known: &[Playlist],
    have: &HashSet<Key>,
    cached: impl Fn(&Key) -> Option<Playlist>,
    client: impl Fn(i64) -> Option<Client>,
) -> Checked {
    let fetch = |key: &Key| Some(client(key.0)?.playlist(&key.1));
    check_with(kept, known, have, cached, fetch)
}

fn check_with(
    kept: &HashSet<Key>,
    known: &[Playlist],
    have: &HashSet<Key>,
    cached: impl Fn(&Key) -> Option<Playlist>,
    fetch: impl Fn(&Key) -> Option<Result<Playlist, ApiError>>,
) -> Checked {
    let mut result = Checked::default();
    for playlist in known {
        let key = (playlist.server, playlist.id.clone());
        if !kept.contains(&key) && cached(&key).is_some_and(|c| complete(playlist, &c, have)) {
            result.completed.push(key);
        }
    }
    let mut seen = HashSet::new();
    let mut silent = HashSet::new();
    for key in kept.iter().chain(&result.completed) {
        // One that does not answer would keep the others waiting.
        if silent.contains(&key.0) {
            continue;
        }
        match fetch(key) {
            Some(Ok(playlist)) => {
                for track in &playlist.entry {
                    let song = (track.server, track.id.clone());
                    if !have.contains(&song) && seen.insert(song) {
                        result.missing.push(track.clone());
                    }
                }
                result.playlists.push(playlist);
            }
            Some(Err(ApiError::Server { code: 70, .. })) => result.gone.push(key.clone()),
            Some(Err(e)) => {
                if matches!(e, ApiError::Network(_)) {
                    silent.insert(key.0);
                }
                result.error = Some(e.to_string());
            }
            // Without a password there is no asking.
            None => {}
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(id: &str, songs: &[&str]) -> Playlist {
        let track = |id: &&str| Track {
            server: 1,
            id: id.to_string(),
            ..Track::default()
        };
        Playlist {
            server: 1,
            id: id.into(),
            song_count: songs.len() as u32,
            entry: songs.iter().map(track).collect(),
            ..Playlist::default()
        }
    }

    fn keys(ids: &[&str]) -> HashSet<Key> {
        ids.iter().map(|id| (1, id.to_string())).collect()
    }

    #[test]
    fn missing_songs_of_kept_playlists_are_found_once() {
        let known = [
            playlist("kept", &["a", "b", "new"]),
            playlist("full", &["a", "b"]),
            playlist("part", &["a", "x"]),
            playlist("grown", &["a", "b", "y"]),
            playlist("empty", &[]),
        ];
        let cached = |key: &Key| match key.1.as_str() {
            "grown" => Some(playlist("grown", &["a", "b"])),
            id => known.iter().find(|p| p.id == id).cloned(),
        };
        let fetch = |key: &Key| match key.1.as_str() {
            "deleted" => Some(Err(ApiError::Server {
                code: 70,
                message: String::new(),
            })),
            "broken" => Some(Err(ApiError::Format)),
            "locked" => None,
            // Has got two more since, one of them twice.
            "full" => Some(Ok(playlist("full", &["a", "b", "new", "z", "z"]))),
            id => known.iter().find(|p| p.id == id).cloned().map(Ok),
        };
        let kept = keys(&["kept", "deleted", "broken", "locked"]);
        let found = check_with(&kept, &known, &keys(&["a", "b"]), cached, fetch);
        assert_eq!(found.completed, [(1, "full".to_string())]);
        assert_eq!(found.gone, [(1, "deleted".to_string())]);
        assert_eq!(found.playlists.len(), 2);
        assert!(found.error.is_some());
        let mut missing: Vec<&str> = found.missing.iter().map(|t| t.id.as_str()).collect();
        missing.sort_unstable();
        assert_eq!(missing, ["new", "z"]);
    }

    #[test]
    fn a_silent_server_is_asked_once() {
        let asked = std::cell::Cell::new(0);
        let fetch = |_: &Key| {
            asked.set(asked.get() + 1);
            Some(Err(ApiError::Network("timeout".into())))
        };
        let mut kept = keys(&["a", "b", "c"]);
        kept.insert((2, "d".into()));
        let found = check_with(&kept, &[], &HashSet::new(), |_| None, fetch);
        assert_eq!(asked.get(), 2);
        assert!(found.error.is_some() && found.gone.is_empty());
    }
}
