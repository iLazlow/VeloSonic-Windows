//! Application state and everything that changes it.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use souvlaki::MediaControlEvent;
use velosonic_core::api::{Client, normalize_host};
use velosonic_core::audio::{Command, Engine, Event, Source, State, playable};
use velosonic_core::db::Db;
use velosonic_core::l10n::t;
use velosonic_core::models::*;
use velosonic_core::queue::{Queue, Repeat};
use velosonic_core::settings::{EQ_PRESETS, ReplayGainMode, Settings};
use velosonic_core::{cache, net, paths, secrets, sync};
use windows_reactor::*;

use crate::media::Media;
use crate::memo::Memo;
use crate::shell;
use crate::state::*;
use crate::ui;
use crate::ui::backdrop;

#[derive(Clone)]
pub enum Message {
    WindowReady(usize),
    Resized(f64),
    External(Vec<Arc<Mutex<Option<External>>>>),

    Navigate(Page),
    NavSelected(Option<String>),
    Back,

    Field(Field, String),
    Login,
    LoggedIn(Result<Server, String>),

    Sync,
    Synced(Result<(), String>),
    RemoteLoaded(Box<Result<Remote, String>>),
    PlaylistLoaded(Box<Result<Playlist, String>>),

    Play(Arc<Vec<Track>>, usize),
    PlayShuffled(Arc<Vec<Track>>),
    PlayStation(i64, String),
    TrackMenu(Box<Track>, TrackAction),
    ToggleStar(StarKind, i64, String),
    DownloadAll(Arc<Vec<Track>>),
    Downloaded(Box<Track>, Result<PathBuf, String>),

    TogglePlay,
    Next,
    Previous,
    ToggleShuffle,
    CycleRepeat,
    Seek(f64),
    Volume(f64),
    JumpTo(usize),
    RemoveQueued(usize),
    ClearQueue,
    LyricsLoaded(Box<LyricsState>),
    ToggleLyrics,

    Search(String),
    ScrollShelf(&'static str, f64),
    SectionLoaded(&'static str, Arc<Vec<Album>>),
    AboutLoaded(Box<About>),

    ShowDialog(Dialog),
    DialogName(String),
    DialogServer(usize),
    DialogClosed(ContentDialogResult),

    ReplayGain(usize),
    EqEnabled(bool),
    EqPreset(usize),
    EqBand(usize, f64),
    StreamQuality(usize),
    Offline(bool),
    Scrobble(bool),
    ServerVisible(i64, bool),
    AddServer,
    ShowLyrics(bool),
    SyncQueueEnabled(bool),
    CacheLimit(usize),
    Precache(bool),
    PrecacheCount(usize),
    StorageMeasured(Box<StorageUse>),

    /// Loads the newest queue a server has saved.
    FetchQueue,
    QueueFetched(Box<Result<Option<PlayQueue>, String>>),

    /// Outcome of a fire-and-forget server call.
    Done(Result<(), String>),
    PlaylistEdited(Result<(), String>),
    Dismiss,
}

pub const STREAM_QUALITIES: [(&str, Option<&str>, Option<u32>); 5] = [
    ("Original", None, None),
    ("MP3 320 kbps", Some("mp3"), Some(320)),
    ("MP3 192 kbps", Some("mp3"), Some(192)),
    ("MP3 128 kbps", Some("mp3"), Some(128)),
    ("AAC 256 kbps", Some("aac"), Some(256)),
];

/// Choices for the stream cache, in megabytes.
pub const CACHE_LIMITS: [u32; 6] = [250, 500, 1024, 2048, 5120, 10240];

/// Choices for how many upcoming songs are fetched ahead.
pub const PRECACHE_COUNTS: [u32; 5] = [1, 3, 5, 10, 20];

pub struct VeloSonic {
    pub db: Db,
    pub settings: Settings,
    pub servers: Vec<Server>,
    pub clients: HashMap<i64, Client>,
    pub pages: Vec<Page>,
    pub library: Library,
    pub remote: Remote,
    pub starred: HashSet<ItemKey>,
    pub playlist: Option<Playlist>,
    pub downloads: HashSet<ItemKey>,
    pub downloading: usize,
    pub download_queue: VecDeque<Track>,
    pub active_download: Option<ItemKey>,
    /// File keys of the songs in the stream cache.
    pub cached: HashSet<String>,
    /// What the playing web radio announces.
    pub radio_title: Option<String>,
    /// Counts station starts; a title poller ends once it is outdated.
    radio_generation: Arc<AtomicUsize>,
    pub queue: Queue,
    pub state: State,
    pub position: f64,
    pub lyrics: Option<LyricsState>,
    pub radio: Option<RadioStation>,
    pub search: String,
    pub login: LoginForm,
    pub dialog: Option<Dialog>,
    pub syncing: bool,
    pub sync_progress: (usize, usize),
    pub shelves: HashMap<&'static str, ShelfScroll>,
    pub section: Option<(&'static str, Arc<Vec<Album>>)>,
    pub about: Option<About>,
    pub notice: Option<String>,
    pub width: f64,
    /// Bumped whenever something that list rows show has changed.
    pub revision: u64,
    pub memo: Memo,
    pub recent_playlists: Vec<RecentPlaylist>,
    pub fetching_queue: bool,
    /// Measured when the storage settings open.
    pub storage: Option<StorageUse>,
    queue_saved: Option<Instant>,
    /// Counts pre-cache runs; an outdated one stops.
    precache_generation: Arc<AtomicUsize>,
    /// Held by the one run that is downloading.
    precache_running: Arc<Mutex<()>>,
    scrobbled: bool,
    /// An index-based playlist edit is on its way; another one would hit the wrong song.
    playlist_busy: bool,
    loaded: bool,
    engine: Engine,
    media: Media,
    events: Arc<Mutex<Receiver<External>>>,
    events_in: Sender<External>,
}

/// Runs a blocking server call off the UI thread.
fn background(
    context: &ComponentContext<VeloSonic>,
    work: impl FnOnce() -> Message + Send + 'static,
) {
    _ = context.spawn_background(move |_| work());
}

impl VeloSonic {
    pub fn page(&self) -> &Page {
        self.pages.last().unwrap_or(&Page::Home)
    }

    /// The page under the now-playing overlay.
    pub fn base_page(&self) -> &Page {
        self.pages
            .iter()
            .rev()
            .find(|p| **p != Page::NowPlaying)
            .unwrap_or(&Page::Home)
    }

    /// Room for all columns of the track table.
    pub fn wide(&self) -> bool {
        self.width >= 1150.0
    }

    /// The small picture behind headers, blurred when shown.
    pub fn backdrop(&self, server: i64, id: Option<&str>) -> Option<backdrop::Source> {
        let id = id.filter(|i| !i.is_empty())?;
        let client = self.client(server)?;
        let full = paths::artwork_dir().join(paths::file_key(server, id));
        Some(backdrop::Source {
            url: if self.settings.offline {
                String::new()
            } else {
                client.cover_url(id, 64)
            },
            small: full.with_extension("bg"),
            full,
        })
    }

    /// Similar music of the playing track, once loaded.
    pub fn about_current(&self) -> Option<&About> {
        let track = self.current()?;
        self.about
            .as_ref()
            .filter(|a| a.key.0 == track.server && a.key.1 == track.id)
    }

    pub fn client(&self, server: i64) -> Option<&Client> {
        self.clients.get(&server)
    }

    /// Cache location and URL for a cover image.
    pub fn cover(&self, server: i64, id: Option<&str>) -> Option<(String, PathBuf)> {
        let id = id.filter(|i| !i.is_empty())?;
        let client = self.client(server)?;
        // An empty URL means: only what is already on disk.
        let url = if self.settings.offline {
            String::new()
        } else {
            client.cover_url(id, 320)
        };
        let path = paths::artwork_dir().join(paths::file_key(server, id));
        Some((url, path))
    }

    pub fn is_starred(&self, server: i64, id: &str) -> bool {
        self.starred.contains(&(server, id.to_string()))
    }

    pub fn current(&self) -> Option<&Track> {
        if self.radio.is_some() {
            None
        } else {
            self.queue.current()
        }
    }

    fn visible_clients(&self) -> Vec<Client> {
        self.servers
            .iter()
            .filter(|s| s.visible)
            .filter_map(|s| self.clients.get(&s.id).cloned())
            .collect()
    }

    fn reload_servers(&mut self) {
        self.servers = self.db.servers().unwrap_or_default();
        self.clients = self
            .servers
            .iter()
            .filter_map(|s| {
                let password = secrets::load(&s.host, &s.username)?;
                Some((s.id, Client::new(s, &password)))
            })
            .collect();
    }

    fn reload_library(&mut self) {
        self.library = Library {
            artists: Arc::new(self.db.artists().unwrap_or_default()),
            albums: Arc::new(self.db.albums().unwrap_or_default()),
            tracks: Arc::new(self.db.tracks().unwrap_or_default()),
            genres: self.db.genres().unwrap_or_default(),
        };
        self.downloads = self
            .db
            .downloaded_tracks()
            .unwrap_or_default()
            .iter()
            .map(|t| (t.server, t.id.clone()))
            .collect();
        self.revision += 1;
    }

    /// Server data saved by the last successful load, limited to visible servers.
    fn cached_remote(&self) -> Remote {
        let mut remote: Remote = read_json("remote.json").unwrap_or_default();
        let visible = |id: i64| self.servers.iter().any(|s| s.id == id && s.visible);
        for shelf in [
            &mut remote.home.newest,
            &mut remote.home.recent,
            &mut remote.home.frequent,
            &mut remote.home.random,
            &mut remote.starred.albums,
        ] {
            shelf.retain(|a| visible(a.server));
        }
        remote.starred.artists.retain(|a| visible(a.server));
        remote.starred.tracks.retain(|t| visible(t.server));
        remote.playlists.retain(|p| visible(p.server));
        remote.stations.retain(|s| visible(s.server));
        remote
    }

    fn show_cached_remote(&mut self) {
        self.remote = self.cached_remote();
        self.starred = starred_keys(&self.remote.starred);
        self.revision += 1;
    }

    /// `false` with a notice while offline mode forbids contacting servers.
    fn online(&mut self) -> bool {
        if self.settings.offline {
            self.notice = Some(t("settings.servers.offline_mode_active").into());
        }
        !self.settings.offline
    }

    fn start_sync(&mut self, context: &ComponentContext<Self>) {
        let clients = self.visible_clients();
        if self.syncing || self.settings.offline || clients.is_empty() {
            return;
        }
        self.syncing = true;
        self.sync_progress = (0, 0);
        let events = self.events_in.clone();
        background(context, move || {
            let result = Db::open().map_err(|e| e.to_string()).and_then(|mut db| {
                clients.iter().try_for_each(|c| {
                    sync::sync(c, &mut db, &|done, total| {
                        let _ = events.send(External::SyncProgress(done, total));
                    })
                    .map(|_| ())
                })
            });
            Message::Synced(result)
        });
    }

    /// Home shelves, favorites, playlists and radio stations of all visible servers.
    fn load_remote(&self, context: &ComponentContext<Self>) {
        let clients = self.visible_clients();
        if self.settings.offline || clients.is_empty() {
            return;
        }
        _ = context.spawn_background(move |_| {
            let mut remote = Remote::default();
            let mut error = None;
            for c in &clients {
                let mut add = |target: &mut Vec<Album>, kind: &str| match c.album_list(kind, 20, 0)
                {
                    Ok(albums) => target.extend(albums),
                    Err(e) => error = Some(e.to_string()),
                };
                add(&mut remote.home.newest, "newest");
                add(&mut remote.home.recent, "recent");
                add(&mut remote.home.frequent, "frequent");
                add(&mut remote.home.random, "random");
                if let Ok(starred) = c.starred() {
                    remote.starred.artists.extend(starred.artists);
                    remote.starred.albums.extend(starred.albums);
                    remote.starred.tracks.extend(starred.tracks);
                }
                remote.playlists.extend(c.playlists().unwrap_or_default());
                remote
                    .stations
                    .extend(c.radio_stations().unwrap_or_default());
            }
            let nothing = remote.home.newest.is_empty() && remote.playlists.is_empty();
            Message::RemoteLoaded(Box::new(match error {
                Some(e) if nothing => Err(e),
                _ => Ok(remote),
            }))
        });
    }

    fn load_playlist(&mut self, context: &ComponentContext<Self>, server: i64, id: String) {
        if self.settings.offline {
            let cached = read_json::<Playlist>(&playlist_file(server, &id));
            self.playlist = cached.or_else(|| {
                self.remote
                    .playlists
                    .iter()
                    .find(|p| p.server == server && p.id == id)
                    .cloned()
            });
            self.revision += 1;
            return;
        }
        if let Some(client) = self.client(server).cloned() {
            background(context, move || {
                Message::PlaylistLoaded(Box::new(client.playlist(&id).map_err(|e| e.to_string())))
            });
        }
    }

    fn server_call(
        &self,
        context: &ComponentContext<Self>,
        server: i64,
        call: impl FnOnce(&Client) -> velosonic_core::api::Result<()> + Send + 'static,
    ) {
        if let Some(client) = self.client(server).cloned() {
            background(context, move || {
                Message::Done(call(&client).map_err(|e| e.to_string()))
            });
        }
    }

    // ---- playback -------------------------------------------------------

    fn replay_gain(&self, track: &Track) -> f32 {
        let Some(gain) = track.replay_gain else {
            return 1.0;
        };
        let (db, peak) = match self.settings.replay_gain {
            ReplayGainMode::Off => return 1.0,
            ReplayGainMode::Track => (gain.track_gain, gain.track_peak),
            ReplayGainMode::Album => (
                gain.album_gain.or(gain.track_gain),
                gain.album_peak.or(gain.track_peak),
            ),
        };
        let factor = db.map_or(1.0, |db| 10f32.powf(db / 20.0));
        // Never amplify past full scale.
        peak.filter(|p| *p > 0.0)
            .map_or(factor, |p| factor.min(1.0 / p))
    }

    /// Format and bit rate a song is streamed in.
    fn stream_quality<'a>(&'a self, track: &Track) -> (Option<&'a str>, Option<u32>) {
        // Formats the decoder lacks are converted by the server.
        let format = self
            .settings
            .stream_format
            .as_deref()
            .or((!playable(track.suffix.as_deref())).then_some("mp3"));
        (format, self.settings.stream_kbps)
    }

    /// The stream of one quality: its address and where the cache keeps it.
    fn stream_target(
        &self,
        track: &Track,
        format: Option<&str>,
        kbps: Option<u32>,
    ) -> Option<(String, PathBuf)> {
        let url = self
            .client(track.server)?
            .stream_url(&track.id, format, kbps);
        Some((url, cache_path(track, format, kbps)))
    }

    /// What to play, plus a second choice if that fails to open.
    fn source(&self, track: &Track) -> Option<(Source, Option<Source>)> {
        let stream = |format: Option<&str>, kbps: Option<u32>| {
            let (url, keep) = self.stream_target(track, format, kbps)?;
            Some(Source::Stream(url, Some(keep)))
        };
        let (format, kbps) = self.stream_quality(track);
        let primary = if self.settings.offline {
            None
        } else {
            stream(format, kbps)
        };
        if let Ok(Some(path)) = self.db.download_path(track) {
            let path = PathBuf::from(path);
            if path.exists() {
                return Some((Source::File(path), primary));
            }
        }
        // An original file can still surprise the decoder, e.g. Opus inside `.ogg`.
        let fallback = match (&primary, format) {
            (Some(_), None) => stream(Some("mp3"), Some(320)),
            _ => None,
        };
        // Offline any cached quality will do; online it has to be the chosen one.
        let cached = if self.settings.offline {
            cache::any(track.server, &track.id)
        } else {
            Some(cache_path(track, format, kbps)).filter(|p| p.exists())
        };
        if let Some(path) = cached {
            cache::touch(&path);
            // The cached bytes are those of `primary`, so only a conversion can help.
            return Some((Source::File(path), fallback.or(primary)));
        }
        primary.map(|p| (p, fallback))
    }

    /// Marks the playing and the prepared song once their buffers have been kept.
    fn check_cache(&mut self) {
        let next = self
            .queue
            .peek_next(false)
            .and_then(|i| self.queue.tracks().nth(i));
        let fresh: Vec<String> = [self.queue.current(), next]
            .into_iter()
            .flatten()
            .filter(|t| !self.cached.contains(&paths::file_key(t.server, &t.id)))
            .filter(|t| cache::any(t.server, &t.id).is_some())
            .map(|t| paths::file_key(t.server, &t.id))
            .collect();
        if !fresh.is_empty() {
            // Keeping a song may have evicted others.
            self.cached = cache::keys();
            self.revision += 1;
        }
    }

    /// The logo of a station, if the server has one.
    pub fn station_art(&self, station: &RadioStation) -> Option<(String, PathBuf)> {
        self.cover(station.server, station.art_id().as_deref())
    }

    fn start_current(&mut self, context: &ComponentContext<Self>, play: bool) {
        self.start_current_at(context, play, 0.0);
    }

    fn start_current_at(&mut self, context: &ComponentContext<Self>, play: bool, start: f64) {
        self.stop_radio();
        let Some(track) = self.queue.current().cloned() else {
            return;
        };
        match self.source(&track) {
            Some((source, fallback)) => {
                self.engine.send(Command::Load {
                    source,
                    fallback,
                    gain: self.replay_gain(&track),
                    play,
                    start,
                });
                self.track_started(context, play);
                self.position = start;
                self.prepare_next();
            }
            None => {
                self.engine.send(Command::Stop);
                self.revision += 1;
                self.notice = Some(t("common.status.not_found").into());
            }
        }
    }

    fn track_started(&mut self, context: &ComponentContext<Self>, playing: bool) {
        self.position = 0.0;
        self.scrobbled = false;
        self.revision += 1;
        self.save_queue();
        let Some(track) = self.queue.current().cloned() else {
            return;
        };
        let cover = self.cover(track.server, track.cover_art.as_deref());
        self.media
            .track(&track, cover.as_ref().map(|c| c.1.as_path()));
        if playing && self.settings.scrobble && !self.settings.offline {
            let id = track.id.clone();
            self.server_call(context, track.server, move |c| c.scrobble(&id, false));
        }
        self.load_lyrics(context);
        self.load_about(context);
    }

    fn prepare_next(&mut self) {
        // While the radio plays, the queue must stay out of the engine.
        if self.radio.is_some() {
            return;
        }
        let next = self
            .queue
            .peek_next(false)
            .and_then(|i| self.queue.tracks().nth(i).cloned());
        let gain = next.as_ref().map_or(1.0, |t| self.replay_gain(t));
        let source = next.and_then(|t| self.source(&t));
        self.engine.send(Command::Prepare { source, gain });
        self.precache();
    }

    /// Fetches the songs after the next one; preparing that one already downloads it.
    fn precache(&mut self) {
        let generation = self.precache_generation.clone();
        let own = generation.fetch_add(1, Ordering::Relaxed) + 1;
        if !self.settings.precache || self.settings.offline {
            return;
        }
        let count = self.settings.precache_count as usize;
        let targets: Vec<(String, PathBuf)> = self
            .queue
            .tracks()
            .skip(self.queue.index() + 2)
            .take(count.saturating_sub(1))
            .filter(|t| !self.downloads.contains(&(t.server, t.id.clone())))
            .filter_map(|t| {
                let (format, kbps) = self.stream_quality(t);
                self.stream_target(t, format, kbps)
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let events = self.events_in.clone();
        let running = self.precache_running.clone();
        // More would push out the songs that come first.
        let budget = u64::from(self.settings.cache_limit_mb) * 1024 * 1024 * 3 / 4;
        std::thread::spawn(move || {
            // An outdated run finishes its current file before the next one starts.
            let _running = running.lock();
            let mut used = 0;
            for (url, path) in targets {
                if generation.load(Ordering::Relaxed) != own || used >= budget {
                    break;
                }
                if cache::fetch(&url, &path).is_ok() {
                    used += std::fs::metadata(&path).map_or(0, |m| m.len());
                    if events.send(External::Cached).is_err() {
                        break;
                    }
                }
            }
        });
    }

    // ---- queue sync -----------------------------------------------------

    /// Hands the queue to the server of the playing song, for other devices.
    fn save_queue_to_server(&mut self) {
        if !self.settings.sync_queue || self.settings.offline || self.radio.is_some() {
            return;
        }
        let Some(current) = self.queue.current() else {
            return;
        };
        let Some(client) = self.client(current.server).cloned() else {
            return;
        };
        // A queue can mix servers, each only knows its own songs.
        let ids: Vec<String> = self
            .queue
            .tracks()
            .filter(|t| t.server == current.server)
            .map(|t| t.id.clone())
            .collect();
        let current = current.id.clone();
        let position = (self.position * 1000.0) as u64;
        self.queue_saved = Some(Instant::now());
        std::thread::spawn(move || {
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            // Tried again in a minute, so a failure needs no message.
            let _ = client.save_play_queue(&ids, Some(&current), position);
        });
    }

    fn fetch_queue(&mut self, context: &ComponentContext<Self>) {
        if self.fetching_queue || !self.online() {
            return;
        }
        let clients = self.visible_clients();
        if clients.is_empty() {
            return;
        }
        self.fetching_queue = true;
        background(context, move || {
            let mut newest: Option<PlayQueue> = None;
            let mut failed = None;
            for client in &clients {
                match client.play_queue() {
                    Ok(Some(queue)) => {
                        if newest
                            .as_ref()
                            .is_none_or(|n| queue.changed_at() > n.changed_at())
                        {
                            newest = Some(queue);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => failed = Some(e.to_string()),
                }
            }
            Message::QueueFetched(Box::new(match (newest, failed) {
                (None, Some(e)) => Err(e),
                (newest, _) => Ok(newest),
            }))
        });
    }

    /// Takes over a saved queue, paused where the other device left off.
    fn load_play_queue(&mut self, context: &ComponentContext<Self>, saved: PlayQueue) {
        let index = saved.index();
        let mut start = saved.position as f64 / 1000.0;
        if saved
            .entry
            .get(index)
            .is_some_and(|t| start >= f64::from(t.duration) - 1.0)
        {
            start = 0.0;
        }
        // Keep the order of the other device.
        self.queue.shuffle = false;
        self.queue.replace(saved.entry, index);
        self.start_current_at(context, false, start);
    }

    /// Notes the playlist whose page the music was started from.
    fn remember_playlist(&mut self) {
        let Page::Playlist(server, id) = self.page() else {
            return;
        };
        let Some(playlist) = self
            .playlist
            .as_ref()
            .filter(|p| p.server == *server && p.id == *id)
        else {
            return;
        };
        let entry = RecentPlaylist {
            server: playlist.server,
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            cover_art: playlist.cover_art.clone(),
        };
        remember_playlist(&mut self.recent_playlists, entry);
        write_json("recent.json", &self.recent_playlists);
    }

    // ---- storage --------------------------------------------------------

    fn measure_storage(&self, context: &ComponentContext<Self>) {
        background(context, || {
            Message::StorageMeasured(Box::new(StorageUse {
                cache: cache::usage(&cache::dir()),
                downloads: cache::usage(&paths::downloads_dir()),
                artwork: cache::usage(&paths::artwork_dir()),
            }))
        });
    }

    fn clear_storage(&mut self, context: &ComponentContext<Self>, storage: Storage) {
        let all = storage == Storage::All;
        if all || storage == Storage::Cache {
            self.precache_generation.fetch_add(1, Ordering::Relaxed);
            cache::clear(&cache::dir());
            self.cached = cache::keys();
        }
        // Like on iOS, "clear all caches" leaves the permanent downloads alone.
        if storage == Storage::Downloads {
            for track in self.db.downloaded_tracks().unwrap_or_default() {
                if let Ok(Some(path)) = self.db.download_path(&track) {
                    let _ = std::fs::remove_file(path);
                }
                let _ = self.db.remove_download(&track);
            }
            self.downloads.clear();
        }
        if all || storage == Storage::Artwork {
            cache::clear(&paths::artwork_dir());
        }
        // The prepared song may have been one of the deleted files.
        self.prepare_next();
        self.revision += 1;
        self.measure_storage(context);
    }

    /// Similar music and biography, once per track while now playing is open.
    fn load_about(&mut self, context: &ComponentContext<Self>) {
        if *self.page() != Page::NowPlaying || self.settings.offline {
            return;
        }
        let Some(track) = self.current() else { return };
        let key = (track.server, track.id.clone());
        if self.about.as_ref().is_some_and(|a| a.key == key) {
            return;
        }
        let artist = track.artist_id.clone();
        if let Some(client) = self.client(key.0).cloned() {
            background(context, move || {
                let mut songs = client.similar_songs(&key.1, 12).unwrap_or_default();
                songs.retain(|s| s.id != key.1);
                let info = artist
                    .and_then(|id| client.artist_info(&id).ok())
                    .unwrap_or_default();
                Message::AboutLoaded(Box::new(About {
                    key,
                    songs,
                    biography: plain_text(&info.biography.unwrap_or_default()),
                    artists: info.similar_artist,
                }))
            });
        }
    }

    fn load_lyrics(&mut self, context: &ComponentContext<Self>) {
        if !self.settings.show_lyrics || *self.page() != Page::NowPlaying {
            return;
        }
        let Some(track) = self.current() else { return };
        let key = (track.server, track.id.clone());
        if self.lyrics.as_ref().is_some_and(|l| l.track == key) || self.settings.offline {
            return;
        }
        if let Some(client) = self.client(key.0).cloned() {
            background(context, move || {
                let lyrics = client.lyrics(&key.1).unwrap_or_default();
                Message::LyricsLoaded(Box::new(LyricsState { track: key, lyrics }))
            });
        }
    }

    /// Call after every change to the queue.
    fn save_queue(&mut self) {
        self.revision += 1;
        let tracks: Vec<&Track> = self.queue.tracks().collect();
        if let Ok(json) = serde_json::to_vec(&(self.queue.index(), tracks)) {
            let _ = std::fs::write(paths::data_dir().join("queue.json"), json);
        }
    }

    fn restore_queue(&mut self) {
        let Ok(bytes) = std::fs::read(paths::data_dir().join("queue.json")) else {
            return;
        };
        if let Ok((index, tracks)) = serde_json::from_slice::<(usize, Vec<Track>)>(&bytes) {
            self.queue.replace(tracks, index);
        }
    }

    fn scrobble_if_due(&mut self, context: &ComponentContext<Self>) {
        if self.scrobbled || !self.settings.scrobble || self.settings.offline {
            return;
        }
        let Some(track) = self.current() else { return };
        let threshold = (f64::from(track.duration) * 0.5).min(240.0);
        if track.duration > 0 && self.position >= threshold {
            let (server, id) = (track.server, track.id.clone());
            self.scrobbled = true;
            self.server_call(context, server, move |c| c.scrobble(&id, true));
        }
    }

    fn play_station(&mut self, server: i64, id: &str) {
        let station = self
            .remote
            .stations
            .iter()
            .find(|s| s.server == server && s.id == id)
            .cloned();
        let Some(station) = station else { return };
        if !self.online() {
            return;
        }
        self.engine.send(Command::Load {
            source: Source::Radio(station.stream_url.clone()),
            fallback: None,
            gain: 1.0,
            play: true,
            start: 0.0,
        });
        self.radio = Some(station.clone());
        self.radio_title = None;
        self.position = 0.0;
        self.revision += 1;
        self.announce_station();
        self.poll_station_title(station.stream_url);
    }

    /// Shows the station in the Windows media controls.
    fn announce_station(&mut self) {
        let Some(station) = &self.radio else { return };
        let (title, artist) = match &self.radio_title {
            Some(title) => (title.clone(), station.name.clone()),
            None => (
                station.name.clone(),
                t("library.radio.live_stream").to_string(),
            ),
        };
        let shown = Track {
            title,
            artist,
            ..Default::default()
        };
        let cover = self.station_art(station);
        self.media
            .track(&shown, cover.as_ref().map(|c| c.1.as_path()));
    }

    /// Reads the announced title over a connection of its own, every 20 seconds.
    fn poll_station_title(&self, url: String) {
        let generation = self.radio_generation.clone();
        let own = generation.fetch_add(1, Ordering::Relaxed) + 1;
        let events = self.events_in.clone();
        std::thread::spawn(move || {
            while generation.load(Ordering::Relaxed) == own {
                let title = net::stream_title(&url);
                if events.send(External::RadioTitle(own, title)).is_err() {
                    break;
                }
                for _ in 0..40 {
                    if generation.load(Ordering::Relaxed) != own {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        });
    }

    /// Drops the stream but keeps the station; playing again reconnects.
    fn pause_radio(&mut self) {
        self.engine.send(Command::Stop);
        self.radio_generation.fetch_add(1, Ordering::Relaxed);
    }

    fn stop_radio(&mut self) {
        self.radio = None;
        self.radio_title = None;
        self.radio_generation.fetch_add(1, Ordering::Relaxed);
    }

    fn toggle_play(&mut self, context: &ComponentContext<Self>) {
        if let Some(station) = self.radio.clone() {
            match self.state {
                State::Playing | State::Buffering => self.pause_radio(),
                _ => self.play_station(station.server, &station.id),
            }
            return;
        }
        match self.state {
            State::Playing | State::Buffering => self.engine.send(Command::Pause),
            State::Paused => self.engine.send(Command::Play),
            State::Stopped => self.start_current(context, true),
        }
    }

    fn next(&mut self, context: &ComponentContext<Self>) {
        // A live stream has nothing to skip to, whoever asks.
        if self.radio.is_none() && self.queue.advance(true).is_some() {
            self.start_current(context, true);
        }
    }

    fn previous(&mut self, context: &ComponentContext<Self>) {
        if self.radio.is_some() {
            return;
        }
        // Like most players: restart the song unless it just began.
        if self.position > 3.0 {
            self.engine.send(Command::Seek(0.0));
        } else if self.queue.previous().is_some() {
            self.start_current(context, true);
        }
    }

    fn audio_event(&mut self, context: &ComponentContext<Self>, event: Event) {
        match event {
            Event::State(state) => {
                let paused = self.state == State::Playing && state == State::Paused;
                self.state = state;
                if paused {
                    self.save_queue_to_server();
                }
                // A paused radio is stopped, but it should stay in the media controls.
                let shown = match state {
                    State::Stopped if self.radio.is_some() => State::Paused,
                    other => other,
                };
                self.media.playback(shown, self.position);
            }
            Event::Position(position) => {
                self.media.refresh_cover();
                let jumped = (position - self.position).abs() > 2.0;
                self.position = position.max(0.0);
                if jumped {
                    self.media.playback(self.state, self.position);
                }
                self.scrobble_if_due(context);
                self.check_cache();
                if self.state == State::Playing
                    && self
                        .queue_saved
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
                {
                    self.save_queue_to_server();
                }
            }
            // A web radio ending or dropping must not start the queue.
            Event::Advanced | Event::Ended if self.radio.is_some() => {}
            Event::Advanced => {
                if self.queue.advance(false).is_some() {
                    self.track_started(context, true);
                    self.media.playback(self.state, 0.0);
                    self.prepare_next();
                }
            }
            Event::Ended => {
                if self.queue.advance(false).is_some() {
                    self.start_current(context, true);
                }
            }
            Event::Error(message) => self.notice = Some(message),
        }
    }

    fn media_event(&mut self, context: &ComponentContext<Self>, event: MediaControlEvent) {
        match event {
            MediaControlEvent::Play => {
                if self.state != State::Playing {
                    self.toggle_play(context);
                }
            }
            MediaControlEvent::Pause | MediaControlEvent::Stop => {
                // A live stream cannot be paused, only dropped.
                if self.radio.is_some() {
                    self.pause_radio();
                } else {
                    self.engine.send(Command::Pause);
                }
            }
            MediaControlEvent::Toggle => self.toggle_play(context),
            MediaControlEvent::Next => self.next(context),
            MediaControlEvent::Previous => self.previous(context),
            MediaControlEvent::SetPosition(p) => self.engine.send(Command::Seek(p.0.as_secs_f64())),
            _ => {}
        }
    }

    /// Waits for the next audio or media-key event without blocking the UI.
    fn pump(&self, context: &ComponentContext<Self>) {
        let events = self.events.clone();
        _ = context.spawn_background(move |_| {
            let events = events.lock().unwrap();
            let wrap = |e| Arc::new(Mutex::new(Some(e)));
            let mut batch: Vec<_> = events.recv().into_iter().map(wrap).collect();
            batch.extend(events.try_iter().map(wrap));
            Message::External(batch)
        });
    }

    // ---- downloads ------------------------------------------------------

    fn enqueue_download(&mut self, context: &ComponentContext<Self>, track: Track) {
        if self.downloads.contains(&(track.server, track.id.clone())) {
            return;
        }
        self.download_queue.push_back(track);
        self.downloading = self.download_queue.len() + usize::from(self.active_download.is_some());
        self.revision += 1;
        self.next_download(context);
    }

    fn next_download(&mut self, context: &ComponentContext<Self>) {
        if self.active_download.is_some() || self.settings.offline {
            return;
        }
        let Some(track) = self.download_queue.pop_front() else {
            return;
        };
        let Some(client) = self.client(track.server) else {
            return;
        };
        let (format, suffix) = if playable(track.suffix.as_deref()) {
            ("raw", track.suffix.as_deref().unwrap_or("audio"))
        } else {
            ("mp3", "mp3")
        };
        let url = client.stream_url(&track.id, Some(format), None);
        let file = paths::downloads_dir().join(format!(
            "{}.{suffix}",
            paths::file_key(track.server, &track.id)
        ));
        self.active_download = Some((track.server, track.id.clone()));
        background(context, move || {
            let result = net::download(&url, &file).map(|()| file);
            Message::Downloaded(Box::new(track), result)
        });
    }

    fn track_menu(&mut self, context: &ComponentContext<Self>, track: Track, action: TrackAction) {
        match action {
            TrackAction::PlayNext => {
                self.queue.play_next(track);
                self.prepare_next();
                self.save_queue();
            }
            TrackAction::Enqueue => {
                self.queue.append(track);
                self.prepare_next();
                self.save_queue();
            }
            TrackAction::ToggleStar => {
                self.toggle_star(context, StarKind::Track, track.server, track.id)
            }
            TrackAction::Download => self.enqueue_download(context, track),
            TrackAction::RemoveDownload => {
                if let Ok(Some(path)) = self.db.download_path(&track) {
                    let _ = std::fs::remove_file(path);
                }
                let _ = self.db.remove_download(&track);
                self.downloads.remove(&(track.server, track.id));
                self.revision += 1;
            }
            TrackAction::GoToAlbum => {
                if let Some(id) = track.album_id {
                    self.pages.push(Page::Album(track.server, id));
                }
            }
            TrackAction::GoToArtist => {
                if let Some(id) = track.artist_id {
                    self.pages.push(Page::Artist(track.server, id));
                }
            }
            TrackAction::AddToPlaylist(playlist) => {
                if !self.online() {
                    return;
                }
                let id = track.id;
                self.server_call(context, track.server, move |c| {
                    c.add_to_playlist(&playlist, &id)
                });
            }
            TrackAction::RemoveFromPlaylist(index) => {
                if self.playlist_busy || !self.online() {
                    return;
                }
                if let Some(playlist) = &mut self.playlist
                    && index < playlist.entry.len()
                {
                    playlist.entry.remove(index);
                    let (server, id) = (playlist.server, playlist.id.clone());
                    self.revision += 1;
                    if let Some(client) = self.client(server).cloned() {
                        self.playlist_busy = true;
                        background(context, move || {
                            let result = client.remove_from_playlist(&id, index);
                            Message::PlaylistEdited(result.map_err(|e| e.to_string()))
                        });
                    }
                }
            }
        }
    }

    fn toggle_star(
        &mut self,
        context: &ComponentContext<Self>,
        kind: StarKind,
        server: i64,
        id: String,
    ) {
        if !self.online() {
            return;
        }
        let key = (server, id.clone());
        let on = !self.starred.contains(&key);
        if on {
            self.starred.insert(key);
        } else {
            self.starred.remove(&key);
        }
        self.revision += 1;
        let param = match kind {
            StarKind::Track => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        };
        self.server_call(context, server, move |c| c.set_star(param, &id, on));
    }

    fn load_section(&mut self, context: &ComponentContext<Self>, kind: &'static str) {
        let clients = self.visible_clients();
        if self.settings.offline || clients.is_empty() {
            return;
        }
        background(context, move || {
            let albums = clients
                .iter()
                .flat_map(|c| c.album_list(kind, 200, 0).unwrap_or_default())
                .collect();
            Message::SectionLoaded(kind, Arc::new(albums))
        });
    }

    fn open(&mut self, context: &ComponentContext<Self>, page: Page) {
        match &page {
            Page::Playlist(server, id) => {
                self.playlist = None;
                self.load_playlist(context, *server, id.clone());
            }
            Page::Home | Page::Favorites | Page::Playlists | Page::Radio => {
                self.load_remote(context)
            }
            Page::SettingsStorage => self.measure_storage(context),
            _ => {}
        }
        if let Page::Section(kind) = page {
            self.load_section(context, kind);
        }
        // The title bar's back button walks this history.
        if self.pages.last() != Some(&page) {
            self.pages.push(page);
            if self.pages.len() > 50 {
                self.pages.remove(0);
            }
        }
        self.revision += 1;
        self.load_lyrics(context);
        self.load_about(context);
    }

    fn login(&mut self, context: &ComponentContext<Self>) {
        let form = &mut self.login;
        let server = Server {
            id: 0,
            name: form.name.trim().to_string(),
            host: normalize_host(&form.host),
            username: form.username.trim().to_string(),
            visible: true,
        };
        if server.host.is_empty() || server.username.is_empty() || form.password.is_empty() {
            return;
        }
        if self
            .servers
            .iter()
            .any(|s| s.host == server.host && s.username == server.username)
        {
            form.error = Some(format!("{} @ {} ✓", server.username, server.host));
            return;
        }
        form.busy = true;
        form.error = None;
        let password = form.password.clone();
        background(context, move || {
            let result = Client::new(&server, &password)
                .ping()
                .map_err(|e| e.to_string())
                .and_then(|_| secrets::save(&server.host, &server.username, &password))
                .map(|()| server);
            Message::LoggedIn(result)
        });
    }

    fn dialog_confirmed(&mut self, context: &ComponentContext<Self>, dialog: Dialog) {
        let local = matches!(dialog, Dialog::DeleteServer(..) | Dialog::ClearStorage(..));
        if !local && !self.online() {
            return;
        }
        match dialog {
            Dialog::Info(..) => {}
            Dialog::ClearStorage(storage, ..) => self.clear_storage(context, storage),
            Dialog::NewPlaylist { name, server } => {
                let name = name.trim().to_string();
                if !name.is_empty() {
                    self.server_call(context, server, move |c| c.create_playlist(&name));
                }
            }
            Dialog::DeletePlaylist(server, id, _) => {
                self.remote
                    .playlists
                    .retain(|p| !(p.server == server && p.id == id));
                self.recent_playlists
                    .retain(|p| !(p.server == server && p.id == id));
                write_json("recent.json", &self.recent_playlists);
                self.open(context, Page::Playlists);
                self.server_call(context, server, move |c| c.delete_playlist(&id));
            }
            Dialog::DeleteServer(id, _) => {
                if let Some(server) = self.servers.iter().find(|s| s.id == id) {
                    secrets::delete(&server.host, &server.username);
                }
                for track in self.db.downloaded_tracks().unwrap_or_default() {
                    if track.server == id
                        && let Ok(Some(path)) = self.db.download_path(&track)
                    {
                        let _ = std::fs::remove_file(path);
                    }
                }
                let _ = self.db.delete_server(id);
                cache::remove_server(id);
                self.recent_playlists.retain(|p| p.server != id);
                write_json("recent.json", &self.recent_playlists);
                self.cached = cache::keys();
                let kept: Vec<Track> = self
                    .queue
                    .tracks()
                    .filter(|t| t.server != id)
                    .cloned()
                    .collect();
                self.engine.send(Command::Stop);
                self.queue.replace(kept, 0);
                self.save_queue();
                self.reload_servers();
                self.reload_library();
                self.show_cached_remote();
                if self.servers.is_empty() {
                    self.pages = vec![Page::Login];
                } else {
                    self.load_remote(context);
                }
            }
        }
    }

    fn save_settings(&mut self) {
        self.settings.save();
        self.engine.send(Command::Equalizer {
            enabled: self.settings.eq_enabled,
            gains: self.settings.eq_gains,
        });
    }
}

impl Component for VeloSonic {
    type Input = ();
    type Message = Message;

    fn create(_: &(), context: &ComponentContext<Self>) -> Self {
        let db = Db::open().expect("cannot open the library database");
        let settings = Settings::load();
        cache::set_limit(settings.cache_limit_mb);
        let (engine, audio) = Engine::start();
        let (events_in, events) = mpsc::channel();
        let forward = events_in.clone();
        std::thread::spawn(move || {
            for event in audio {
                if forward.send(External::Audio(event)).is_err() {
                    break;
                }
            }
        });
        engine.send(Command::Volume(settings.volume));
        engine.send(Command::Equalizer {
            enabled: settings.eq_enabled,
            gains: settings.eq_gains,
        });
        let mut app = Self {
            db,
            settings,
            servers: Vec::new(),
            clients: HashMap::new(),
            pages: vec![Page::Home],
            library: Library::default(),
            remote: Remote::default(),
            starred: HashSet::new(),
            playlist: None,
            downloads: HashSet::new(),
            downloading: 0,
            download_queue: VecDeque::new(),
            active_download: None,
            cached: cache::keys(),
            radio_title: None,
            radio_generation: Arc::default(),
            queue: Queue::default(),
            state: State::Stopped,
            position: 0.0,
            lyrics: None,
            radio: None,
            search: String::new(),
            login: LoginForm::default(),
            dialog: None,
            syncing: false,
            sync_progress: (0, 0),
            shelves: ["recent", "newest", "frequent", "random", "playlists"]
                .into_iter()
                .map(|kind| (kind, ShelfScroll::new()))
                .collect(),
            section: None,
            about: None,
            notice: None,
            width: 1280.0,
            revision: 0,
            memo: Memo::default(),
            recent_playlists: read_json("recent.json").unwrap_or_default(),
            fetching_queue: false,
            storage: None,
            queue_saved: None,
            precache_generation: Arc::default(),
            precache_running: Arc::default(),
            scrobbled: false,
            playlist_busy: false,
            loaded: false,
            engine,
            media: Media::none(),
            events: Arc::new(Mutex::new(events)),
            events_in,
        };
        app.reload_servers();
        app.reload_library();
        app.restore_queue();
        app.show_cached_remote();
        clear_stream_buffers();
        if app.servers.is_empty() {
            app.pages = vec![Page::Login];
        } else {
            app.load_remote(context);
            app.start_sync(context);
        }
        app.pump(context);
        _ = context.run_window(|window| Message::WindowReady(window.as_raw() as usize));
        app
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::WindowReady(hwnd) => {
                if !self.loaded {
                    self.loaded = true;
                    self.media = Media::attach(hwnd, self.events_in.clone());
                    shell::create_start_menu_entry();
                    shell::attach(hwnd, self.events_in.clone());
                }
            }
            Message::Resized(width) => self.width = width,
            Message::External(batch) => {
                for slot in batch {
                    match slot.lock().unwrap().take() {
                        Some(External::Audio(event)) => self.audio_event(context, event),
                        Some(External::Media(event)) => self.media_event(context, event),
                        Some(External::SyncProgress(done, total)) => {
                            self.sync_progress = (done, total);
                        }
                        Some(External::RadioTitle(generation, title))
                            if generation == self.radio_generation.load(Ordering::Relaxed)
                                && title != self.radio_title =>
                        {
                            self.radio_title = title;
                            self.revision += 1;
                            self.announce_station();
                            self.media.playback(self.state, 0.0);
                        }
                        Some(External::Cached) => {
                            self.cached = cache::keys();
                            self.revision += 1;
                        }
                        Some(External::RadioTitle(..)) | None => {}
                    }
                }
                self.pump(context);
            }

            Message::Navigate(page) => self.open(context, page),
            Message::NavSelected(tag) => {
                if let Some(page) = tag.as_deref().and_then(Page::from_nav_tag)
                    && *self.base_page() != page
                    && *self.page() != Page::Login
                {
                    self.open(context, page);
                }
            }
            Message::Back => {
                if self.pages.len() > 1 {
                    self.pages.pop();
                    self.revision += 1;
                    if let Page::Playlist(server, id) = self.page().clone() {
                        self.load_playlist(context, server, id);
                    }
                }
            }

            Message::Field(field, value) => match field {
                Field::Name => self.login.name = value,
                Field::Host => self.login.host = value,
                Field::Username => self.login.username = value,
                Field::Password => self.login.password = value,
            },
            Message::Login => self.login(context),
            Message::LoggedIn(Ok(server)) => {
                if let Err(e) = self.db.add_server(&server) {
                    self.login.error = Some(e.to_string());
                    return;
                }
                self.login = LoginForm::default();
                self.reload_servers();
                self.pages.clear();
                self.open(context, Page::Home);
                self.start_sync(context);
            }
            Message::LoggedIn(Err(e)) => {
                self.login.busy = false;
                self.login.error = Some(e);
            }

            Message::Sync => {
                self.load_remote(context);
                self.start_sync(context);
            }
            Message::Synced(result) => {
                self.syncing = false;
                if let Err(e) = result {
                    self.notice = Some(e);
                }
                self.reload_library();
            }
            Message::RemoteLoaded(result) => match *result {
                Ok(remote) => {
                    write_json("remote.json", &remote);
                    self.starred = starred_keys(&remote.starred);
                    self.remote = remote;
                    self.revision += 1;
                }
                Err(e) => self.notice = Some(e),
            },
            Message::PlaylistLoaded(result) => match *result {
                Ok(playlist) => {
                    write_json(&playlist_file(playlist.server, &playlist.id), &playlist);
                    self.playlist = Some(playlist);
                    self.revision += 1;
                }
                Err(e) => self.notice = Some(e),
            },

            Message::Play(tracks, index) => {
                self.remember_playlist();
                self.queue.replace(tracks.to_vec(), index);
                self.start_current(context, true);
            }
            Message::PlayShuffled(tracks) => {
                if !tracks.is_empty() {
                    self.remember_playlist();
                    let start = rand_index(tracks.len());
                    self.queue.shuffle = true;
                    self.queue.replace(tracks.to_vec(), start);
                    self.start_current(context, true);
                }
            }
            Message::PlayStation(server, id) => self.play_station(server, &id),
            Message::TrackMenu(track, action) => self.track_menu(context, *track, action),
            Message::ToggleStar(kind, server, id) => self.toggle_star(context, kind, server, id),
            Message::DownloadAll(tracks) => {
                for track in tracks.iter() {
                    self.enqueue_download(context, track.clone());
                }
            }
            Message::Downloaded(track, result) => {
                self.active_download = None;
                self.revision += 1;
                match result {
                    Ok(path) => {
                        let _ = self.db.set_download(&track, &path.to_string_lossy());
                        self.downloads.insert((track.server, track.id.clone()));
                        self.revision += 1;
                    }
                    Err(e) => self.notice = Some(format!("{}: {e}", track.title)),
                }
                self.downloading = self.download_queue.len();
                self.next_download(context);
            }

            Message::TogglePlay => self.toggle_play(context),
            Message::Next => self.next(context),
            Message::Previous => self.previous(context),
            Message::ToggleShuffle => {
                let on = !self.queue.shuffle;
                self.queue.set_shuffle(on);
                self.prepare_next();
                self.save_queue();
                self.revision += 1;
            }
            Message::CycleRepeat => {
                self.queue.repeat = match self.queue.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                self.prepare_next();
            }
            Message::Seek(seconds) => {
                // The slider also reports the positions we set ourselves.
                if (seconds - self.position).abs() > 1.5 {
                    self.position = seconds;
                    self.engine.send(Command::Seek(seconds));
                }
            }
            Message::Volume(volume) => {
                let volume = volume as f32 / 100.0;
                if (volume - self.settings.volume).abs() > 0.001 {
                    self.settings.volume = volume;
                    self.settings.save();
                    self.engine.send(Command::Volume(volume));
                }
            }
            Message::JumpTo(index) => {
                self.queue.jump(index);
                self.start_current(context, true);
            }
            Message::RemoveQueued(index) => {
                self.queue.remove(index);
                self.prepare_next();
                self.save_queue();
                self.revision += 1;
            }
            Message::ClearQueue => {
                self.queue.clear_upcoming();
                self.prepare_next();
                self.save_queue();
                self.revision += 1;
            }
            Message::LyricsLoaded(lyrics) => self.lyrics = Some(*lyrics),
            Message::ToggleLyrics => {
                self.settings.show_lyrics = !self.settings.show_lyrics;
                self.settings.save();
                self.load_lyrics(context);
            }

            Message::Search(text) => {
                // The box also reports the text we set ourselves.
                if text == self.search {
                    return;
                }
                self.search = text;
                self.revision += 1;
                if !self.search.is_empty() && *self.page() != Page::Search {
                    self.open(context, Page::Search);
                }
            }
            Message::ScrollShelf(kind, direction) => {
                if let Some(shelf) = self.shelves.get(kind) {
                    let m = shelf.metrics.get();
                    let target = (m.horizontal_offset + direction * m.viewport_width * 0.8)
                        .clamp(0.0, (m.extent_width - m.viewport_width).max(0.0));
                    _ = shelf.view.request_scroll_to(target, 0.0, true, |_| {});
                }
            }
            Message::SectionLoaded(kind, albums) => {
                self.section = Some((kind, albums));
                self.revision += 1;
            }
            Message::AboutLoaded(about) => self.about = Some(*about),

            Message::ShowDialog(dialog) => self.dialog = Some(dialog),
            Message::DialogName(value) => {
                if let Some(Dialog::NewPlaylist { name, .. }) = &mut self.dialog {
                    *name = value;
                }
            }
            Message::DialogServer(index) => {
                if let Some(Dialog::NewPlaylist { server, .. }) = &mut self.dialog
                    && let Some(chosen) = self.servers.get(index)
                {
                    *server = chosen.id;
                }
            }
            Message::DialogClosed(result) => {
                if let Some(dialog) = self.dialog.take()
                    && result == ContentDialogResult::Primary
                {
                    self.dialog_confirmed(context, dialog);
                }
            }

            Message::ReplayGain(index) => {
                self.settings.replay_gain = [
                    ReplayGainMode::Off,
                    ReplayGainMode::Track,
                    ReplayGainMode::Album,
                ][index.min(2)];
                self.save_settings();
            }
            Message::EqEnabled(on) => {
                self.settings.eq_enabled = on;
                self.save_settings();
            }
            Message::EqPreset(index) => {
                if let Some((_, gains)) = EQ_PRESETS.get(index) {
                    self.settings.eq_gains = *gains;
                    self.save_settings();
                }
            }
            Message::EqBand(band, gain) => {
                let gain = gain as f32;
                if (self.settings.eq_gains[band] - gain).abs() > 0.01 {
                    self.settings.eq_gains[band] = gain;
                    self.save_settings();
                }
            }
            Message::StreamQuality(index) => {
                let (_, format, kbps) = STREAM_QUALITIES[index.min(STREAM_QUALITIES.len() - 1)];
                self.settings.stream_format = format.map(str::to_string);
                self.settings.stream_kbps = kbps;
                self.save_settings();
            }
            Message::Offline(on) => {
                if self.settings.offline != on {
                    self.settings.offline = on;
                    self.save_settings();
                    self.load_remote(context);
                    self.next_download(context);
                }
            }
            Message::Scrobble(on) => {
                self.settings.scrobble = on;
                self.save_settings();
            }
            Message::ServerVisible(id, visible) => {
                if self
                    .servers
                    .iter()
                    .any(|s| s.id == id && s.visible != visible)
                {
                    let _ = self.db.set_server_visible(id, visible);
                    self.reload_servers();
                    self.reload_library();
                    self.show_cached_remote();
                    self.load_remote(context);
                }
            }
            Message::ShowLyrics(on) => {
                if self.settings.show_lyrics != on {
                    self.settings.show_lyrics = on;
                    self.save_settings();
                }
            }
            Message::SyncQueueEnabled(on) => {
                if self.settings.sync_queue != on {
                    self.settings.sync_queue = on;
                    self.queue_saved = None;
                    self.save_settings();
                }
            }
            Message::CacheLimit(index) => {
                if let Some(&limit) = CACHE_LIMITS.get(index)
                    && self.settings.cache_limit_mb != limit
                {
                    self.settings.cache_limit_mb = limit;
                    self.save_settings();
                    cache::set_limit(limit);
                    cache::trim();
                    self.cached = cache::keys();
                    self.prepare_next();
                    self.revision += 1;
                    self.measure_storage(context);
                }
            }
            Message::Precache(on) => {
                if self.settings.precache != on {
                    self.settings.precache = on;
                    self.save_settings();
                    self.precache();
                }
            }
            Message::PrecacheCount(index) => {
                if let Some(&count) = PRECACHE_COUNTS.get(index)
                    && self.settings.precache_count != count
                {
                    self.settings.precache_count = count;
                    self.save_settings();
                    self.precache();
                }
            }
            Message::StorageMeasured(used) => self.storage = Some(*used),
            Message::FetchQueue => self.fetch_queue(context),
            Message::QueueFetched(result) => {
                self.fetching_queue = false;
                let failed = t("up_next.fetch_failed");
                match *result {
                    Ok(Some(saved)) => self.load_play_queue(context, saved),
                    Ok(None) => self.notice = Some(failed.into()),
                    Err(e) => self.notice = Some(format!("{failed}: {e}")),
                }
            }
            Message::AddServer => {
                self.login = LoginForm::default();
                self.pages.push(Page::Login);
            }

            Message::Done(result) => {
                if let Err(e) = result {
                    self.notice = Some(e);
                } else if *self.page() == Page::Playlists {
                    self.load_remote(context);
                }
            }
            Message::PlaylistEdited(result) => {
                self.playlist_busy = false;
                if let Err(e) = result {
                    self.notice = Some(e);
                }
                if let Page::Playlist(server, id) = self.page().clone() {
                    self.load_playlist(context, server, id);
                }
            }
            Message::Dismiss => self.notice = None,
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        context.window_title("VeloSonic");
        shell::update(
            matches!(self.state, State::Playing | State::Buffering),
            self.radio.is_some() || self.queue.current().is_some(),
            self.radio.is_some(),
        );
        context.window_visuals(WindowVisuals::new().backdrop(SystemBackdrop::Mica));
        context.on_window_size(context.callback(|s: WindowSize| Message::Resized(s.width)));
        ui::root(self, context.forward())
    }
}

/// Where one quality of a song is cached.
fn cache_path(track: &Track, format: Option<&str>, kbps: Option<u32>) -> PathBuf {
    let extension = format.or(track.suffix.as_deref()).unwrap_or("audio");
    let quality = format!("{}-{}", format.unwrap_or("raw"), kbps.unwrap_or(0));
    cache::path(track.server, &track.id, &quality, extension)
}

/// Drops the links and entities some metadata providers put into biographies.
fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => text.push(c),
            _ => {}
        }
    }
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(paths::data_dir().join(name)).ok()?).ok()
}

fn write_json<T: serde::Serialize>(name: &str, value: &T) {
    if let Ok(json) = serde_json::to_vec(value) {
        let _ = std::fs::write(paths::data_dir().join(name), json);
    }
}

fn playlist_file(server: i64, id: &str) -> String {
    format!("playlist-{}.json", paths::file_key(server, id))
}

/// Buffers of earlier sessions; a closed window does not run their destructors.
fn clear_stream_buffers() {
    if let Ok(entries) = std::fs::read_dir(paths::stream_dir()) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn rand_index(len: usize) -> usize {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize % len)
}
