//! Opens `velosonic://` links.
use velosonic_core::api::{ApiError, Client};
use velosonic_core::l10n::t;
use velosonic_core::links::{self, Kind, Link};
use velosonic_core::log;
use velosonic_core::models::{Album, Playlist, Track};
use windows_reactor::ComponentContext;

use std::sync::Arc;

use crate::app::{Message, SyncKind, VeloSonic, background, playlist_file, read_json};
use crate::state::{Dialog, Page};

/// What a server answered about something the library does not know.
#[derive(Clone)]
pub enum Linked {
    Song(Track),
    Album(Album, Vec<Track>),
    Playlist(i64, String),
}

fn ask(client: &Client, kind: Kind, id: &str) -> Result<Linked, ApiError> {
    match kind {
        Kind::Song => client.track(id).map(Linked::Song),
        Kind::Album => client.album(id).map(|(a, songs)| Linked::Album(a, songs)),
        _ => {
            let playlist = client.playlist(id)?;
            Ok(Linked::Playlist(playlist.server, playlist.id))
        }
    }
}

impl VeloSonic {
    pub fn open_link(&mut self, context: &ComponentContext<Self>, text: &str) {
        let Some(link) = links::read(text) else {
            return;
        };
        log::write(|| {
            format!(
                "[Link] {}",
                if link == Link::Liked { "liked" } else { "item" }
            )
        });
        // Nothing to look for before the first login.
        if self.servers.is_empty() {
            return;
        }
        let (host, kind, id) = match link {
            Link::Liked => return self.open(context, Page::Liked),
            Link::Item { host, kind, id } => (host, kind, id),
        };
        let Some(server) = self.linked_server(&host, kind, &id) else {
            return;
        };
        if self.has(server, kind, &id) {
            match kind {
                Kind::Song => {
                    let mut songs = self.library.tracks.iter();
                    let song = songs.find(|t| t.server == server && t.id == id).cloned();
                    self.play_list(context, song.into_iter().collect(), false, None);
                }
                Kind::Album => self.open(context, Page::Album(server, id)),
                Kind::Artist => self.open(context, Page::Artist(server, id)),
                Kind::Playlist => self.open(context, Page::Playlist(server, id)),
            }
            return;
        }
        // It may be newer than the last sync.
        let client = self.client(server).filter(|_| !self.settings.offline);
        match client.filter(|_| kind != Kind::Artist).cloned() {
            Some(client) => background(context, move || {
                Message::Linked(kind, Box::new(ask(&client, kind, &id).map_err(Arc::new)))
            }),
            None => self.link_leads_nowhere(kind),
        }
    }

    /// Opens an album that the library may not know yet.
    pub fn open_album(&mut self, context: &ComponentContext<Self>, server: i64, id: String) {
        let client = self.client(server).filter(|_| !self.settings.offline);
        match client.cloned() {
            Some(client) if !self.has(server, Kind::Album, &id) => background(context, move || {
                let answer = ask(&client, Kind::Album, &id).map_err(Arc::new);
                Message::Linked(Kind::Album, Box::new(answer))
            }),
            _ => self.open(context, Page::Album(server, id)),
        }
    }

    /// The server of that name. The same server may be known by another address here, so the
    /// one that has the item is next, and then the first.
    fn linked_server(&self, host: &str, kind: Kind, id: &str) -> Option<i64> {
        let mut servers = self.servers.iter();
        let named = servers.find(|s| links::authority(&s.host) == host);
        let having = || self.servers.iter().find(|s| self.has(s.id, kind, id));
        let first = || self.servers.iter().find(|s| s.visible);
        let found = named.or_else(having).or_else(first);
        found.or(self.servers.first()).map(|s| s.id)
    }

    fn has(&self, server: i64, kind: Kind, id: &str) -> bool {
        let library = &self.library;
        match kind {
            Kind::Song => library
                .tracks
                .iter()
                .any(|t| t.server == server && t.id == id),
            Kind::Album => library
                .albums
                .iter()
                .any(|a| a.server == server && a.id == id),
            // Featured artists are only named by songs.
            Kind::Artist => {
                let listed = |a: &velosonic_core::models::Artist| a.server == server && a.id == id;
                let named = |t: &Track| {
                    t.server == server && t.artist_refs().into_iter().any(|a| a.id == id)
                };
                library.artists.iter().any(listed) || library.tracks.iter().any(named)
            }
            Kind::Playlist => {
                let mut known = self.remote.playlists.iter();
                known.any(|p| p.server == server && p.id == id)
                    || self.settings.offline
                        && read_json::<Playlist>(&playlist_file(server, id)).is_some()
            }
        }
    }

    pub fn linked(
        &mut self,
        context: &ComponentContext<Self>,
        kind: Kind,
        answer: Result<Linked, Arc<ApiError>>,
    ) {
        match answer {
            Ok(Linked::Song(track)) => self.play_list(context, vec![track], false, None),
            Ok(Linked::Album(album, songs)) => {
                let page = Page::Album(album.server, album.id.clone());
                // Shown right away; the sync then brings it into the database.
                if !self.has(album.server, Kind::Album, &album.id) {
                    Arc::make_mut(&mut self.library.albums).push(album);
                    Arc::make_mut(&mut self.library.tracks).extend(songs);
                }
                self.open(context, page);
                self.start_sync(context, SyncKind::Quiet);
            }
            Ok(Linked::Playlist(server, id)) => self.open(context, Page::Playlist(server, id)),
            Err(e) => match *e {
                ApiError::Network(_) => self.notice = Some(e.to_string()),
                _ => self.link_leads_nowhere(kind),
            },
        }
    }

    fn link_leads_nowhere(&mut self, kind: Kind) {
        let text = t(if kind == Kind::Playlist {
            "playlists.not_found"
        } else {
            "common.alert.item_not_found"
        });
        // An open dialog may hold something the user is writing.
        if self.dialog.is_none() {
            let title = t("common.status.not_found").to_string();
            self.dialog = Some(Dialog::Info(title, text.to_string()));
        } else {
            self.notice = Some(text.to_string());
        }
    }
}
