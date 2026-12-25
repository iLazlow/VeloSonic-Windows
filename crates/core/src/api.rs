//! Blocking Subsonic client. Call it from background threads only.
//!
//! Request URLs carry the auth token, so neither errors nor logs may include them.
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::models::*;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("network error: {0}")]
    Network(String),
    #[error("server error {code}: {message}")]
    Server { code: i32, message: String },
    #[error("unexpected response from server")]
    Format,
}

pub type Result<T> = std::result::Result<T, ApiError>;

#[derive(Clone)]
pub struct Client {
    pub server: i64,
    host: String,
    username: String,
    token: String,
    salt: String,
    agent: ureq::Agent,
}

#[derive(Debug, Default)]
pub struct ServerInfo {
    pub server_type: Option<String>,
    pub version: Option<String>,
}

/// Percent-encodes a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Adds a scheme if the user typed a bare host name and drops trailing slashes.
pub fn normalize_host(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

fn list<T: DeserializeOwned>(value: &serde_json::Value, path: &[&str]) -> Result<Vec<T>> {
    let mut node = value;
    for key in path {
        match node.get(key) {
            Some(next) => node = next,
            // Subsonic omits empty lists entirely.
            None => return Ok(Vec::new()),
        }
    }
    Vec::<T>::deserialize(node).map_err(|_| ApiError::Format)
}

fn object<T: DeserializeOwned>(value: &serde_json::Value, key: &str) -> Result<T> {
    T::deserialize(value.get(key).ok_or(ApiError::Format)?).map_err(|_| ApiError::Format)
}

impl Client {
    pub fn new(server: &Server, password: &str) -> Self {
        let salt: String = (0..12)
            .map(|_| char::from(b'a' + rand::random_range(0..26u8)))
            .collect();
        let token = format!("{:x}", md5::compute(format!("{password}{salt}")));
        Self {
            server: server.id,
            host: normalize_host(&server.host),
            username: server.username.clone(),
            token,
            salt,
            agent: crate::net::agent(),
        }
    }

    pub fn url(&self, endpoint: &str, params: &[(&str, &str)]) -> String {
        let mut url = format!(
            "{}/rest/{endpoint}.view?u={}&t={}&s={}&v=1.16.1&c=VeloSonic&f=json",
            self.host,
            encode(&self.username),
            self.token,
            self.salt
        );
        for (key, value) in params {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&encode(value));
        }
        url
    }

    pub fn cover_url(&self, id: &str, size: u32) -> String {
        // Some bridge servers put a complete image URL into `coverArt`.
        if id.starts_with("http://") || id.starts_with("https://") {
            return id.to_string();
        }
        self.url("getCoverArt", &[("id", id), ("size", &size.to_string())])
    }

    pub fn stream_url(&self, id: &str, format: Option<&str>, max_kbps: Option<u32>) -> String {
        let kbps = max_kbps.map(|k| k.to_string());
        let mut params = vec![("id", id)];
        if let Some(format) = format {
            params.push(("format", format));
        }
        if let Some(kbps) = &kbps {
            params.push(("maxBitRate", kbps));
        }
        self.url("stream", &params)
    }

    fn call(&self, endpoint: &str, params: &[(&str, &str)]) -> Result<serde_json::Value> {
        read_envelope(self.agent.get(&self.url(endpoint, params)).call())
    }

    pub fn ping(&self) -> Result<ServerInfo> {
        let body = self.call("ping", &[])?;
        let text = |key: &str| body.get(key).and_then(|v| v.as_str()).map(str::to_string);
        Ok(ServerInfo {
            server_type: text("type"),
            version: text("serverVersion"),
        })
    }

    pub fn artists(&self) -> Result<Vec<Artist>> {
        let body = self.call("getArtists", &[])?;
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Index {
            artist: Vec<Artist>,
        }
        let mut artists: Vec<Artist> = list::<Index>(&body, &["artists", "index"])?
            .into_iter()
            .flat_map(|i| i.artist)
            .collect();
        artists.iter_mut().for_each(|a| a.server = self.server);
        Ok(artists)
    }

    pub fn artist_albums(&self, id: &str) -> Result<Vec<Album>> {
        let body = self.call("getArtist", &[("id", id)])?;
        Ok(self.tag_albums(list(&body, &["artist", "album"])?))
    }

    /// `kind` is a getAlbumList2 type such as `newest`, `recent`, `frequent` or `random`.
    pub fn album_list(&self, kind: &str, size: u32, offset: u32) -> Result<Vec<Album>> {
        let body = self.call(
            "getAlbumList2",
            &[
                ("type", kind),
                ("size", &size.to_string()),
                ("offset", &offset.to_string()),
            ],
        )?;
        Ok(self.tag_albums(list(&body, &["albumList2", "album"])?))
    }

    pub fn album(&self, id: &str) -> Result<(Album, Vec<Track>)> {
        let body = self.call("getAlbum", &[("id", id)])?;
        let mut album: Album = object(&body, "album")?;
        album.server = self.server;
        Ok((album, self.tag_tracks(list(&body, &["album", "song"])?)))
    }

    /// One page of every song on the server (Navidrome answers an empty query with everything).
    pub fn all_songs(&self, count: u32, offset: u32) -> Result<Vec<Track>> {
        let body = self.call(
            "search3",
            &[
                ("query", ""),
                ("artistCount", "0"),
                ("albumCount", "0"),
                ("songCount", &count.to_string()),
                ("songOffset", &offset.to_string()),
            ],
        )?;
        Ok(self.tag_tracks(list(&body, &["searchResult3", "song"])?))
    }

    pub fn all_albums(&self, count: u32, offset: u32) -> Result<Vec<Album>> {
        self.album_list("alphabeticalByName", count, offset)
    }

    pub fn starred(&self) -> Result<Starred> {
        let body = self.call("getStarred2", &[])?;
        let mut artists: Vec<Artist> = list(&body, &["starred2", "artist"])?;
        artists.iter_mut().for_each(|a| a.server = self.server);
        Ok(Starred {
            artists,
            albums: self.tag_albums(list(&body, &["starred2", "album"])?),
            tracks: self.tag_tracks(list(&body, &["starred2", "song"])?),
        })
    }

    /// `key` is `id`, `albumId` or `artistId`.
    pub fn set_star(&self, key: &str, id: &str, on: bool) -> Result<()> {
        self.call(if on { "star" } else { "unstar" }, &[(key, id)])?;
        Ok(())
    }

    /// One to five stars; 0 takes the rating away.
    pub fn set_rating(&self, id: &str, stars: u8) -> Result<()> {
        self.call("setRating", &[("id", id), ("rating", &stars.to_string())])?;
        Ok(())
    }

    /// `time` is when a song was listened to, in milliseconds since 1970; without it the
    /// server takes the time of the call.
    pub fn scrobble(&self, id: &str, submission: bool, time: Option<u64>) -> Result<()> {
        let submission = if submission { "true" } else { "false" };
        let time = time.map(|t| t.to_string());
        let mut params = vec![("id", id), ("submission", submission)];
        if let Some(time) = &time {
            params.push(("time", time));
        }
        self.call("scrobble", &params)?;
        Ok(())
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let body = self.call("getPlaylists", &[])?;
        let mut playlists: Vec<Playlist> = list(&body, &["playlists", "playlist"])?;
        playlists.iter_mut().for_each(|p| p.server = self.server);
        Ok(playlists)
    }

    pub fn playlist(&self, id: &str) -> Result<Playlist> {
        let body = self.call("getPlaylist", &[("id", id)])?;
        let mut playlist: Playlist = object(&body, "playlist")?;
        playlist.server = self.server;
        playlist.entry = self.tag_tracks(std::mem::take(&mut playlist.entry));
        Ok(playlist)
    }

    pub fn create_playlist(&self, name: &str) -> Result<()> {
        self.call("createPlaylist", &[("name", name)])?;
        Ok(())
    }

    pub fn update_playlist(&self, id: &str, name: &str, public: bool) -> Result<()> {
        self.call(
            "updatePlaylist",
            &[
                ("playlistId", id),
                ("name", name),
                ("public", if public { "true" } else { "false" }),
            ],
        )?;
        Ok(())
    }

    /// Gives a playlist its own cover. Only Navidrome's own API can do that, and it wants a
    /// login with the password.
    pub fn upload_playlist_image(&self, id: &str, password: &str, jpeg: &[u8]) -> Result<()> {
        let network = |e: ureq::Error| ApiError::Network(e.to_string());
        let login = serde_json::json!({ "username": self.username, "password": password });
        let mut response = self
            .agent
            .post(&format!("{}/auth/login", self.host))
            .header("Content-Type", "application/json")
            .send(login.to_string())
            .map_err(network)?;
        let text = response.body_mut().read_to_string().map_err(network)?;
        let token = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("token")?.as_str().map(str::to_string))
            .ok_or(ApiError::Format)?;

        let boundary = format!("VeloSonic{}", self.salt);
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; \
             filename=\"cover.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(jpeg);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        self.agent
            .post(&format!("{}/api/playlist/{}/image", self.host, encode(id)))
            .header("x-nd-authorization", &format!("Bearer {token}"))
            .header(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(&body[..])
            .map_err(network)?;
        Ok(())
    }

    pub fn delete_playlist(&self, id: &str) -> Result<()> {
        self.call("deletePlaylist", &[("id", id)])?;
        Ok(())
    }

    pub fn add_to_playlist(&self, playlist: &str, track: &str) -> Result<()> {
        self.call(
            "updatePlaylist",
            &[("playlistId", playlist), ("songIdToAdd", track)],
        )?;
        Ok(())
    }

    pub fn remove_from_playlist(&self, playlist: &str, index: usize) -> Result<()> {
        self.call(
            "updatePlaylist",
            &[
                ("playlistId", playlist),
                ("songIndexToRemove", &index.to_string()),
            ],
        )?;
        Ok(())
    }

    /// The saved queue of this user, if the server holds one.
    pub fn play_queue(&self) -> Result<Option<PlayQueue>> {
        let body = self.call("getPlayQueue", &[])?;
        parse_play_queue(&body, self.server)
    }

    /// Saves the queue for other devices; no ids at all clear it. Sent as a form, because
    /// a long queue does not fit into an address. Of a huge queue only the part around
    /// the current song is sent, as servers limit the number of parameters.
    pub fn save_play_queue(
        &self,
        ids: &[&str],
        current: Option<&str>,
        position_ms: u64,
    ) -> Result<()> {
        let position = position_ms.to_string();
        let mut form: Vec<(&str, &str)> = saved_part(ids, current)
            .iter()
            .map(|id| ("id", *id))
            .collect();
        if let Some(current) = current {
            form.push(("current", current));
            form.push(("position", &position));
        }
        let response = self
            .agent
            .post(&self.url("savePlayQueue", &[]))
            .send_form(form);
        read_envelope(response)?;
        Ok(())
    }

    pub fn radio_stations(&self) -> Result<Vec<RadioStation>> {
        let body = self.call("getInternetRadioStations", &[])?;
        let mut stations: Vec<RadioStation> =
            list(&body, &["internetRadioStations", "internetRadioStation"])?;
        stations.iter_mut().for_each(|s| s.server = self.server);
        Ok(stations)
    }

    pub fn similar_songs(&self, id: &str, count: u32) -> Result<Vec<Track>> {
        let body = self.call(
            "getSimilarSongs2",
            &[("id", id), ("count", &count.to_string())],
        )?;
        Ok(self.tag_tracks(list(&body, &["similarSongs2", "song"])?))
    }

    /// Songs that sound alike; needs an analysis plugin on the server.
    pub fn sonic_similar(&self, id: &str, count: u32) -> Result<Vec<Track>> {
        #[derive(serde::Deserialize)]
        struct Match {
            entry: Track,
        }
        let body = self.call(
            "getSonicSimilarTracks",
            &[("id", id), ("count", &count.to_string())],
        )?;
        let matches: Vec<Match> = list(&body, &["sonicSimilarTracks", "sonicMatch"])?;
        Ok(self.tag_tracks(matches.into_iter().map(|m| m.entry).collect()))
    }

    /// Biography and similar artists; empty unless the server has a metadata provider.
    pub fn artist_info(&self, id: &str) -> Result<ArtistInfo> {
        let body = self.call("getArtistInfo2", &[("id", id), ("count", "8")])?;
        let mut info: ArtistInfo = object(&body, "artistInfo2")?;
        info.similar_artist
            .iter_mut()
            .for_each(|a| a.server = self.server);
        Ok(info)
    }

    /// The recording code of a song, which finds lyrics more reliably than its name.
    pub fn isrc(&self, id: &str) -> Result<Option<String>> {
        let body = self.call("getSong", &[("id", id)])?;
        let isrc = body.get("song").and_then(|s| s.get("isrc"));
        let first = isrc.and_then(|v| v.as_array()?.first()?.as_str());
        Ok(first.map(str::to_string))
    }

    pub fn lyrics(&self, id: &str) -> Result<crate::lyrics::Lyrics> {
        // `enhanced` asks for word timing; servers without it ignore the wish.
        let body = self.call("getLyricsBySongId", &[("id", id), ("enhanced", "true")])?;
        Ok(crate::lyrics::from_structured(list(
            &body,
            &["lyricsList", "structuredLyrics"],
        )?))
    }

    fn tag_albums(&self, mut albums: Vec<Album>) -> Vec<Album> {
        albums.iter_mut().for_each(|a| a.server = self.server);
        albums
    }

    fn tag_tracks(&self, mut tracks: Vec<Track>) -> Vec<Track> {
        tracks.iter_mut().for_each(|t| t.server = self.server);
        tracks
    }
}

fn read_envelope(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<serde_json::Value> {
    let text = response
        .map_err(|e| ApiError::Network(e.to_string()))?
        .body_mut()
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| ApiError::Network(e.to_string()))?;
    parse_envelope(&text)
}

/// Songs of a queue that are saved at most.
const SAVED_LIMIT: usize = 5000;

/// Keeps a few songs before the current one and as many after it as fit.
fn saved_part<'a>(ids: &'a [&'a str], current: Option<&str>) -> &'a [&'a str] {
    if ids.len() <= SAVED_LIMIT {
        return ids;
    }
    let at = current
        .and_then(|current| ids.iter().position(|id| *id == current))
        .unwrap_or(0);
    let start = at.saturating_sub(500).min(ids.len() - SAVED_LIMIT);
    &ids[start..start + SAVED_LIMIT]
}

fn parse_play_queue(body: &serde_json::Value, server: i64) -> Result<Option<PlayQueue>> {
    if body.get("playQueue").is_none() {
        return Ok(None);
    }
    let mut queue: PlayQueue = object(body, "playQueue")?;
    queue.server = server;
    queue.entry.iter_mut().for_each(|t| t.server = server);
    Ok((!queue.entry.is_empty()).then_some(queue))
}

fn parse_envelope(text: &str) -> Result<serde_json::Value> {
    let mut json: serde_json::Value = serde_json::from_str(text).map_err(|_| ApiError::Format)?;
    let body = json
        .get_mut("subsonic-response")
        .map(serde_json::Value::take)
        .ok_or(ApiError::Format)?;
    if body.get("status").and_then(|s| s.as_str()) == Some("ok") {
        return Ok(body);
    }
    let error = body.get("error");
    Err(ApiError::Server {
        code: error
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_i64())
            .unwrap_or(0) as i32,
        message: error
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown error")
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_errors_are_reported() {
        let err = parse_envelope(
            r#"{"subsonic-response":{"status":"failed","error":{"code":40,"message":"Wrong"}}}"#,
        );
        assert!(matches!(err, Err(ApiError::Server { code: 40, .. })));
    }

    #[test]
    fn host_and_query_are_normalized() {
        assert_eq!(
            normalize_host(" music.example.com/ "),
            "https://music.example.com"
        );
        assert_eq!(
            normalize_host("http://10.0.0.2:4533"),
            "http://10.0.0.2:4533"
        );
        assert_eq!(encode("a b&ü"), "a%20b%26%C3%BC");
    }

    #[test]
    fn huge_queues_are_cut_around_the_current_song() {
        let names: Vec<String> = (0..12_000).map(|i| i.to_string()).collect();
        let ids: Vec<&str> = names.iter().map(String::as_str).collect();
        for (current, first) in [("0", "0"), ("6000", "5500"), ("11999", "7000")] {
            let part = saved_part(&ids, Some(current));
            assert_eq!((part.len(), part[0]), (SAVED_LIMIT, first));
            assert!(part.contains(&current));
        }
        assert_eq!(saved_part(&ids[..3], Some("1")), &ids[..3]);
    }

    #[test]
    fn play_queues_are_optional() {
        let none = serde_json::json!({ "status": "ok" });
        assert_eq!(parse_play_queue(&none, 3).unwrap(), None);
        let saved = serde_json::json!({ "playQueue": {
            "entry": [{ "id": "a" }, { "id": "b" }],
            "current": "b",
            "position": 4200,
        }});
        let queue = parse_play_queue(&saved, 3).unwrap().unwrap();
        assert_eq!((queue.index(), queue.position), (1, 4200));
        assert!(queue.entry.iter().all(|t| t.server == 3));
    }

    #[test]
    fn missing_lists_are_empty() {
        let body = serde_json::json!({ "starred2": {} });
        assert!(
            list::<Track>(&body, &["starred2", "song"])
                .unwrap()
                .is_empty()
        );
    }
}
