//! Playlists and albums that are to stay downloaded as a whole.
use std::collections::{HashMap, HashSet};

use crate::api::{ApiError, Client};
use crate::models::{Album, Playlist, Track};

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

fn album_of(track: &Track) -> Option<Key> {
    let id = track.album_id.clone().filter(|id| !id.is_empty())?;
    Some((track.server, id))
}

fn is_here(track: &Track, have: &HashSet<Key>) -> bool {
    have.contains(&(track.server, track.id.clone()))
}

/// The albums of which every song is here.
pub fn complete_albums(library: &[Track], have: &HashSet<Key>) -> HashSet<Key> {
    let mut albums: HashMap<Key, bool> = HashMap::new();
    for track in library {
        if let Some(album) = album_of(track) {
            *albums.entry(album).or_insert(true) &= is_here(track, have);
        }
    }
    let complete = albums.into_iter().filter(|(_, complete)| *complete);
    complete.map(|(album, _)| album).collect()
}

/// The songs of these albums without a file.
pub fn missing_songs(library: &[Track], albums: &HashSet<Key>, have: &HashSet<Key>) -> Vec<Track> {
    let wanted = |track: &&Track| album_of(track).is_some_and(|a| albums.contains(&a));
    let songs = library.iter().filter(wanted);
    songs.filter(|t| !is_here(t, have)).cloned().collect()
}

/// The servers of which every liked song is here.
pub fn complete_liked(liked: &[Track], have: &HashSet<Key>) -> HashSet<i64> {
    let mut servers: HashSet<i64> = liked.iter().map(|t| t.server).collect();
    for track in liked.iter().filter(|t| !is_here(t, have)) {
        servers.remove(&track.server);
    }
    servers
}

/// The liked songs of these servers without a file.
pub fn missing_liked(liked: &[Track], servers: &HashSet<i64>, have: &HashSet<Key>) -> Vec<Track> {
    let kept = liked.iter().filter(|t| servers.contains(&t.server));
    kept.filter(|t| !is_here(t, have)).cloned().collect()
}

/// The albums these songs are on.
pub fn albums_with(library: &[Track], songs: &HashSet<Key>) -> HashSet<Key> {
    let chosen = library.iter().filter(|t| is_here(t, songs));
    chosen.filter_map(album_of).collect()
}

/// Whether the server lists more or fewer songs for one of these albums than before.
pub fn albums_changed(albums: &HashSet<Key>, before: &[Album], now: &[Album]) -> bool {
    let key = |album: &Album| (album.server, album.id.clone());
    let kept = before.iter().filter(|a| albums.contains(&key(a)));
    let counts: HashMap<Key, Option<u32>> = kept.map(|a| (key(a), a.song_count)).collect();
    let mut now = now.iter();
    now.any(|a| counts.get(&key(a)).is_some_and(|c| *c != a.song_count))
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
    fn new_songs_of_downloaded_albums_are_found() {
        let track = |id: &str, album: &str| Track {
            server: 1,
            id: id.into(),
            album_id: Some(album.into()),
            ..Track::default()
        };
        let mut library = vec![
            track("a", "full"),
            track("b", "full"),
            track("c", "part"),
            track("d", "part"),
            track("e", ""),
        ];
        let have = keys(&["a", "b", "c", "e"]);
        let albums = complete_albums(&library, &have);
        assert_eq!(albums, keys(&["full"]));
        assert!(missing_songs(&library, &albums, &have).is_empty());
        library.push(track("new", "full"));
        let missing = missing_songs(&library, &albums, &have);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].id, "new");
        assert_eq!(albums_with(&library, &keys(&["a", "e"])), keys(&["full"]));

        let album = |id: &str, songs| Album {
            server: 1,
            id: id.into(),
            song_count: Some(songs),
            ..Album::default()
        };
        let before = [album("full", 2), album("part", 2)];
        assert!(!albums_changed(
            &albums,
            &before,
            &[album("full", 2), album("part", 9)]
        ));
        assert!(albums_changed(&albums, &before, &[album("full", 3)]));
    }

    #[test]
    fn liked_songs_are_missing_only_on_kept_servers() {
        let song = |server, id: &str| Track {
            server,
            id: id.into(),
            ..Track::default()
        };
        // The same id may stand for different songs on two servers.
        let liked = [song(1, "a"), song(1, "new"), song(2, "a"), song(2, "b")];
        let have = keys(&["a"]);
        let missing = |servers: &[i64]| -> Vec<Key> {
            let servers = servers.iter().copied().collect();
            let songs = missing_liked(&liked, &servers, &have).into_iter();
            songs.map(|t| (t.server, t.id)).collect()
        };
        assert!(missing(&[]).is_empty());
        assert_eq!(missing(&[1]), [(1, "new".to_string())]);
        assert_eq!(missing(&[1, 2]).len(), 3);

        assert!(complete_liked(&[], &have).is_empty());
        assert!(complete_liked(&liked, &have).is_empty());
        assert_eq!(complete_liked(&liked[..1], &have), HashSet::from([1]));
        let both = [song(1, "a"), song(2, "a")];
        assert_eq!(complete_liked(&both, &have), HashSet::from([1]));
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
