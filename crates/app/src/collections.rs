//! What the context menus of albums and playlists do.
use std::collections::HashSet;
use std::sync::Arc;

use velosonic_core::history::Origin;
use velosonic_core::l10n::t;
use velosonic_core::models::{Playlist, Track};
use velosonic_core::{playlist_sort, romaji};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background, playlist_file, read_json, write_json};
use crate::playlist_tools::SmartEdit;
use crate::server_tools::{ShareForm, ShareKind};
use crate::state::{Dialog, ItemKey, Page, StarKind};

const PINS: &str = "pinned_playlists.json";

pub fn pins() -> HashSet<ItemKey> {
    read_json(PINS).unwrap_or_default()
}

/// Server and id.
#[derive(Clone, Debug, PartialEq)]
pub enum Collection {
    Album(i64, String),
    Playlist(i64, String),
}

impl Collection {
    pub fn key(&self) -> ItemKey {
        let (Self::Album(server, id) | Self::Playlist(server, id)) = self;
        (*server, id.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CollectionAction {
    // These need the songs.
    Play,
    Shuffle,
    PlayNext,
    Enqueue,
    Download,
    AddToPlaylist,

    Star,
    Artist,
    Share,
    Info,
    Pin,
    Edit,
    Delete,
}

impl VeloSonic {
    /// The dialog for changing one's own playlist, or for the rules of a smart one.
    pub fn edit_message(&self, playlist: &Playlist) -> Option<Message> {
        if self.owns(playlist) {
            Some(Message::ShowDialog(Dialog::EditPlaylist {
                server: playlist.server,
                id: playlist.id.clone(),
                name: playlist.name.clone(),
                public: playlist.is_public == Some(true),
                image: None,
            }))
        } else if self.owns_smart(playlist) {
            let id = playlist.id.clone();
            Some(Message::Smart(SmartEdit::Open(playlist.server, id)))
        } else {
            None
        }
    }

    pub fn may_delete(&self, playlist: &Playlist) -> bool {
        playlist.readonly != Some(true) || self.owns_smart(playlist)
    }

    fn known_playlist(&self, key: &ItemKey) -> Option<&Playlist> {
        let same = |p: &&Playlist| p.server == key.0 && p.id == key.1;
        self.remote.playlists.iter().find(same)
    }

    pub fn collection(
        &mut self,
        context: &ComponentContext<Self>,
        item: Collection,
        action: CollectionAction,
    ) {
        use CollectionAction as A;
        let (server, id) = item.key();
        match action {
            A::Play | A::Shuffle | A::PlayNext | A::Enqueue | A::Download | A::AddToPlaylist => {
                self.collect(context, item, action);
            }
            A::Star => self.toggle_star(context, StarKind::Album, server, id),
            A::Artist => {
                let artist = self.known_album(server, &id).and_then(|a| {
                    let refs = a.artist_refs();
                    refs.into_iter().map(|r| r.id).find(|id| !id.is_empty())
                });
                if let Some(artist) = artist {
                    self.open(context, Page::Artist(server, artist));
                }
            }
            A::Share => {
                let name = match &item {
                    Collection::Album(..) => self
                        .known_album(server, &id)
                        .map(|a| a.display_name().to_string()),
                    Collection::Playlist(..) => {
                        self.known_playlist(&item.key()).map(|p| p.name.clone())
                    }
                };
                let kind = match item {
                    Collection::Album(..) => ShareKind::Album,
                    Collection::Playlist(..) => ShareKind::Playlist,
                };
                if self.online() {
                    let form = ShareForm::new(server, kind, id, name.unwrap_or_default());
                    self.dialog = Some(Dialog::Share(Box::new(form)));
                }
            }
            A::Info => {
                if let Some(album) = self.known_album(server, &id) {
                    let mut facts = vec![romaji::album_artist(album)];
                    facts.extend(album.genre.clone().filter(|g| !g.is_empty()));
                    facts.extend(album.year.filter(|y| *y > 0).map(|y| y.to_string()));
                    self.dialog = Some(Dialog::Info(romaji::album(album), facts.join("\n")));
                }
            }
            A::Pin => {
                let key = item.key();
                if !self.pinned.remove(&key) {
                    self.pinned.insert(key);
                }
                self.save_pins();
                self.revision += 1;
            }
            A::Edit => {
                if self.online()
                    && let Some(playlist) = self.known_playlist(&item.key())
                {
                    match self.edit_message(playlist) {
                        Some(Message::ShowDialog(dialog)) => self.dialog = Some(dialog),
                        Some(Message::Smart(edit)) => self.smart_edited(context, edit),
                        _ => {}
                    }
                }
            }
            A::Delete => {
                if self.online()
                    && let Some(playlist) = self.known_playlist(&item.key())
                {
                    let name = playlist.name.clone();
                    self.dialog = Some(Dialog::DeletePlaylist(server, id, name));
                }
            }
        }
    }

    pub fn save_pins(&self) {
        write_json(PINS, &self.pinned);
    }

    /// Finds the songs, here or on the server.
    fn collect(
        &mut self,
        context: &ComponentContext<Self>,
        item: Collection,
        action: CollectionAction,
    ) {
        let (server, id) = item.key();
        let local = match &item {
            Collection::Album(..) => crate::ui::album_tracks(self, server, &id),
            Collection::Playlist(..) if self.settings.offline => {
                read_json::<Playlist>(&playlist_file(server, &id)).map_or(Vec::new(), |p| p.entry)
            }
            Collection::Playlist(..) => Vec::new(),
        };
        if !local.is_empty() {
            self.collected(context, item, action, local);
        } else if self.online()
            && let Some(client) = self.client(server).cloned()
        {
            background(context, move || {
                let tracks = match &item {
                    Collection::Album(..) => client.album(&id).map(|found| found.1),
                    Collection::Playlist(..) => client.playlist(&id).map(|playlist| {
                        // Offline mode and the check of downloaded playlists read it.
                        write_json(&playlist_file(server, &id), &playlist);
                        playlist.entry
                    }),
                };
                Message::Collected(item, action, tracks.map_err(|e| e.to_string()))
            });
        }
    }

    pub fn collected(
        &mut self,
        context: &ComponentContext<Self>,
        item: Collection,
        action: CollectionAction,
        mut tracks: Vec<Track>,
    ) {
        use CollectionAction as A;
        if let Collection::Playlist(server, id) = &item {
            self.append_waiting(*server, id, &mut tracks);
        }
        if tracks.is_empty() {
            self.notice = Some(t("playlist_detail.no_tracks").into());
            return;
        }
        let key = item.key();
        if let Collection::Playlist(server, id) = &item {
            let order = playlist_sort::order(&tracks, self.playlist_sort(*server, id));
            tracks = order.into_iter().map(|i| tracks[i].clone()).collect();
        }
        match action {
            A::Play | A::Shuffle => {
                let origin = match &item {
                    Collection::Album(server, id) => self
                        .known_album(*server, id)
                        .map(|a| Origin::Album(a.display_name().to_string())),
                    Collection::Playlist(..) => {
                        let playlist = self.known_playlist(&key).cloned();
                        if let Some(playlist) = &playlist {
                            self.remember_playlist(playlist);
                        }
                        playlist.map(|p| Origin::Playlist(p.name))
                    }
                };
                self.play_list(context, tracks, action == A::Shuffle, origin);
            }
            A::PlayNext | A::Enqueue => {
                tracks.retain(|track| !self.blocked(track));
                self.add_to_queue(tracks, action == A::PlayNext);
            }
            A::Download => {
                match item {
                    Collection::Playlist(..) => self.keep_playlist(key),
                    Collection::Album(..) => self.keep_album(key),
                }
                self.enqueue_downloads(context, tracks);
            }
            A::AddToPlaylist => {
                let songs = tracks.into_iter().map(|t| t.id).collect();
                self.dialog = Some(Dialog::AddToPlaylist {
                    server: key.0,
                    songs: Arc::new(songs),
                    chosen: 0,
                });
            }
            _ => {}
        }
    }

    /// The playlists of a server that take songs.
    pub fn open_playlists(&self, server: i64) -> Vec<&Playlist> {
        let mut all: Vec<&Playlist> = self.remote.playlists.iter().collect();
        all.retain(|p| p.server == server && p.readonly != Some(true));
        all
    }
}
