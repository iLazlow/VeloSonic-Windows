//! Listens that could not be reported yet, because of offline mode or a lost connection.
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::api::{ApiError, Client, Result};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scrobble {
    pub server: i64,
    pub id: String,
    /// When it was listened to, in milliseconds since 1970.
    pub time: u64,
}

impl Scrobble {
    pub fn now(server: i64, id: String) -> Self {
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Self { server, id, time }
    }

    pub fn send(&self, client: &Client) -> Result<()> {
        client.scrobble(&self.id, true, Some(self.time))
    }
}

/// Whether an entry is finished: reported, or about a song the server no longer has.
fn settled(result: &Result<()>) -> bool {
    matches!(result, Ok(()) | Err(ApiError::Server { code: 70, .. }))
}

/// Reports what is waiting for one server and returns the finished entries.
pub fn flush(client: &Client, waiting: &[Scrobble]) -> Vec<Scrobble> {
    let mut finished = Vec::new();
    for entry in waiting.iter().filter(|s| s.server == client.server) {
        let result = entry.send(client);
        if !settled(&result) {
            // Unreachable or refusing us; the next attempt takes it from here.
            break;
        }
        finished.push(entry.clone());
    }
    finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_missing_songs_are_given_up() {
        let refused = |code| {
            Err(ApiError::Server {
                code,
                message: String::new(),
            })
        };
        assert!(settled(&Ok(())));
        assert!(settled(&refused(70)));
        assert!(!settled(&refused(40)));
        assert!(!settled(&Err(ApiError::Network(String::new()))));
    }
}
