//! The queue of songs being downloaded to this PC.
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use velosonic_core::audio::playable;
use velosonic_core::l10n::t;
use velosonic_core::models::Track;
use velosonic_core::net::{self, Fetched};
use velosonic_core::{log, paths};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background};
use crate::state::{External, ItemKey};

/// How often a running download tells how far it is.
const REPORT: Duration = Duration::from_millis(250);

pub struct ActiveDownload {
    pub track: Track,
    pub done: u64,
    /// Unknown while the server converts the song.
    pub total: Option<u64>,
    number: u64,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Transfers {
    pub waiting: VecDeque<Track>,
    pub active: Option<ActiveDownload>,
    /// With the reason.
    pub failed: Vec<(Track, String)>,
    /// The failed song the user was last told about, and in which words.
    told: Option<(ItemKey, String)>,
    /// Since the app started or the list was cleared.
    pub completed: Vec<Track>,
    /// Counts downloads; the answer of a cancelled one is outdated.
    number: u64,
    /// Songs finished one way or another since the queue was last empty, and when that was.
    batch: usize,
    since: Option<Instant>,
}

#[derive(Clone)]
pub enum TransferStep {
    /// Number of the download, song and outcome.
    Ended(u64, Box<Track>, Result<PathBuf, String>),
    Cancel,
    Retry(ItemKey),
    RetryAll,
    Clear,
}

pub fn key(track: &Track) -> ItemKey {
    (track.server, track.id.clone())
}

impl Transfers {
    /// Songs not finished yet.
    pub fn left(&self) -> usize {
        self.waiting.len() + usize::from(self.active.is_some())
    }

    /// Finished songs and all songs of the running batch.
    pub fn batch(&self) -> (usize, usize) {
        (self.batch, self.batch + self.left())
    }

    /// How much of the running song is there, from 0 to 1.
    pub fn part(&self) -> f64 {
        self.active
            .as_ref()
            .and_then(|a| Some(a.done as f64 / a.total? as f64))
            .map_or(0.0, |part| part.min(1.0))
    }

    /// Seconds until the batch is through, judged by the songs so far.
    pub fn eta(&self) -> Option<u64> {
        let finished = self.batch as f64 + self.part();
        let elapsed = self.since?.elapsed().as_secs_f64();
        let left = self.left() as f64 - self.part();
        (self.batch > 0 && left > 0.0).then(|| (elapsed / finished * left).ceil() as u64)
    }

    pub fn contains(&self, key: &ItemKey) -> bool {
        self.active
            .iter()
            .map(|a| &a.track)
            .chain(&self.waiting)
            .any(|t| t.server == key.0 && t.id == key.1)
    }

    /// The message about a failed song, once that song is no longer among the failed ones.
    fn settled(&mut self) -> Option<String> {
        let failed = &self.failed;
        let told = self
            .told
            .take_if(|told| !failed.iter().any(|f| key(&f.0) == told.0))?;
        Some(told.1)
    }

    pub fn progress(&mut self, number: u64, done: u64, total: Option<u64>) {
        if let Some(active) = self.active.as_mut().filter(|a| a.number == number) {
            (active.done, active.total) = (done, total);
        }
    }
}

/// "1h 5m", "3m 20s" or "12s", as on iOS.
pub fn eta_text(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

impl VeloSonic {
    pub fn enqueue_downloads(
        &mut self,
        context: &ComponentContext<Self>,
        tracks: impl IntoIterator<Item = Track>,
    ) {
        let transfers = &mut self.transfers;
        let mut known: HashSet<ItemKey> = transfers.waiting.iter().map(key).collect();
        known.extend(transfers.active.iter().map(|a| key(&a.track)));
        for track in tracks {
            let key = key(&track);
            if self.downloads.contains(&key) || !known.insert(key.clone()) {
                continue;
            }
            // It gets another chance.
            transfers.failed.retain(|f| self::key(&f.0) != key);
            transfers.waiting.push_back(track);
        }
        self.revision += 1;
        self.next_download(context);
    }

    pub fn next_download(&mut self, context: &ComponentContext<Self>) {
        if self.transfers.active.is_some() || self.settings.offline {
            return;
        }
        while let Some(track) = self.transfers.waiting.pop_front() {
            if self.transfers.since.is_none() {
                self.transfers.since = Some(Instant::now());
                self.transfers.batch = 0;
            }
            let Some(client) = self.client(track.server) else {
                // The others may be on a server that can be reached.
                self.transfers.batch += 1;
                let reason = t("windows.enter_password").to_string();
                self.transfers.failed.push((track, reason));
                continue;
            };
            let (format, suffix, kbps) = match self.settings.downloads.of(&track) {
                (Some(format), kbps) => (format, format, kbps),
                (None, _) if playable(track.suffix.as_deref()) => {
                    ("raw", track.suffix.as_deref().unwrap_or("audio"), None)
                }
                (None, _) => ("mp3", "mp3", None),
            };
            let fetched = |format: &str, suffix: &str, kbps| Fetched {
                url: client.stream_url(&track.id, Some(format), kbps),
                file: paths::downloads_dir().join(format!(
                    "{}.{suffix}",
                    paths::file_key(track.server, &track.id)
                )),
            };
            let song = fetched(format, suffix, kbps);
            let other = (!["raw", "mp3"].contains(&format))
                .then(|| fetched("mp3", "mp3", Some(kbps.unwrap_or(320).min(320))));
            self.transfers.number += 1;
            let number = self.transfers.number;
            let cancel = Arc::new(AtomicBool::new(false));
            self.transfers.active = Some(ActiveDownload {
                track: track.clone(),
                done: 0,
                total: None,
                number,
                cancel: cancel.clone(),
            });
            let events = self.events_in.clone();
            background(context, move || {
                let mut told: Option<Instant> = None;
                let result = net::download_song(song, other, &cancel, &mut |done, total| {
                    if told.is_none_or(|at| at.elapsed() >= REPORT) {
                        told = Some(Instant::now());
                        let _ = events.send(External::DownloadProgress(number, done, total));
                    }
                });
                let ended = TransferStep::Ended(number, Box::new(track), result);
                Message::Transfer(ended)
            });
            break;
        }
        if self.transfers.active.is_none() {
            self.transfers.since = None;
        }
        self.revision += 1;
    }

    pub fn transfer_step(&mut self, context: &ComponentContext<Self>, step: TransferStep) {
        match step {
            TransferStep::Ended(number, track, result) => {
                let current = self.transfers.active.as_ref().map(|a| a.number);
                if current != Some(number) {
                    // It got through just before it was cancelled.
                    let key = key(&track);
                    if let Ok(file) = result
                        && !self.downloads.contains(&key)
                        && !self.transfers.contains(&key)
                    {
                        let _ = std::fs::remove_file(file);
                    }
                    return;
                }
                self.transfers.active = None;
                self.transfers.batch += 1;
                log::write(|| {
                    let outcome = result.as_ref().map_or_else(|e| e.as_str(), |_| "done");
                    format!("[Download] {}: {outcome}", track.title)
                });
                match result {
                    Ok(path) => {
                        let _ = self.db.set_download(&track, &path.to_string_lossy());
                        self.downloads.insert(key(&track));
                        self.find_motion(context, &track);
                        self.transfers.completed.push(*track);
                    }
                    Err(e) => {
                        let text = format!("{}: {e}", track.title);
                        self.notice = Some(text.clone());
                        self.transfers.told = Some((key(&track), text));
                        self.transfers.failed.push((*track, e));
                    }
                }
                self.next_download(context);
            }
            TransferStep::Cancel => {
                let mut dropped: HashSet<ItemKey> =
                    self.transfers.waiting.drain(..).map(|t| key(&t)).collect();
                if let Some(active) = self.transfers.active.take() {
                    active.cancel.store(true, Ordering::Relaxed);
                    dropped.insert(key(&active.track));
                }
                self.transfers.since = None;
                // Or the next check of downloaded playlists would bring them back.
                self.release_with(&dropped);
                self.revision += 1;
            }
            TransferStep::Retry(wanted) => {
                let failed = &mut self.transfers.failed;
                if let Some(at) = failed.iter().position(|f| key(&f.0) == wanted) {
                    let (track, _) = failed.remove(at);
                    self.enqueue_downloads(context, [track]);
                }
            }
            TransferStep::RetryAll => {
                let failed = std::mem::take(&mut self.transfers.failed);
                self.enqueue_downloads(context, failed.into_iter().map(|f| f.0));
            }
            TransferStep::Clear => {
                self.transfers.completed.clear();
                self.transfers.failed.clear();
                self.revision += 1;
            }
        }
        if let Some(text) = self.transfers.settled()
            && self.notice.as_ref() == Some(&text)
        {
            self.notice = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_counts_the_running_song_and_ignores_cancelled_ones() {
        let track = Track::default();
        let mut transfers = Transfers {
            waiting: VecDeque::from([track.clone(), track.clone()]),
            active: Some(ActiveDownload {
                track,
                done: 0,
                total: None,
                number: 5,
                cancel: Arc::default(),
            }),
            batch: 1,
            ..Default::default()
        };
        assert_eq!(transfers.batch(), (1, 4));
        transfers.progress(4, 90, Some(100));
        assert_eq!(transfers.part(), 0.0);
        transfers.progress(5, 50, Some(100));
        assert_eq!(transfers.part(), 0.5);
        transfers.progress(5, 50, None);
        assert_eq!(transfers.part(), 0.0);
        assert_eq!(transfers.eta(), None);
    }

    #[test]
    fn a_message_is_settled_once_its_song_is_tried_again() {
        let song = |id: &str| Track {
            id: id.into(),
            ..Track::default()
        };
        let mut transfers = Transfers {
            failed: vec![(song("a"), "e".into()), (song("b"), "e".into())],
            told: Some((key(&song("b")), "b: e".into())),
            ..Default::default()
        };
        transfers.failed.remove(0);
        assert_eq!(transfers.settled(), None);
        transfers.failed.clear();
        assert_eq!(transfers.settled().as_deref(), Some("b: e"));
        assert_eq!(transfers.settled(), None);
    }

    #[test]
    fn remaining_time_reads_like_on_ios() {
        let text = [9, 75, 3600, 3900].map(eta_text);
        assert_eq!(text, ["9s", "1m 15s", "1h", "1h 5m"]);
    }
}
