//! Keeps whole playlists downloaded, and gathers what is known about a song.
use std::collections::HashSet;

use serde_json::Value;
use velosonic_core::db::Db;
use velosonic_core::kept::{self, Checked};
use velosonic_core::l10n::{t, tf};
use velosonic_core::models::{Playlist, Track};
use velosonic_core::{cache, log};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background, playlist_file, read_json, write_json};
use crate::state::{Dialog, ItemKey, Page};

const FILE: &str = "kept_playlists.json";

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

impl VeloSonic {
    pub fn save_kept(&self) {
        write_json(FILE, &self.kept_playlists);
    }

    /// The open playlist is downloaded as a whole from now on.
    pub fn keep_open_playlist(&mut self) {
        if let Page::Playlist(server, id) = self.page().clone() {
            self.keep_playlist((server, id));
        }
    }

    pub fn keep_playlist(&mut self, playlist: ItemKey) {
        if self.kept_playlists.insert(playlist) {
            self.save_kept();
        }
    }

    /// Whoever removes a song from this PC does not want it to come back with its playlist.
    pub fn release_playlists_with(&mut self, songs: &HashSet<ItemKey>) {
        self.kept_changes += 1;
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

    /// Looks for songs missing from downloaded playlists. Only a check the user asked for
    /// tells how it went.
    pub fn check_kept(&mut self, context: &ComponentContext<Self>, asked: bool) {
        if self.checking_kept || (asked && !self.online()) || self.settings.offline {
            return;
        }
        self.checking_kept = true;
        self.kept_checked = true;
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
            if asked {
                self.check_kept(context, true);
            }
            return;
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
