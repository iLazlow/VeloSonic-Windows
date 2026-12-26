//! How a playlist is shown. The order on the server stays as it is.
use serde::{Deserialize, Serialize};

use crate::models::Track;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SortField {
    #[default]
    Custom,
    Title,
    Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaylistSort {
    pub field: SortField,
    pub reversed: bool,
}

/// The playlist positions in the order they are shown. Removing a song needs its position,
/// not the row it happens to be in.
pub fn order(tracks: &[Track], sort: PlaylistSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    match sort.field {
        SortField::Custom => {}
        SortField::Title => order.sort_by_cached_key(|&i| tracks[i].title.to_lowercase()),
        SortField::Duration => order.sort_by_key(|&i| tracks[i].duration),
    }
    if sort.reversed {
        order.reverse();
    }
    order
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LikedField {
    #[default]
    Added,
    Title,
    Artist,
    Duration,
}

/// How the liked songs are shown: the newest first unless asked otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LikedSort {
    pub field: LikedField,
    pub ascending: bool,
}

pub fn sort_liked(tracks: &mut [Track], sort: LikedSort) {
    match sort.field {
        LikedField::Added => tracks.sort_by(|a, b| a.starred.cmp(&b.starred)),
        LikedField::Title => tracks.sort_by_cached_key(|t| t.title.to_lowercase()),
        LikedField::Artist => tracks.sort_by_cached_key(|t| t.artist.to_lowercase()),
        LikedField::Duration => tracks.sort_by_key(|t| t.duration),
    }
    if !sort.ascending {
        tracks.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_liked_song_comes_first() {
        let mut tracks: Vec<Track> = [
            ("b", "2026-01-02"),
            ("C", "2026-03-01"),
            ("a", "2025-12-31"),
        ]
        .iter()
        .map(|(title, starred)| Track {
            title: title.to_string(),
            starred: Some(starred.to_string()),
            ..Default::default()
        })
        .collect();
        let mut by = |field, ascending| {
            sort_liked(&mut tracks, LikedSort { field, ascending });
            tracks.iter().map(|t| t.title.clone()).collect::<String>()
        };
        assert_eq!(by(LikedField::Added, false), "Cba");
        assert_eq!(by(LikedField::Added, true), "abC");
        assert_eq!(by(LikedField::Title, true), "abC");
    }

    #[test]
    fn rows_know_their_playlist_position() {
        let tracks: Vec<Track> = [("b", 30), ("A", 10), ("b", 30), ("c", 20)]
            .iter()
            .map(|(title, duration)| Track {
                title: title.to_string(),
                duration: *duration,
                ..Default::default()
            })
            .collect();
        let by = |field, reversed| order(&tracks, PlaylistSort { field, reversed });
        assert_eq!(by(SortField::Custom, false), [0, 1, 2, 3]);
        assert_eq!(by(SortField::Custom, true), [3, 2, 1, 0]);
        assert_eq!(by(SortField::Title, false), [1, 0, 2, 3]);
        assert_eq!(by(SortField::Title, true), [3, 2, 0, 1]);
        assert_eq!(by(SortField::Duration, false), [1, 3, 0, 2]);
    }
}
