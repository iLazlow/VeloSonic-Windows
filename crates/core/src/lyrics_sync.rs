//! Fetches the lyrics of many songs from their servers, to have them at hand without a connection.
use std::collections::HashMap;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::api::ApiError;
use crate::lyrics::Lyrics;

/// Requests at a time, as on iOS.
const PARALLEL: usize = 5;
/// A server that fails this often in a row is left alone.
const PATIENCE: u32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub server: i64,
    pub id: String,
    pub title: String,
}

/// A song and its lyrics, `None` if the server has none.
pub type Found = (Job, Option<Lyrics>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Finished,
    Stopped,
    /// At least one server did not answer.
    Unreachable,
}

/// Asks for the lyrics of each song and hands them to `store` in small lots. Songs whose
/// request failed are not among them, so the next run tries them again.
pub fn run(
    jobs: Vec<Job>,
    stopped: impl Fn() -> bool + Sync,
    ask: impl Fn(&Job) -> Result<Lyrics, ApiError> + Sync,
    mut store: impl FnMut(Vec<Found>),
) -> End {
    let jobs = Mutex::new(jobs.into_iter());
    let failures: Mutex<HashMap<i64, u32>> = Mutex::default();
    let given_up = |server: i64| {
        let failures = failures.lock().unwrap_or_else(|e| e.into_inner());
        failures.get(&server).is_some_and(|n| *n >= PATIENCE)
    };
    let work = |found: mpsc::Sender<Found>| {
        while !stopped() {
            let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).next();
            let Some(job) = next else { return };
            if given_up(job.server) {
                continue;
            }
            let answer = match ask(&job) {
                Ok(lyrics) => Some((!lyrics.lines.is_empty()).then_some(lyrics)),
                // The song is gone.
                Err(ApiError::Server { code: 70, .. }) => Some(None),
                Err(_) => None,
            };
            let mut failures = failures.lock().unwrap_or_else(|e| e.into_inner());
            let count = failures.entry(job.server).or_default();
            // Giving up is final; answers still under way do not change that.
            if *count < PATIENCE {
                *count = if answer.is_some() { 0 } else { *count + 1 };
            }
            drop(failures);
            if let Some(lyrics) = answer
                && found.send((job, lyrics)).is_err()
            {
                return;
            }
        }
    };
    std::thread::scope(|scope| {
        let (sender, found) = mpsc::channel();
        for _ in 0..PARALLEL {
            let sender = sender.clone();
            scope.spawn(|| work(sender));
        }
        drop(sender);
        let mut lot = Vec::new();
        let mut stored = Instant::now();
        for song in found {
            lot.push(song);
            if lot.len() >= 50 || stored.elapsed() > Duration::from_millis(500) {
                store(std::mem::take(&mut lot));
                stored = Instant::now();
            }
        }
        if !lot.is_empty() {
            store(lot);
        }
    });
    let failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    if stopped() {
        End::Stopped
    } else if failures.values().any(|n| *n >= PATIENCE) {
        End::Unreachable
    } else {
        End::Finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::plain;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn jobs(server: i64, count: usize) -> Vec<Job> {
        let job = |i: usize| Job {
            server,
            id: i.to_string(),
            title: String::new(),
        };
        (0..count).map(job).collect()
    }

    #[test]
    fn a_silent_server_does_not_hold_up_the_others() {
        let asked = AtomicUsize::new(0);
        let ask = |job: &Job| match (job.server, job.id.as_str()) {
            (1, _) => {
                asked.fetch_add(1, Ordering::Relaxed);
                Err(ApiError::Network("timeout".into()))
            }
            (_, "0") => Err(ApiError::Server {
                code: 70,
                message: String::new(),
            }),
            (_, "1") => Ok(Lyrics::default()),
            (_, "2") => Err(ApiError::Format),
            _ => Ok(plain("la la")),
        };
        let all = [jobs(1, 100), jobs(2, 120)].concat();
        let mut found = Vec::new();
        let end = run(all, || false, ask, |lot| found.extend(lot));
        assert_eq!(end, End::Unreachable);
        assert!(asked.into_inner() < 5 + PARALLEL);
        assert!(found.iter().all(|f| f.0.server == 2));
        // The one whose request failed is missing.
        assert_eq!(found.len(), 119);
        assert_eq!(found.iter().filter(|f| f.1.is_none()).count(), 2);
    }

    #[test]
    fn stopping_ends_it() {
        let asked = AtomicUsize::new(0);
        let ask = |_: &Job| {
            asked.fetch_add(1, Ordering::Relaxed);
            Ok(Lyrics::default())
        };
        let stopped = || asked.load(Ordering::Relaxed) >= 10;
        assert_eq!(run(jobs(1, 1000), stopped, ask, |_| {}), End::Stopped);
        assert!(asked.load(Ordering::Relaxed) < 10 + PARALLEL);
        assert_eq!(run(jobs(1, 3), || false, ask, |_| {}), End::Finished);
    }
}
