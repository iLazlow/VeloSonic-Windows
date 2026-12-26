//! Smart playlists, the playlist import and the access to Spotify it needs.
use std::path::PathBuf;
use std::sync::Arc;

use velosonic_core::api::Client;
use velosonic_core::import::{self, ImportError, Index, Source, Spotify};
use velosonic_core::l10n::{t, tf};
use velosonic_core::models::*;
use velosonic_core::secrets;
use velosonic_core::smart::{Criteria, Value};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background};
use crate::state::Page;
use crate::{dates, file_dialog};

// ---- state --------------------------------------------------------------

/// The smart playlist being made or changed.
pub struct SmartEditor {
    pub server: i64,
    /// `None` for a new one.
    pub id: Option<String>,
    pub name: String,
    pub public: bool,
    /// `None` until the server has sent the rules.
    pub criteria: Option<Criteria>,
    pub failed: bool,
    pub saving: bool,
    /// Something was missing when it should be saved; the page marks it.
    pub incomplete: bool,
}

#[derive(Clone)]
pub enum SmartEdit {
    New,
    Open(i64, String),
    Reload,
    Loaded(i64, String, Option<Box<Criteria>>),
    Name(String),
    Public(bool),
    /// Position among the visible servers.
    Server(usize),
    MatchAll(bool),
    AddRule,
    RemoveRule(u64),
    Field(u64, usize),
    Operator(u64, usize),
    Value(u64, Value),
    Sort(usize),
    Descending(bool),
    Limited(bool),
    Limit(Option<f64>),
    Save,
    /// The server and the id of the playlist, if that worked.
    Saved(i64, Result<String, String>),
}

/// A song of the source in the library of the target server.
#[derive(Clone)]
pub struct Match {
    pub id: String,
    pub title: String,
    pub artist: String,
}

#[derive(Clone)]
pub struct Matches {
    /// One entry per song of the source.
    pub songs: Arc<Vec<Option<Match>>>,
    /// The playlist of the same name, which will be replaced.
    pub existing: Option<Box<Playlist>>,
}

#[derive(Default)]
pub struct ImportForm {
    pub url: String,
    pub source: Option<Arc<Source>>,
    pub server: i64,
    pub matches: Option<Matches>,
    /// Key of the text that says what is going on.
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    /// The finished playlist.
    pub done: Option<String>,
    /// Counts the lookups; the answer to an older one is dropped.
    generation: u64,
}

#[derive(Clone)]
pub enum ImportStep {
    Open,
    Url(String),
    LoadUrl,
    PickFile,
    FilePicked(Option<PathBuf>),
    Loaded(u64, Result<Arc<Source>, ImportError>),
    /// Position among the visible servers.
    Server(usize),
    Matched(u64, Result<Matches, String>),
    Start,
    Written(u64, Result<String, String>),
}

#[derive(Default)]
pub struct SpotifyForm {
    pub id: String,
    pub secret: String,
    /// A secret is stored; it is never shown.
    pub has_secret: bool,
    pub saved: bool,
}

#[derive(Clone)]
pub enum SpotifyEdit {
    Id(String),
    Secret(String),
    Save,
}

/// Host name under which the Credential Manager keeps the Spotify access.
const SPOTIFY: &str = "spotify";

fn spotify_secret(name: &str) -> Option<String> {
    secrets::load(SPOTIFY, name).filter(|v| !v.is_empty())
}

fn spotify_access() -> Option<(String, String)> {
    Some((
        spotify_secret("client_id")?,
        spotify_secret("client_secret")?,
    ))
}

impl SpotifyForm {
    pub fn stored() -> Self {
        Self {
            has_secret: spotify_secret("client_secret").is_some(),
            id: spotify_secret("client_id").unwrap_or_default(),
            ..Self::default()
        }
    }
}

fn import_error(error: ImportError) -> String {
    let key = match error {
        ImportError::MissingCredentials => "import.error.missing_credentials",
        ImportError::InvalidUrl => "import.error.invalid_url",
        ImportError::AuthFailed => "import.error.auth_failed",
        ImportError::NotAccessible => "import.error.playlist_not_accessible",
        ImportError::Csv => "import.error.csv",
        ImportError::Failed(e) => return tf("import.error.fetch_failed %@", &[&e]),
    };
    t(key).into()
}

/// Looks for the songs in the library and for a playlist this import would replace.
fn find_matches(
    client: &Client,
    username: &str,
    library: &[Track],
    source: &Source,
) -> Result<Matches, String> {
    let index = Index::new(library.iter().filter(|t| t.server == client.server));
    let songs = source.tracks.iter().map(|song| {
        index.find(song).map(|t| Match {
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
        })
    });
    let songs = Arc::new(songs.collect());
    // Without the list a second playlist of the same name might be created.
    let playlists = client.playlists().map_err(|e| e.to_string())?;
    let existing = playlists.into_iter().find(|p| {
        p.readonly != Some(true)
            && p.owner
                .as_deref()
                .is_none_or(|o| o.eq_ignore_ascii_case(username))
            && p.name.to_lowercase() == source.name.to_lowercase()
    });
    Ok(Matches {
        songs,
        existing: existing.map(Box::new),
    })
}

// ---- changes ------------------------------------------------------------

impl VeloSonic {
    /// Servers a playlist can be made on.
    pub fn target_servers(&self) -> Vec<&Server> {
        self.servers
            .iter()
            .filter(|s| s.visible && self.client(s.id).is_some())
            .collect()
    }

    pub fn account(&self, server: i64) -> Option<(Client, String, String)> {
        let client = self.client(server)?.clone();
        let server = self.servers.iter().find(|s| s.id == server)?;
        Some((client, server.host.clone(), server.username.clone()))
    }

    pub fn smart_edited(&mut self, context: &ComponentContext<Self>, edit: SmartEdit) {
        match edit {
            SmartEdit::New => {
                self.smart = Some(SmartEditor {
                    server: self.target_servers().first().map_or(0, |s| s.id),
                    id: None,
                    name: String::new(),
                    public: false,
                    criteria: Some(Criteria::default()),
                    failed: false,
                    saving: false,
                    incomplete: false,
                });
                self.open(context, Page::SmartPlaylist);
                return;
            }
            SmartEdit::Open(server, id) => {
                let Some(playlist) = self
                    .playlist
                    .as_ref()
                    .filter(|p| p.server == server && p.id == id)
                else {
                    return;
                };
                self.smart = Some(SmartEditor {
                    server,
                    name: playlist.name.clone(),
                    public: playlist.is_public == Some(true),
                    id: Some(id),
                    criteria: None,
                    failed: false,
                    saving: false,
                    incomplete: false,
                });
                self.open(context, Page::SmartPlaylist);
                self.load_rules(context);
                return;
            }
            SmartEdit::Reload => return self.load_rules(context),
            SmartEdit::Save => return self.save_smart(context),
            SmartEdit::Saved(server, result) => return self.smart_saved(context, server, result),
            _ => {}
        }
        let servers: Vec<i64> = self.target_servers().iter().map(|s| s.id).collect();
        let Some(editor) = &mut self.smart else {
            return;
        };
        match edit {
            SmartEdit::Loaded(server, id, criteria) => {
                if editor.server == server && editor.id.as_ref() == Some(&id) {
                    editor.failed = criteria.is_none();
                    editor.criteria = criteria.map(|c| *c);
                }
            }
            SmartEdit::Name(name) => editor.name = name,
            SmartEdit::Public(on) => editor.public = on,
            SmartEdit::Server(index) => {
                if let Some(id) = servers.get(index) {
                    editor.server = *id;
                }
            }
            edit => {
                let Some(criteria) = &mut editor.criteria else {
                    return;
                };
                change_criteria(criteria, edit);
            }
        }
    }

    fn load_rules(&mut self, context: &ComponentContext<Self>) {
        let offline = !self.online();
        let Some(editor) = &mut self.smart else {
            return;
        };
        let (server, Some(id)) = (editor.server, editor.id.clone()) else {
            return;
        };
        editor.failed = offline;
        if offline {
            return;
        }
        let account = self.account(server);
        background(context, move || {
            let criteria = account.and_then(|(client, host, user)| {
                let password = secrets::load(&host, &user)?;
                let rules = client.smart_rules(&password, &id).ok()?;
                Criteria::read(&rules).map(Box::new)
            });
            Message::Smart(SmartEdit::Loaded(server, id, criteria))
        });
    }

    fn save_smart(&mut self, context: &ComponentContext<Self>) {
        if !self.online() {
            return;
        }
        let Some(editor) = &mut self.smart else {
            return;
        };
        let name = editor.name.trim().to_string();
        let Some(criteria) = editor.criteria.as_ref().filter(|_| !editor.saving) else {
            return;
        };
        editor.incomplete = name.is_empty() || !criteria.complete();
        if editor.incomplete {
            return;
        }
        let rules = criteria.json();
        let (server, id, public) = (editor.server, editor.id.clone(), editor.public);
        editor.saving = true;
        let account = self.account(server);
        background(context, move || {
            let save = || {
                let (client, host, user) = account.ok_or("no such server")?;
                let password = secrets::load(&host, &user).ok_or("no password stored")?;
                match id {
                    Some(id) => client
                        .update_smart_playlist(&password, &id, &name, public, &rules)
                        .map(|()| id),
                    None => client.create_smart_playlist(&password, &name, public, &rules),
                }
                .map_err(|e| e.to_string())
            };
            Message::Smart(SmartEdit::Saved(server, save()))
        });
    }

    fn smart_saved(
        &mut self,
        context: &ComponentContext<Self>,
        server: i64,
        result: Result<String, String>,
    ) {
        // Another playlist may have been opened meanwhile.
        let Some(editor) = self.smart.as_mut().filter(|e| e.saving) else {
            self.load_remote(context);
            return;
        };
        editor.saving = false;
        let id = match result {
            Ok(id) => id,
            Err(e) => {
                let failed = t(if editor.id.is_some() {
                    "playlists.edit_failed"
                } else {
                    "playlists.create_failed"
                });
                self.notice = Some(format!("{failed} ({e})"));
                return;
            }
        };
        let (name, public) = (editor.name.trim().to_string(), editor.public);
        self.rename_playlist(server, &id, &name, public);
        self.load_remote(context);
        // The editor must not come back, or saving again would create a second playlist.
        // Somebody who has moved on stays where they are.
        let open = *self.page() == Page::SmartPlaylist;
        self.smart = None;
        self.pages.retain(|p| *p != Page::SmartPlaylist);
        if open {
            self.open(context, Page::Playlist(server, id));
        }
    }

    pub fn import_step(&mut self, context: &ComponentContext<Self>, step: ImportStep) {
        let current = self.import.generation;
        match step {
            ImportStep::Open => {
                // An import still running keeps its page.
                if self.import.busy.is_none() {
                    let server = self.target_servers().first().map_or(0, |s| s.id);
                    self.import = ImportForm {
                        server,
                        generation: current + 1,
                        ..ImportForm::default()
                    };
                }
                self.open(context, Page::ImportPlaylist);
            }
            ImportStep::Url(url) => self.import.url = url,
            ImportStep::LoadUrl => {
                if self.import.busy.is_some() || !self.online() {
                    return;
                }
                let url = self.import.url.clone();
                let generation = self.start_loading();
                background(context, move || {
                    let load = || {
                        let id = import::spotify_id(&url).ok_or(ImportError::InvalidUrl)?;
                        let (client, secret) =
                            spotify_access().ok_or(ImportError::MissingCredentials)?;
                        Spotify::default().playlist(&id, &client, &secret)
                    };
                    let source = load().map(Arc::new);
                    Message::Import(ImportStep::Loaded(generation, source))
                });
            }
            ImportStep::PickFile => {
                let window = self.window;
                background(context, move || {
                    Message::Import(ImportStep::FilePicked(file_dialog::pick_csv(window)))
                });
            }
            ImportStep::FilePicked(path) => {
                let Some(path) = path.filter(|_| self.import.busy.is_none()) else {
                    return;
                };
                let generation = self.start_loading();
                background(context, move || {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let source = std::fs::read(&path)
                        .map_err(|e| ImportError::Failed(e.to_string()))
                        .and_then(|bytes| import::parse_csv(&bytes, import::playlist_name(&name)));
                    Message::Import(ImportStep::Loaded(generation, source.map(Arc::new)))
                });
            }
            ImportStep::Loaded(generation, _) | ImportStep::Matched(generation, _)
                if generation != current => {}
            ImportStep::Loaded(_, Ok(source)) => {
                self.import.source = Some(source);
                self.match_import(context);
            }
            ImportStep::Loaded(_, Err(e)) => {
                self.import.busy = None;
                self.import.error = Some(import_error(e));
            }
            ImportStep::Server(index) => {
                let chosen = self.target_servers().get(index).map(|s| s.id);
                if let Some(server) = chosen.filter(|s| *s != self.import.server)
                    && self.import.busy != Some("import.importing")
                {
                    self.import.server = server;
                    if self.import.source.is_some() {
                        self.match_import(context);
                    }
                }
            }
            ImportStep::Matched(_, result) => {
                self.import.busy = None;
                self.revision += 1;
                match result {
                    Ok(matches) => self.import.matches = Some(matches),
                    Err(e) => {
                        self.import.error = Some(tf("import.error.fetch_failed %@", &[&e]));
                    }
                }
            }
            ImportStep::Start => self.write_import(context),
            ImportStep::Written(generation, result) => {
                self.load_remote(context);
                if generation != current {
                    return;
                }
                self.import.busy = None;
                match result {
                    Ok(id) => self.import.done = Some(id),
                    Err(e) => {
                        // What has arrived is found again, so that another try replaces it.
                        self.match_import(context);
                        let failed = t("import.error.import_failed");
                        self.import.error = Some(format!("{failed} ({e})"));
                    }
                }
            }
        }
    }

    fn start_loading(&mut self) -> u64 {
        let form = &mut self.import;
        form.generation += 1;
        form.source = None;
        form.matches = None;
        form.error = None;
        form.done = None;
        form.busy = Some("import.loading");
        form.generation
    }

    /// Needs a source.
    fn match_import(&mut self, context: &ComponentContext<Self>) {
        self.revision += 1;
        let account = self.account(self.import.server);
        let library = Arc::clone(&self.library.tracks);
        let offline = !self.online();
        let form = &mut self.import;
        form.generation += 1;
        form.matches = None;
        form.error = None;
        form.done = None;
        form.busy = None;
        let generation = form.generation;
        let (Some((client, _, user)), Some(source), false) =
            (account, form.source.clone(), offline)
        else {
            return;
        };
        form.busy = Some("import.matching");
        background(context, move || {
            let matches = find_matches(&client, &user, &library, &source);
            Message::Import(ImportStep::Matched(generation, matches))
        });
    }

    fn write_import(&mut self, context: &ComponentContext<Self>) {
        if !self.online() {
            return;
        }
        let account = self.account(self.import.server);
        let form = &mut self.import;
        let (Some((client, host, user)), Some(source), Some(matches)) =
            (account, form.source.clone(), form.matches.clone())
        else {
            return;
        };
        // Nothing found must not empty the playlist that is there.
        let nothing = matches.songs.iter().all(Option::is_none);
        if form.busy.is_some() || form.done.is_some() || nothing {
            return;
        }
        form.busy = Some("import.importing");
        form.error = None;
        let generation = form.generation;
        background(context, move || {
            let songs: Vec<&str> = matches
                .songs
                .iter()
                .flatten()
                .map(|m| m.id.as_str())
                .collect();
            // An existing playlist keeps the way its name is written.
            let (id, name) = match &matches.existing {
                Some(p) => (Some(p.id.as_str()), p.name.as_str()),
                None => (None, source.name.as_str()),
            };
            let written = client
                .write_playlist(id, name, &songs)
                .map_err(|e| e.to_string());
            // The cover is an extra that not every server takes.
            if let (Ok(id), Some(url)) = (&written, &source.image)
                && let Some(picture) = import::picture(url)
                && let Some(password) = secrets::load(&host, &user)
            {
                let _ = client.upload_playlist_image(id, &password, &picture);
            }
            Message::Import(ImportStep::Written(generation, written))
        });
    }

    pub fn spotify_edited(&mut self, edit: SpotifyEdit) {
        let form = &mut self.spotify;
        match edit {
            SpotifyEdit::Id(id) => {
                form.saved &= form.id == id;
                form.id = id;
            }
            SpotifyEdit::Secret(secret) => {
                form.saved &= form.secret == secret;
                form.secret = secret;
            }
            SpotifyEdit::Save => {
                let (id, secret) = (form.id.trim(), form.secret.trim());
                let result = if id.is_empty() {
                    secrets::delete(SPOTIFY, "client_id");
                    secrets::delete(SPOTIFY, "client_secret");
                    Ok(())
                } else if secret.is_empty() {
                    secrets::save(SPOTIFY, "client_id", id)
                } else {
                    secrets::save(SPOTIFY, "client_id", id)
                        .and_then(|()| secrets::save(SPOTIFY, "client_secret", secret))
                };
                match result {
                    Ok(()) => {
                        *form = SpotifyForm::stored();
                        // Half of the access is no use.
                        form.saved = form.id.is_empty() || form.has_secret;
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
        }
    }
}

fn change_criteria(criteria: &mut Criteria, edit: SmartEdit) {
    let today = dates::today();
    match edit {
        SmartEdit::MatchAll(all) => criteria.all = all,
        SmartEdit::AddRule => criteria.add_rule(),
        SmartEdit::RemoveRule(id) => criteria.remove_rule(id),
        SmartEdit::Field(id, index) => {
            if let Some(rule) = criteria.rule(id) {
                rule.set_field(index, &today);
            }
        }
        SmartEdit::Operator(id, index) => {
            if let Some(rule) = criteria.rule(id) {
                rule.set_operator(index, &today);
            }
        }
        SmartEdit::Value(id, value) => {
            if let Some(rule) = criteria.rule(id) {
                rule.set_value(value);
            }
        }
        SmartEdit::Sort(index) => criteria.set_sort_index(index),
        SmartEdit::Descending(on) => criteria.descending = on,
        SmartEdit::Limited(on) => {
            if on != criteria.limit.is_some() {
                criteria.limit = on.then_some(50);
            }
        }
        SmartEdit::Limit(Some(n)) if criteria.limit.is_some() => {
            let most = f64::from(velosonic_core::smart::MAX_LIMIT);
            criteria.limit = Some(n.clamp(1.0, most) as u32);
        }
        _ => {}
    }
}
