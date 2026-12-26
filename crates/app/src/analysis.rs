//! Runs the audio analysis over the library and keeps what it found at hand.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use velosonic_core::analysis::{self, End, Features, Job, Report};
use velosonic_core::db::Db;
use velosonic_core::l10n::t;
use velosonic_core::models::Track;
use velosonic_core::{cache, log, paths};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
};

use crate::app::VeloSonic;
use crate::state::{External, ItemKey};

#[derive(Clone)]
pub enum AnalysisStep {
    /// Everything new, or what failed before.
    Start {
        failed: bool,
    },
    Stop,
    Remote(bool),
    Parallel(f64),
}

/// The run in progress.
pub struct Running {
    stop: Arc<AtomicBool>,
    generation: u64,
    started: Instant,
    pub done: usize,
    pub total: usize,
    /// The latest song.
    pub title: String,
}

impl Running {
    /// Seconds left at the speed so far, once that says something.
    pub fn left(&self) -> Option<u32> {
        let seconds = self.started.elapsed().as_secs_f64();
        let rest = self.total.saturating_sub(self.done) as f64;
        (seconds > 5.0 && self.done > 0).then(|| (seconds / self.done as f64 * rest) as u32)
    }
}

#[derive(Default)]
pub struct Analysis {
    pub known: Arc<HashMap<ItemKey, Features>>,
    pub skipped: HashSet<ItemKey>,
    pub running: Option<Running>,
    generation: u64,
    /// Counted for the settings page: songs of the library that are analyzed and waiting.
    pub analyzed: usize,
    pub waiting: usize,
}

impl VeloSonic {
    /// Tempo and key of a song, if they could be found.
    pub fn features(&self, track: &Track) -> Option<&Features> {
        self.analysis.known.get(&(track.server, track.id.clone()))
    }

    pub fn reload_analysis(&mut self) {
        self.analysis.known = Arc::new(self.db.analysis().unwrap_or_default());
        self.analysis.skipped = self.db.analysis_skips().unwrap_or_default();
        self.count_analysis();
    }

    /// Whether the song is on this PC or may be fetched.
    fn reachable(&self, track: &Track) -> bool {
        // A server without a password cannot be asked.
        (self.settings.analyze_remote
            && !self.settings.offline
            && self.clients.contains_key(&track.server))
            || self.downloads.contains(&(track.server, track.id.clone()))
            || self
                .cached
                .contains(&paths::file_key(track.server, &track.id))
    }

    pub fn count_analysis(&mut self) {
        let (mut analyzed, mut waiting) = (0, 0);
        for track in self.library.tracks.iter() {
            let key = (track.server, track.id.clone());
            if self.analysis.known.contains_key(&key) {
                analyzed += 1;
            } else if !self.analysis.skipped.contains(&key) && self.reachable(track) {
                waiting += 1;
            }
        }
        self.analysis.analyzed = analyzed;
        self.analysis.waiting = waiting;
    }

    pub fn stop_analysis(&self) {
        if let Some(running) = &self.analysis.running {
            running.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn analysis_step(&mut self, step: AnalysisStep) {
        match step {
            AnalysisStep::Start { failed } => self.start_analysis(failed),
            AnalysisStep::Stop => self.stop_analysis(),
            AnalysisStep::Remote(on) => {
                if self.settings.analyze_remote != on {
                    self.settings.analyze_remote = on;
                    self.save_settings();
                    self.count_analysis();
                }
            }
            AnalysisStep::Parallel(count) => {
                let count = count.round().clamp(1.0, 16.0) as u32;
                if self.settings.analyze_parallel != count {
                    self.settings.analyze_parallel = count;
                    self.save_settings();
                }
            }
        }
    }

    fn start_analysis(&mut self, failed: bool) {
        if self.analysis.running.is_some() || self.upkeep {
            return;
        }
        let remote = self.settings.analyze_remote && !self.settings.offline;
        let songs: Vec<Track> = self
            .library
            .tracks
            .iter()
            .filter(|track| {
                let key = (track.server, track.id.clone());
                !self.analysis.known.contains_key(&key)
                    && self.analysis.skipped.contains(&key) == failed
                    && self.reachable(track)
            })
            .cloned()
            .collect();
        if songs.is_empty() {
            return;
        }
        log::write(|| format!("[Analysis] started for {} songs", songs.len()));
        self.analysis.generation += 1;
        let generation = self.analysis.generation;
        let stop = Arc::new(AtomicBool::new(false));
        self.analysis.running = Some(Running {
            stop: stop.clone(),
            generation,
            started: Instant::now(),
            done: 0,
            total: songs.len(),
            title: String::new(),
        });
        let clients = if remote {
            self.clients.clone()
        } else {
            HashMap::new()
        };
        let threads = self.settings.analyze_parallel as usize;
        let (downloads, cached) = (self.downloads.clone(), self.cached.clone());
        let events = self.events_in.clone();
        std::thread::spawn(move || {
            let end = match Db::open() {
                Ok(mut db) => {
                    let jobs = songs
                        .into_iter()
                        .map(|track| Job {
                            local: downloads
                                .contains(&(track.server, track.id.clone()))
                                .then(|| db.download_path(&track).ok().flatten())
                                .flatten()
                                .map(PathBuf::from),
                            client: clients.get(&track.server).cloned(),
                            track,
                        })
                        .collect();
                    analysis::run(
                        jobs,
                        threads,
                        &stop,
                        // Playing music and the window come first.
                        || unsafe {
                            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                        },
                        |job| {
                            let key = paths::file_key(job.track.server, &job.track.id);
                            analysis::analyze(job, || {
                                cached
                                    .contains(&key)
                                    .then(|| cache::any(job.track.server, &job.track.id))
                                    .flatten()
                            })
                        },
                        |report| {
                            // What is not stored is analyzed again next time.
                            if db.add_analysis(&report).is_ok() {
                                let _ = events.send(External::Analyzed(generation, report));
                            }
                        },
                    )
                }
                Err(_) => End::Stopped,
            };
            let _ = events.send(External::AnalysisEnded(generation, end));
        });
    }

    pub fn analyzed(&mut self, generation: u64, report: Report) {
        let analysis = &mut self.analysis;
        let Some(running) = &mut analysis.running else {
            return;
        };
        if running.generation != generation {
            return;
        }
        let count = report.done.len() + report.unusable.len();
        running.done += count;
        running.title = report.title;
        analysis.analyzed += report.done.len();
        analysis.waiting = analysis.waiting.saturating_sub(count);
        let known = Arc::make_mut(&mut analysis.known);
        for (key, features) in report.done {
            analysis.skipped.remove(&key);
            known.insert(key, features);
        }
        analysis
            .skipped
            .extend(report.unusable.into_iter().map(|(key, _)| key));
    }

    pub fn analysis_ended(&mut self, generation: u64, end: End) {
        if self
            .analysis
            .running
            .as_ref()
            .is_some_and(|r| r.generation == generation)
        {
            log::write(|| format!("[Analysis] {end:?}"));
            self.analysis.running = None;
            // Songs may have come or gone meanwhile.
            self.reload_analysis();
            if end == End::Unreachable {
                self.notice = Some(t("status.no_network").into());
            }
        }
    }

    pub fn clear_analysis(&mut self, only_skips: bool) {
        // One may have been started while the question was open.
        if self.analysis.running.is_none() {
            if let Err(e) = self.db.clear_analysis(only_skips) {
                self.notice = Some(e.to_string());
            }
            self.reload_analysis();
        }
    }
}
