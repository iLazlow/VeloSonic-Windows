//! How a playlist is shown. The order on the server stays as it is.
use serde::{Deserialize, Serialize};

use crate::models::{Playlist, Track};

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ListField {
    #[default]
    Name,
    Created,
    Changed,
    Duration,
    Songs,
}

/// How the overview of all playlists is shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overview {
    pub field: ListField,
    /// For the last change this means the latest first, as on iOS.
    pub ascending: bool,
    pub grid: bool,
    /// Only those whose songs are all here.
    pub downloaded: bool,
    /// Only this user's.
    pub owner: Option<String>,
}

impl Default for Overview {
    fn default() -> Self {
        Self {
            field: ListField::Name,
            ascending: true,
            grid: false,
            downloaded: false,
            owner: None,
        }
    }
}

impl Overview {
    /// Choosing the same field again turns the order around.
    pub fn sorted_by(&self, field: ListField) -> Self {
        Self {
            field,
            ascending: field != self.field || !self.ascending,
            ..self.clone()
        }
    }

    pub fn filters(&self) -> bool {
        self.downloaded || self.owner.is_some()
    }

    /// The playlists to show, pinned ones first in either direction. `text` is looked for in
    /// the names.
    pub fn arrange<'a>(
        &self,
        playlists: &'a [Playlist],
        text: &str,
        pinned: impl Fn(&Playlist) -> bool,
        downloaded: impl Fn(&Playlist) -> bool,
    ) -> Vec<&'a Playlist> {
        let text = text.trim().to_lowercase();
        let mut shown: Vec<&Playlist> = playlists
            .iter()
            .filter(|p| text.is_empty() || p.name.to_lowercase().contains(&text))
            .filter(|p| self.owner.is_none() || p.owner == self.owner)
            .filter(|p| !self.downloaded || downloaded(p))
            .collect();
        shown.sort_by(|a, b| {
            let order = match self.field {
                ListField::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                ListField::Created => (&a.created, &a.id).cmp(&(&b.created, &b.id)),
                ListField::Changed => b.changed.cmp(&a.changed),
                ListField::Duration => a.duration.cmp(&b.duration),
                ListField::Songs => a.song_count.cmp(&b.song_count),
            };
            let order = if self.ascending {
                order
            } else {
                order.reverse()
            };
            pinned(b).cmp(&pinned(a)).then(order)
        });
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_sorts_and_filters() {
        let list = |name: &str, owner: Option<&str>, day: u32, songs: u32| Playlist {
            id: name.to_lowercase(),
            name: name.into(),
            owner: owner.map(str::to_string),
            created: Some(format!("2026-01-{:02}", 30 - day)),
            changed: Some(format!("2026-02-{day:02}")),
            song_count: songs,
            duration: songs * 100,
            ..Default::default()
        };
        let all = [
            list("b", Some("me"), 3, 5),
            list("A", Some("you"), 1, 9),
            list("c", None, 2, 0),
            list("Pin", Some("me"), 4, 7),
        ];
        let show = |view: &Overview, text: &str| -> String {
            let found = view.arrange(&all, text, |p| p.name == "Pin", |p| p.song_count > 6);
            let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
            names.join(" ")
        };
        let view = Overview::default();
        assert_eq!(show(&view, ""), "Pin A b c");
        // Pinned ones stay in front.
        assert_eq!(show(&view.sorted_by(ListField::Name), ""), "Pin c b A");
        let changed = view.sorted_by(ListField::Changed);
        assert_eq!(show(&changed, ""), "Pin b c A");
        assert_eq!(
            show(&changed.sorted_by(ListField::Changed), ""),
            "Pin A c b"
        );
        assert_eq!(show(&view.sorted_by(ListField::Created), ""), "Pin b c A");
        assert_eq!(show(&view.sorted_by(ListField::Songs), ""), "Pin c b A");
        assert_eq!(show(&view, " a "), "A");
        let mut mine = view.clone();
        mine.owner = Some("me".into());
        assert_eq!(show(&mine, ""), "Pin b");
        mine.downloaded = true;
        assert_eq!(show(&mine, ""), "Pin");
        assert!(mine.filters() && !view.filters());
    }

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
