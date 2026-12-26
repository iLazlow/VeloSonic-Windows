//! Where the current song was, so that it goes on there after the app was closed.
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use velosonic_core::models::Track;

use crate::app::{read_json, write_json};

const FILE: &str = "position.json";
/// Closing the window writes it as well; this is for crashes and power cuts.
const EVERY: Duration = Duration::from_secs(5);
/// A song this close to its end starts over.
const END: f64 = 3.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Spot {
    server: i64,
    id: String,
    seconds: f64,
}

impl Spot {
    fn is_in(&self, track: &Track) -> bool {
        self.server == track.server && self.id == track.id
    }
}

struct Noted {
    spot: Spot,
    written: Option<Instant>,
}

/// Outside of the app's state, as a closing window can no longer ask for that.
static NOTED: Mutex<Option<Noted>> = Mutex::new(None);

fn noted() -> MutexGuard<'static, Option<Noted>> {
    NOTED.lock().unwrap_or_else(|e| e.into_inner())
}

impl Noted {
    fn write(&mut self) {
        write_json(FILE, &self.spot);
        self.written = Some(Instant::now());
    }
}

/// Remembers the place in the song and writes it down now and then.
pub fn note(track: &Track, seconds: f64) {
    let mut noted = noted();
    let written = noted
        .as_ref()
        .filter(|n| n.spot.is_in(track))
        .and_then(|n| n.written);
    let now = noted.insert(Noted {
        spot: Spot {
            server: track.server,
            id: track.id.clone(),
            seconds,
        },
        written,
    });
    if written.is_none_or(|at| at.elapsed() >= EVERY) {
        now.write();
    }
}

/// Whether the remembered place is one in this song.
pub fn is_noted(track: &Track) -> bool {
    noted().as_ref().is_some_and(|n| n.spot.is_in(track))
}

/// Writes the latest place down at once.
pub fn save() {
    if let Some(noted) = noted().as_mut() {
        noted.write();
    }
}

/// Where the song was when the app was closed.
pub fn saved(track: &Track) -> f64 {
    read_json(FILE).map_or(0.0, |spot| place(&spot, track))
}

fn place(spot: &Spot, track: &Track) -> f64 {
    if spot.is_in(track) {
        start(track, spot.seconds)
    } else {
        0.0
    }
}

/// From where a song that stands at this place is played.
pub fn start(track: &Track, seconds: f64) -> f64 {
    let over = track.duration > 0 && seconds >= f64::from(track.duration) - END;
    if over { 0.0 } else { seconds.max(0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_unfinished_song_goes_on() {
        let track = Track {
            server: 1,
            id: "a".into(),
            duration: 200,
            ..Default::default()
        };
        let spot = |server, id: &str, seconds| Spot {
            server,
            id: id.into(),
            seconds,
        };
        assert_eq!(place(&spot(1, "a", 75.5), &track), 75.5);
        assert_eq!(place(&spot(1, "a", 198.0), &track), 0.0);
        assert_eq!(place(&spot(2, "a", 75.5), &track), 0.0);
        assert_eq!(place(&spot(1, "b", 75.5), &track), 0.0);
    }
}
