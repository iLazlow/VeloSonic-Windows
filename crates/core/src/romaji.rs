//! Japanese names in Latin letters, from custom tags that only Navidrome passes on.
//!
//! Only for display: searching lyrics, scrobbling and sharing go on with the original names.
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::models::*;

/// What the tags of one song hold.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Names {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
}

type Key = (i64, String);

/// The names of everything, by the ids of the server.
#[derive(Debug, Default)]
pub struct Shown {
    titles: HashMap<Key, String>,
    albums: HashMap<Key, String>,
    artists: HashMap<Key, String>,
}

static SHOWN: RwLock<Option<Arc<Shown>>> = RwLock::new(None);

/// Uses these names from now on, or the original ones.
pub fn show(names: Option<Shown>) {
    *SHOWN.write().unwrap_or_else(|e| e.into_inner()) = names.map(Arc::new);
}

fn shown() -> Option<Arc<Shown>> {
    SHOWN.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// An artist without an id is known by the name.
fn artist_key(server: i64, artist: &ArtistRef) -> Key {
    let id = if artist.id.is_empty() {
        &artist.name
    } else {
        &artist.id
    };
    (server, id.clone())
}

impl Shown {
    pub fn new(names: HashMap<Key, Names>, tracks: &[Track]) -> Self {
        let mut shown = Self::default();
        if names.is_empty() {
            return shown;
        }
        for track in tracks {
            let key = (track.server, track.id.clone());
            let Some(names) = names.get(&key) else {
                continue;
            };
            if let Some(title) = &names.title {
                shown.titles.insert(key, title.clone());
            }
            if let (Some(name), Some(id)) = (&names.album, &track.album_id) {
                shown
                    .albums
                    .entry((track.server, id.clone()))
                    .or_insert_with(|| name.clone());
            }
            // The tags do not say which name is whose; the order only fits if the count does.
            let artists = track.artist_refs();
            if artists.len() == names.artists.len() {
                for (artist, name) in artists.iter().zip(&names.artists) {
                    shown
                        .artists
                        .entry(artist_key(track.server, artist))
                        .or_insert_with(|| name.clone());
                }
            }
        }
        shown
    }

    fn title(&self, track: &Track) -> Option<&String> {
        self.titles.get(&(track.server, track.id.clone()))
    }

    fn album(&self, server: i64, id: Option<&String>) -> Option<&String> {
        self.albums.get(&(server, id?.clone()))
    }

    fn rename(&self, server: i64, mut artists: Vec<ArtistRef>) -> Vec<ArtistRef> {
        for artist in &mut artists {
            if let Some(name) = self.artists.get(&artist_key(server, artist)) {
                artist.name = name.clone();
            }
        }
        artists
    }

    /// The artists in one line; `original` unless one of them has another name.
    fn line(&self, server: i64, artists: Vec<ArtistRef>, original: &str) -> String {
        let renamed = self.rename(server, artists.clone());
        if renamed == artists {
            return original.to_string();
        }
        let names: Vec<String> = renamed.into_iter().map(|a| a.name).collect();
        names.join(" • ")
    }
}

pub fn title(track: &Track) -> String {
    shown()
        .and_then(|s| s.title(track).cloned())
        .unwrap_or_else(|| track.title.clone())
}

pub fn track_artists(track: &Track) -> Vec<ArtistRef> {
    match shown() {
        Some(shown) => shown.rename(track.server, track.artist_refs()),
        None => track.artist_refs(),
    }
}

pub fn track_artist(track: &Track) -> String {
    match shown() {
        Some(shown) => shown.line(track.server, track.artist_refs(), &track.artist),
        None => track.artist.clone(),
    }
}

pub fn track_album(track: &Track) -> Option<String> {
    shown()
        .and_then(|s| s.album(track.server, track.album_id.as_ref()).cloned())
        .or_else(|| track.album.clone())
}

pub fn album(album: &Album) -> String {
    shown()
        .and_then(|s| s.album(album.server, Some(&album.id)).cloned())
        .unwrap_or_else(|| album.display_name().to_string())
}

pub fn album_artists(album: &Album) -> Vec<ArtistRef> {
    match shown() {
        Some(shown) => shown.rename(album.server, album.artist_refs()),
        None => album.artist_refs(),
    }
}

pub fn album_artist(album: &Album) -> String {
    match shown() {
        Some(shown) => shown.line(album.server, album.artist_refs(), &album.artist),
        None => album.artist.clone(),
    }
}

pub fn artist(server: i64, id: &str, name: &str) -> String {
    shown()
        .and_then(|s| s.artists.get(&(server, id.to_string())).cloned())
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, artists: &[(&str, &str)]) -> Track {
        Track {
            server: 1,
            id: id.into(),
            title: format!("title {id}"),
            artist: "original".into(),
            album: Some("album".into()),
            album_id: Some("al".into()),
            artists: artists
                .iter()
                .map(|(id, name)| ArtistRef {
                    id: id.to_string(),
                    name: name.to_string(),
                })
                .collect(),
            ..Track::default()
        }
    }

    #[test]
    fn names_belong_to_artists_only_if_their_number_fits() {
        let solo = track("a", &[("x", "尾丸")]);
        let duet = track("b", &[("x", "尾丸"), ("y", "大野")]);
        let names = |artists: &[&str]| Names {
            title: Some("romaji".into()),
            artists: artists.iter().map(|a| a.to_string()).collect(),
            album: Some("romaji album".into()),
        };
        let shown = Shown::new(
            HashMap::from([
                ((1, "a".to_string()), names(&["Omaru"])),
                // One text for two people says nothing about either.
                ((1, "b".to_string()), names(&["Omaru, Ohno"])),
                ((1, "gone".to_string()), names(&["?"])),
            ]),
            &[solo.clone(), duet.clone()],
        );
        assert_eq!(shown.title(&solo).unwrap(), "romaji");
        assert_eq!(
            shown.album(1, solo.album_id.as_ref()).unwrap(),
            "romaji album"
        );
        assert_eq!(shown.album(2, solo.album_id.as_ref()), None);
        let line = |t: &Track| shown.line(1, t.artist_refs(), &t.artist);
        assert_eq!(line(&solo), "Omaru");
        assert_eq!(line(&duet), "Omaru • 大野");
        assert_eq!(line(&track("c", &[("y", "大野")])), "original");
        assert_eq!(shown.artists.len(), 1);
    }
}
