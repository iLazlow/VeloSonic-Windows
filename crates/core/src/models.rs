//! Subsonic/OpenSubsonic data shapes. The same structs are stored as JSON in the local library.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Server {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub username: String,
    pub visible: bool,
}

impl Server {
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.host
        } else {
            &self.name
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Artist {
    pub server: i64,
    pub id: String,
    pub name: String,
    pub album_count: Option<u32>,
    pub cover_art: Option<String>,
    pub starred: Option<String>,
}

/// One of several artists of a song or album.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtistRef {
    pub id: String,
    pub name: String,
}

/// The individual artists, or the single one of servers without the `artists` list.
fn artist_refs(all: &[ArtistRef], name: &str, id: Option<&String>) -> Vec<ArtistRef> {
    if all.is_empty() {
        vec![ArtistRef {
            id: id.cloned().unwrap_or_default(),
            name: name.to_string(),
        }]
    } else {
        all.to_vec()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Album {
    pub server: i64,
    pub id: String,
    pub name: String,
    pub title: Option<String>,
    pub artist: String,
    pub artist_id: Option<String>,
    pub artists: Vec<ArtistRef>,
    pub cover_art: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub song_count: Option<u32>,
    pub duration: Option<u32>,
    pub created: Option<String>,
    pub starred: Option<String>,
    pub explicit_status: Option<String>,
    /// "Album", "Single" and the like, if the files say so.
    pub release_types: Vec<String>,
}

impl Album {
    /// Whether it is one of these kinds of release.
    pub fn is_release(&self, kinds: &[&str]) -> bool {
        let is = |kind: &String| kinds.iter().any(|k| kind.eq_ignore_ascii_case(k));
        self.release_types.iter().any(is)
    }

    pub fn artist_refs(&self) -> Vec<ArtistRef> {
        artist_refs(&self.artists, &self.artist, self.artist_id.as_ref())
    }

    /// Some endpoints send `title`, others `name`.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            self.title.as_deref().unwrap_or("")
        } else {
            &self.name
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReplayGain {
    pub track_gain: Option<f32>,
    pub album_gain: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_peak: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Track {
    pub server: i64,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub artists: Vec<ArtistRef>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub duration: u32,
    pub track: Option<u32>,
    pub disc_number: Option<u32>,
    pub cover_art: Option<String>,
    pub suffix: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub bit_rate: Option<u32>,
    pub bit_depth: Option<u32>,
    pub sampling_rate: Option<u32>,
    pub comment: Option<String>,
    pub user_rating: Option<u8>,
    pub play_count: Option<u32>,
    pub starred: Option<String>,
    pub explicit_status: Option<String>,
    pub replay_gain: Option<ReplayGain>,
}

impl Track {
    pub fn artist_refs(&self) -> Vec<ArtistRef> {
        artist_refs(&self.artists, &self.artist, self.artist_id.as_ref())
    }

    pub fn is_explicit(&self) -> bool {
        self.explicit_status.as_deref() == Some("explicit")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Playlist {
    pub server: i64,
    pub id: String,
    pub name: String,
    pub song_count: u32,
    pub duration: u32,
    pub cover_art: Option<String>,
    pub owner: Option<String>,
    #[serde(rename = "public")]
    pub is_public: Option<bool>,
    pub readonly: Option<bool>,
    pub created: Option<String>,
    /// When the server last changed it.
    pub changed: Option<String>,
    pub entry: Vec<Track>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RadioStation {
    pub server: i64,
    pub id: String,
    pub name: String,
    pub stream_url: String,
    pub home_page_url: Option<String>,
    pub cover_art: Option<String>,
}

impl RadioStation {
    /// Navidrome serves station logos under this id, whatever `coverArt` holds.
    pub fn art_id(&self) -> Option<String> {
        self.cover_art
            .as_ref()
            .filter(|c| !c.is_empty())
            .map(|_| format!("ra-{}", self.id))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Starred {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

/// What a server found, the best first.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArtistInfo {
    pub biography: Option<String>,
    pub similar_artist: Vec<Artist>,
}

/// Formats seconds as `m:ss` or `h:mm:ss`.
pub fn format_duration(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A public link to something on the server.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Share {
    pub server: i64,
    pub id: String,
    pub url: String,
    pub description: Option<String>,
    pub created: String,
    pub expires: Option<String>,
    pub visit_count: u32,
    pub entry: Vec<Track>,
}

impl Share {
    pub fn title(&self) -> String {
        let note = self.description.as_deref().filter(|d| !d.is_empty());
        match (self.entry.as_slice(), note) {
            ([only], _) if !only.title.is_empty() => only.title.clone(),
            (_, Some(note)) => note.to_string(),
            ([first, rest @ ..], None) => format!("{} (+{})", first.title, rest.len()),
            _ => self.id.clone(),
        }
    }
}

/// How the server's own search for music files is going.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanStatus {
    pub scanning: bool,
    pub count: Option<u64>,
    pub folder_count: Option<u64>,
    pub last_scan: Option<String>,
}

/// What somebody is listening to on the server.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: Option<String>,
    pub duration: Option<u32>,
    pub username: String,
    pub player_name: Option<String>,
    /// Only from servers that know the position.
    pub position_ms: Option<i64>,
}

/// The queue a server holds for resuming on another device.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PlayQueue {
    #[serde(skip)]
    pub server: i64,
    pub entry: Vec<Track>,
    /// Id of the song that was playing.
    pub current: Option<String>,
    /// Milliseconds into that song.
    pub position: u64,
    /// ISO 8601 time of the last save.
    pub changed: String,
}

impl PlayQueue {
    /// When it was saved, comparable between servers in different time zones.
    pub fn changed_at(&self) -> i64 {
        unix_millis(&self.changed).unwrap_or(i64::MIN)
    }

    pub fn index(&self) -> usize {
        self.current
            .as_ref()
            .and_then(|id| self.entry.iter().position(|t| &t.id == id))
            .unwrap_or(0)
    }
}

/// Milliseconds since 1970 of an ISO 8601 time such as `2026-01-02T03:04:05.6+01:00`.
pub fn unix_millis(text: &str) -> Option<i64> {
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let mut rest = text.get(19..)?;
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.len()
            - fraction
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        millis = format!("{:0<3}", &fraction[..digits.min(3)]).parse().ok()?;
        rest = &fraction[digits..];
    }
    let offset = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let minutes =
                rest.get(1..3)?.parse::<i64>().ok()? * 60 + rest.get(4..6)?.parse::<i64>().ok()?;
            if sign == '-' { -minutes } else { minutes }
        }
        _ => 0,
    };
    // Days since 1970, counting years from March so the leap day comes last.
    let year = if month <= 2 { year - 1 } else { year };
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year
        - 719_468;
    let minutes = days * 1440 + hour * 60 + minute - offset;
    Some((minutes * 60 + second) * 1000 + millis)
}

/// A playlist that was played lately.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentPlaylist {
    pub server: i64,
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
}

/// Puts a playlist in front; the list keeps the newest twelve.
pub fn remember_playlist(list: &mut Vec<RecentPlaylist>, playlist: RecentPlaylist) {
    list.retain(|p| (p.server, &p.id) != (playlist.server, &playlist.id));
    list.insert(0, playlist);
    list.truncate(12);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_times_compare_across_time_zones() {
        assert_eq!(unix_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            unix_millis("2026-12-23T08:00:32.60611448+01:00"),
            unix_millis("2026-12-23T07:00:32.606Z")
        );
        assert_eq!(unix_millis("2024-03-01T00:00:00Z"), Some(1_709_251_200_000));
        let at = |changed: &str| {
            PlayQueue {
                changed: changed.into(),
                ..Default::default()
            }
            .changed_at()
        };
        assert!(at("2026-12-23T07:30:00Z") > at("2026-12-23T08:00:00+01:00"));
    }

    #[test]
    fn recent_playlists_move_to_the_front_and_stay_few() {
        let playlist = |id: u32| RecentPlaylist {
            id: id.to_string(),
            ..Default::default()
        };
        let mut list = Vec::new();
        for id in 0..14 {
            remember_playlist(&mut list, playlist(id));
        }
        remember_playlist(&mut list, playlist(5));
        assert_eq!(list.len(), 12);
        assert_eq!(list[0].id, "5");
        assert_eq!(list.iter().filter(|p| p.id == "5").count(), 1);
    }
}
