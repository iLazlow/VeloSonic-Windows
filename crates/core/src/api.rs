//! Blocking Subsonic client. Call it from background threads only.
//!
//! Request URLs carry the auth token, so neither errors nor logs may include them.
use std::collections::HashMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::models::*;
use crate::romaji::Names;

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

#[derive(Clone, Debug, Default)]
pub struct ServerInfo {
    pub server_type: Option<String>,
    pub version: Option<String>,
}

/// Percent-encodes a query value.
pub(crate) fn encode(value: &str) -> String {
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

/// How many of a kind a search asks for, as on iOS.
pub const FOUND_ARTISTS: usize = 40;
pub const FOUND_ALBUMS: usize = 40;
pub const FOUND_SONGS: usize = 100;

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
        crate::log::keep_secret(&normalize_host(&server.host), &server.username, password);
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

    /// A small MP3 from `start` seconds on, or from the beginning if the server cannot do that.
    pub fn excerpt_url(&self, id: &str, start: u32) -> String {
        let start = start.to_string();
        let params = [
            ("id", id),
            ("format", "mp3"),
            ("maxBitRate", "128"),
            ("timeOffset", &start),
        ];
        self.url("stream", &params)
    }

    fn call(&self, endpoint: &str, params: &[(&str, &str)]) -> Result<serde_json::Value> {
        read_envelope(self.agent.get(&self.url(endpoint, params)).call())
    }

    /// A ping that also tells what happened, for the login page. The password is not in it.
    pub fn ping_traced(&self) -> (Result<ServerInfo>, Vec<String>) {
        let mut trace = Vec::new();
        let mut note = |text: String| trace.push(format!("[{}] {text}", crate::log::clock()));
        note(format!("Host: {}, user: {}", self.host, self.username));
        let url = self.url("ping", &[]);
        let hidden = url
            .replace(&format!("t={}", self.token), "t=***")
            .replace(&format!("s={}", self.salt), "s=***");
        note(format!("GET {hidden}"));
        let response = self.agent.get(&url).call();
        if let Ok(response) = &response {
            note(format!("HTTP {}", response.status()));
        }
        let result = read_text(response).and_then(|text| {
            let start: String = text.chars().take(200).collect();
            note(format!("Response: {start}"));
            server_info(&parse_envelope(&text)?)
        });
        match &result {
            Ok(_) => note("OK".into()),
            Err(e) => note(format!("Error: {e}")),
        }
        (result, trace)
    }

    pub fn ping(&self) -> Result<ServerInfo> {
        server_info(&self.call("ping", &[])?)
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

    pub fn search(&self, text: &str) -> Result<Found> {
        let body = self.call(
            "search3",
            &[
                ("query", text),
                ("artistCount", &FOUND_ARTISTS.to_string()),
                ("albumCount", &FOUND_ALBUMS.to_string()),
                ("songCount", &FOUND_SONGS.to_string()),
            ],
        )?;
        let mut artists: Vec<Artist> = list(&body, &["searchResult3", "artist"])?;
        artists.iter_mut().for_each(|a| a.server = self.server);
        Ok(Found {
            artists,
            albums: self.tag_albums(list(&body, &["searchResult3", "album"])?),
            tracks: self.tag_tracks(list(&body, &["searchResult3", "song"])?),
        })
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

    /// A login for Navidrome's own API, which wants the password.
    fn native_token(&self, password: &str) -> Result<String> {
        let login = serde_json::json!({ "username": self.username, "password": password });
        let answer = read_json(
            self.agent
                .post(&format!("{}/auth/login", self.host))
                .header("Content-Type", "application/json")
                .send(login.to_string()),
        )?;
        let token = answer.get("token").and_then(|t| t.as_str());
        Ok(format!("Bearer {}", token.ok_or(ApiError::Format)?))
    }

    fn native<T: DeserializeOwned>(&self, token: &str, path: &str) -> Result<T> {
        let text = read_text(
            self.agent
                .get(&format!("{}/api/{path}", self.host))
                .header("x-nd-authorization", token)
                .call(),
        )?;
        serde_json::from_str(&text).map_err(|_| ApiError::Format)
    }

    /// The names in Latin letters of all songs that carry them, by song id. Fails on servers
    /// other than Navidrome.
    pub fn romaji(&self, password: &str) -> Result<HashMap<String, Names>> {
        #[derive(Deserialize)]
        struct Tag {
            id: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Tags {
            romaji_title: Vec<String>,
            romaji_artist: Vec<String>,
            romaji_album: Vec<String>,
        }
        #[derive(Deserialize)]
        struct Song {
            id: String,
            #[serde(default)]
            tags: Option<Tags>,
        }
        const PAGE: usize = 1000;
        let token = self.native_token(password)?;
        let mut all = HashMap::new();
        // Asking for the songs by the values of the tags spares reading the whole library.
        for name in ["romaji_title", "romaji_artist", "romaji_album"] {
            let tags: Vec<Tag> =
                self.native(&token, &format!("tag?tag_name={name}&_start=0&_end=100000"))?;
            for some in tags.chunks(TAGS_PER_REQUEST) {
                let wanted: String = some
                    .iter()
                    .map(|t| format!("&{name}={}", encode(&t.id)))
                    .collect();
                for start in (0..).step_by(PAGE) {
                    let end = start + PAGE;
                    let path = format!("song?_sort=id&_start={start}&_end={end}{wanted}");
                    let songs: Vec<Song> = self.native(&token, &path)?;
                    let last = songs.len() < PAGE;
                    for song in songs {
                        let tags = song.tags.unwrap_or_default();
                        let first = |values: Vec<String>| values.into_iter().next();
                        let names = Names {
                            title: first(tags.romaji_title),
                            artists: tags.romaji_artist,
                            album: first(tags.romaji_album),
                        };
                        if names != Names::default() {
                            all.insert(song.id, names);
                        }
                    }
                    if last {
                        break;
                    }
                }
            }
        }
        Ok(all)
    }

    /// Creates a smart playlist and returns its id. Only Navidrome has them.
    pub fn create_smart_playlist(
        &self,
        password: &str,
        name: &str,
        public: bool,
        rules: &serde_json::Value,
    ) -> Result<String> {
        let token = self.native_token(password)?;
        let body = serde_json::json!({ "name": name, "public": public, "rules": rules });
        let answer = read_json(
            self.agent
                .post(&format!("{}/api/playlist", self.host))
                .header("x-nd-authorization", &token)
                .header("Content-Type", "application/json")
                .send(body.to_string()),
        )?;
        object(&answer, "id")
    }

    /// The rules of a smart playlist.
    pub fn smart_rules(&self, password: &str, id: &str) -> Result<serde_json::Value> {
        let token = self.native_token(password)?;
        let mut answer = read_json(
            self.agent
                .get(&format!("{}/api/playlist/{}", self.host, encode(id)))
                .header("x-nd-authorization", &token)
                .call(),
        )?;
        let rules = answer.get_mut("rules").map(serde_json::Value::take);
        rules.filter(|r| r.is_object()).ok_or(ApiError::Format)
    }

    pub fn update_smart_playlist(
        &self,
        password: &str,
        id: &str,
        name: &str,
        public: bool,
        rules: &serde_json::Value,
    ) -> Result<()> {
        let token = self.native_token(password)?;
        let body = serde_json::json!({ "name": name, "public": public, "rules": rules });
        self.agent
            .put(&format!("{}/api/playlist/{}", self.host, encode(id)))
            .header("x-nd-authorization", &token)
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(())
    }

    /// Creates a playlist with these songs, or replaces all songs of `existing`, which keeps
    /// its id. Returns the id. After an error the playlist may hold only some of the songs.
    pub fn write_playlist(
        &self,
        existing: Option<&str>,
        name: &str,
        songs: &[&str],
    ) -> Result<String> {
        let mut batches = songs.chunks(SONGS_PER_REQUEST);
        let mut form = vec![("name", name)];
        if let Some(id) = existing {
            form.push(("playlistId", id));
        }
        form.extend(batches.next().into_iter().flatten().map(|s| ("songId", *s)));
        let body = self.post("createPlaylist", form)?;
        let id = match existing {
            Some(id) => id.to_string(),
            None => object::<Playlist>(&body, "playlist")?.id,
        };
        for batch in batches {
            self.add_to_playlist(&id, batch)?;
        }
        Ok(id)
    }

    /// For lists that do not fit into an address.
    fn post(&self, endpoint: &str, form: Vec<(&str, &str)>) -> Result<serde_json::Value> {
        read_envelope(self.agent.post(&self.url(endpoint, &[])).send_form(form))
    }

    /// Gives a playlist its own cover. Only Navidrome's own API can do that.
    pub fn upload_playlist_image(&self, id: &str, password: &str, jpeg: &[u8]) -> Result<()> {
        let token = self.native_token(password)?;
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
            .header("x-nd-authorization", &token)
            .header(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(&body[..])
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(())
    }

    pub fn delete_playlist(&self, id: &str) -> Result<()> {
        self.call("deletePlaylist", &[("id", id)])?;
        Ok(())
    }

    pub fn add_to_playlist(&self, playlist: &str, songs: &[&str]) -> Result<()> {
        for batch in songs.chunks(SONGS_PER_REQUEST) {
            let mut form = vec![("playlistId", playlist)];
            form.extend(batch.iter().map(|s| ("songIdToAdd", *s)));
            self.post("updatePlaylist", form)?;
        }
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
        self.post("savePlayQueue", form)?;
        Ok(())
    }

    /// Whether this account may scan and see what others play.
    pub fn is_admin(&self) -> Result<bool> {
        let body = self.call("getUser", &[("username", &self.username)])?;
        let role = body.get("user").and_then(|u| u.get("adminRole"));
        Ok(role.and_then(|r| r.as_bool()).unwrap_or(false))
    }

    pub fn scan_status(&self) -> Result<ScanStatus> {
        object(&self.call("getScanStatus", &[])?, "scanStatus")
    }

    /// Lets the server look for changed music files; `full` reads every file again.
    pub fn start_scan(&self, full: bool) -> Result<ScanStatus> {
        let full = if full { "true" } else { "false" };
        object(
            &self.call("startScan", &[("fullScan", full)])?,
            "scanStatus",
        )
    }

    pub fn now_playing(&self) -> Result<Vec<NowPlaying>> {
        list(&self.call("getNowPlaying", &[])?, &["nowPlaying", "entry"])
    }

    pub fn shares(&self) -> Result<Vec<Share>> {
        let mut shares: Vec<Share> = list(&self.call("getShares", &[])?, &["shares", "share"])?;
        shares.iter_mut().for_each(|s| s.server = self.server);
        Ok(shares)
    }

    /// Makes a public link. `expires` is in milliseconds since 1970; without it the server
    /// decides, which for Navidrome means a year.
    pub fn create_share(
        &self,
        password: &str,
        id: &str,
        description: &str,
        expires: Option<i64>,
        downloads: bool,
    ) -> Result<Share> {
        let expires = expires.map(|e| e.to_string());
        let mut form = vec![("id", id)];
        if !description.is_empty() {
            form.push(("description", description));
        }
        if let Some(expires) = &expires {
            form.push(("expires", expires));
        }
        let body = self.post("createShare", form)?;
        let mut share = list::<Share>(&body, &["shares", "share"])?
            .into_iter()
            .next()
            .ok_or(ApiError::Format)?;
        share.server = self.server;
        if let Err(e) = self.allow_downloads(password, &share, description, downloads) {
            // Better no link than one that allows more than was asked for.
            let _ = self.delete_share(&share.id);
            return Err(e);
        }
        Ok(share)
    }

    /// Only Navidrome's own API knows this choice; other servers do without.
    fn allow_downloads(
        &self,
        password: &str,
        share: &Share,
        description: &str,
        downloads: bool,
    ) -> Result<()> {
        let kind = self.ping()?.server_type.unwrap_or_default();
        if !kind.eq_ignore_ascii_case("navidrome") {
            return Ok(());
        }
        let token = self.native_token(password)?;
        // The server forgets what is not sent along.
        let body = serde_json::json!({
            "downloadable": downloads,
            "description": description,
            "expiresAt": share.expires,
        });
        self.agent
            .put(&format!("{}/api/share/{}", self.host, encode(&share.id)))
            .header("x-nd-authorization", &token)
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(())
    }

    pub fn delete_share(&self, id: &str) -> Result<()> {
        self.call("deleteShare", &[("id", id)])?;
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
    /// Biography and at most `count` similar artists.
    pub fn artist_info(&self, id: &str, count: u32) -> Result<ArtistInfo> {
        let count = count.to_string();
        let body = self.call("getArtistInfo2", &[("id", id), ("count", &count)])?;
        let mut info: ArtistInfo = object(&body, "artistInfo2")?;
        info.similar_artist
            .iter_mut()
            .for_each(|a| a.server = self.server);
        Ok(info)
    }

    /// The best known songs of an artist, as far as the server has them.
    pub fn top_songs(&self, artist: &str, count: u32) -> Result<Vec<Track>> {
        let count = count.to_string();
        let body = self.call("getTopSongs", &[("artist", artist), ("count", &count)])?;
        Ok(self.tag_tracks(list(&body, &["topSongs", "song"])?))
    }

    /// All a server tells about an album, without its songs.
    pub fn album_details(&self, id: &str) -> Result<serde_json::Value> {
        let mut body = self.call("getAlbum", &[("id", id)])?;
        let mut album = body["album"].take();
        if let Some(fields) = album.as_object_mut() {
            fields.remove("song");
        }
        Ok(album)
    }

    /// The recording code of a song, which finds lyrics more reliably than its name.
    pub fn isrc(&self, id: &str) -> Result<Option<String>> {
        let song = self.song(id)?;
        let first = song["isrc"]
            .as_array()
            .and_then(|all| all.first()?.as_str());
        Ok(first.map(str::to_string))
    }

    /// All a server tells about a song, also what the library does not keep.
    pub fn song(&self, id: &str) -> Result<serde_json::Value> {
        let mut body = self.call("getSong", &[("id", id)])?;
        Ok(body["song"].take())
    }

    pub fn track(&self, id: &str) -> Result<Track> {
        let mut track: Track = object(&self.call("getSong", &[("id", id)])?, "song")?;
        track.server = self.server;
        Ok(track)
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

type Response = std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>;

fn read_envelope(response: Response) -> Result<serde_json::Value> {
    parse_envelope(&read_text(response)?)
}

fn read_json(response: Response) -> Result<serde_json::Value> {
    serde_json::from_str(&read_text(response)?).map_err(|_| ApiError::Format)
}

fn read_text(response: Response) -> Result<String> {
    response
        .map_err(|e| ApiError::Network(e.to_string()))?
        .body_mut()
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| ApiError::Network(e.to_string()))
}

fn server_info(body: &serde_json::Value) -> Result<ServerInfo> {
    let text = |key: &str| body.get(key).and_then(|v| v.as_str()).map(str::to_string);
    Ok(ServerInfo {
        server_type: text("type"),
        version: text("serverVersion"),
    })
}

/// Keeps the address below the length servers accept.
const TAGS_PER_REQUEST: usize = 150;

/// Songs one request to change a playlist carries.
const SONGS_PER_REQUEST: usize = 200;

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
    // The request itself counts as answered.
    crate::log::write(|| format!("[Server] refused: {}", error.unwrap_or(&body)));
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
    fn the_trace_of_a_failed_login_keeps_the_secrets() {
        let server = Server {
            host: "http://127.0.0.1:1".into(),
            username: "me".into(),
            ..Server::default()
        };
        let client = Client::new(&server, "hush-hush");
        let (result, trace) = client.ping_traced();
        assert!(result.is_err());
        let trace = trace.join("\n");
        assert!(trace.contains("t=***&s=***") && trace.contains("Error: "));
        for secret in ["hush-hush", &client.token, &client.salt] {
            assert!(!trace.contains(secret));
        }
    }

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
