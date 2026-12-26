//! Puts songs into playlists, later if the server cannot be reached now.
use std::collections::HashSet;

use velosonic_core::api::Client;
use velosonic_core::l10n::t;
use velosonic_core::log;
use velosonic_core::models::Track;
use velosonic_core::playlist_adds::{self, Flushed, PlaylistAdd};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background, read_json, write_json};
use crate::state::{ItemKey, Page};

const FILE: &str = "playlist_adds.json";

pub fn load() -> Vec<PlaylistAdd> {
    read_json(FILE).unwrap_or_default()
}

impl VeloSonic {
    pub fn save_playlist_adds(&self) {
        write_json(FILE, &self.waiting_adds);
    }

    pub fn add_to_playlist(
        &mut self,
        context: &ComponentContext<Self>,
        server: i64,
        playlist: String,
        songs: Vec<String>,
    ) {
        let adds: Vec<PlaylistAdd> = songs
            .into_iter()
            .map(|song| PlaylistAdd {
                server,
                playlist: playlist.clone(),
                song,
            })
            .collect();
        if self.settings.offline {
            self.wait_with(adds);
            return;
        }
        if let Some(client) = self.client(server).cloned() {
            background(context, move || {
                let songs: Vec<&str> = adds.iter().map(|a| a.song.as_str()).collect();
                match client.add_to_playlist(&playlist, &songs) {
                    Err(e) if playlist_adds::may_wait(&e) => {
                        log::write(|| format!("[Playlists] adding failed: {e}"));
                        Message::PlaylistAddsWait(adds)
                    }
                    Ok(()) => Message::PlaylistGrew((server, playlist)),
                    Err(e) => Message::Done(Err(e.to_string())),
                }
            });
        }
    }

    pub fn playlist_grew(&mut self, context: &ComponentContext<Self>, key: ItemKey) {
        if self.kept_playlists.contains(&key) {
            self.check_kept(context, false);
        }
        if *self.page() == Page::Playlists {
            self.load_remote(context);
        }
    }

    /// Keeps the songs until the server answers again; the playlist shows them already.
    fn wait_with(&mut self, adds: Vec<PlaylistAdd>) {
        for add in adds {
            if !self.waiting_adds.contains(&add) {
                self.waiting_adds.push(add);
            }
        }
        self.save_playlist_adds();
        if let Some(mut playlist) = self.playlist.take() {
            self.append_waiting(playlist.server, &playlist.id, &mut playlist.entry);
            self.playlist = Some(playlist);
        }
        self.notice = Some(t("windows.playlist_waiting").into());
        self.revision += 1;
    }

    pub fn playlist_adds_wait(&mut self, context: &ComponentContext<Self>, adds: Vec<PlaylistAdd>) {
        self.wait_with(adds);
        self.ask_again(context);
    }

    /// Completes a playlist from the server with the songs it does not know about yet.
    pub fn append_waiting(&self, server: i64, playlist: &str, entry: &mut Vec<Track>) {
        let waiting = self.waiting_adds.iter();
        let ids: Vec<&str> = waiting
            .filter(|a| a.server == server && a.playlist == playlist)
            .map(|a| a.song.as_str())
            .collect();
        if ids.is_empty() {
            return;
        }
        let present: HashSet<String> = entry.iter().map(|t| t.id.clone()).collect();
        for id in ids.into_iter().filter(|id| !present.contains(*id)) {
            let mut library = self.library.tracks.iter();
            entry.extend(library.find(|t| t.server == server && t.id == id).cloned());
        }
    }

    /// Takes back a song of the open playlist that the server never got to know. Those are
    /// the last ones.
    pub fn take_back(&mut self, position: usize) -> bool {
        let Some(playlist) = &mut self.playlist else {
            return false;
        };
        let (server, id) = (playlist.server, playlist.id.clone());
        let waits = |adds: &[PlaylistAdd], song: &str| {
            adds.iter()
                .any(|a| a.server == server && a.playlist == id && a.song == song)
        };
        let tail = playlist.entry.iter().skip(position);
        if position >= playlist.entry.len()
            || !tail.into_iter().all(|t| waits(&self.waiting_adds, &t.id))
        {
            return false;
        }
        let song = playlist.entry.remove(position).id;
        self.waiting_adds
            .retain(|a| !(a.server == server && a.playlist == id && a.song == song));
        self.save_playlist_adds();
        self.revision += 1;
        true
    }

    /// Adds waiting songs, one run at a time.
    pub fn flush_playlist_adds(&mut self, context: &ComponentContext<Self>) {
        if self.flushing_adds || self.settings.offline || self.waiting_adds.is_empty() {
            return;
        }
        let clients: Vec<Client> = self.clients.values().cloned().collect();
        let waiting = self.waiting_adds.clone();
        self.flushing_adds = true;
        background(context, move || {
            let mut all = Flushed::default();
            for client in &clients {
                let flushed = playlist_adds::flush(client, &waiting);
                all.finished.extend(flushed.finished);
                all.refused = flushed.refused.or(all.refused);
            }
            Message::PlaylistAddsFlushed(all)
        });
    }

    pub fn playlist_adds_flushed(&mut self, context: &ComponentContext<Self>, flushed: Flushed) {
        self.flushing_adds = false;
        if flushed.finished.is_empty() {
            return;
        }
        let refused = flushed.refused.as_deref().unwrap_or("none");
        let count = flushed.finished.len();
        log::write(|| format!("[Playlists] sent {count} waiting songs, refused: {refused}"));
        self.waiting_adds.retain(|a| !flushed.finished.contains(a));
        self.save_playlist_adds();
        if flushed.refused.is_some() {
            self.notice = flushed.refused;
        }
        let mut grown = flushed.finished.iter();
        if grown.any(|a| {
            let key = (a.server, a.playlist.clone());
            self.kept_playlists.contains(&key)
        }) {
            self.check_kept(context, false);
        }
        if let Page::Playlist(server, id) = self.base_page().clone() {
            let mut finished = flushed.finished.iter();
            if finished.any(|a| a.server == server && a.playlist == id) {
                self.load_playlist(context, server, id);
            }
        }
    }
}
