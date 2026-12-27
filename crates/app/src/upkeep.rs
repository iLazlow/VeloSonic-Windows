//! Backup, cleaning up, and the lyrics kept on this PC.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use velosonic_core::audio::Command;
use velosonic_core::backup::{self, Error};
use velosonic_core::db::Db;
use velosonic_core::l10n::{t, tf};
use velosonic_core::providers::{self, KeptLyrics};
use velosonic_core::settings::Settings;
use velosonic_core::{cache, cleanup, paths};
use windows_reactor::ComponentContext;

use crate::app::{Message, SyncKind, VeloSonic, background, read_json};
use crate::state::{Dialog, LoginForm, Page};
use crate::{dates, file_dialog};

#[derive(Clone)]
pub enum UpkeepStep {
    Export,
    Exported(Option<Result<(), Error>>),
    PickBackup,
    /// The chosen file, and whether it can be read.
    BackupPicked(Option<(PathBuf, Result<(), Error>)>),
    CleanUp,
    CleanedUp(Result<usize, String>),
    LyricsListed(Arc<Vec<KeptLyrics>>),
}

fn explain(error: Error) -> String {
    match error {
        Error::Invalid => t("settings.backup.error.invalid_file").to_string(),
        Error::Failed(text) => text,
    }
}

/// Deletes only if the database answers: without it everything would look unused.
fn clean_up() -> Result<usize, String> {
    let read = || {
        let db = Db::open()?;
        db.forget_lost_downloads()?;
        let servers: HashSet<i64> = db.servers()?.iter().map(|s| s.id).collect();
        Ok((servers, db.download_paths()?))
    };
    let (servers, downloads) = read().map_err(|e: Box<dyn std::error::Error>| e.to_string())?;
    Ok(cleanup::run(&servers, &downloads))
}

impl VeloSonic {
    /// Whether the library may be replaced now.
    pub fn can_import(&self) -> bool {
        !self.upkeep
            && !self.syncing
            && self.transfers.left() == 0
            && self.analysis.running.is_none()
            && !self.checking_kept
    }

    pub fn upkeep_step(&mut self, context: &ComponentContext<Self>, step: UpkeepStep) {
        match step {
            UpkeepStep::Export => {
                self.upkeep = true;
                let window = self.window;
                let name = format!("VeloSonic-Backup-{}.db", dates::today());
                background(context, move || {
                    let done = file_dialog::save_backup(window, name).map(|target| {
                        let db = Db::open().map_err(|e| Error::Failed(e.to_string()))?;
                        backup::export(&db, &paths::data_dir(), &target)
                    });
                    Message::Upkeep(UpkeepStep::Exported(done))
                });
            }
            UpkeepStep::Exported(done) => {
                self.upkeep = false;
                match done {
                    Some(Ok(())) => {
                        self.dialog = Some(Dialog::Info(
                            t("settings.backup.export_done_title").into(),
                            t("settings.backup.export_success").into(),
                        ));
                    }
                    Some(Err(e)) => self.notice = Some(explain(e)),
                    None => {}
                }
            }
            UpkeepStep::PickBackup => {
                self.upkeep = true;
                let window = self.window;
                background(context, move || {
                    let picked = file_dialog::pick_backup(window).map(|path| {
                        let usable = backup::check(&path);
                        (path, usable)
                    });
                    Message::Upkeep(UpkeepStep::BackupPicked(picked))
                });
            }
            UpkeepStep::BackupPicked(picked) => {
                self.upkeep = false;
                match picked {
                    // On first start there is nothing to lose.
                    Some((path, Ok(()))) if self.servers.is_empty() => {
                        self.import_backup(context, path);
                    }
                    Some((path, Ok(()))) => self.dialog = Some(Dialog::ImportBackup(path)),
                    Some((_, Err(e))) => self.backup_failed(e),
                    None => {}
                }
            }
            UpkeepStep::CleanUp => {
                self.upkeep = true;
                background(context, || {
                    Message::Upkeep(UpkeepStep::CleanedUp(clean_up()))
                });
            }
            UpkeepStep::CleanedUp(result) => {
                self.upkeep = false;
                match result {
                    Ok(count) => {
                        self.reload_library();
                        self.cached = cache::keys();
                        self.measure_storage(context);
                        let text = if count == 0 {
                            t("settings.storage.cleanup_orphans_none").to_string()
                        } else {
                            tf(
                                "settings.storage.cleanup_orphans_result",
                                &[&count.to_string()],
                            )
                        };
                        let name = t("settings.storage.cleanup_orphans").to_string();
                        self.dialog = Some(Dialog::Info(name, text));
                    }
                    Err(e) => self.notice = Some(e),
                }
            }
            UpkeepStep::LyricsListed(all) => {
                self.kept_lyrics = Some(all);
                self.revision += 1;
            }
        }
    }

    /// The login page has a place of its own for errors.
    fn backup_failed(&mut self, error: Error) {
        if *self.page() == Page::Login {
            self.login.error = Some(explain(error));
        } else {
            self.notice = Some(explain(error));
        }
    }

    /// Runs on the UI thread, so that nothing is saved into the files being replaced.
    pub fn import_backup(&mut self, context: &ComponentContext<Self>, source: PathBuf) {
        // A sync or download may have begun while the question was open.
        if !self.can_import() {
            self.notice = Some(t("sync.live_activity.title").into());
            return;
        }
        // Its servers may get other numbers.
        self.halt_lyrics_sync();
        let (data, downloads) = (paths::data_dir(), paths::downloads_dir());
        if let Err(e) = backup::import(&mut self.db, &data, &downloads, &source) {
            self.backup_failed(e);
            return;
        }
        self.forget_playback();
        self.kept_playlists = crate::kept::load();
        self.kept_liked = crate::kept::load_liked();
        self.pinned = crate::collections::pins();
        self.kept_changes += 1;
        // Their songs are looked for once the server has listed its playlists.
        self.kept_checked = false;
        self.kept_lyrics = None;
        // Being offline is a state of this PC, not a preference.
        self.settings = Settings {
            offline: self.settings.offline,
            ..Settings::load()
        };
        self.engine.send(Command::Volume(self.settings.volume));
        self.save_settings();
        self.queue_origin = read_json("queue_origin.json").unwrap_or_default();
        self.queue_history = read_json("queue_history.json").unwrap_or_default();
        self.recent_playlists = read_json("recent.json").unwrap_or_default();
        self.playlist_sorts = read_json("playlist_sort.json").unwrap_or_default();
        self.restore_queue();
        self.reload_servers();
        self.waiting_scrobbles
            .retain(|s| self.servers.iter().any(|known| known.id == s.server));
        self.save_scrobbles();
        self.waiting_adds
            .retain(|a| self.servers.iter().any(|known| known.id == a.server));
        self.save_playlist_adds();
        self.reload_library();
        // The servers may have other numbers now.
        self.kept_albums.clear();
        self.keep_complete_albums();
        self.save_kept_albums();
        self.reload_analysis();
        self.lyrics_sync.running = None;
        self.more = crate::more::More::default();
        self.forget_answers();
        self.reload_lyrics_sync();
        self.show_cached_remote();
        self.cached = cache::keys();
        self.login = LoginForm::default();
        self.pages = if self.servers.is_empty() {
            vec![Page::Login]
        } else if self.servers.iter().any(|s| self.client(s.id).is_none()) {
            // Passwords are not part of a backup; they are entered there.
            vec![Page::Home, Page::Settings, Page::SettingsServers]
        } else {
            vec![Page::Home]
        };
        self.load_remote(context);
        // The backup may be old, and so may be what it knows about single songs.
        for server in &self.servers {
            let _ = self.db.forget_sync(server.id);
        }
        self.start_sync(context, SyncKind::Asked);
    }

    pub fn list_kept_lyrics(&self, context: &ComponentContext<Self>) {
        let tracks = self.library.tracks.clone();
        background(context, move || {
            let all = providers::kept_lyrics(&tracks);
            Message::Upkeep(UpkeepStep::LyricsListed(Arc::new(all)))
        });
    }

    pub fn delete_kept_lyrics(&mut self, file: &str) {
        providers::delete_kept(file);
        if let Some(all) = &self.kept_lyrics {
            let rest = all.iter().filter(|l| l.file != file).cloned().collect();
            self.kept_lyrics = Some(Arc::new(rest));
        }
        self.pages.retain(|p| *p != Page::KeptLyrics(file.into()));
        self.revision += 1;
    }
}
