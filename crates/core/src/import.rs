//! Playlists from elsewhere: Spotify's web API and the CSV files of Exportify, and the search
//! for their songs in the library.
use std::collections::HashMap;

use base64::Engine;
use serde_json::Value as Json;
use unicode_normalization::UnicodeNormalization;

use crate::models::Track;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceTrack {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    /// 0 if unknown.
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub name: String,
    pub image: Option<String>,
    pub tracks: Vec<SourceTrack>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImportError {
    MissingCredentials,
    InvalidUrl,
    AuthFailed,
    NotAccessible,
    /// The file is not a playlist by Exportify.
    Csv,
    /// Never holds an address or a token.
    Failed(String),
}

type Result<T> = std::result::Result<T, ImportError>;

// ---- CSV ----------------------------------------------------------------

/// Reads a whole CSV file; line breaks inside quotes belong to the value.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                value.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if value.is_empty() => quoted = true,
            ',' if !quoted => row.push(std::mem::take(&mut value)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut value));
                rows.push(std::mem::take(&mut row));
            }
            c => value.push(c),
        }
    }
    if !value.is_empty() || !row.is_empty() {
        row.push(value);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|v| !v.trim().is_empty()));
    rows
}

/// "My_Road-Trip.csv" is the playlist "My Road Trip".
pub fn playlist_name(file: &str) -> String {
    let stem = match file.rsplit_once('.') {
        Some((stem, end)) if ["csv", "txt"].iter().any(|e| end.eq_ignore_ascii_case(e)) => stem,
        _ => file,
    };
    let spaced = stem.replace(['_', '-'], " ");
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_csv(bytes: &[u8], name: String) -> Result<Source> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{FEFF}').to_string(),
        // Latin-1 maps every byte to the character of the same number.
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    };
    let mut rows = csv_rows(&text).into_iter();
    let head = rows.next().ok_or(ImportError::Csv)?;
    let column = |names: &[&str]| {
        head.iter()
            .position(|h| names.iter().any(|n| h.trim().eq_ignore_ascii_case(n)))
    };
    let title = column(&["Track Name"]).ok_or(ImportError::Csv)?;
    let artist = column(&["Artist Name(s)", "Artist Name"]).ok_or(ImportError::Csv)?;
    let album = column(&["Album Name"]);
    let duration = column(&["Duration (ms)", "Track Duration (ms)"]);
    let uri = column(&["Track URI"]);
    let tracks: Vec<SourceTrack> = rows
        .filter_map(|row| {
            let get = |i: Option<usize>| i.and_then(|i| row.get(i)).map_or("", |v| v.trim());
            // Older exports separate artists by commas, which may also be part of a name.
            let names = get(Some(artist));
            let by = if names.contains(';') { ';' } else { ',' };
            let track = SourceTrack {
                title: get(Some(title)).to_string(),
                artists: names
                    .split(by)
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect(),
                album: get(album).to_string(),
                duration_ms: get(duration).parse().unwrap_or(0),
            };
            let song = !get(uri).starts_with("spotify:episode:");
            (song && !track.title.is_empty()).then_some(track)
        })
        .collect();
    if tracks.is_empty() {
        return Err(ImportError::Csv);
    }
    Ok(Source {
        name,
        image: None,
        tracks,
    })
}

// ---- Spotify ------------------------------------------------------------

/// The id in `spotify:playlist:ID` or `https://open.spotify.com/intl-de/playlist/ID?si=…`.
pub fn spotify_id(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = match text.strip_prefix("spotify:playlist:") {
        Some(rest) => rest,
        None => {
            let (_, rest) = text.split_once("open.spotify.com/")?;
            let path = rest.split(['?', '#']).next()?;
            let mut parts = path.split('/').skip_while(|p| *p != "playlist");
            parts.next()?;
            parts.next()?
        }
    };
    let valid = !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric());
    valid.then(|| rest.to_string())
}

pub struct Spotify {
    accounts: String,
    api: String,
    agent: ureq::Agent,
}

impl Default for Spotify {
    fn default() -> Self {
        Self::at("https://accounts.spotify.com", "https://api.spotify.com/v1")
    }
}

fn json(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> std::result::Result<Json, ureq::Error> {
    let text = response?
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

/// What an answer to a playlist request means.
fn refused(error: ureq::Error) -> ImportError {
    match error {
        ureq::Error::StatusCode(401) => ImportError::AuthFailed,
        // Playlists made by Spotify itself, private ones, and those the app may not read.
        ureq::Error::StatusCode(403 | 404) => ImportError::NotAccessible,
        ureq::Error::StatusCode(code) => ImportError::Failed(format!("HTTP {code}")),
        other => ImportError::Failed(other.to_string()),
    }
}

impl Spotify {
    fn at(accounts: &str, api: &str) -> Self {
        Self {
            accounts: accounts.into(),
            api: api.into(),
            agent: crate::net::agent(),
        }
    }

    fn token(&self, id: &str, secret: &str) -> Result<String> {
        let basic = base64::engine::general_purpose::STANDARD.encode(format!("{id}:{secret}"));
        let answer = self
            .agent
            .post(&format!("{}/api/token", self.accounts))
            .header("Authorization", &format!("Basic {basic}"))
            .send_form([("grant_type", "client_credentials")]);
        let answer = json(answer).map_err(|e| match e {
            ureq::Error::StatusCode(400 | 401 | 403) => ImportError::AuthFailed,
            other => refused(other),
        })?;
        let token = answer.get("access_token").and_then(Json::as_str);
        token.map(str::to_string).ok_or(ImportError::AuthFailed)
    }

    pub fn playlist(&self, id: &str, client: &str, secret: &str) -> Result<Source> {
        let bearer = format!("Bearer {}", self.token(client, secret)?);
        let get = |path: String| {
            json(
                self.agent
                    .get(&format!("{}{path}", self.api))
                    .header("Authorization", &bearer)
                    .call(),
            )
            .map_err(refused)
        };
        let info = get(format!("/playlists/{id}"))?;
        let mut source = Source {
            name: info["name"].as_str().unwrap_or("Spotify").to_string(),
            image: info["images"][0]["url"].as_str().map(str::to_string),
            tracks: Vec::new(),
        };
        let mut offset = 0;
        loop {
            let page = get(format!("/playlists/{id}/items?limit=100&offset={offset}"))?;
            let items = page["items"].as_array().ok_or(ImportError::NotAccessible)?;
            source.tracks.extend(items.iter().filter_map(spotify_track));
            offset += items.len();
            if items.is_empty() || page["next"].is_null() {
                break;
            }
        }
        if source.tracks.is_empty() {
            return Err(ImportError::NotAccessible);
        }
        Ok(source)
    }
}

/// The song is called `item` since 2026 and was `track` before.
fn spotify_track(entry: &Json) -> Option<SourceTrack> {
    let song = [&entry["item"], &entry["track"]]
        .into_iter()
        .find(|s| s.is_object())?;
    if song["type"].as_str() == Some("episode") {
        return None;
    }
    let title = song["name"].as_str().filter(|n| !n.is_empty())?;
    let artists = song["artists"].as_array();
    Some(SourceTrack {
        title: title.to_string(),
        artists: artists
            .into_iter()
            .flatten()
            .filter_map(|a| a["name"].as_str())
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .collect(),
        album: song["album"]["name"].as_str().unwrap_or("").to_string(),
        duration_ms: song["duration_ms"].as_u64().unwrap_or(0),
    })
}

/// A picture from the web, such as the cover of a playlist.
pub fn picture(url: &str) -> Option<Vec<u8>> {
    crate::net::agent()
        .get(url)
        .call()
        .ok()?
        .body_mut()
        .read_to_vec()
        .ok()
}

// ---- matching -----------------------------------------------------------

/// Lower case without accents and punctuation, words separated by single spaces.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfkd().flat_map(char::to_lowercase) {
        match c {
            'ø' => out.push('o'),
            'đ' => out.push('d'),
            'ł' => out.push('l'),
            'ı' => out.push('i'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            // Accents after decomposition, and apostrophes.
            '\u{300}'..='\u{36F}' | '\'' | '’' | '‘' | '`' => {}
            // The voicing marks of Japanese tell syllables apart.
            c if c.is_alphanumeric() || matches!(c, '\u{3099}' | '\u{309A}') => out.push(c),
            _ => out.push(' '),
        }
    }
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // Names such as "!!!" consist of nothing else.
    if words.is_empty() {
        text.trim().to_lowercase()
    } else {
        words
    }
}

/// The title without additions such as "- Remastered 2011" or "(feat. …)".
fn base(title: &str) -> String {
    let cut = [" - ", " (", " [", "（", " feat. ", " ft. "]
        .iter()
        .filter_map(|mark| title.find(mark))
        .filter(|at| *at > 0)
        .min()
        .unwrap_or(title.len());
    plain(&title[..cut])
}

/// Whether one name contains the other as whole words.
fn related(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (a, b) = (format!(" {a} "), format!(" {b} "));
    a.contains(&b) || b.contains(&a)
}

struct Entry {
    title: String,
    artist: String,
    album: String,
    /// In seconds.
    duration: u32,
}

/// The songs of one server, ready for many lookups.
pub struct Index<'a> {
    tracks: Vec<&'a Track>,
    entries: Vec<Entry>,
    /// By title without additions.
    by_base: HashMap<String, Vec<usize>>,
}

/// Seconds two versions of the same recording may differ.
const SAME_LENGTH: u32 = 3;

impl<'a> Index<'a> {
    pub fn new(tracks: impl Iterator<Item = &'a Track>) -> Self {
        let tracks: Vec<&Track> = tracks.collect();
        let mut by_base: HashMap<String, Vec<usize>> = HashMap::new();
        let entries = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                by_base.entry(base(&t.title)).or_default().push(i);
                Entry {
                    title: plain(&t.title),
                    artist: plain(&t.artist),
                    album: plain(t.album.as_deref().unwrap_or("")),
                    duration: t.duration,
                }
            })
            .collect();
        Self {
            tracks,
            entries,
            by_base,
        }
    }

    /// The song that fits best. Without a matching artist only the exact title at the same
    /// length counts.
    pub fn find(&self, song: &SourceTrack) -> Option<&'a Track> {
        let title = plain(&song.title);
        let album = plain(&song.album);
        let artists: Vec<String> = song.artists.iter().map(|a| plain(a)).collect();
        let seconds = u32::try_from((song.duration_ms + 500) / 1000).unwrap_or(0);
        let candidates = self.by_base.get(&base(&song.title))?;
        let best = candidates
            .iter()
            .filter_map(|&i| {
                let entry = &self.entries[i];
                let known = seconds > 0 && entry.duration > 0;
                let apart = if known {
                    entry.duration.abs_diff(seconds)
                } else {
                    0
                };
                let exact = entry.title == title;
                let rank = if artists.iter().any(|a| related(a, &entry.artist)) {
                    u8::from(!exact)
                } else if exact && known && apart <= SAME_LENGTH {
                    2
                } else {
                    return None;
                };
                let other_album = album.is_empty() || entry.album != album;
                Some(((rank, apart > SAME_LENGTH, other_album, apart), i))
            })
            .min()?;
        Some(self.tracks[best.1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn exportify_files_are_read() {
        let text = "\u{FEFF}\"Track URI\",\"Track Name\",\"Artist Name(s)\",\"Album Name\",\"Duration (ms)\"\r\n\
             \"spotify:track:1\",\"Say \"\"Hi\"\", now\",\"A;B\",\"Two\nlines\",\"61000\"\r\n\
             \"spotify:episode:2\",\"Talk\",\"C\",\"\",\"1\"\r\n\r\n\
             spotify:track:3,Plain,D,,\n";
        let source = parse_csv(text.as_bytes(), playlist_name("My_Road-Trip.CSV")).unwrap();
        assert_eq!(source.name, "My Road Trip");
        assert_eq!(source.tracks.len(), 2);
        assert_eq!(
            source.tracks[0],
            SourceTrack {
                title: "Say \"Hi\", now".into(),
                artists: vec!["A".into(), "B".into()],
                album: "Two\nlines".into(),
                duration_ms: 61000,
            }
        );
        assert_eq!(source.tracks[1].title, "Plain");
    }

    #[test]
    fn latin_1_and_foreign_files() {
        let latin = b"Track Name,Artist Name(s)\nF\xFCr,Die \xC4rzte\n";
        let source = parse_csv(latin, "x".into()).unwrap();
        assert_eq!(source.tracks[0].artists, ["Die Ärzte"]);
        for text in ["", "a,b\n1,2\n", "Track Name,Artist Name(s)\n"] {
            assert_eq!(
                parse_csv(text.as_bytes(), "x".into()),
                Err(ImportError::Csv)
            );
        }
    }

    #[test]
    fn spotify_addresses() {
        for text in [
            "spotify:playlist:37i9dQ",
            " https://open.spotify.com/playlist/37i9dQ?si=abc ",
            "https://open.spotify.com/intl-de/playlist/37i9dQ",
            "open.spotify.com/user/me/playlist/37i9dQ#x",
        ] {
            assert_eq!(spotify_id(text).as_deref(), Some("37i9dQ"), "{text}");
        }
        for text in [
            "",
            "https://open.spotify.com/album/1",
            "https://example.com/playlist/1",
            "spotify:playlist:",
            "https://open.spotify.com/playlist/../x",
        ] {
            assert_eq!(spotify_id(text), None, "{text}");
        }
    }

    /// Answers each request with the next of these.
    fn serve(answers: Vec<(u16, String)>) -> (Spotify, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in answers {
                let (mut socket, _) = listener.accept().unwrap();
                let mut text = String::new();
                let mut buffer = [0; 4096];
                // The whole request, as the body of the login may come on its own.
                while !text.contains("\r\n\r\n")
                    || text.starts_with("POST") && !text.ends_with("client_credentials")
                {
                    let n = socket.read(&mut buffer).unwrap();
                    assert!(n > 0);
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                }
                seen.push(text.lines().next().unwrap_or("").to_string());
                let head = format!(
                    "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).unwrap();
                socket.write_all(body.as_bytes()).unwrap();
            }
            seen
        });
        (Spotify::at(&host, &host), thread)
    }

    #[test]
    fn spotify_playlists_are_read_page_by_page() {
        let (spotify, server) = serve(vec![
            (200, r#"{"access_token":"t"}"#.into()),
            (
                200,
                r#"{"name":"Mix","images":[{"url":"http://i/1"}]}"#.into(),
            ),
            (
                200,
                r#"{"next":"more","items":[
                    {"item":{"type":"track","name":"A","duration_ms":1000,
                        "artists":[{"name":"X"},{"name":"Y"}],"album":{"name":"L"}}},
                    {"item":null},{"item":{"type":"episode","name":"Talk"}}]}"#
                    .into(),
            ),
            (
                200,
                r#"{"next":null,"items":[{"track":{"name":"B","artists":[]}}]}"#.into(),
            ),
        ]);
        let source = spotify.playlist("p", "id", "secret").unwrap();
        assert_eq!(source.image.as_deref(), Some("http://i/1"));
        let titles: Vec<&str> = source.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["A", "B"]);
        assert_eq!(source.tracks[0].artists, ["X", "Y"]);
        let seen = server.join().unwrap();
        assert!(seen[2].contains("/playlists/p/items?limit=100&offset=0"));
        assert!(seen[3].contains("offset=3"));
    }

    #[test]
    fn spotify_refusals_are_told_apart() {
        let (spotify, server) = serve(vec![(400, "{}".into())]);
        assert_eq!(
            spotify.playlist("p", "id", "secret"),
            Err(ImportError::AuthFailed)
        );
        server.join().unwrap();
        let token = (200, r#"{"access_token":"t"}"#.to_string());
        let (spotify, server) = serve(vec![token.clone(), (404, "{}".into())]);
        assert_eq!(
            spotify.playlist("p", "id", "secret"),
            Err(ImportError::NotAccessible)
        );
        server.join().unwrap();
        // The name is there, but not the songs.
        let (spotify, server) = serve(vec![
            token,
            (200, r#"{"name":"Mix"}"#.into()),
            (200, "{}".into()),
        ]);
        assert_eq!(
            spotify.playlist("p", "id", "secret"),
            Err(ImportError::NotAccessible)
        );
        server.join().unwrap();
    }

    fn track(id: &str, title: &str, artist: &str, album: &str, duration: u32) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            album: Some(album.into()),
            duration,
            ..Track::default()
        }
    }

    fn song(title: &str, artist: &str, album: &str, seconds: u64) -> SourceTrack {
        SourceTrack {
            title: title.into(),
            artists: vec![artist.into()],
            album: album.into(),
            duration_ms: seconds * 1000,
        }
    }

    #[test]
    fn songs_are_found_despite_spelling() {
        let library = [
            track("1", "Love", "Taylor Swift", "Else", 200),
            track("2", "Love Story", "Taylor Swift", "Fearless", 235),
            track("3", "Love Story", "Taylor Swift", "Hits", 235),
            track("4", "Love Story (Live)", "Taylor Swift", "Live", 260),
            track("5", "Don’t Stop", "VØJ • Narvent", "", 120),
            track("6", "ガラス", "米津玄師", "", 100),
            track("7", "カラス", "米津玄師", "", 100),
            track("8", "Intro", "Somebody", "", 60),
            track("9", "Halo", "Beyoncé", "", 260),
        ];
        let index = Index::new(library.iter());
        let id = |s: SourceTrack| index.find(&s).map(|t| t.id.as_str());
        assert_eq!(
            id(song("Love Story", "Taylor Swift", "Hits", 235)),
            Some("3")
        );
        assert_eq!(
            id(song("Love Story - Live", "Taylor Swift", "", 260)),
            Some("4")
        );
        assert_eq!(
            id(song(
                "Love Story - Remastered",
                "Taylor Swift",
                "Fearless",
                235
            )),
            Some("2")
        );
        assert_eq!(id(song("Don't Stop", "VOJ", "", 0)), Some("5"));
        assert_eq!(id(song("ガラス", "米津玄師", "", 0)), Some("6"));
        assert_eq!(id(song("HALO", "Beyonce", "", 261)), Some("9"));
        // The same title by somebody else needs the same length.
        assert_eq!(id(song("Intro", "Nobody", "", 90)), None);
        assert_eq!(id(song("Intro", "Nobody", "", 61)), Some("8"));
        assert_eq!(id(song("Missing", "Taylor Swift", "", 200)), None);
        assert_eq!(id(song("Halo", "", "", 0)), None);
    }
}
