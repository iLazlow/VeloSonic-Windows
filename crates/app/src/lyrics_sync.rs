//! Fetches the lyrics of the whole library in the background and keeps count of them.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use velosonic_core::api::ApiError;
use velosonic_core::db::Db;
use velosonic_core::l10n::t;
use velosonic_core::log;
use velosonic_core::lyrics_sync::{self, End, Job};

use crate::app::VeloSonic;
use crate::state::{External, ItemKey};

#[derive(Clone)]
pub enum LyricsStep {
    Start,
    Stop,
    /// Whether every sync of the library starts it.
    Auto(bool),
}

/// Ends a run, also from the middle of it.
#[derive(Default)]
struct Stop {
    asked: AtomicBool,
    /// Held while lyrics are written.
    writing: Mutex<()>,
}

/// The run in progress.
pub struct Running {
    stop: Arc<Stop>,
    generation: u64,
    /// Started by hand, so a failure is worth a notice.
    asked: bool,
    pub done: usize,
    pub total: usize,
    /// The latest song.
    pub title: String,
}

#[derive(Default)]
pub struct LyricsSync {
    checked: HashSet<ItemKey>,
    pub running: Option<Running>,
    generation: u64,
    /// How many songs of the library are checked, and how many could be.
    pub known: usize,
    pub waiting: usize,
}

impl VeloSonic {
    pub fn reload_lyrics_sync(&mut self) {
        self.lyrics_sync.checked = self.db.lyrics_checked().unwrap_or_default();
        self.count_lyrics();
    }

    pub fn count_lyrics(&mut self) {
        let (mut known, mut waiting) = (0, 0);
        for track in self.library.tracks.iter() {
            if self
                .lyrics_sync
                .checked
                .contains(&(track.server, track.id.clone()))
            {
                known += 1;
            } else if self.clients.contains_key(&track.server) {
                waiting += 1;
            }
        }
        self.lyrics_sync.known = known;
        self.lyrics_sync.waiting = waiting;
    }

    pub fn lyrics_step(&mut self, step: LyricsStep) {
        match step {
            LyricsStep::Start => {
                if self.online() {
                    self.start_lyrics_sync(true);
                }
            }
            LyricsStep::Stop => self.stop_lyrics_sync(),
            LyricsStep::Auto(on) => {
                if self.settings.lyrics_sync != on {
                    self.settings.lyrics_sync = on;
                    self.save_settings();
                }
            }
        }
    }

    pub fn stop_lyrics_sync(&self) {
        if let Some(running) = &self.lyrics_sync.running {
            running.stop.asked.store(true, Ordering::Relaxed);
        }
    }

    /// Stops it and waits until nothing is written any more.
    pub fn halt_lyrics_sync(&self) {
        self.stop_lyrics_sync();
        if let Some(running) = &self.lyrics_sync.running {
            drop(
                running
                    .stop
                    .writing
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
    }

    /// Asks for the lyrics of all songs once more, also of those checked before.
    pub fn recheck_lyrics(&mut self) {
        // One may have been started while the question was open.
        self.halt_lyrics_sync();
        self.lyrics_sync.running = None;
        if let Err(e) = self.db.recheck_lyrics() {
            self.notice = Some(e.to_string());
        }
        self.reload_lyrics_sync();
        self.start_lyrics_sync(true);
    }

    pub fn start_lyrics_sync(&mut self, asked: bool) {
        if self.lyrics_sync.running.is_some() || self.settings.offline {
            return;
        }
        let jobs: Vec<Job> = self
            .library
            .tracks
            .iter()
            .filter(|track| {
                self.clients.contains_key(&track.server)
                    && !self
                        .lyrics_sync
                        .checked
                        .contains(&(track.server, track.id.clone()))
            })
            .map(|track| Job {
                server: track.server,
                id: track.id.clone(),
                title: track.title.clone(),
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        log::write(|| format!("[Lyrics] sync started for {} songs", jobs.len()));
        self.lyrics_sync.generation += 1;
        let generation = self.lyrics_sync.generation;
        let stop = Arc::new(Stop::default());
        self.lyrics_sync.running = Some(Running {
            stop: stop.clone(),
            generation,
            asked,
            done: 0,
            total: jobs.len(),
            title: String::new(),
        });
        let clients = self.clients.clone();
        let events = self.events_in.clone();
        std::thread::spawn(move || {
            let end = match Db::open() {
                Ok(mut db) => lyrics_sync::run(
                    jobs,
                    || stop.asked.load(Ordering::Relaxed),
                    |job| match clients.get(&job.server) {
                        Some(client) => client.lyrics(&job.id),
                        None => Err(ApiError::Format),
                    },
                    |found| {
                        let _writing = stop.writing.lock().unwrap_or_else(|e| e.into_inner());
                        if stop.asked.load(Ordering::Relaxed) {
                            return;
                        }
                        let rows: Vec<_> = found
                            .iter()
                            .map(|(job, lyrics)| (job.server, job.id.as_str(), lyrics.as_ref()))
                            .collect();
                        // What is not stored is asked for again next time.
                        if db.add_lyrics(&rows).is_ok() {
                            let title = found.last().map_or(String::new(), |f| f.0.title.clone());
                            let keys = found.into_iter().map(|(job, _)| (job.server, job.id));
                            let _ = events.send(External::LyricsChecked(
                                generation,
                                keys.collect(),
                                title,
                            ));
                        }
                    },
                ),
                Err(_) => End::Stopped,
            };
            let _ = events.send(External::LyricsSyncEnded(generation, end));
        });
    }

    pub fn lyrics_checked(&mut self, generation: u64, songs: Vec<ItemKey>, title: String) {
        let sync = &mut self.lyrics_sync;
        let Some(running) = &mut sync.running else {
            return;
        };
        if running.generation != generation {
            return;
        }
        running.done += songs.len();
        running.title = title;
        sync.known += songs.len();
        sync.waiting = sync.waiting.saturating_sub(songs.len());
        sync.checked.extend(songs);
    }

    pub fn lyrics_sync_ended(&mut self, generation: u64, end: End) {
        let running = &mut self.lyrics_sync.running;
        let Some(ended) = running.take_if(|r| r.generation == generation) else {
            return;
        };
        log::write(|| format!("[Lyrics] sync {end:?}, {} songs", ended.done));
        // Songs may have come or gone meanwhile.
        self.count_lyrics();
        if end == End::Unreachable && ended.asked {
            self.notice = Some(t("status.no_network").into());
        }
    }
}
