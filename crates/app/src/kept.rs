//! Keeps whole playlists and albums downloaded, and gathers what is known about a song.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use velosonic_core::db::Db;
use velosonic_core::kept::{self, Checked};
use velosonic_core::l10n::{t, tf};
use velosonic_core::models::{Playlist, Starred, Track};
use velosonic_core::{cache, log, paths};
use windows_reactor::ComponentContext;

use crate::app::{Message, SyncKind, VeloSonic, background, playlist_file, read_json, write_json};
use crate::state::{Dialog, ItemKey, Page, starred_keys};

const FILE: &str = "kept_playlists.json";
const ALBUMS: &str = "kept_albums.json";
const LIKED: &str = "kept_liked.json";
/// How often the servers are asked for new songs while the app stays open.
const EVERY: Duration = Duration::from_secs(60 * 60);

/// A server whose liked songs are downloaded. A backup finds the server by the field's name.
#[derive(Serialize, Deserialize)]
struct KeptLiked {
    server: i64,
}

/// The part of a kept playlist that tells its songs apart.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Songs {
    entry: Vec<Song>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Song {
    id: String,
}

/// A song's file on this PC.
#[derive(Clone)]
pub struct SongFile {
    pub downloaded: bool,
    /// Its extension.
    pub format: String,
    pub size: u64,
}

/// What the dialog about a song shows beside the song itself.
#[derive(Clone)]
pub struct SongDetails {
    pub key: ItemKey,
    pub file: Option<SongFile>,
    /// The song as the server describes it.
    pub server: Value,
}

pub fn load() -> HashSet<ItemKey> {
    read_json(FILE).unwrap_or_default()
}

pub fn load_albums() -> HashSet<ItemKey> {
    read_json(ALBUMS).unwrap_or_default()
}

pub fn load_liked() -> HashSet<i64> {
    let kept: Vec<KeptLiked> = read_json(LIKED).unwrap_or_default();
    kept.into_iter().map(|k| k.server).collect()
}

impl VeloSonic {
    pub fn save_kept_liked(&self) {
        let servers = self.kept_liked.iter();
        let kept: Vec<_> = servers.map(|&server| KeptLiked { server }).collect();
        write_json(LIKED, &kept);
    }

    /// Finds liked songs downloaded before the app took note of it. Only once: later, a single
    /// liked song that happens to be here must not fetch all that follow. Call before the
    /// server's news are taken over.
    pub fn find_downloaded_liked(&mut self) {
        if !paths::data_dir().join(LIKED).exists() {
            let liked = &self.remote.starred.tracks;
            self.kept_liked = kept::complete_liked(liked, &self.downloads);
            self.save_kept_liked();
        }
    }

    /// Fetches liked songs that are not here yet, where the liked songs are downloaded. This
    /// runs often, so those that failed are left to the user or the next start.
    pub fn complete_liked(&mut self, context: &ComponentContext<Self>) {
        let liked = &self.remote.starred.tracks;
        let mut missing = kept::missing_liked(liked, &self.kept_liked, &self.downloads);
        let failed = &self.transfers.failed;
        missing.retain(|t| {
            !failed
                .iter()
                .any(|(f, _)| (f.server, &f.id) == (t.server, &t.id))
        });
        if !missing.is_empty() {
            let count = missing.len();
            log::write(|| format!("[Liked] {count} liked songs missing"));
            self.enqueue_downloads(context, missing);
        }
    }

    /// Asks for songs that were liked on another device.
    fn look_at_liked(&self, context: &ComponentContext<Self>) {
        let mut clients = self.visible_clients();
        clients.retain(|c| self.kept_liked.contains(&c.server));
        if clients.is_empty() {
            return;
        }
        let before = self.starred.clone();
        background(context, move || {
            let answers = clients.iter();
            let found = answers.filter_map(|c| Some((c.server, c.starred().ok()?)));
            Message::LikedLookedAt(before, found.collect())
        });
    }

    pub fn liked_looked_at(
        &mut self,
        context: &ComponentContext<Self>,
        before: HashSet<ItemKey>,
        found: Vec<(i64, Starred)>,
    ) {
        // What the user liked meanwhile is newer than the answer.
        if self.starred != before {
            return;
        }
        let lists = &mut self.remote.starred;
        for (server, starred) in found {
            lists.artists.retain(|a| a.server != server);
            lists.albums.retain(|a| a.server != server);
            lists.tracks.retain(|t| t.server != server);
            lists.artists.extend(starred.artists);
            lists.albums.extend(starred.albums);
            lists.tracks.extend(starred.tracks);
        }
        self.starred = starred_keys(lists);
        write_json("remote.json", &self.remote);
        self.revision += 1;
        self.complete_liked(context);
    }

    /// Albums that are here as a whole get the songs the server adds to them later.
    pub fn keep_complete_albums(&mut self) {
        let before = self.kept_albums.len();
        self.kept_albums
            .extend(kept::complete_albums(&self.library.tracks, &self.downloads));
        if self.kept_albums.len() != before {
            self.save_kept_albums();
        }
    }

    pub fn keep_album(&mut self, album: ItemKey) {
        if self.kept_albums.insert(album) {
            self.save_kept_albums();
        }
    }

    pub fn save_kept_albums(&self) {
        write_json(ALBUMS, &self.kept_albums);
    }

    /// Call after the library was read anew.
    pub fn complete_albums(&mut self, context: &ComponentContext<Self>) {
        let library = &self.library.tracks;
        let missing = kept::missing_songs(library, &self.kept_albums, &self.downloads);
        if !missing.is_empty() {
            let count = missing.len();
            log::write(|| format!("[Albums] {count} songs missing from downloaded albums"));
            self.enqueue_downloads(context, missing);
        }
    }

    /// The playlists whose songs are all here. Only those opened or downloaded before are
    /// known well enough.
    pub fn downloaded_playlists(&self) -> HashSet<ItemKey> {
        let mut here = HashSet::new();
        if self.downloads.is_empty() {
            return here;
        }
        let mut read = self.playlist_songs.borrow_mut();
        for p in self.remote.playlists.iter().filter(|p| p.song_count > 0) {
            let key = (p.server, p.id.clone());
            let name = playlist_file(p.server, &p.id);
            let file = std::fs::metadata(paths::data_dir().join(&name));
            let Ok(changed) = file.and_then(|f| f.modified()) else {
                continue;
            };
            if read.get(&key).is_none_or(|(at, _)| *at != changed) {
                let songs = read_json::<Songs>(&name).unwrap_or_default().entry;
                let songs = songs.into_iter().map(|s| s.id).collect();
                read.insert(key.clone(), (changed, songs));
            }
            let songs = &read[&key].1;
            let has = |id: &String| self.downloads.contains(&(p.server, id.clone()));
            if songs.len() == p.song_count as usize && songs.iter().all(has) {
                here.insert(key);
            }
        }
        here
    }

    /// Whether the server lists a downloaded playlist differently than at the last check.
    pub fn kept_playlists_changed(&self) -> bool {
        let mut listed = self.remote.playlists.iter();
        listed.any(|p| {
            let key = (p.server, p.id.clone());
            self.kept_playlists.contains(&key)
                && self.kept_seen.get(&key) != Some(&(p.song_count, p.changed.clone()))
        })
    }

    /// Fetches what is new in a downloaded playlist right when it is seen.
    pub fn complete_playlist(&mut self, context: &ComponentContext<Self>, playlist: &Playlist) {
        let key = (playlist.server, playlist.id.clone());
        if self.kept_playlists.contains(&key) {
            self.enqueue_downloads(context, playlist.entry.iter().cloned());
        }
    }

    /// Looks for new songs now and then, as the app may stay open for days.
    pub fn look_for_new_songs(&mut self, context: &ComponentContext<Self>) {
        if self.settings.offline || self.looked.elapsed() < EVERY {
            return;
        }
        self.looked = Instant::now();
        if !self.kept_playlists.is_empty() {
            self.check_kept(context, false);
        }
        self.look_at_liked(context);
        // Brings the new songs of downloaded albums, too.
        self.start_sync(context, SyncKind::Quiet);
    }

    pub fn save_kept(&self) {
        write_json(FILE, &self.kept_playlists);
    }

    /// The open playlist or album, or the liked songs, are downloaded as a whole from now on.
    pub fn keep_open_page(&mut self) {
        match self.page().clone() {
            Page::Playlist(server, id) => self.keep_playlist((server, id)),
            Page::Album(server, id) => self.keep_album((server, id)),
            Page::Liked => {
                // Those of the other servers are not in the list.
                let shown = self.servers.iter().filter(|s| s.visible).map(|s| s.id);
                let shown = shown.filter(|id| !self.liked_hidden.contains(id));
                self.kept_liked.extend(shown);
                self.save_kept_liked();
            }
            _ => {}
        }
    }

    pub fn keep_playlist(&mut self, playlist: ItemKey) {
        if self.kept_playlists.insert(playlist) {
            self.save_kept();
        }
    }

    /// Whoever removes a song from this PC does not want it to come back with its playlist
    /// or album, or as a liked song.
    pub fn release_with(&mut self, songs: &HashSet<ItemKey>) {
        self.kept_changes += 1;
        // All of them count: one may be complete without having been noted yet.
        let albums = kept::albums_with(&self.library.tracks, songs);
        self.kept_albums.retain(|key| !albums.contains(key));
        self.save_kept_albums();
        for track in &self.remote.starred.tracks {
            if songs.contains(&(track.server, track.id.clone())) {
                self.kept_liked.remove(&track.server);
            }
        }
        self.save_kept_liked();
        let before = self.kept_playlists.len();
        self.kept_playlists.retain(|key| {
            !songs.iter().any(|song| song.0 == key.0)
                || read_json::<Playlist>(&playlist_file(key.0, &key.1)).is_none_or(|p| {
                    let mut entries = p.entry.into_iter();
                    entries.all(|t| !songs.contains(&(key.0, t.id)))
                })
        });
        if self.kept_playlists.len() != before {
            self.save_kept();
        }
    }

    /// Deletes songs from this PC, except those a downloaded playlist or the downloaded liked
    /// songs still need.
    pub fn remove_downloads(&mut self, tracks: &[Track]) {
        let mut needed: HashSet<ItemKey> = HashSet::new();
        for (server, id) in &self.kept_playlists {
            let playlist = read_json::<Playlist>(&playlist_file(*server, id));
            let entries = playlist.into_iter().flat_map(|p| p.entry);
            needed.extend(entries.map(|t| (*server, t.id)));
        }
        let liked = self.remote.starred.tracks.iter();
        let liked = liked.filter(|t| self.kept_liked.contains(&t.server));
        needed.extend(liked.map(|t| (t.server, t.id.clone())));
        let mut removed = HashSet::new();
        for track in tracks {
            let key = (track.server, track.id.clone());
            if needed.contains(&key) || !self.downloads.remove(&key) {
                continue;
            }
            if let Ok(Some(path)) = self.db.download_path(track) {
                let _ = std::fs::remove_file(path);
            }
            let _ = self.db.remove_download(track);
            removed.insert(key);
        }
        if !removed.is_empty() {
            self.release_with(&removed);
            self.revision += 1;
        }
    }

    /// Looks for songs missing from downloaded playlists. Only a check the user asked for
    /// tells how it went.
    pub fn check_kept(&mut self, context: &ComponentContext<Self>, asked: bool) {
        if self.checking_kept || (asked && !self.online()) || self.settings.offline {
            return;
        }
        self.checking_kept = true;
        self.kept_checked = true;
        let listed = self.remote.playlists.iter();
        self.kept_seen = listed
            .map(|p| {
                let key = (p.server, p.id.clone());
                (key, (p.song_count, p.changed.clone()))
            })
            .collect();
        let changes = self.kept_changes;
        let kept = self.kept_playlists.clone();
        let known = self.remote.playlists.clone();
        let clients = self.clients.clone();
        background(context, move || {
            let read = Db::open().and_then(|db| {
                let before = db.download_keys()?;
                db.forget_lost_downloads()?;
                Ok((before, db.download_keys()?))
            });
            let result = read.map_err(|e| e.to_string()).map(|(before, have)| {
                let lost = before.difference(&have).cloned().collect();
                let cached = |key: &ItemKey| read_json(&playlist_file(key.0, &key.1));
                let client = |server| clients.get(&server).cloned();
                (kept::check(&kept, &known, &have, cached, client), lost)
            });
            Message::KeptChecked(changes, asked, Box::new(result))
        });
    }

    pub fn kept_checked(
        &mut self,
        context: &ComponentContext<Self>,
        changes: u64,
        asked: bool,
        result: Result<(Checked, HashSet<ItemKey>), String>,
    ) {
        self.checking_kept = false;
        let (found, lost) = match result {
            Ok(found) => found,
            Err(e) => {
                self.kept_seen.clear();
                if asked {
                    self.notice = Some(e);
                }
                return;
            }
        };
        // Files may have been deleted behind the app's back.
        self.downloads.retain(|key| !lost.contains(key));
        if changes != self.kept_changes {
            // The user removed something meanwhile, which must not come back.
            self.kept_seen.clear();
            if asked {
                self.check_kept(context, true);
            }
            return;
        }
        if found.error.is_some() {
            // The next list of playlists brings another try.
            self.kept_seen.clear();
        }
        log::write(|| {
            format!(
                "[Playlists] checked {}, complete by chance {}, gone {}, songs missing {}, \
                 error: {}",
                found.playlists.len(),
                found.completed.len(),
                found.gone.len(),
                found.missing.len(),
                found.error.as_deref().unwrap_or("none")
            )
        });
        self.kept_playlists.extend(found.completed);
        // One may have been deleted meanwhile.
        self.kept_playlists
            .retain(|key| self.servers.iter().any(|s| s.id == key.0));
        for key in &found.gone {
            self.kept_playlists.remove(key);
        }
        self.save_kept();
        let checked = found.playlists.len();
        for playlist in found.playlists {
            write_json(&playlist_file(playlist.server, &playlist.id), &playlist);
        }
        let missing = found.missing.len();
        self.enqueue_downloads(context, found.missing);
        // Their files may be among the lost ones.
        self.complete_liked(context);
        self.revision += 1;
        if !asked {
            return;
        }
        let failed = found.error.is_some();
        self.notice = found.error;
        let text = if missing > 0 {
            tf(
                "settings.storage.verify_playlists_result",
                &[&missing.to_string(), &checked.to_string()],
            )
        } else if failed {
            return;
        } else {
            t("settings.storage.verify_playlists_ok").to_string()
        };
        let name = t("settings.storage.verify_playlists").to_string();
        self.dialog = Some(Dialog::Info(name, text));
    }

    /// Opens the dialog about a song and fills in what the library does not hold.
    pub fn show_song(&mut self, context: &ComponentContext<Self>, track: Track) {
        let key = (track.server, track.id.clone());
        let download = self.db.download_path(&track).ok().flatten();
        let client = self
            .client(track.server)
            .filter(|_| !self.settings.offline)
            .cloned();
        self.song_details = None;
        self.dialog = Some(Dialog::Song(Box::new(track)));
        background(context, move || {
            let file = |path: std::path::PathBuf, downloaded| {
                let size = std::fs::metadata(&path).ok()?.len();
                let format = path.extension()?.to_string_lossy().to_uppercase();
                Some(SongFile {
                    downloaded,
                    format,
                    size,
                })
            };
            let file = download
                .and_then(|path| file(path.into(), true))
                .or_else(|| file(cache::any(key.0, &key.1)?, false));
            let server = client
                .and_then(|c| c.song(&key.1).ok())
                .unwrap_or(Value::Null);
            Message::SongDetails(Box::new(SongDetails { key, file, server }))
        });
    }
}
