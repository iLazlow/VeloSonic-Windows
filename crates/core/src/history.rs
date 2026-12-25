//! The last queues that were replaced, so that a wrong click does not lose what was playing.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::models::Track;

/// Where the songs of a queue came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    Album(String),
    Playlist(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedQueue {
    /// Seconds since 1970.
    pub saved_at: i64,
    pub origin: Option<Origin>,
    /// Title and cover of the first song, for the list.
    pub title: String,
    pub cover: Option<(i64, String)>,
    pub index: usize,
    /// Only ids: a queue may hold the whole library, which knows the rest.
    pub songs: Vec<(i64, String)>,
}

const LIMIT: usize = 10;

/// Puts a queue in front. The same songs in the same order count only once.
pub fn record(
    list: &mut Vec<SavedQueue>,
    tracks: &[&Track],
    index: usize,
    origin: Option<Origin>,
    now: i64,
) {
    let Some(first) = tracks.first() else { return };
    let songs: Vec<(i64, String)> = tracks.iter().map(|t| (t.server, t.id.clone())).collect();
    list.retain(|q| q.songs != songs);
    list.insert(
        0,
        SavedQueue {
            saved_at: now,
            origin,
            title: first.title.clone(),
            cover: first.cover_art.clone().map(|id| (first.server, id)),
            index,
            songs,
        },
    );
    list.truncate(LIMIT);
}

impl SavedQueue {
    /// The songs still in the library, and which of them was playing.
    pub fn resolve(&self, library: &[Track]) -> (Vec<Track>, usize) {
        let known: HashMap<(i64, &str), &Track> = library
            .iter()
            .map(|t| ((t.server, t.id.as_str()), t))
            .collect();
        let mut tracks = Vec::with_capacity(self.songs.len());
        let mut index = 0;
        for (i, (server, id)) in self.songs.iter().enumerate() {
            if i == self.index {
                index = tracks.len();
            }
            if let Some(track) = known.get(&(*server, id.as_str())) {
                tracks.push((*track).clone());
            }
        }
        let last = tracks.len().saturating_sub(1);
        (tracks, index.min(last))
    }
}

/// Drops the songs of a removed server.
pub fn forget_server(list: &mut Vec<SavedQueue>, server: i64) {
    for queue in list.iter_mut() {
        let before = queue
            .songs
            .iter()
            .take(queue.index)
            .filter(|s| s.0 == server)
            .count();
        queue.songs.retain(|s| s.0 != server);
        queue.index = (queue.index - before).min(queue.songs.len().saturating_sub(1));
        queue.cover.take_if(|c| c.0 == server);
    }
    list.retain(|q| !q.songs.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(server: i64, id: &str) -> Track {
        Track {
            server,
            id: id.into(),
            title: format!("song {id}"),
            ..Default::default()
        }
    }

    #[test]
    fn newest_first_without_repeats_and_never_more_than_ten() {
        let mut list = Vec::new();
        for i in 0..12 {
            record(&mut list, &[&track(1, &i.to_string())], 0, None, i);
        }
        assert_eq!(list.len(), 10);
        record(&mut list, &[&track(1, "5")], 0, None, 99);
        assert_eq!((list.len(), list[0].saved_at), (10, 99));
        record(&mut list, &[], 0, None, 100);
        assert_eq!(list[0].saved_at, 99);
    }

    #[test]
    fn the_playing_song_survives_missing_ones() {
        let all = [track(1, "a"), track(2, "b"), track(1, "c"), track(1, "d")];
        let mut list = Vec::new();
        record(&mut list, &all.iter().collect::<Vec<_>>(), 2, None, 0);
        // "b" is no longer in the library.
        let library = [all[3].clone(), all[2].clone(), all[0].clone()];
        let (tracks, index) = list[0].resolve(&library);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[index].id, "c");
        // The playing song itself is gone: the one after it takes its place.
        let (tracks, index) = list[0].resolve(&[all[0].clone(), all[3].clone()]);
        assert_eq!(tracks[index].id, "d");

        forget_server(&mut list, 2);
        assert_eq!((list[0].songs.len(), list[0].index), (3, 1));
        forget_server(&mut list, 1);
        assert!(list.is_empty());
    }
}
