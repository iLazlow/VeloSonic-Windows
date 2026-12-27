//! Data types shared by the application logic and the views.
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use crate::server_tools::ShareForm;
use serde::{Deserialize, Serialize};
use souvlaki::MediaControlEvent;
use velosonic_core::analysis::{End, Report};
use velosonic_core::audio::Event;
use velosonic_core::lyrics::Lyrics;
use velosonic_core::lyrics_sync;
use velosonic_core::models::*;
use velosonic_core::settings::LyricsSource;
use windows_reactor::{ElementObservation, ElementRef, ScrollView, ScrollViewMetrics};

/// Scroll position of one start-page shelf.
pub struct ShelfScroll {
    pub view: ElementRef<ScrollView>,
    pub metrics: Rc<Cell<ScrollViewMetrics>>,
    _observation: ElementObservation,
}

impl ShelfScroll {
    pub fn new() -> Self {
        let view = ElementRef::<ScrollView>::new();
        let metrics = Rc::new(Cell::new(ScrollViewMetrics::default()));
        let seen = metrics.clone();
        let _observation = view.observe_view(move |m| seen.set(m));
        Self {
            view,
            metrics,
            _observation,
        }
    }
}

/// What the now-playing view shows next to the player.
#[derive(Clone)]
pub struct About {
    pub key: ItemKey,
    pub songs: Vec<Track>,
    pub biography: String,
    pub artists: Vec<Artist>,
}

/// Things that happen outside the UI thread on their own.
pub enum External {
    Audio(Event),
    /// Songs fetched and expected by the running sync.
    SyncProgress(usize, usize),
    /// Number of a download, its bytes so far and how many there will be.
    DownloadProgress(u64, u64, Option<u64>),
    Media(MediaControlEvent),
    /// A `velosonic://` link opened while the app runs.
    Link(String),
    /// The text a web radio announces, for the station started as number `0`.
    RadioTitle(usize, Option<String>),
    /// A song arrived in the cache ahead of its turn.
    Cached,
    /// What an audio analysis found, with the number of its run.
    Analyzed(u64, Report),
    AnalysisEnded(u64, End),
    /// Songs whose lyrics were asked for, with the number of the run and the latest title.
    LyricsChecked(u64, Vec<ItemKey>, String),
    LyricsSyncEnded(u64, lyrics_sync::End),
    /// How much of a new version is there, in percent.
    UpdateProgress(u32),
    /// Time to try the waiting scrobbles again.
    Tick,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Login,
    Home,
    Artists,
    Albums,
    Songs,
    Genres,
    Genre(String),
    Radio,
    Favorites,
    Downloads,
    DownloadQueue,
    Liked,
    Playlists,
    Playlist(i64, String),
    /// Creates or changes the smart playlist in `VeloSonic::smart`.
    SmartPlaylist,
    ImportPlaylist,
    Album(i64, String),
    Artist(i64, String),
    Search,
    Queue,
    QueueHistory,
    NowPlaying,
    /// All albums behind a start-page heading; holds the getAlbumList2 type.
    Section(&'static str),
    Settings,
    SettingsServers,
    Server(i64),
    Shares,
    SettingsAppearance,
    RomajiInfo,
    SettingsPlayback,
    SettingsLyrics,
    SettingsBackup,
    SettingsAnalysis,
    SettingsDebug,
    /// The name of the session's file.
    Log(String),
    Tables,
    Table(String),
    /// Table and number of the row.
    TableRow(String, i64),
    KeptLyricsList,
    /// The name of the file.
    KeptLyrics(String),
    SettingsStorage,
    SettingsApi,
}

impl Page {
    /// Tag of the navigation item that stands for this page.
    pub fn nav_tag(&self) -> Option<&'static str> {
        Some(match self {
            Page::Home => "home",
            Page::Artists => "artists",
            Page::Albums => "albums",
            Page::Songs => "songs",
            Page::Genres => "genres",
            Page::Radio => "radio",
            Page::Favorites => "favorites",
            Page::Downloads => "downloads",
            Page::Playlists => "playlists",
            Page::Search => "search",
            Page::Queue => "queue",
            Page::Settings => "settings",
            _ => return None,
        })
    }

    pub fn from_nav_tag(tag: &str) -> Option<Page> {
        [
            Page::Home,
            Page::Artists,
            Page::Albums,
            Page::Songs,
            Page::Genres,
            Page::Radio,
            Page::Favorites,
            Page::Downloads,
            Page::Playlists,
            Page::Search,
            Page::Queue,
            Page::Settings,
        ]
        .into_iter()
        .find(|p| p.nav_tag() == Some(tag))
    }
}

/// Snapshot of the local database for the visible servers.
#[derive(Default)]
pub struct Library {
    pub artists: Arc<Vec<Artist>>,
    pub albums: Arc<Vec<Album>>,
    pub tracks: Arc<Vec<Track>>,
    pub genres: Vec<(String, u32)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub newest: Vec<Album>,
    pub recent: Vec<Album>,
    pub frequent: Vec<Album>,
    pub random: Vec<Album>,
}

/// Data that comes from the servers and is not stored locally.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    pub home: Home,
    pub starred: Starred,
    pub playlists: Vec<Playlist>,
    pub stations: Vec<RadioStation>,
}

pub type ItemKey = (i64, String);

pub fn starred_keys(starred: &Starred) -> HashSet<ItemKey> {
    starred
        .tracks
        .iter()
        .map(|t| (t.server, t.id.clone()))
        .chain(starred.albums.iter().map(|a| (a.server, a.id.clone())))
        .chain(starred.artists.iter().map(|a| (a.server, a.id.clone())))
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum StarKind {
    Track,
    Album,
    Artist,
}

#[derive(Clone)]
pub enum Dialog {
    NewPlaylist {
        name: String,
        server: i64,
    },
    EditPlaylist {
        server: i64,
        id: String,
        name: String,
        public: bool,
        /// A new cover, if one was chosen.
        image: Option<std::path::PathBuf>,
    },
    /// The name for the current equalizer setting.
    SaveEqPreset(String),
    DeletePlaylist(i64, String, String),
    CancelDownloads,
    /// Songs of a server, and which of its playlists they go into.
    AddToPlaylist {
        server: i64,
        songs: Arc<Vec<String>>,
        chosen: usize,
    },
    DeleteServer(i64, String),
    Share(Box<ShareForm>),
    /// A finished link.
    Shared(Box<Share>),
    DeleteShare(i64, String),
    /// Back to the web service for animated covers the app comes with.
    ResetArtworkApi,
    /// Replaces the library with this file.
    ImportBackup(std::path::PathBuf),
    DeleteKeptLyrics(String),
    ClearLogs,
    /// Before values in the database may be changed, and before they are written.
    EditRow,
    SaveRow,
    /// All about a song.
    Song(Box<Track>),
    /// Everything the audio analysis found, or only its failures.
    /// All about an album.
    Album(Box<Album>),
    /// Whose songs are to be deleted from this PC.
    RemoveDownloads(String, Arc<Vec<Track>>),
    ClearAnalysis {
        only_skips: bool,
    },
    /// Before the lyrics of all songs are asked for again.
    RecheckLyrics,
    /// Title and question before files are deleted.
    ClearStorage(Storage, String, String),
    /// A title and a few lines of facts.
    Info(String, String),
}

/// What the storage settings can empty.
#[derive(Clone, Copy, PartialEq)]
pub enum Storage {
    Cache,
    Downloads,
    Artwork,
    /// Radiant Lyrics kept on disk.
    Lyrics,
    All,
}

/// File count and bytes of each store.
#[derive(Clone, Copy)]
pub struct StorageUse {
    pub cache: (usize, u64),
    pub downloads: (usize, u64),
    pub artwork: (usize, u64),
}

#[derive(Clone, Default)]
pub struct LoginForm {
    /// The server being changed; an empty password keeps the stored one.
    pub editing: Option<i64>,
    pub has_password: bool,
    pub name: String,
    pub host: String,
    pub username: String,
    pub password: String,
    pub busy: bool,
    pub error: Option<String>,
    /// What happened at the last attempt, and whether that is shown.
    pub trace: Vec<String>,
    pub show_trace: bool,
}

#[derive(Clone, Copy)]
pub enum Field {
    Name,
    Host,
    Username,
    Password,
}

/// Everything that decides which lyrics a song gets; a change means looking them up again.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LyricsKey {
    pub track: ItemKey,
    pub radiant: bool,
    pub romanize: bool,
    pub synthesize: bool,
    pub source: LyricsSource,
    pub offline: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum LyricsOrigin {
    Radiant,
    Server,
    Lrclib,
    /// Fetched earlier with those of the whole library.
    Local,
}

#[derive(Clone)]
pub struct LyricsState {
    pub key: LyricsKey,
    pub lyrics: Arc<Lyrics>,
    /// `None` if there are none.
    pub origin: Option<LyricsOrigin>,
}

/// What a track menu can do.
#[derive(Clone)]
pub enum TrackAction {
    PlayNext,
    Enqueue,
    ToggleStar,
    Rate(u8),
    Download,
    RemoveDownload,
    Mix,
    GoToAlbum,
    GoToArtist,
    Share,
    Info,
    AddToPlaylist(String),
    RemoveFromPlaylist(usize),
}
