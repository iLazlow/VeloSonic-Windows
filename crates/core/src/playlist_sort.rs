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

#[cfg(test)]
mod tests {
    use super::*;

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
