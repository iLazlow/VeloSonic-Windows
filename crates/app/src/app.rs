//! Application state and everything that changes it.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use image::ImageDecoder;
use souvlaki::MediaControlEvent;
use velosonic_core::analysis::{self, Features};
use velosonic_core::api::{ApiError, Client, normalize_host};
use velosonic_core::audio::{Command, Engine, Event, Source, State, playable};
use velosonic_core::db::Db;
use velosonic_core::history::{self, Origin, SavedQueue};
use velosonic_core::kept::Checked;
use velosonic_core::l10n::t;
use velosonic_core::log;
use velosonic_core::lyrics::Lyrics;
use velosonic_core::models::*;
use velosonic_core::playlist_adds::{Flushed, PlaylistAdd};
use velosonic_core::playlist_sort::{self, LikedSort, Overview, PlaylistSort};
use velosonic_core::providers::{self, KeptLyrics, RadiantOptions};
use velosonic_core::queue::{Queue, Repeat, without_explicit};
use velosonic_core::scrobbles::{self, Scrobble};
use velosonic_core::settings::{
    BIT_RATES, EQ_PRESETS, FORMATS, LyricsSource, MIX_LIMITS, MixMode, ReplayGainMode,
    SCROBBLE_AFTER, Settings, Transcoding,
};
use velosonic_core::{artwork, cache, mix, net, paths, romaji, secrets, sync};
use windows_reactor::*;

use crate::analysis::{Analysis, AnalysisStep};
use crate::collections::{self, Collection, CollectionAction};
use crate::dates;
use crate::debug::{Debug, DebugStep};
use crate::file_dialog;
use crate::kept::SongDetails;
use crate::links::Linked;
use crate::lyrics_sync::{LyricsStep, LyricsSync};
use crate::media::Media;
use crate::memo::Memo;
use crate::more::{More, MoreStep, ReleaseFilter};
use crate::motion;
use crate::playlist_tools::{
    ImportForm, ImportStep, SmartEdit, SmartEditor, SpotifyEdit, SpotifyForm,
};
use crate::resume;
use crate::search::{FindStep, Finder};
use crate::server_tools::{ServerDetail, ServerStep, ShareEdit, ShareForm, ShareKind};
use crate::shell;
use crate::state::*;
use crate::transfers::{TransferStep, Transfers};
use crate::ui;
use crate::ui::backdrop;
use crate::ui::moving::{self, Place};
use crate::updates::{UpdateStep, Updates};
use crate::upkeep::UpkeepStep;

#[derive(Clone)]
pub enum Message {
    WindowReady(usize),
    Resized(f64, f64),
    ColorScheme(ColorScheme),
    External(Vec<Arc<Mutex<Option<External>>>>),

    Navigate(Page),
    NavSelected(Option<String>),
    Back,

    Field(Field, String),
    Login,
    LoggedIn(Result<Server, (String, Vec<String>)>),
    LoginTrace(bool),

    Sync,
    /// Whether the library changed.
    Synced(Result<bool, String>),
    /// Fetches the whole library anew.
    FullSync,
    Lyrics(LyricsStep),
    RemoteLoaded(Box<Result<Remote, String>>),
    PlaylistLoaded(Box<Result<Playlist, String>>),

    Play(Arc<Vec<Track>>, usize),
    PlayShuffled(Arc<Vec<Track>>),
    PlayStation(i64, String),
    TrackMenu(Box<Track>, TrackAction),
    ToggleStar(StarKind, i64, String),
    Rate(ItemKey, u8),
    /// The server refused a rating; holds the one before.
    RateFailed(ItemKey, u8, String),
    DownloadAll(Arc<Vec<Track>>),
    Transfer(TransferStep),
    /// An entry of an album's or playlist's context menu.
    Collection(Collection, CollectionAction),
    /// The songs it needs have been fetched.
    Collected(Collection, CollectionAction, Result<Vec<Track>, String>),
    SortLiked(LikedSort),
    /// Looks for songs in the open playlist.
    SearchPage(String),
    SearchPlaylists(String),
    Overview(Box<Overview>),
    Find(FindStep),
    /// Songs for a playlist whose server cannot be reached.
    PlaylistAddsWait(Vec<PlaylistAdd>),
    PlaylistAddsFlushed(Flushed),
    /// Songs were added to it.
    PlaylistGrew(ItemKey),
    /// Leaves a server's songs out of the liked ones, or shows them again.
    HideLiked(i64),

    TogglePlay,
    Next,
    Previous,
    ToggleShuffle,
    CycleRepeat,
    Seek(f64),
    /// The server could not be reached a while ago.
    Retry,
    Volume(f64),
    JumpTo(usize),
    RemoveQueued(usize),
    ClearQueue,
    RestoreQueue(usize),
    /// Takes one queue out of the history, or all of them.
    ForgetQueue(Option<usize>),
    /// `None` if the lookup was dropped because the song was skipped.
    LyricsLoaded(Box<(LyricsKey, Option<LyricsState>)>),
    RadiantEnabled(bool),
    RadiantRomanize(bool),
    RadiantSynthesize(bool),
    RadiantSparkles(bool),
    LyricsSource(usize),
    ToggleLyrics,
    /// Shows the player with the lyrics.
    OpenLyrics,

    Search(String),
    ScrollShelf(&'static str, f64),
    SectionLoaded(&'static str, Arc<Vec<Album>>),
    AboutLoaded(Box<About>),
    More(MoreStep),
    Update(UpdateStep),

    ShowDialog(Dialog),
    DialogName(String),
    DialogServer(usize),
    DialogPublic(bool),
    PickCover,
    CoverPicked(Option<PathBuf>),
    SortPlaylist(i64, String, PlaylistSort),
    /// The playlist and whether the server took the changes; with a new cover its id and a
    /// copy of the picture.
    PlaylistSaved(i64, String, Result<Option<(String, PathBuf)>, String>),
    DialogClosed(ContentDialogResult),

    ReplayGain(usize),
    EqEnabled(bool),
    EqPreset(usize),
    EqBand(usize, f64),
    DeleteEqPreset(usize),
    /// For streaming, or else for downloads.
    Transcode(bool, TranscodeStep),
    ScrobbleAfter(usize),
    ShowRating(bool),
    Romaji(bool),
    /// The Latin names were fetched, or could not be.
    RomajiLoaded,
    AnimatedCovers(bool),
    AnimatedGrid(bool),
    ArtworkApi(bool),
    ArtworkApiUrl(String),
    /// A song has been playing for a moment: look for an animated cover.
    FindMotion(Box<Track>),
    /// Whether the web service has one for this album; `None` if it could not be asked.
    MotionFound(String, Option<bool>),
    Offline(bool),
    Scrobble(bool),
    ServerVisible(i64, bool),
    AddServer,
    ShowLyrics(bool),
    SyncQueueEnabled(bool),
    CacheLimit(usize),
    Precache(bool),
    PrecacheCount(usize),
    Continuous(bool),
    ContinuousMode(usize),
    MixLimit(usize),
    SonicSimilar(bool),
    /// Generation and songs.
    MixFetched(u64, Vec<Track>),
    Crossfade(bool),
    Sfw(bool),
    CrossfadeSeconds(usize),
    StorageMeasured(Box<StorageUse>),

    /// The outcome of reporting one listen.
    Scrobbled(Scrobble, bool),
    ScrobblesFlushed(Vec<Scrobble>),

    /// Loads the newest queue a server has saved.
    FetchQueue,
    QueueFetched(Box<Result<Option<PlayQueue>, String>>),

    /// Outcome of a fire-and-forget server call.
    Done(Result<(), String>),
    PlaylistEdited(Result<(), String>),
    Smart(SmartEdit),
    Import(ImportStep),
    Spotify(SpotifyEdit),
    Share(ShareEdit),
    Shared(Box<Result<Share, String>>),
    /// The shares, and why some may be missing.
    SharesLoaded(Vec<Share>, Option<String>),
    ShareDeleted(Result<(), String>),
    Copy(String),
    Server(ServerStep),
    Dismiss,
    Upkeep(UpkeepStep),
    Analysis(AnalysisStep),
    Debug(DebugStep),
    SongDetails(Box<SongDetails>),
    /// Looks for songs missing from downloaded playlists.
    CheckKept,
    /// Whether a downloaded album has got other songs.
    /// What a server knows about the item of a link.
    Linked(ShareKind, Box<Result<Linked, Arc<ApiError>>>),
    /// What was liked before the question, and the answers of the servers.
    LikedLookedAt(HashSet<ItemKey>, Vec<(i64, Starred)>),
    /// State of the changes, whether the user asked, what was found, and downloads whose file is gone.
    KeptChecked(u64, bool, Box<Result<(Checked, HashSet<ItemKey>), String>>),
    CopyKeptLyrics(String),
}

/// A change to what songs are converted to. The numbers count the choices on screen: none,
/// those offered, and one entered by hand.
#[derive(Clone)]
pub enum TranscodeStep {
    Format(usize),
    BitRate(usize),
    OwnFormat(String),
    OwnBitRate(String),
    OnlyLossless(bool),
}

/// Choices for the stream cache, in megabytes.
pub const CACHE_LIMITS: [u32; 6] = [250, 500, 1024, 2048, 5120, 10240];

/// Choices for how many upcoming songs are fetched ahead.
pub const LYRICS_SOURCES: [LyricsSource; 3] = [
    LyricsSource::Auto,
    LyricsSource::Server,
    LyricsSource::Lrclib,
];
pub const MIX_MODES: [MixMode; 4] = [
    MixMode::Similar,
    MixMode::Artist,
    MixMode::Genre,
    MixMode::Global,
];

pub const MAX_CROSSFADE: u32 = 15;

pub const PRECACHE_COUNTS: [u32; 5] = [1, 3, 5, 10, 20];

/// Songs a sync nobody asked for may fetch without being announced.
const QUIET_SONGS: usize = 500;

#[derive(Clone, Copy, PartialEq)]
pub enum SyncKind {
    /// By itself, for what is new.
    Quiet,
    /// The user wants to see it happen.
    Asked,
    /// Everything anew.
    Full,
}

type Scrolls = HashMap<(usize, String), Rc<Cell<f64>>>;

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
    pub transfers: Transfers,
    /// Covers chosen here since the start. The server may keep the id, and needs a while.
    fresh_covers: HashMap<ItemKey, PathBuf>,
    pub pinned: HashSet<ItemKey>,
    pub liked_sort: LikedSort,
    /// Servers left out of the liked songs.
    pub liked_hidden: HashSet<i64>,
    /// Whether music is sounding, for the bars in the lists.
    pub sounding: Rc<Cell<bool>>,
    /// File keys of the songs in the stream cache.
    pub cached: HashSet<String>,
    /// What the playing web radio announces.
    pub radio_title: Option<String>,
    /// Counts station starts; a title poller ends once it is outdated.
    radio_generation: Arc<AtomicUsize>,
    pub queue: Queue,
    /// Where the songs in the queue came from.
    pub queue_origin: Option<Origin>,
    pub queue_history: Vec<SavedQueue>,
    /// Stars of all rated songs in the library, and 0 where they were taken away.
    pub ratings: HashMap<ItemKey, u8>,
    /// Given while a sync was running, which may still bring the old ones.
    fresh_ratings: HashMap<ItemKey, u8>,
    pub state: State,
    pub position: f64,
    pub lyrics: Option<LyricsState>,
    /// Lookups on their way, so that none is sent twice.
    lyrics_pending: HashSet<LyricsKey>,
    /// The lookup now playing waits for.
    lyrics_wanted: Arc<Mutex<Option<LyricsKey>>>,
    pub radio: Option<RadioStation>,
    pub search: String,
    pub login: LoginForm,
    pub dialog: Option<Dialog>,
    pub smart: Option<SmartEditor>,
    pub import: ImportForm,
    pub spotify: SpotifyForm,
    pub server_detail: ServerDetail,
    /// `None` while they are loading.
    pub shares: Option<Vec<Share>>,
    pub syncing: bool,
    /// Whether the running sync was asked for.
    sync_shown: bool,
    /// Asked for while another one was running.
    sync_next: Option<SyncKind>,
    pub sync_progress: (usize, usize),
    pub shelves: HashMap<&'static str, ShelfScroll>,
    pub section: Option<(&'static str, Arc<Vec<Album>>)>,
    pub about: Option<About>,
    pub more: More,
    pub updates: Updates,
    pub notice: Option<String>,
    /// Runs while the server could not be reached.
    retry: Option<ComponentTimer>,
    retries: u32,
    /// The notice the next answer of the server takes away.
    network_notice: Option<String>,
    pub width: f64,
    pub height: f64,
    /// The app follows the system theme.
    pub dark: bool,
    /// Bumped whenever something that list rows show has changed.
    pub revision: u64,
    pub memo: Memo,
    /// Scroll position of each visited list, by its depth in the history and name.
    scrolls: RefCell<Scrolls>,
    pub recent_playlists: Vec<RecentPlaylist>,
    pub fetching_queue: bool,
    /// Listens the server has not heard of yet.
    pub waiting_scrobbles: Vec<Scrobble>,
    pub waiting_adds: Vec<PlaylistAdd>,
    pub flushing_adds: bool,
    /// What is looked for in the open playlist or the liked songs.
    pub page_search: String,
    /// The same for the names of the playlists.
    pub playlist_search: String,
    pub finder: Finder,
    /// The songs of playlists that were opened before, and how old the file about them is.
    pub playlist_songs: RefCell<HashMap<ItemKey, (SystemTime, Vec<String>)>>,
    flushing_scrobbles: bool,
    /// Measured when the storage settings open.
    pub storage: Option<StorageUse>,
    queue_saved: Option<Instant>,
    /// Counts pre-cache runs; an outdated one stops.
    precache_generation: Arc<AtomicUsize>,
    /// Held by the one run that is downloading.
    precache_running: Arc<Mutex<()>>,
    scrobbled: bool,
    /// Bumped when a mix still being fetched no longer belongs to the queue.
    mix_generation: u64,
    mix_fetching: bool,
    /// The queue began as an instant mix.
    instant_mix: bool,
    /// The queue ran out: play on as soon as the mix is there.
    mix_wanted: bool,
    /// An index-based playlist edit is on its way; another one would hit the wrong song.
    playlist_busy: bool,
    /// Chosen order per playlist, keyed by `server:id`.
    pub playlist_sorts: HashMap<String, PlaylistSort>,
    pub window: usize,
    /// A backup or clean-up is running.
    pub upkeep: bool,
    pub analysis: Analysis,
    pub lyrics_sync: LyricsSync,
    pub debug: Debug,
    pub song_details: Option<SongDetails>,
    /// Playlists to be downloaded as a whole.
    pub kept_playlists: HashSet<ItemKey>,
    pub kept_albums: HashSet<ItemKey>,
    /// Servers whose liked songs are to be downloaded.
    pub kept_liked: HashSet<i64>,
    /// Song count and time of change of the playlists at the last check.
    pub kept_seen: HashMap<ItemKey, (u32, Option<String>)>,
    /// When the servers were last asked for new songs of what is downloaded.
    pub looked: Instant,
    pub checking_kept: bool,
    /// Counts what the user removed; a check from before is outdated.
    pub kept_changes: u64,
    /// Checked since the app started.
    pub kept_checked: bool,
    /// The notice last written to the log.
    logged_notice: Option<String>,
    /// Listed when their page opens.
    pub kept_lyrics: Option<Arc<Vec<KeptLyrics>>>,
    /// Counts the animated covers that arrived.
    motion_arrived: u64,
    motion_pending: HashSet<String>,
    /// Albums without an animated cover, and when that was found out.
    motion_missing: HashMap<String, i64>,
    motion_timer: Option<ComponentTimer>,
    loaded: bool,
    pub engine: Engine,
    media: Media,
    events: Arc<Mutex<Receiver<External>>>,
    pub events_in: Sender<External>,
}

/// By sound as the server knows it, else as the audio analysis does, else what the server
/// suggests by artist.
fn similar_songs(
    seed: &Track,
    client: Option<&Client>,
    sonic: bool,
    known: &HashMap<ItemKey, Features>,
    pool: &[Track],
    count: usize,
) -> Vec<Track> {
    let mut found = Vec::new();
    if let Some(client) = client.filter(|_| sonic) {
        found = client
            .sonic_similar(&seed.id, count as u32)
            .unwrap_or_default();
    }
    if found.is_empty() {
        found = analysis::similar(seed, known, pool, count);
    }
    if let Some(client) = client.filter(|_| found.is_empty()) {
        found = client
            .similar_songs(&seed.id, count as u32)
            .unwrap_or_default();
    }
    found
}

/// Radiant Lyrics if enabled, else the chosen source. `None` if the song was skipped meanwhile.
fn find_lyrics(
    track: &Track,
    client: Option<Client>,
    key: &LyricsKey,
    wanted: &Mutex<Option<LyricsKey>>,
) -> Option<LyricsState> {
    // Skipping through a queue must not send a request per song.
    std::thread::sleep(Duration::from_millis(500));
    if wanted.lock().unwrap_or_else(|e| e.into_inner()).as_ref() != Some(key) {
        return None;
    }
    let state = |lyrics: Lyrics, origin| LyricsState {
        key: key.clone(),
        lyrics: Arc::new(lyrics),
        origin,
    };
    let none = state(Lyrics::default(), None);
    let stored = || {
        let lyrics = Db::open().ok()?.lyrics(track.server, &track.id).ok()??;
        Some(state(lyrics, Some(LyricsOrigin::Local)))
    };
    if key.offline {
        return Some(stored().unwrap_or(none));
    }
    // Text without timing from Radiant; only shown if nobody has a timed version.
    let mut untimed = None;
    if key.radiant {
        // The ISRC makes the match exact.
        let isrc = client
            .as_ref()
            .and_then(|c| c.isrc(&track.id).ok().flatten());
        let options = RadiantOptions {
            romanize: key.romanize,
            synthesize: key.synthesize,
        };
        if let Some(lyrics) = providers::radiant(track, isrc.as_deref(), options) {
            let synced = lyrics.synced;
            let found = state(lyrics, Some(LyricsOrigin::Radiant));
            if synced {
                return Some(found);
            }
            untimed = Some(found);
        }
    }
    let server = || {
        let lyrics = client.as_ref()?.lyrics(&track.id).ok()?;
        (!lyrics.lines.is_empty()).then(|| state(lyrics, Some(LyricsOrigin::Server)))
    };
    let lrclib = || providers::lrclib(track).map(|l| state(l, Some(LyricsOrigin::Lrclib)));
    let found = match key.source {
        LyricsSource::Auto => server().or_else(lrclib),
        LyricsSource::Server => server(),
        LyricsSource::Lrclib => lrclib(),
    };
    let found = match (found, untimed) {
        (Some(found), Some(untimed)) if !found.lyrics.synced => Some(untimed),
        (found, untimed) => found.or(untimed),
    };
    Some(found.or_else(stored).unwrap_or(none))
}

/// Runs a blocking server call off the UI thread.
pub fn background(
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

    fn depth(&self) -> usize {
        let base = self.pages.iter().rposition(|p| *p != Page::NowPlaying);
        base.unwrap_or(0)
    }

    /// Names one stop in the history, so the same page visited twice counts as two.
    pub fn visit(&self) -> String {
        format!("{} {:?}", self.depth(), self.base_page())
    }

    /// Where the list of the page on screen was scrolled to.
    pub fn scrolled(&self) -> Rc<Cell<f64>> {
        let mut scrolls = self.scrolls.borrow_mut();
        let entry = scrolls.entry((self.depth(), self.visit()));
        entry.or_default().clone()
    }

    /// Drops the positions of pages that were left by going back.
    pub fn forget_scrolls(&self) {
        let depth = self.depth();
        self.scrolls.borrow_mut().retain(|(at, _), _| *at <= depth);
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
        if !self.fresh_covers.is_empty()
            && let Some(path) = self.fresh_covers.get(&(server, id.to_string()))
        {
            return Some((url, path.clone()));
        }
        let path = paths::artwork_dir().join(paths::file_key(server, id));
        Some((url, path))
    }

    pub fn known_album(&self, server: i64, id: &str) -> Option<&Album> {
        let home = &self.remote.home;
        self.library
            .albums
            .iter()
            .chain(&home.newest)
            .chain(&home.recent)
            .chain(&home.frequent)
            .chain(&home.random)
            .chain(&self.remote.starred.albums)
            .chain(self.found_albums())
            .find(|a| a.server == server && a.id == id)
    }

    /// What a cover can show moving. The web service only counts where one picture is the
    /// subject, not in the grid, as on iOS.
    pub fn motion(
        &self,
        server: i64,
        cover: Option<&str>,
        album: Option<&str>,
        place: Place,
    ) -> Option<moving::Source> {
        let settings = &self.settings;
        let grid = place == Place::Grid;
        if !settings.animated_covers || grid && !settings.animated_grid {
            return None;
        }
        Some(moving::Source {
            cover: self.cover(server, cover)?.1,
            video: album
                .filter(|_| settings.artwork_api && !grid)
                .map(|id| motion_file(server, id)),
            window: self.window,
            covered: place != Place::Player && *self.page() == Page::NowPlaying,
            arrived: self.motion_arrived,
        })
    }

    /// Asks the web service for an animated cover of the song's album, once.
    pub fn find_motion(&mut self, context: &ComponentContext<Self>, track: &Track) {
        let settings = &self.settings;
        let Some(album) = track
            .album_id
            .clone()
            .filter(|_| settings.animated_covers && settings.artwork_api && !settings.offline)
        else {
            return;
        };
        let Some(client) = self.client(track.server).cloned() else {
            return;
        };
        let key = format!("{}:{album}", track.server);
        let target = motion_file(track.server, &album);
        let missing = self
            .motion_missing
            .get(&key)
            .is_some_and(|&at| at + MOTION_RETRY > unix_now());
        if missing || target.exists() || !self.motion_pending.insert(key.clone()) {
            return;
        }
        let url = settings.artwork_api_url.clone();
        let track = track.clone();
        let still = self.cover(track.server, track.cover_art.as_deref());
        background(context, move || {
            // The server's own cover moves already.
            if still.is_some_and(|(_, path)| motion::is_animated(&path)) {
                return Message::MotionFound(key, None);
            }
            let artist = track.artist_refs().first().map(|a| a.name.clone());
            let song = artwork::Song {
                artist: artist.unwrap_or_default(),
                isrc: client.isrc(&track.id).ok().flatten().unwrap_or_default(),
                album: track.album.unwrap_or_default(),
                title: track.title,
            };
            let found = match artwork::find(&url, &song) {
                Ok(Some(video)) => artwork::download(&video, &target).ok().map(|()| true),
                Ok(None) => Some(false),
                Err(_) => None,
            };
            Message::MotionFound(key, found)
        });
    }

    /// Uses the names in Latin letters, or the original ones.
    fn show_romaji(&self) {
        romaji::show(self.settings.romaji.then(|| {
            romaji::Shown::new(self.db.romaji().unwrap_or_default(), &self.library.tracks)
        }));
    }

    fn load_romaji(&self, context: &ComponentContext<Self>) {
        let clients = self.romaji_clients();
        if self.settings.offline || clients.is_empty() {
            return;
        }
        background(context, move || {
            if let Ok(mut db) = Db::open() {
                for (client, password) in &clients {
                    sync::romaji(client, password, &mut db);
                }
            }
            Message::RomajiLoaded
        });
    }

    /// Visible servers with their passwords, which Navidrome's own API wants.
    fn romaji_clients(&self) -> Vec<(Client, String)> {
        self.servers
            .iter()
            .filter(|s| s.visible && self.settings.romaji)
            .filter_map(|s| {
                let client = self.clients.get(&s.id)?.clone();
                Some((client, secrets::load(&s.host, &s.username)?))
            })
            .collect()
    }

    /// The server's name for a badge; with only one there is nothing to tell apart.
    pub fn server_badge(&self, server: i64) -> Option<String> {
        if self.servers.len() < 2 {
            return None;
        }
        let server = self.servers.iter().find(|s| s.id == server)?;
        Some(server.display_name().to_string())
    }

    pub fn is_starred(&self, server: i64, id: &str) -> bool {
        self.starred.contains(&(server, id.to_string()))
    }

    pub fn rating(&self, track: &Track) -> u8 {
        let known = self.ratings.get(&(track.server, track.id.clone())).copied();
        match known {
            Some(stars) => stars,
            // Before the first sync only the song itself knows.
            None if self.library.tracks.is_empty() => track.user_rating.unwrap_or(0),
            None => 0,
        }
    }

    pub fn current(&self) -> Option<&Track> {
        if self.radio.is_some() {
            None
        } else {
            self.queue.current()
        }
    }

    pub fn visible_clients(&self) -> Vec<Client> {
        self.servers
            .iter()
            .filter(|s| s.visible)
            .filter_map(|s| self.clients.get(&s.id).cloned())
            .collect()
    }

    pub fn reload_servers(&mut self) {
        self.servers = self.db.servers().unwrap_or_default();
        let before = std::mem::take(&mut self.clients);
        self.clients = self
            .servers
            .iter()
            .filter_map(|s| {
                let password = secrets::load(&s.host, &s.username)?;
                Some((s.id, Client::new(s, &password)))
            })
            .collect();
        // Its downloaded playlists could not be checked without a password.
        if self.clients.keys().any(|id| !before.contains_key(id)) {
            self.kept_checked = false;
        }
    }

    pub fn reload_library(&mut self) {
        self.library = Library {
            artists: Arc::new(self.db.artists().unwrap_or_default()),
            albums: Arc::new(self.db.albums().unwrap_or_default()),
            tracks: Arc::new(self.db.tracks().unwrap_or_default()),
            genres: self.db.genres().unwrap_or_default(),
        };
        self.show_romaji();
        self.ratings = self
            .library
            .tracks
            .iter()
            .filter_map(|t| Some(((t.server, t.id.clone()), t.user_rating.filter(|s| *s > 0)?)))
            .collect();
        self.downloads = self
            .db
            .downloaded_tracks()
            .unwrap_or_default()
            .iter()
            .map(|t| (t.server, t.id.clone()))
            .collect();
        self.count_analysis();
        self.count_lyrics();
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

    pub fn show_cached_remote(&mut self) {
        self.remote = self.cached_remote();
        self.starred = starred_keys(&self.remote.starred);
        self.revision += 1;
    }

    /// `false` with a notice while offline mode forbids contacting servers.
    pub fn online(&mut self) -> bool {
        if self.settings.offline {
            self.notice = Some(t("settings.servers.offline_mode_active").into());
        }
        !self.settings.offline
    }

    /// Whether the running sync is worth a place on the screen.
    pub fn sync_visible(&self) -> bool {
        self.syncing && (self.sync_shown || self.sync_progress.1 >= QUIET_SONGS)
    }

    pub fn start_sync(&mut self, context: &ComponentContext<Self>, kind: SyncKind) {
        let clients = self.visible_clients();
        if self.settings.offline || clients.is_empty() {
            return;
        }
        if self.syncing {
            // The running one may not know of a new server.
            if kind != SyncKind::Quiet && self.sync_next != Some(SyncKind::Full) {
                self.sync_shown = true;
                self.sync_next = Some(kind);
            }
            return;
        }
        if kind == SyncKind::Full {
            // Noted there, so that a retry after an error is a complete one, too.
            for client in &clients {
                let _ = self.db.forget_sync(client.server);
            }
        }
        self.syncing = true;
        self.sync_shown = kind != SyncKind::Quiet;
        self.sync_progress = (0, 0);
        log::write(|| format!("[Sync] started for {} servers", clients.len()));
        let romaji = self.romaji_clients();
        let events = self.events_in.clone();
        background(context, move || {
            let result = Db::open().map_err(|e| e.to_string()).and_then(|mut db| {
                let progress = |done, total| {
                    let _ = events.send(External::SyncProgress(done, total));
                };
                let mut changed = HashSet::new();
                for client in &clients {
                    if sync::update(client, &mut db, &progress)? {
                        changed.insert(client.server);
                    }
                }
                for (client, password) in &romaji {
                    if kind != SyncKind::Quiet || changed.contains(&client.server) {
                        sync::romaji(client, password, &mut db);
                    }
                }
                Ok(!changed.is_empty() || (kind != SyncKind::Quiet && !romaji.is_empty()))
            });
            Message::Synced(result)
        });
    }

    /// Shows why the server could not be asked, and asks again later if it was the network.
    fn request_failed(&mut self, error: String, context: &ComponentContext<Self>) {
        if !error.contains("network error") {
            self.notice = Some(error);
            return;
        }
        self.notice = Some(error);
        self.ask_again(context);
    }

    /// Tries to reach the server again later. The notice stays until then.
    pub fn ask_again(&mut self, context: &ComponentContext<Self>) {
        self.network_notice = self.notice.clone();
        let delay = Duration::from_secs((5 << self.retries.min(4)).min(60));
        self.retries += 1;
        self.retry = Some(context.set_timeout(delay, Message::Retry));
    }

    fn server_answered(&mut self) {
        if self
            .network_notice
            .take()
            .is_some_and(|n| self.notice.as_ref() == Some(&n))
        {
            self.notice = None;
        }
        self.retry = None;
        self.retries = 0;
    }

    /// Home shelves, favorites, playlists and radio stations of all visible servers.
    pub fn load_remote(&self, context: &ComponentContext<Self>) {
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

    pub fn load_playlist(&mut self, context: &ComponentContext<Self>, server: i64, id: String) {
        if self.settings.offline {
            self.show_cached_playlist(server, &id);
            return;
        }
        if let Some(client) = self.client(server).cloned() {
            background(context, move || {
                Message::PlaylistLoaded(Box::new(client.playlist(&id).map_err(|e| e.to_string())))
            });
        }
    }

    /// The playlist as it was when it was last open.
    fn show_cached_playlist(&mut self, server: i64, id: &str) {
        let cached = read_json::<Playlist>(&playlist_file(server, id));
        let mut playlist = cached.or_else(|| {
            let mut known = self.remote.playlists.iter();
            known.find(|p| p.server == server && p.id == id).cloned()
        });
        if let Some(playlist) = &mut playlist {
            self.append_waiting(server, id, &mut playlist.entry);
        }
        self.playlist = playlist;
        self.revision += 1;
    }

    pub fn playlist_sort(&self, server: i64, id: &str) -> PlaylistSort {
        self.playlist_sorts
            .get(&format!("{server}:{id}"))
            .copied()
            .unwrap_or_default()
    }

    pub fn is_mine(&self, playlist: &Playlist) -> bool {
        self.servers.iter().any(|s| {
            s.id == playlist.server
                && playlist
                    .owner
                    .as_deref()
                    .is_some_and(|owner| owner.eq_ignore_ascii_case(&s.username))
        })
    }

    /// Only the owner may rename a playlist or change its cover.
    pub fn owns(&self, playlist: &Playlist) -> bool {
        playlist.readonly != Some(true) && self.is_mine(playlist)
    }

    /// The server fills smart playlists itself, so it reports even one's own as read-only.
    pub fn owns_smart(&self, playlist: &Playlist) -> bool {
        playlist.readonly == Some(true) && self.is_mine(playlist)
    }

    /// Sends the edit dialog to the server and shows it at once.
    fn save_playlist(
        &mut self,
        context: &ComponentContext<Self>,
        server: i64,
        id: String,
        name: String,
        public: bool,
        image: Option<PathBuf>,
    ) {
        let name = name.trim().to_string();
        let Some(client) = self.client(server).cloned() else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let account = self
            .servers
            .iter()
            .find(|s| s.id == server)
            .map(|s| (s.host.clone(), s.username.clone()));
        self.rename_playlist(server, &id, &name, public);
        background(context, move || {
            let result = client
                .update_playlist(&id, &name, public)
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    let Some(image) = image else {
                        return Ok(None);
                    };
                    let jpeg = cover_jpeg(&image)?;
                    let password = account
                        .and_then(|(host, user)| secrets::load(&host, &user))
                        .ok_or("no password stored")?;
                    client
                        .upload_playlist_image(&id, &password, &jpeg)
                        .map_err(|e| e.to_string())?;
                    // Shown from here at once: the server takes a while to prepare it. A new
                    // file name, as pictures are remembered by theirs.
                    let playlists = client.playlists().unwrap_or_default();
                    let now = playlists.into_iter().find(|p| p.id == id);
                    let Some(cover) = now.and_then(|p| p.cover_art) else {
                        return Ok(None);
                    };
                    let key = paths::file_key(server, &cover);
                    let _ = std::fs::write(paths::artwork_dir().join(&key), &jpeg);
                    let copy = paths::stream_dir().join(format!("{key}-{}", dates::now_millis()));
                    let written = std::fs::write(&copy, &jpeg).is_ok();
                    Ok(written.then_some((cover, copy)))
                });
            if let Err(e) = &result {
                log::write(|| format!("[Playlist] could not be saved: {e}"));
            }
            Message::PlaylistSaved(server, id, result)
        });
    }

    pub fn rename_playlist(&mut self, server: i64, id: &str, name: &str, public: bool) {
        let open = self.playlist.iter_mut();
        for playlist in open.chain(self.remote.playlists.iter_mut()) {
            if playlist.server == server && playlist.id == id {
                playlist.name = name.to_string();
                playlist.is_public = Some(public);
            }
        }
        for recent in &mut self.recent_playlists {
            if recent.server == server && recent.id == id {
                recent.name = name.to_string();
            }
        }
        write_json("recent.json", &self.recent_playlists);
        write_json("remote.json", &self.remote);
        self.revision += 1;
    }

    /// Names and covers change on the server; the recently played shelf follows.
    fn refresh_recent_playlists(&mut self) {
        let mut changed = false;
        for recent in &mut self.recent_playlists {
            let Some(now) = self
                .remote
                .playlists
                .iter()
                .find(|p| p.server == recent.server && p.id == recent.id)
            else {
                continue;
            };
            if recent.name != now.name || recent.cover_art != now.cover_art {
                recent.name = now.name.clone();
                recent.cover_art = now.cover_art.clone();
                changed = true;
            }
        }
        if changed {
            write_json("recent.json", &self.recent_playlists);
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
        match self.settings.streaming.of(track) {
            (None, _) if !playable(track.suffix.as_deref()) => (Some("mp3"), None),
            quality => quality,
        }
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
        let fallback = match (&primary, substitute(format)) {
            (Some(_), Some((format, kbps))) => stream(Some(format), Some(kbps)),
            _ => None,
        };
        // Offline any cached quality will do; online it has to be the chosen one.
        let cached = if self.settings.offline {
            cache::any(track.server, &track.id)
        } else {
            // The substitute of a chosen format is there if the server lacks that one.
            let other = format.and(substitute(format));
            let other = other.map(|(format, kbps)| cache_path(track, Some(format), Some(kbps)));
            [Some(cache_path(track, format, kbps)), other]
                .into_iter()
                .flatten()
                .find(|p| p.exists())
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
        self.mix_wanted = false;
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
                self.note_position();
                // The part before was listened to earlier, and counted then.
                self.scrobbled = start > 0.0 && start >= self.scrobble_threshold(&track);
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
        log::write(|| {
            format!(
                "[Player] {} – {} (server {}, id {}, {})",
                track.artist,
                track.title,
                track.server,
                track.id,
                track.suffix.as_deref().unwrap_or("?")
            )
        });
        let cover = self.cover(track.server, track.cover_art.as_deref());
        self.media
            .track(&track, cover.as_ref().map(|c| c.1.as_path()));
        if playing
            && self.settings.scrobble
            && !self.settings.offline
            && let Some(client) = self.client(track.server).cloned()
        {
            // Only says what is playing right now, so a failure does not matter.
            let id = track.id.clone();
            std::thread::spawn(move || client.scrobble(&id, false, None));
        }
        self.load_lyrics(context);
        self.load_about(context);
        self.fill_mix(context);
        // Skipping through a queue must not ask for every song.
        let find = Message::FindMotion(Box::new(track));
        self.motion_timer = Some(context.set_timeout(Duration::from_secs(2), find));
    }

    // ---- continuous playback --------------------------------------------

    fn continues(&self) -> bool {
        (self.settings.continuous || self.instant_mix)
            && self.queue.repeat == Repeat::Off
            && self.radio.is_none()
    }

    /// The queue changed under a mix that may still be on its way.
    /// Stops and empties the queue, before another library takes over.
    pub fn forget_playback(&mut self) {
        self.stop_radio();
        self.engine.send(Command::Stop);
        self.drop_mix();
        self.queue.replace(Vec::new(), 0);
        self.position = 0.0;
        self.lyrics = None;
        self.about = None;
        self.section = None;
        self.playlist = None;
        self.shares = None;
        self.fresh_ratings.clear();
    }

    fn drop_mix(&mut self) {
        self.mix_generation += 1;
        self.mix_fetching = false;
        self.mix_wanted = false;
    }

    /// Fetches more songs once the last queued one is playing.
    fn fill_mix(&mut self, context: &ComponentContext<Self>) {
        if self.mix_fetching || !self.continues() || self.queue.index() + 1 < self.queue.len() {
            return;
        }
        let Some(seed) = self.queue.current().cloned() else {
            return;
        };
        let mode = match self.instant_mix {
            true => MixMode::Similar,
            false => self.settings.continuous_mode,
        };
        let limit = self.settings.mix_limit as usize;
        let sonic = self.settings.sonic_similar;
        let sfw = self.settings.sfw;
        let queued: Vec<String> = self.queue.tracks().map(|t| t.id.clone()).collect();
        let library = self.library.tracks.clone();
        // Offline only what is on this computer can follow.
        let local = self
            .settings
            .offline
            .then(|| (self.downloads.clone(), self.cached.clone()));
        let client = self
            .client(seed.server)
            .filter(|_| !self.settings.offline && mode == MixMode::Similar)
            .cloned();
        let known = self.analysis.known.clone();
        let generation = self.mix_generation;
        self.mix_fetching = true;
        background(context, move || {
            let pool: Vec<Track> = library
                .iter()
                .filter(|t| t.server == seed.server && !(sfw && t.is_explicit()))
                .filter(|t| {
                    local.as_ref().is_none_or(|(downloads, cached)| {
                        downloads.contains(&(t.server, t.id.clone()))
                            || cached.contains(&paths::file_key(t.server, &t.id))
                    })
                })
                .cloned()
                .collect();
            let count = (limit * 2).max(20);
            let mut similar = Vec::new();
            if mode == MixMode::Similar {
                similar = similar_songs(&seed, client.as_ref(), sonic, &known, &pool, count);
            }
            similar.retain(|t| !(sfw && t.is_explicit()));
            let queued: Vec<&str> = queued.iter().map(String::as_str).collect();
            Message::MixFetched(
                generation,
                mix::pick(mode, &seed, &queued, similar, &pool, limit),
            )
        });
    }

    fn append_mix(
        &mut self,
        context: &ComponentContext<Self>,
        generation: u64,
        tracks: Vec<Track>,
    ) {
        if generation != self.mix_generation {
            return;
        }
        self.mix_fetching = false;
        let wanted = std::mem::take(&mut self.mix_wanted);
        if !self.continues() {
            return;
        }
        for track in tracks {
            self.queue.append(track);
        }
        self.revision += 1;
        self.save_queue();
        if wanted && self.queue.advance(false).is_some() {
            self.start_current(context, true);
        } else {
            self.prepare_next();
        }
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
        let fade = next.as_ref().map_or(0.0, |t| self.fade_into(t));
        let source = next.and_then(|t| self.source(&t));
        self.engine.send(Command::Prepare { source, gain, fade });
        self.precache();
    }

    /// Seconds to crossfade from the current song into `next`. Whether both are
    /// completely there is for the engine to tell.
    fn fade_into(&self, next: &Track) -> f64 {
        let Some(current) = self.queue.current() else {
            return 0.0;
        };
        if !self.settings.crossfade || self.queue.repeat == Repeat::One {
            return 0.0;
        }
        // Less than half of the shorter song: it has to pass the scrobble mark at its
        // middle before the next one takes over.
        let shorter = f64::from(current.duration.min(next.duration));
        f64::from(self.settings.crossfade_seconds).min((shorter / 2.0 - 1.0).max(0.0))
    }

    /// Fetches the songs after the next one; preparing that one already downloads it.
    fn precache(&mut self) {
        let keep = if self.settings.precache {
            self.settings.precache_count as usize + 1
        } else {
            2
        };
        cache::protect(
            self.queue
                .tracks()
                .skip(self.queue.index())
                .take(keep)
                .map(|t| paths::file_key(t.server, &t.id))
                .collect(),
        );
        let generation = self.precache_generation.clone();
        let own = generation.fetch_add(1, Ordering::Relaxed) + 1;
        if !self.settings.precache || self.settings.offline {
            return;
        }
        let count = self.settings.precache_count as usize;
        let targets: Vec<Vec<(String, PathBuf)>> = self
            .queue
            .tracks()
            .skip(self.queue.index() + 2)
            .take(count.saturating_sub(1))
            .filter(|t| !self.downloads.contains(&(t.server, t.id.clone())))
            .map(|t| {
                let (format, kbps) = self.stream_quality(t);
                // As in `source`, which takes the substitute of a chosen format only.
                let other = format
                    .and(substitute(format))
                    .and_then(|(format, kbps)| self.stream_target(t, Some(format), Some(kbps)));
                let chosen = self.stream_target(t, format, kbps);
                chosen.into_iter().chain(other).collect()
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
            for choices in targets {
                if generation.load(Ordering::Relaxed) != own || used >= budget {
                    break;
                }
                // One that is there already spares asking for a format the server lacks.
                let kept = choices.iter().find(|(_, path)| path.exists());
                let kept = kept
                    .filter(|(url, path)| cache::fetch(url, path).is_ok())
                    .or_else(|| {
                        choices
                            .iter()
                            .find(|(url, path)| cache::fetch(url, path).is_ok())
                    });
                if let Some((_, path)) = kept {
                    used += std::fs::metadata(path).map_or(0, |m| m.len());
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
        self.replace_queue(saved.entry, index, None);
        self.start_current_at(context, false, start);
    }

    /// Whether the SFW mode keeps this song from being played.
    pub fn blocked(&self, track: &Track) -> bool {
        self.settings.sfw && track.is_explicit()
    }

    /// The songs of a list that may be played, and where to start in them.
    fn playable(&self, tracks: Vec<Track>, start: usize) -> (Vec<Track>, usize) {
        if self.settings.sfw {
            without_explicit(tracks, start)
        } else {
            (tracks, start)
        }
    }

    /// Starts a new queue and remembers the one it replaces.
    fn replace_queue(&mut self, tracks: Vec<Track>, index: usize, origin: Option<Origin>) {
        // Choosing another song of the same list replaces nothing.
        let same = self.queue.len() == tracks.len()
            && self
                .queue
                .tracks()
                .zip(&tracks)
                .all(|(a, b)| (a.server, &a.id) == (b.server, &b.id));
        if !same {
            self.remember_queue();
        }
        self.drop_mix();
        self.instant_mix = false;
        self.queue.replace(tracks, index);
        self.queue_origin = origin;
        write_json("queue_origin.json", &self.queue_origin);
    }

    fn remember_queue(&mut self) {
        let tracks: Vec<&Track> = self.queue.tracks().collect();
        history::record(
            &mut self.queue_history,
            &tracks,
            self.queue.index(),
            self.queue_origin.clone(),
            unix_now(),
        );
        write_json("queue_history.json", &self.queue_history);
    }

    /// The album or playlist on whose page the music was started.
    fn origin(&self) -> Option<Origin> {
        match self.page() {
            Page::Album(server, id) => self
                .known_album(*server, id)
                .map(|a| Origin::Album(a.display_name().to_string())),
            Page::Playlist(server, id) => self
                .playlist
                .as_ref()
                .filter(|p| p.server == *server && p.id == *id)
                .map(|p| Origin::Playlist(p.name.clone())),
            Page::Liked => Some(Origin::Playlist(t("playlists.liked_songs").to_string())),
            _ => None,
        }
    }

    /// Plays these songs, all of them from the first or in random order.
    pub fn play_list(
        &mut self,
        context: &ComponentContext<Self>,
        tracks: Vec<Track>,
        shuffled: bool,
        origin: Option<Origin>,
    ) {
        let (tracks, _) = self.playable(tracks, 0);
        if tracks.is_empty() {
            return;
        }
        let start = if shuffled {
            self.queue.shuffle = true;
            rand_index(tracks.len())
        } else {
            0
        };
        self.replace_queue(tracks, start, origin);
        self.start_current(context, true);
    }

    pub fn add_to_queue(&mut self, tracks: Vec<Track>, next: bool) {
        if next {
            // Each goes right behind the current song.
            for track in tracks.into_iter().rev() {
                self.queue.play_next(track);
            }
        } else {
            tracks.into_iter().for_each(|t| self.queue.append(t));
        }
        self.prepare_next();
        self.save_queue();
        self.revision += 1;
    }

    fn restore_from_history(&mut self, context: &ComponentContext<Self>, index: usize) {
        let Some(saved) = self.queue_history.get(index).cloned() else {
            return;
        };
        let (tracks, start) = saved.resolve(&self.library.tracks);
        let (tracks, start) = self.playable(tracks, start);
        if tracks.is_empty() {
            self.notice = Some(t("common.status.not_found").into());
            return;
        }
        // The songs come back in the order they had, shuffled or not.
        self.queue.shuffle = false;
        self.replace_queue(tracks, start, saved.origin);
        self.start_current(context, true);
        self.pages.pop_if(|p| *p == Page::QueueHistory);
    }

    /// Notes the playlist whose page the music was started from.
    fn remember_open_playlist(&mut self) {
        let Page::Playlist(server, id) = self.page().clone() else {
            return;
        };
        let open = self.playlist.take_if(|p| p.server == server && p.id == id);
        if let Some(playlist) = open {
            self.remember_playlist(&playlist);
            self.playlist = Some(playlist);
        }
    }

    pub fn remember_playlist(&mut self, playlist: &Playlist) {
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

    pub fn measure_storage(&self, context: &ComponentContext<Self>) {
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
            self.kept_changes += 1;
            self.kept_playlists.clear();
            self.save_kept();
            self.kept_albums.clear();
            self.save_kept_albums();
            self.kept_liked.clear();
            self.save_kept_liked();
        }
        if all || storage == Storage::Artwork {
            cache::clear(&paths::artwork_dir());
            self.forget_missing_motion();
        }
        if all || storage == Storage::Lyrics {
            providers::clear_radiant_cache();
            self.lyrics = None;
            self.kept_lyrics = Some(Arc::default());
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
        let track = track.clone();
        let (sonic, sfw) = (self.settings.sonic_similar, self.settings.sfw);
        let (known, library) = (self.analysis.known.clone(), self.library.tracks.clone());
        if let Some(client) = self.client(key.0).cloned() {
            background(context, move || {
                let mut songs = similar_songs(&track, Some(&client), sonic, &known, &library, 12);
                songs.retain(|s| s.id != key.1 && !(sfw && s.is_explicit()));
                let info = track
                    .artist_id
                    .and_then(|id| client.artist_info(&id, 8).ok())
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
        let Some(track) = self.current().cloned() else {
            return;
        };
        let key = LyricsKey {
            track: (track.server, track.id.clone()),
            radiant: self.settings.radiant,
            romanize: self.settings.radiant_romanize,
            synthesize: self.settings.radiant_synthesize,
            source: self.settings.lyrics_source,
            offline: self.settings.offline,
        };
        *self.lyrics_wanted.lock().unwrap_or_else(|e| e.into_inner()) = Some(key.clone());
        if self.lyrics.as_ref().is_some_and(|l| l.key == key) || self.lyrics_pending.contains(&key)
        {
            return;
        }
        let options = RadiantOptions {
            romanize: key.romanize,
            synthesize: key.synthesize,
        };
        if key.radiant
            && let Some(lyrics) = providers::radiant_cached(&track, options)
        {
            self.lyrics = Some(LyricsState {
                key,
                lyrics: Arc::new(lyrics),
                origin: Some(LyricsOrigin::Radiant),
            });
            return;
        }
        self.lyrics_pending.insert(key.clone());
        let client = self.client(track.server).cloned();
        let wanted = self.lyrics_wanted.clone();
        background(context, move || {
            let found = find_lyrics(&track, client, &key, &wanted);
            Message::LyricsLoaded(Box::new((key, found)))
        });
    }

    fn lyrics_loaded(
        &mut self,
        key: LyricsKey,
        found: Option<LyricsState>,
        context: &ComponentContext<Self>,
    ) {
        self.lyrics_pending.remove(&key);
        let wanted = self
            .lyrics_wanted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if wanted.as_ref() == Some(&key) && found.is_some() {
            self.lyrics = found;
        }
        // A skipped lookup may be wanted again by now.
        self.load_lyrics(context);
    }

    /// Call after every change to the queue.
    fn save_queue(&mut self) {
        self.revision += 1;
        // Another song took the place of the current one: it starts at its beginning.
        if self.current().is_some_and(|t| !resume::is_noted(t)) {
            self.position = 0.0;
        }
        let tracks: Vec<&Track> = self.queue.tracks().collect();
        if let Ok(json) = serde_json::to_vec(&(self.queue.index(), tracks)) {
            let _ = std::fs::write(paths::data_dir().join("queue.json"), json);
        }
    }

    pub fn restore_queue(&mut self) {
        let Ok(bytes) = std::fs::read(paths::data_dir().join("queue.json")) else {
            return;
        };
        if let Ok((index, tracks)) = serde_json::from_slice::<(usize, Vec<Track>)>(&bytes) {
            self.queue.replace(tracks, index);
            self.position = self.queue.current().map_or(0.0, resume::saved);
            self.note_position();
        }
    }

    /// The song goes on here after a restart.
    fn note_position(&self) {
        if let Some(track) = self.current() {
            resume::note(track, self.position);
        }
    }

    /// Seconds after which a song counts as listened to.
    fn scrobble_threshold(&self, track: &Track) -> f64 {
        let part = f64::from(self.settings.scrobble_after) / 100.0;
        (f64::from(track.duration) * part).min(240.0)
    }

    fn scrobble_if_due(&mut self, context: &ComponentContext<Self>) {
        if self.scrobbled || !self.settings.scrobble {
            return;
        }
        let Some(track) = self.current() else { return };
        let threshold = self.scrobble_threshold(track);
        if track.duration > 0 && self.position >= threshold {
            let listen = Scrobble::now(track.server, track.id.clone());
            self.scrobbled = true;
            self.report(context, listen);
        }
    }

    fn report(&mut self, context: &ComponentContext<Self>, listen: Scrobble) {
        let client = self.client(listen.server).cloned();
        match client {
            Some(client) if !self.settings.offline => background(context, move || {
                let sent = listen.send(&client).is_ok();
                Message::Scrobbled(listen, sent)
            }),
            _ => {
                self.waiting_scrobbles.push(listen);
                self.save_scrobbles();
            }
        }
    }

    pub fn save_scrobbles(&self) {
        write_json("scrobbles.json", &self.waiting_scrobbles);
    }

    /// Reports waiting listens, one run at a time.
    fn flush_scrobbles(&mut self, context: &ComponentContext<Self>) {
        if self.flushing_scrobbles || self.settings.offline || self.waiting_scrobbles.is_empty() {
            return;
        }
        // Hidden servers count as well: the listening happened.
        let clients: Vec<Client> = self.clients.values().cloned().collect();
        let waiting = self.waiting_scrobbles.clone();
        self.flushing_scrobbles = true;
        background(context, move || {
            Message::ScrobblesFlushed(
                clients
                    .iter()
                    .flat_map(|c| scrobbles::flush(c, &waiting))
                    .collect(),
            )
        });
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
        self.drop_mix();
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
            State::Stopped => {
                let current = self.queue.current();
                let start = current.map_or(0.0, |t| resume::start(t, self.position));
                self.start_current_at(context, true, start);
            }
        }
    }

    fn next(&mut self, context: &ComponentContext<Self>) {
        // A live stream has nothing to skip to, whoever asks.
        if self.radio.is_some() {
            return;
        }
        if self.queue.advance(true).is_some() {
            self.start_current(context, true);
        } else if self.continues() {
            self.mix_wanted = true;
            self.fill_mix(context);
        }
    }

    fn previous(&mut self, context: &ComponentContext<Self>) {
        if self.radio.is_some() {
            return;
        }
        // Like most players: restart the song unless it just began.
        if self.position > 3.0 {
            self.position = 0.0;
            self.note_position();
            self.engine.send(Command::Seek(0.0));
        } else if self.queue.previous().is_some() {
            self.start_current(context, true);
        }
    }

    fn audio_event(&mut self, context: &ComponentContext<Self>, event: Event) {
        match event {
            Event::State(state) => {
                let paused = self.state == State::Playing && state == State::Paused;
                if self.state != state {
                    log::write(|| format!("[Player] {state:?} at {:.1} s", self.position));
                }
                self.state = state;
                self.sounding.set(state == State::Playing);
                if paused {
                    self.note_position();
                    resume::save();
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
                self.note_position();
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
                    self.note_position();
                    self.media.playback(self.state, 0.0);
                    self.prepare_next();
                }
            }
            Event::Ended => {
                if self.queue.advance(false).is_some() {
                    self.start_current(context, true);
                } else if self.continues() {
                    self.mix_wanted = true;
                    self.fill_mix(context);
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

    fn track_menu(&mut self, context: &ComponentContext<Self>, track: Track, action: TrackAction) {
        match action {
            TrackAction::PlayNext | TrackAction::Enqueue if self.blocked(&track) => {}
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
            TrackAction::Rate(stars) => self.rate(context, (track.server, track.id), stars),
            TrackAction::Download => self.enqueue_downloads(context, [track]),
            TrackAction::Mix => self.instant_mix(context, track),
            TrackAction::RemoveDownload => {
                if let Ok(Some(path)) = self.db.download_path(&track) {
                    let _ = std::fs::remove_file(path);
                }
                let _ = self.db.remove_download(&track);
                self.release_with(&HashSet::from([(track.server, track.id.clone())]));
                self.downloads.remove(&(track.server, track.id));
                self.revision += 1;
            }
            TrackAction::GoToAlbum => {
                if let Some(id) = track.album_id {
                    self.open_album(context, track.server, id);
                }
            }
            TrackAction::GoToArtist => {
                if let Some(id) = track.artist_id {
                    self.open(context, Page::Artist(track.server, id));
                }
            }
            TrackAction::Info => self.show_song(context, track),
            TrackAction::Share => {
                let form = ShareForm::new(track.server, ShareKind::Song, track.id, track.title);
                self.dialog = Some(Dialog::Share(Box::new(form)));
            }
            TrackAction::AddToPlaylist(playlist) => {
                self.add_to_playlist(context, track.server, playlist, vec![track.id]);
            }
            TrackAction::RemoveFromPlaylist(index) => {
                // The row is not the position if the list is sorted.
                let position = self.playlist.as_ref().and_then(|p| {
                    let sort = self.playlist_sort(p.server, &p.id);
                    playlist_sort::order(&p.entry, sort).get(index).copied()
                });
                if position.is_some_and(|p| self.take_back(p))
                    || self.playlist_busy
                    || !self.online()
                {
                    return;
                }
                if let Some(index) = position
                    && let Some(playlist) = &mut self.playlist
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

    pub fn toggle_star(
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
        self.show_star(kind, server, &id, on);
        if on && kind == StarKind::Track {
            self.complete_liked(context);
        }
        self.revision += 1;
        let param = match kind {
            StarKind::Track => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        };
        self.server_call(context, server, move |c| c.set_star(param, &id, on));
    }

    /// Brings the lists of favourites up to date without asking the server.
    fn show_star(&mut self, kind: StarKind, server: i64, id: &str, on: bool) {
        let lists = &mut self.remote.starred;
        match kind {
            StarKind::Track => lists.tracks.retain(|t| !(t.server == server && t.id == id)),
            StarKind::Album => lists.albums.retain(|a| !(a.server == server && a.id == id)),
            StarKind::Artist => lists
                .artists
                .retain(|a| !(a.server == server && a.id == id)),
        }
        if on {
            match kind {
                StarKind::Track => {
                    let same = |t: &&Track| t.server == server && t.id == id;
                    let known = self.library.tracks.iter().find(same);
                    if let Some(track) = known.or_else(|| self.queue.tracks().find(same)) {
                        lists.tracks.push(Track {
                            starred: Some(dates::now_utc()),
                            ..track.clone()
                        });
                    }
                }
                StarKind::Album => {
                    let album = self.known_album(server, id).cloned();
                    self.remote.starred.albums.extend(album);
                }
                StarKind::Artist => {
                    let same = |a: &&Artist| a.server == server && a.id == id;
                    let artist = self.library.artists.iter().find(same).cloned();
                    lists.artists.extend(artist);
                }
            }
        }
        write_json("remote.json", &self.remote);
    }

    /// Plays a song and then others like it, whether or not music otherwise goes on by itself.
    fn instant_mix(&mut self, context: &ComponentContext<Self>, seed: Track) {
        if self.blocked(&seed) {
            return;
        }
        self.replace_queue(vec![seed], 0, None);
        self.instant_mix = true;
        self.start_current(context, true);
        self.fill_mix(context);
    }

    fn rate(&mut self, context: &ComponentContext<Self>, key: ItemKey, stars: u8) {
        if !self.online() {
            return;
        }
        let Some(client) = self.client(key.0).cloned() else {
            return;
        };
        let before = self
            .ratings
            .get(&key)
            .copied()
            .or_else(|| {
                let song = self
                    .queue
                    .tracks()
                    .find(|t| (t.server, &t.id) == (key.0, &key.1));
                song.map(|t| self.rating(t))
            })
            .unwrap_or(0);
        self.note_rating(key.clone(), stars);
        background(context, move || match client.set_rating(&key.1, stars) {
            Ok(()) => Message::Done(Ok(())),
            Err(e) => Message::RateFailed(key, before, e.to_string()),
        });
    }

    fn note_rating(&mut self, key: ItemKey, stars: u8) {
        let _ = self.db.set_rating(key.0, &key.1, stars);
        self.queue.rate(key.0, &key.1, stars);
        if self.syncing {
            self.fresh_ratings.insert(key.clone(), stars);
        }
        self.ratings.insert(key, stars);
        // Also bumps the revision.
        self.save_queue();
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

    pub fn open(&mut self, context: &ComponentContext<Self>, page: Page) {
        if matches!(page, Page::Playlist(..) | Page::Liked) {
            self.page_search.clear();
        }
        if page == Page::Playlists {
            self.playlist_search.clear();
        }
        match &page {
            Page::Search => self.renew_search(context),
            Page::Artist(..) => {
                self.more.filter = ReleaseFilter::All;
                self.more.whole_biography = false;
            }
            Page::Playlist(server, id) => {
                self.playlist = None;
                self.load_playlist(context, *server, id.clone());
            }
            Page::Home | Page::Favorites | Page::Liked | Page::Playlists | Page::Radio => {
                self.load_remote(context)
            }
            Page::SettingsStorage => self.measure_storage(context),
            Page::SettingsAnalysis => self.count_analysis(),
            Page::SettingsDebug => self.open_log(context, None),
            Page::Log(name) => self.open_log(context, Some(name.clone())),
            Page::Tables => self.read_tables(context),
            Page::TableRow(..) => self.debug.edit = None,
            Page::Table(name) => self.open_table(context, name.clone()),
            Page::KeptLyricsList => {
                self.kept_lyrics = None;
                self.list_kept_lyrics(context);
            }
            Page::SettingsApi => self.spotify = SpotifyForm::stored(),
            Page::Server(id) => self.visit_server(context, *id),
            Page::Shares => {
                self.shares = None;
                self.load_shares(context);
            }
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
        self.load_more(context);
    }

    fn login(&mut self, context: &ComponentContext<Self>) {
        let form = &mut self.login;
        let old = form
            .editing
            .and_then(|id| self.servers.iter().find(|s| s.id == id));
        // An unchanged password is not typed again.
        if form.password.is_empty()
            && let Some(old) = old
        {
            match secrets::load(&old.host, &old.username) {
                Some(password) => form.password = password,
                None => {
                    form.error = Some(t("windows.enter_password").to_string());
                    return;
                }
            }
        }
        let server = Server {
            id: form.editing.unwrap_or(0),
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
            .any(|s| s.id != server.id && s.host == server.host && s.username == server.username)
        {
            form.error = Some(format!("{} @ {} ✓", server.username, server.host));
            return;
        }
        form.busy = true;
        form.error = None;
        form.trace.clear();
        let password = form.password.clone();
        background(context, move || {
            let (result, trace) = Client::new(&server, &password).ping_traced();
            let result = result
                .map_err(|e| e.to_string())
                .and_then(|_| secrets::save(&server.host, &server.username, &password))
                .map(|()| server);
            Message::LoggedIn(result.map_err(|e| (e, trace)))
        });
    }

    fn dialog_confirmed(&mut self, context: &ComponentContext<Self>, dialog: Dialog) {
        let local = matches!(
            dialog,
            Dialog::DeleteServer(..)
                | Dialog::ClearStorage(..)
                | Dialog::SaveEqPreset(_)
                | Dialog::Shared(_)
                | Dialog::ResetArtworkApi
                | Dialog::ImportBackup(_)
                | Dialog::DeleteKeptLyrics(_)
                | Dialog::ClearAnalysis { .. }
                | Dialog::ClearLogs
                | Dialog::CancelDownloads
                | Dialog::EditRow
                | Dialog::SaveRow
                | Dialog::Song(_)
                | Dialog::Album(_)
                | Dialog::RemoveDownloads(..)
        );
        if !local && !self.online() {
            return;
        }
        match dialog {
            Dialog::Info(..) | Dialog::Song(_) | Dialog::Album(_) => {}
            Dialog::RemoveDownloads(_, tracks) => self.remove_downloads(&tracks),
            Dialog::ImportBackup(path) => self.import_backup(context, path),
            Dialog::DeleteKeptLyrics(file) => self.delete_kept_lyrics(&file),
            Dialog::ClearLogs => self.clear_logs(context),
            Dialog::EditRow => self.edit_row(),
            Dialog::SaveRow => self.save_row(context),
            Dialog::RecheckLyrics => self.recheck_lyrics(),
            Dialog::ClearAnalysis { only_skips } => self.clear_analysis(only_skips),
            Dialog::ResetArtworkApi => {
                self.settings.artwork_api_url = artwork::DEFAULT_API.to_string();
                self.settings.save();
                self.forget_missing_motion();
            }
            Dialog::Share(form) => self.create_share(context, *form),
            Dialog::Shared(share) => self.copy(&share.url),
            Dialog::DeleteShare(server, id) => {
                if let Some(client) = self.client(server).cloned() {
                    background(context, move || {
                        let result = client.delete_share(&id);
                        Message::ShareDeleted(result.map_err(|e| e.to_string()))
                    });
                }
            }
            Dialog::SaveEqPreset(name) => {
                self.settings.save_eq_preset(&name);
                self.save_settings();
            }
            Dialog::ClearStorage(storage, ..) => self.clear_storage(context, storage),
            Dialog::NewPlaylist { name, server } => {
                let name = name.trim().to_string();
                if !name.is_empty() {
                    self.server_call(context, server, move |c| c.create_playlist(&name));
                }
            }
            Dialog::EditPlaylist {
                server,
                id,
                name,
                public,
                image,
            } => self.save_playlist(context, server, id, name, public, image),
            Dialog::CancelDownloads => self.transfer_step(context, TransferStep::Cancel),
            Dialog::AddToPlaylist {
                server,
                songs,
                chosen,
            } => {
                let playlist = self
                    .open_playlists(server)
                    .get(chosen)
                    .map(|p| p.id.clone());
                if let Some(playlist) = playlist {
                    self.add_to_playlist(context, server, playlist, songs.to_vec());
                }
            }
            Dialog::DeletePlaylist(server, id, _) => {
                self.waiting_adds
                    .retain(|a| !(a.server == server && a.playlist == id));
                self.save_playlist_adds();
                self.playlist_sorts.remove(&format!("{server}:{id}"));
                self.kept_changes += 1;
                if self.kept_playlists.remove(&(server, id.clone())) {
                    self.save_kept();
                }
                write_json("playlist_sort.json", &self.playlist_sorts);
                self.remote
                    .playlists
                    .retain(|p| !(p.server == server && p.id == id));
                self.recent_playlists
                    .retain(|p| !(p.server == server && p.id == id));
                write_json("recent.json", &self.recent_playlists);
                if self.pinned.remove(&(server, id.clone())) {
                    self.save_pins();
                }
                self.revision += 1;
                // Its own page has nothing left to show.
                if *self.page() == Page::Playlist(server, id.clone()) {
                    self.open(context, Page::Playlists);
                }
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
                self.stop_analysis();
                self.stop_lyrics_sync();
                self.kept_changes += 1;
                self.kept_playlists.retain(|key| key.0 != id);
                self.save_kept();
                self.kept_albums.retain(|key| key.0 != id);
                self.save_kept_albums();
                self.kept_liked.remove(&id);
                self.save_kept_liked();
                let _ = self.db.delete_server(id);
                self.pages.retain(|p| *p != Page::Server(id));
                self.playlist_sorts
                    .retain(|key, _| !key.starts_with(&format!("{id}:")));
                write_json("playlist_sort.json", &self.playlist_sorts);
                cache::remove_server(id);
                providers::forget_server(id);
                self.lyrics = None;
                self.waiting_adds.retain(|a| a.server != id);
                self.save_playlist_adds();
                self.waiting_scrobbles.retain(|s| s.server != id);
                self.save_scrobbles();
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
                self.drop_mix();
                self.queue.replace(kept, 0);
                self.save_queue();
                history::forget_server(&mut self.queue_history, id);
                write_json("queue_history.json", &self.queue_history);
                self.reload_servers();
                self.reload_library();
                self.reload_analysis();
                self.reload_lyrics_sync();
                self.more = More::default();
                self.forget_answers();
                self.show_cached_remote();
                if self.servers.is_empty() {
                    self.pages = vec![Page::Login];
                } else {
                    self.load_remote(context);
                }
            }
        }
    }

    fn motion_setting_changed(&mut self, context: &ComponentContext<Self>) {
        self.settings.save();
        self.revision += 1;
        if let Some(track) = self.current().cloned() {
            self.find_motion(context, &track);
        }
    }

    /// So that the web service is asked again.
    fn forget_missing_motion(&mut self) {
        self.motion_missing.clear();
        write_json("no_motion.json", &self.motion_missing);
    }

    pub fn save_settings(&mut self) {
        self.settings.save();
        log::configure(&self.settings);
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
        // First of all, so that a crash from here on is noted.
        let settings = Settings::load();
        log::configure(&settings);
        let db = Db::open().expect("cannot open the library database");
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
            transfers: Transfers::default(),
            fresh_covers: HashMap::new(),
            pinned: collections::pins(),
            liked_sort: LikedSort::default(),
            liked_hidden: HashSet::new(),
            sounding: Rc::default(),
            cached: cache::keys(),
            radio_title: None,
            radio_generation: Arc::default(),
            queue: Queue::default(),
            queue_origin: read_json("queue_origin.json").unwrap_or_default(),
            queue_history: read_json("queue_history.json").unwrap_or_default(),
            ratings: HashMap::new(),
            fresh_ratings: HashMap::new(),
            state: State::Stopped,
            position: 0.0,
            lyrics: None,
            lyrics_pending: HashSet::new(),
            lyrics_wanted: Arc::default(),
            radio: None,
            search: String::new(),
            login: LoginForm::default(),
            dialog: None,
            smart: None,
            import: ImportForm::default(),
            spotify: SpotifyForm::default(),
            server_detail: ServerDetail::default(),
            shares: None,
            syncing: false,
            sync_shown: false,
            sync_next: None,
            sync_progress: (0, 0),
            shelves: [
                "recent",
                "newest",
                "frequent",
                "random",
                "playlists",
                "same_artist",
                "suggested",
            ]
            .into_iter()
            .map(|kind| (kind, ShelfScroll::new()))
            .collect(),
            section: None,
            about: None,
            more: More::default(),
            updates: Updates::default(),
            notice: None,
            retry: None,
            retries: 0,
            network_notice: None,
            width: 1280.0,
            height: 820.0,
            dark: true,
            revision: 0,
            memo: Memo::default(),
            scrolls: RefCell::default(),
            recent_playlists: read_json("recent.json").unwrap_or_default(),
            fetching_queue: false,
            waiting_scrobbles: read_json("scrobbles.json").unwrap_or_default(),
            waiting_adds: crate::playlist_adds::load(),
            flushing_adds: false,
            page_search: String::new(),
            playlist_search: String::new(),
            finder: Finder::default(),
            playlist_songs: RefCell::default(),
            flushing_scrobbles: false,
            storage: None,
            queue_saved: None,
            precache_generation: Arc::default(),
            precache_running: Arc::default(),
            scrobbled: false,
            mix_generation: 0,
            mix_fetching: false,
            instant_mix: false,
            mix_wanted: false,
            playlist_busy: false,
            playlist_sorts: read_json("playlist_sort.json").unwrap_or_default(),
            window: 0,
            upkeep: false,
            kept_lyrics: None,
            analysis: Analysis::default(),
            lyrics_sync: LyricsSync::default(),
            debug: Debug::default(),
            song_details: None,
            kept_playlists: crate::kept::load(),
            kept_albums: crate::kept::load_albums(),
            kept_liked: crate::kept::load_liked(),
            kept_seen: HashMap::new(),
            looked: Instant::now(),
            checking_kept: false,
            kept_changes: 0,
            kept_checked: false,
            logged_notice: None,
            motion_arrived: 0,
            motion_pending: HashSet::new(),
            motion_missing: read_json("no_motion.json").unwrap_or_default(),
            motion_timer: None,
            loaded: false,
            engine,
            media: Media::none(),
            events: Arc::new(Mutex::new(events)),
            events_in,
        };
        app.reload_servers();
        app.reload_library();
        app.keep_complete_albums();
        app.reload_analysis();
        app.reload_lyrics_sync();
        app.note_start();
        app.restore_queue();
        app.show_cached_remote();
        clear_stream_buffers();
        if app.servers.is_empty() {
            app.pages = vec![Page::Login];
        } else {
            app.load_remote(context);
            app.start_sync(context, SyncKind::Quiet);
        }
        let ticks = app.events_in.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(300));
                if ticks.send(External::Tick).is_err() {
                    break;
                }
            }
        });
        app.flush_scrobbles(context);
        velosonic_core::update::clean();
        app.look_for_update(context);
        app.pump(context);
        _ = context.run_window(|window| Message::WindowReady(window.as_raw() as usize));
        app
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        if self.notice != self.logged_notice {
            self.logged_notice = self.notice.clone();
            if let Some(notice) = &self.notice {
                log::write(|| format!("[Notice] {notice}"));
            }
        }
        // Using a hit makes the search one to remember.
        if *self.page() == Page::Search
            && matches!(
                message,
                Message::Navigate(Page::Album(..) | Page::Artist(..))
                    | Message::Play(..)
                    | Message::PlayStation(..)
            )
        {
            self.remember_search();
        }
        match message {
            Message::WindowReady(hwnd) => {
                if !self.loaded {
                    self.loaded = true;
                    self.window = hwnd;
                    self.media = Media::attach(hwnd, self.events_in.clone());
                    shell::create_start_menu_entry();
                    shell::attach(hwnd, self.events_in.clone());
                    if let Some(link) = shell::launch_link() {
                        self.open_link(context, &link);
                    }
                }
            }
            Message::ColorScheme(scheme) => self.dark = scheme == ColorScheme::Dark,
            Message::Resized(width, height) => {
                self.width = width;
                self.height = height;
            }
            Message::External(batch) => {
                for slot in batch {
                    match slot.lock().unwrap().take() {
                        Some(External::Audio(event)) => self.audio_event(context, event),
                        Some(External::Media(event)) => self.media_event(context, event),
                        Some(External::Link(link)) => self.open_link(context, &link),
                        Some(External::SyncProgress(done, total)) => {
                            self.sync_progress = (done, total);
                        }
                        Some(External::DownloadProgress(number, done, total)) => {
                            self.transfers.progress(number, done, total);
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
                        Some(External::Analyzed(generation, report)) => {
                            self.analyzed(generation, report);
                        }
                        Some(External::AnalysisEnded(generation, end)) => {
                            self.analysis_ended(generation, end);
                        }
                        Some(External::LyricsChecked(generation, songs, title)) => {
                            self.lyrics_checked(generation, songs, title);
                        }
                        Some(External::LyricsSyncEnded(generation, end)) => {
                            self.lyrics_sync_ended(generation, end);
                        }
                        Some(External::Tick) => {
                            self.flush_scrobbles(context);
                            self.flush_playlist_adds(context);
                            self.look_for_new_songs(context);
                            self.look_for_update(context);
                        }
                        Some(External::UpdateProgress(percent)) => self.update_progress(percent),
                        Some(External::Cached) => {
                            self.cached = cache::keys();
                            self.revision += 1;
                        }
                        Some(External::RadioTitle(..)) | None => {}
                    }
                }
                self.pump(context);
            }

            Message::Navigate(Page::Album(server, id)) => self.open_album(context, server, id),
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
                    match self.page().clone() {
                        Page::Playlist(server, id) => self.load_playlist(context, server, id),
                        Page::Server(id) => self.visit_server(context, id),
                        Page::Shares => self.load_shares(context),
                        Page::Search => self.renew_search(context),
                        // They share the place for the lines.
                        Page::SettingsDebug => self.open_log(context, None),
                        Page::Log(name) => self.open_log(context, Some(name)),
                        Page::Table(name) if self.debug.table != name => {
                            self.open_table(context, name);
                        }
                        _ => self.load_more(context),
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
            Message::LoggedIn(Ok(server)) if server.id != 0 => {
                if self.login.editing == Some(server.id) && *self.page() == Page::Login {
                    self.server_changed(context, &server);
                } else if !self
                    .servers
                    .iter()
                    .any(|s| (&s.host, &s.username) == (&server.host, &server.username))
                {
                    // Cancelled: the password was stored for an account nobody has.
                    secrets::delete(&server.host, &server.username);
                }
            }
            Message::LoggedIn(Ok(server)) => {
                if let Err(e) = self.db.add_server(&server) {
                    self.login.error = Some(e.to_string());
                    return;
                }
                self.login = LoginForm::default();
                self.reload_servers();
                self.pages.clear();
                self.open(context, Page::Home);
                self.start_sync(context, SyncKind::Asked);
            }
            Message::LoginTrace(shown) => self.login.show_trace = shown,
            Message::LoggedIn(Err((e, trace))) => {
                self.login.busy = false;
                self.login.trace = trace;
                self.login.error = Some(e);
            }

            Message::Sync => {
                self.load_remote(context);
                self.start_sync(context, SyncKind::Asked);
            }
            Message::FullSync => {
                self.load_remote(context);
                self.start_sync(context, SyncKind::Full);
            }
            Message::Retry => {
                self.load_remote(context);
                self.start_sync(context, SyncKind::Quiet);
            }
            Message::Lyrics(step) => self.lyrics_step(step),
            Message::Synced(result) => {
                self.syncing = false;
                log::write(|| match &result {
                    Ok(true) => "[Sync] finished".into(),
                    Ok(false) => "[Sync] finished, nothing new".into(),
                    Err(e) => format!("[Sync] failed: {e}"),
                });
                for ((server, id), stars) in std::mem::take(&mut self.fresh_ratings) {
                    let _ = self.db.set_rating(server, &id, stars);
                }
                // As they were before the server's news.
                self.keep_complete_albums();
                // With several servers, some may have been done before the error.
                if result != Ok(false) {
                    self.reload_library();
                }
                self.complete_albums(context);
                match result {
                    Ok(_) if self.settings.lyrics_sync => self.start_lyrics_sync(false),
                    Ok(_) => {}
                    Err(e) => self.request_failed(e, context),
                }
                if let Some(kind) = self.sync_next.take() {
                    self.start_sync(context, kind);
                }
            }
            Message::RemoteLoaded(result) => match *result {
                Ok(remote) => {
                    write_json("remote.json", &remote);
                    self.find_downloaded_liked();
                    self.starred = starred_keys(&remote.starred);
                    self.remote = remote;
                    self.refresh_recent_playlists();
                    self.revision += 1;
                    self.server_answered();
                    self.flush_playlist_adds(context);
                    if !self.kept_checked || self.kept_playlists_changed() {
                        self.check_kept(context, false);
                    }
                    self.complete_liked(context);
                }
                Err(e) => self.request_failed(e, context),
            },
            Message::PlaylistLoaded(result) => match *result {
                Ok(mut playlist) => {
                    write_json(&playlist_file(playlist.server, &playlist.id), &playlist);
                    self.complete_playlist(context, &playlist);
                    self.append_waiting(playlist.server, &playlist.id, &mut playlist.entry);
                    self.playlist = Some(playlist);
                    self.revision += 1;
                }
                Err(e) => {
                    self.notice = Some(e);
                    if let Page::Playlist(server, id) = self.base_page().clone()
                        && self.playlist.is_none()
                    {
                        self.show_cached_playlist(server, &id);
                    }
                }
            },

            Message::Play(tracks, index) => {
                let (tracks, index) = self.playable(tracks.to_vec(), index);
                if !tracks.is_empty() {
                    self.remember_open_playlist();
                    self.replace_queue(tracks, index, self.origin());
                    self.start_current(context, true);
                }
            }
            Message::PlayShuffled(tracks) => {
                let (tracks, _) = self.playable(tracks.to_vec(), 0);
                if !tracks.is_empty() {
                    self.remember_open_playlist();
                    let start = rand_index(tracks.len());
                    self.queue.shuffle = true;
                    self.replace_queue(tracks, start, self.origin());
                    self.start_current(context, true);
                }
            }
            Message::PlayStation(server, id) => self.play_station(server, &id),
            Message::TrackMenu(track, action) => self.track_menu(context, *track, action),
            Message::ToggleStar(kind, server, id) => self.toggle_star(context, kind, server, id),
            Message::Rate(key, stars) => self.rate(context, key, stars),
            Message::RateFailed(key, before, error) => {
                self.note_rating(key, before);
                self.notice = Some(error);
            }
            Message::DownloadAll(tracks) => {
                self.keep_open_page();
                self.enqueue_downloads(context, tracks.iter().cloned());
            }
            Message::Transfer(step) => self.transfer_step(context, step),
            Message::Collection(item, action) => self.collection(context, item, action),
            Message::Collected(item, action, tracks) => match tracks {
                Ok(tracks) => self.collected(context, item, action, tracks),
                Err(e) => self.notice = Some(e),
            },
            Message::SortLiked(sort) => {
                self.liked_sort = sort;
                self.revision += 1;
            }
            Message::SearchPage(text) => {
                if self.page_search != text {
                    self.page_search = text;
                    self.revision += 1;
                }
            }
            Message::SearchPlaylists(text) => {
                if self.playlist_search != text {
                    self.playlist_search = text;
                    self.revision += 1;
                }
            }
            Message::Overview(view) => {
                self.settings.playlists = *view;
                self.settings.save();
                self.revision += 1;
            }
            Message::PlaylistGrew(key) => self.playlist_grew(context, key),
            Message::PlaylistAddsWait(adds) => self.playlist_adds_wait(context, adds),
            Message::PlaylistAddsFlushed(flushed) => self.playlist_adds_flushed(context, flushed),
            Message::HideLiked(server) => {
                if !self.liked_hidden.remove(&server) {
                    self.liked_hidden.insert(server);
                }
                self.revision += 1;
            }
            Message::OpenLyrics => {
                self.settings.show_lyrics = true;
                self.settings.save();
                self.open(context, Page::NowPlaying);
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
                self.fill_mix(context);
            }
            Message::Seek(seconds) => {
                // The slider also reports the positions we set ourselves.
                if (seconds - self.position).abs() > 1.5 {
                    self.position = seconds;
                    self.note_position();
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
                self.remember_queue();
                self.drop_mix();
                self.queue.clear_upcoming();
                self.prepare_next();
                self.save_queue();
                self.revision += 1;
            }
            Message::RestoreQueue(index) => self.restore_from_history(context, index),
            Message::ForgetQueue(index) => {
                match index {
                    Some(index) if index < self.queue_history.len() => {
                        self.queue_history.remove(index);
                    }
                    Some(_) => {}
                    None => self.queue_history.clear(),
                }
                write_json("queue_history.json", &self.queue_history);
                self.revision += 1;
            }
            Message::LyricsLoaded(result) => {
                let (key, found) = *result;
                self.lyrics_loaded(key, found, context);
            }
            Message::RadiantEnabled(on) => {
                if self.settings.radiant != on {
                    self.settings.radiant = on;
                    self.save_settings();
                }
            }
            Message::RadiantRomanize(on) => {
                if self.settings.radiant_romanize != on {
                    self.settings.radiant_romanize = on;
                    self.save_settings();
                }
            }
            Message::RadiantSynthesize(on) => {
                if self.settings.radiant_synthesize != on {
                    self.settings.radiant_synthesize = on;
                    self.save_settings();
                }
            }
            Message::RadiantSparkles(on) => {
                if self.settings.radiant_sparkles != on {
                    self.settings.radiant_sparkles = on;
                    self.save_settings();
                }
            }
            Message::LyricsSource(index) => {
                if let Some(&source) = LYRICS_SOURCES.get(index)
                    && self.settings.lyrics_source != source
                {
                    self.settings.lyrics_source = source;
                    self.save_settings();
                }
            }
            Message::ToggleLyrics => {
                self.settings.show_lyrics = !self.settings.show_lyrics;
                self.settings.save();
                self.load_lyrics(context);
            }

            Message::Search(text) => self.search_for(context, text),
            Message::Find(step) => self.find_step(context, step),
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
            Message::More(step) => self.more_step(step),
            Message::Update(step) => self.update_step(context, step),

            Message::ShowDialog(dialog) => self.dialog = Some(dialog),
            Message::DialogName(value) => {
                if let Some(
                    Dialog::NewPlaylist { name, .. }
                    | Dialog::EditPlaylist { name, .. }
                    | Dialog::SaveEqPreset(name),
                ) = &mut self.dialog
                {
                    *name = value;
                }
            }
            Message::DialogPublic(on) => {
                if let Some(Dialog::EditPlaylist { public, .. }) = &mut self.dialog {
                    *public = on;
                }
            }
            Message::PickCover => {
                let window = self.window;
                background(context, move || {
                    Message::CoverPicked(file_dialog::pick_image(window))
                });
            }
            Message::CoverPicked(path) => {
                if let Some(Dialog::EditPlaylist { image, .. }) = &mut self.dialog
                    && path.is_some()
                {
                    *image = path;
                }
            }
            Message::SortPlaylist(server, id, sort) => {
                self.playlist_sorts.insert(format!("{server}:{id}"), sort);
                write_json("playlist_sort.json", &self.playlist_sorts);
                self.revision += 1;
            }
            Message::PlaylistSaved(server, id, result) => {
                match result {
                    Ok(Some((cover, file))) => {
                        self.fresh_covers.insert((server, cover), file);
                        self.revision += 1;
                    }
                    Ok(None) => {}
                    Err(e) => self.notice = Some(format!("{} ({e})", t("playlists.edit_failed"))),
                }
                // Brings the new cover, or the old name if the server refused.
                self.load_remote(context);
                if *self.page() == Page::Playlist(server, id.clone()) {
                    self.load_playlist(context, server, id);
                }
            }
            Message::DialogServer(index) => {
                if let Some(Dialog::AddToPlaylist { chosen, .. }) = &mut self.dialog {
                    *chosen = index;
                } else if let Some(Dialog::NewPlaylist { server, .. }) = &mut self.dialog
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
                let own = |i: usize| self.settings.eq_presets.get(i).map(|p| p.gains);
                let gains = match index.checked_sub(EQ_PRESETS.len()) {
                    Some(i) => own(i),
                    None => Some(EQ_PRESETS[index].1),
                };
                if let Some(gains) = gains
                    && self.settings.eq_gains != gains
                {
                    self.settings.eq_gains = gains;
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
            Message::DeleteEqPreset(index) => {
                if index < self.settings.eq_presets.len() {
                    self.settings.eq_presets.remove(index);
                    self.save_settings();
                }
            }
            Message::ShowRating(on) => {
                if self.settings.player_rating != on {
                    self.settings.player_rating = on;
                    self.save_settings();
                }
            }
            Message::Romaji(on) => {
                if self.settings.romaji != on {
                    self.settings.romaji = on;
                    self.settings.save();
                    self.show_romaji();
                    self.revision += 1;
                    self.load_romaji(context);
                }
            }
            Message::RomajiLoaded => {
                self.show_romaji();
                self.revision += 1;
            }
            Message::AnimatedCovers(on) => {
                if self.settings.animated_covers != on {
                    self.settings.animated_covers = on;
                    self.motion_setting_changed(context);
                }
            }
            Message::AnimatedGrid(on) => {
                if self.settings.animated_grid != on {
                    self.settings.animated_grid = on;
                    self.motion_setting_changed(context);
                }
            }
            Message::ArtworkApi(on) => {
                if self.settings.artwork_api != on {
                    self.settings.artwork_api = on;
                    self.motion_setting_changed(context);
                }
            }
            Message::ArtworkApiUrl(url) => {
                if self.settings.artwork_api_url != url {
                    self.settings.artwork_api_url = url;
                    self.settings.save();
                    self.forget_missing_motion();
                }
            }
            Message::FindMotion(track) => self.find_motion(context, &track),
            Message::MotionFound(key, found) => {
                self.motion_pending.remove(&key);
                match found {
                    Some(true) => {
                        self.motion_arrived += 1;
                        self.revision += 1;
                    }
                    Some(false) => {
                        self.motion_missing.insert(key, unix_now());
                        write_json("no_motion.json", &self.motion_missing);
                    }
                    None => {}
                }
            }
            Message::Offline(on) => {
                if self.settings.offline != on {
                    self.settings.offline = on;
                    self.save_settings();
                    if on {
                        self.stop_lyrics_sync();
                        self.stop_analysis();
                    }
                    self.forget_answers();
                    self.load_remote(context);
                    // Starts or stops with the connection.
                    self.next_download(context);
                    self.flush_scrobbles(context);
                }
            }
            Message::Transcode(streaming, step) => {
                let choice = if streaming {
                    &mut self.settings.streaming
                } else {
                    &mut self.settings.downloads
                };
                let before = choice.clone();
                change_transcoding(choice, step);
                if *choice != before {
                    self.save_settings();
                }
            }
            Message::ScrobbleAfter(index) => {
                if let Some(&percent) = SCROBBLE_AFTER.get(index)
                    && self.settings.scrobble_after != percent
                {
                    self.settings.scrobble_after = percent;
                    self.save_settings();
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
                    self.forget_answers();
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
            Message::Continuous(on) => {
                if self.settings.continuous != on {
                    self.settings.continuous = on;
                    self.save_settings();
                    self.drop_mix();
                    self.fill_mix(context);
                }
            }
            Message::ContinuousMode(index) => {
                if let Some(&mode) = MIX_MODES.get(index)
                    && self.settings.continuous_mode != mode
                {
                    self.settings.continuous_mode = mode;
                    self.save_settings();
                }
            }
            Message::MixLimit(index) => {
                if let Some(&limit) = MIX_LIMITS.get(index)
                    && self.settings.mix_limit != limit
                {
                    self.settings.mix_limit = limit;
                    self.save_settings();
                }
            }
            Message::SonicSimilar(on) => {
                if self.settings.sonic_similar != on {
                    self.settings.sonic_similar = on;
                    self.save_settings();
                }
            }
            Message::MixFetched(generation, tracks) => self.append_mix(context, generation, tracks),
            Message::Crossfade(on) => {
                if self.settings.crossfade != on {
                    self.settings.crossfade = on;
                    self.save_settings();
                    self.prepare_next();
                }
            }
            Message::Sfw(on) => {
                if self.settings.sfw != on {
                    self.settings.sfw = on;
                    self.save_settings();
                    self.revision += 1;
                }
            }
            Message::CrossfadeSeconds(index) => {
                let seconds = index as u32 + 1;
                if seconds <= MAX_CROSSFADE && self.settings.crossfade_seconds != seconds {
                    self.settings.crossfade_seconds = seconds;
                    self.save_settings();
                    self.prepare_next();
                }
            }
            Message::StorageMeasured(used) => self.storage = Some(*used),
            Message::Scrobbled(listen, sent) => {
                if sent {
                    // The connection works, so the others may go out too.
                    self.flush_scrobbles(context);
                } else {
                    self.waiting_scrobbles.push(listen);
                    self.save_scrobbles();
                }
            }
            Message::ScrobblesFlushed(finished) => {
                self.flushing_scrobbles = false;
                self.waiting_scrobbles.retain(|s| !finished.contains(s));
                self.save_scrobbles();
            }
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
            Message::Smart(edit) => self.smart_edited(context, edit),
            Message::Import(step) => self.import_step(context, step),
            Message::Spotify(edit) => self.spotify_edited(edit),
            Message::Share(edit) => self.share_edited(edit),
            Message::Linked(kind, answer) => self.linked(context, kind, *answer),
            Message::Shared(share) => self.shared(context, *share),
            Message::SharesLoaded(shares, error) => {
                self.shares = Some(shares);
                if let Some(e) = error {
                    self.notice = Some(e);
                }
            }
            Message::ShareDeleted(result) => {
                if let Err(e) = result {
                    self.notice = Some(e);
                }
                if *self.page() == Page::Shares {
                    self.load_shares(context);
                }
            }
            Message::Copy(text) => self.copy(&text),
            Message::Server(step) => self.server_step(context, step),
            Message::Dismiss => self.notice = None,
            Message::Upkeep(step) => self.upkeep_step(context, step),
            Message::Analysis(step) => self.analysis_step(step),
            Message::Debug(step) => self.debug_step(context, step),
            Message::SongDetails(details) => self.song_details = Some(*details),
            Message::LikedLookedAt(before, found) => self.liked_looked_at(context, before, found),
            Message::CheckKept => self.check_kept(context, true),
            Message::KeptChecked(changes, asked, result) => {
                self.kept_checked(context, changes, asked, *result)
            }
            Message::CopyKeptLyrics(file) => {
                if let Some(text) = providers::kept_raw(&file) {
                    self.copy(&text);
                }
            }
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
        context.on_color_scheme(context.callback(Message::ColorScheme));
        context
            .on_window_size(context.callback(|s: WindowSize| Message::Resized(s.width, s.height)));
        ui::root(self, context.forward())
    }
}

fn change_transcoding(choice: &mut Transcoding, step: TranscodeStep) {
    match step {
        TranscodeStep::Format(0) => {
            *choice = Transcoding {
                only_lossless: choice.only_lossless,
                ..Default::default()
            };
        }
        TranscodeStep::Format(index) => {
            choice.format = FORMATS.get(index - 1).map(|f| f.to_string());
            // What was entered stays when the list reports the same choice again.
            choice.own_format = match choice.format {
                Some(_) => None,
                None => choice.own_format.take().or(Some(String::new())),
            };
        }
        TranscodeStep::BitRate(index) => {
            choice.kbps = index.checked_sub(1).and_then(|i| BIT_RATES.get(i).copied());
            choice.own_kbps = match choice.own_kbps {
                own if index > BIT_RATES.len() => own.or(Some(0)),
                _ => None,
            };
        }
        // Both boxes also report the text they are given.
        TranscodeStep::OwnFormat(text) => {
            if choice.own_format.is_some() {
                let mut text = text.to_lowercase();
                text.retain(|c| c.is_ascii_alphanumeric());
                choice.own_format = Some(text);
            }
        }
        TranscodeStep::OwnBitRate(text) => {
            if choice.own_kbps.is_some() {
                let digits = text.chars().filter(char::is_ascii_digit).take(4);
                choice.own_kbps = Some(digits.collect::<String>().parse().unwrap_or(0));
            }
        }
        TranscodeStep::OnlyLossless(on) => choice.only_lossless = on,
    }
}

/// Where one quality of a song is cached.
/// What to ask for if a format turns out not to be playable: an original file can surprise
/// the decoder, e.g. Opus inside `.ogg`, and a server need not know the chosen format.
fn substitute(format: Option<&str>) -> Option<(&'static str, u32)> {
    (format != Some("mp3")).then_some(("mp3", 320))
}

fn cache_path(track: &Track, format: Option<&str>, kbps: Option<u32>) -> PathBuf {
    let extension = format.or(track.suffix.as_deref()).unwrap_or("audio");
    let quality = format!("{}-{}", format.unwrap_or("raw"), kbps.unwrap_or(0));
    cache::path(track.server, &track.id, &quality, extension)
}

/// Drops the links and entities some metadata providers put into biographies.
pub fn plain_text(html: &str) -> String {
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

/// Seconds after which an album without an animated cover is looked up again.
const MOTION_RETRY: i64 = 14 * 24 * 3600;

/// Where the web service's video for an album is kept, next to the covers.
fn motion_file(server: i64, album: &str) -> PathBuf {
    let key = paths::file_key(server, &format!("album:{album}"));
    paths::artwork_dir().join(key).with_extension("mp4")
}

pub fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(paths::data_dir().join(name)).ok()?).ok()
}

pub fn write_json<T: serde::Serialize>(name: &str, value: &T) {
    if let Ok(json) = serde_json::to_vec(value) {
        let _ = std::fs::write(paths::data_dir().join(name), json);
    }
}

/// The chosen picture as a JPEG of moderate size.
fn cover_jpeg(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let failed = |e: image::ImageError| e.to_string();
    // The content decides the format, and a phone photo says in EXIF which way is up.
    let mut decoder = image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(failed)?;
    let orientation = decoder.orientation().map_err(failed)?;
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(failed)?;
    picture.apply_orientation(orientation);
    let picture = if picture.width().max(picture.height()) > 1200 {
        picture.thumbnail(1200, 1200)
    } else {
        picture
    };
    let mut jpeg = std::io::Cursor::new(Vec::new());
    picture
        .to_rgb8()
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(jpeg.into_inner())
}

pub fn playlist_file(server: i64, id: &str) -> String {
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

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn rand_index(len: usize) -> usize {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize % len)
}
