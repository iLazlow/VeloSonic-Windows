//! Songs that could not be put into a playlist yet, because of offline mode or a lost
//! connection. Only adding can wait: removing goes by position, which may have moved by then.
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::api::{ApiError, Client, Result};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaylistAdd {
    pub server: i64,
    pub playlist: String,
    pub song: String,
}

#[derive(Clone, Debug, Default)]
pub struct Flushed {
    /// Added, or given up.
    pub finished: Vec<PlaylistAdd>,
    /// Why the server will never take some of them.
    pub refused: Option<String>,
}

/// Whether trying again later may help. A server that answers has made up its mind.
pub fn may_wait(error: &ApiError) -> bool {
    !matches!(error, ApiError::Server { .. })
}

/// Whether the playlist is gone, or belongs to someone else by now.
fn hopeless(error: &ApiError) -> bool {
    matches!(error, ApiError::Server { code: 50 | 70, .. })
}

/// The songs still missing. A request may have arrived although its answer was lost.
fn missing<'a>(waiting: &[&'a PlaylistAdd], present: &HashSet<&str>) -> Vec<&'a str> {
    let songs = waiting.iter().map(|add| add.song.as_str());
    songs.filter(|song| !present.contains(song)).collect()
}

fn send(client: &Client, playlist: &str, waiting: &[&PlaylistAdd]) -> Result<()> {
    let found = client.playlist(playlist)?;
    let present = found.entry.iter().map(|t| t.id.as_str()).collect();
    client.add_to_playlist(playlist, &missing(waiting, &present))
}

/// Adds what is waiting for one server.
pub fn flush(client: &Client, waiting: &[PlaylistAdd]) -> Flushed {
    let mut flushed = Flushed::default();
    let mut left: Vec<&PlaylistAdd> = waiting
        .iter()
        .filter(|add| add.server == client.server)
        .collect();
    while let Some(first) = left.first() {
        let playlist = first.playlist.clone();
        let (these, others): (Vec<_>, Vec<_>) =
            left.into_iter().partition(|add| add.playlist == playlist);
        left = others;
        match send(client, &playlist, &these) {
            Ok(()) => {}
            Err(e) if hopeless(&e) => flushed.refused = Some(e.to_string()),
            // Not reachable: the others would only time out as well.
            Err(e) if may_wait(&e) => break,
            Err(_) => continue,
        }
        flushed.finished.extend(these.into_iter().cloned());
    }
    flushed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lost_connection_is_worth_waiting_for() {
        let refused = |code| ApiError::Server {
            code,
            message: String::new(),
        };
        assert!(may_wait(&ApiError::Network(String::new())));
        assert!(!may_wait(&refused(70)));
        assert!(hopeless(&refused(70)) && hopeless(&refused(50)));
        assert!(!hopeless(&refused(40)));
        assert!(!hopeless(&ApiError::Network(String::new())));
    }

    #[test]
    fn songs_that_arrived_are_not_sent_twice() {
        let add = |song: &str| PlaylistAdd {
            server: 1,
            playlist: "p".into(),
            song: song.into(),
        };
        let (a, b) = (add("a"), add("b"));
        assert_eq!(missing(&[&a, &b], &HashSet::from(["a", "x"])), ["b"]);
    }
}
