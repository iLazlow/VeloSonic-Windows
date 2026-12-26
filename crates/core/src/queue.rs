//! Play order, shuffle and repeat. Knows nothing about audio.
use rand::seq::SliceRandom;

use crate::models::Track;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    items: Vec<(u64, Track)>,
    /// Order before shuffling, as entry ids.
    original: Vec<u64>,
    index: usize,
    next_entry: u64,
    pub shuffle: bool,
    pub repeat: Repeat,
}

impl Queue {
    fn entry(&mut self, track: Track) -> (u64, Track) {
        self.next_entry += 1;
        (self.next_entry, track)
    }

    pub fn current(&self) -> Option<&Track> {
        self.items.get(self.index).map(|e| &e.1)
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.items.iter().map(|e| &e.1)
    }

    /// Notes a new rating on every copy of a song.
    pub fn rate(&mut self, server: i64, id: &str, stars: u8) {
        for (_, track) in &mut self.items {
            if track.server == server && track.id == id {
                track.user_rating = (stars > 0).then_some(stars);
            }
        }
    }

    pub fn replace(&mut self, tracks: Vec<Track>, start: usize) {
        self.items = tracks.into_iter().map(|t| self.entry(t)).collect();
        self.original = self.items.iter().map(|e| e.0).collect();
        self.index = start.min(self.items.len().saturating_sub(1));
        if self.shuffle {
            self.shuffle_rest(true);
        }
    }

    /// Moves the current entry to the front and shuffles everything behind it.
    fn shuffle_rest(&mut self, current_first: bool) {
        if self.items.is_empty() {
            return;
        }
        if current_first {
            self.items.swap(0, self.index);
            self.index = 0;
        }
        let from = self.index + 1;
        self.items[from..].shuffle(&mut rand::rng());
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        if on {
            self.shuffle_rest(false);
        } else if let Some(current) = self.items.get(self.index).map(|e| e.0) {
            let original = &self.original;
            self.items
                .sort_by_key(|e| original.iter().position(|id| *id == e.0));
            self.index = self.items.iter().position(|e| e.0 == current).unwrap_or(0);
        }
    }

    pub fn jump(&mut self, index: usize) -> Option<&Track> {
        if index < self.items.len() {
            self.index = index;
        }
        self.current()
    }

    /// Index that follows, or `None` at the end. `manual` skips ignore repeat-one.
    pub fn peek_next(&self, manual: bool) -> Option<usize> {
        if self.items.is_empty() {
            None
        } else if self.repeat == Repeat::One && !manual {
            Some(self.index)
        } else if self.index + 1 < self.items.len() {
            Some(self.index + 1)
        } else if self.repeat != Repeat::Off {
            Some(0)
        } else {
            None
        }
    }

    pub fn advance(&mut self, manual: bool) -> Option<&Track> {
        self.index = self.peek_next(manual)?;
        self.current()
    }

    pub fn previous(&mut self) -> Option<&Track> {
        if self.index > 0 {
            self.index -= 1;
        } else if self.repeat != Repeat::Off {
            self.index = self.items.len().saturating_sub(1);
        }
        self.current()
    }

    pub fn play_next(&mut self, track: Track) {
        let entry = self.entry(track);
        let at = (self.index + 1).min(self.items.len());
        let after = self
            .items
            .get(self.index)
            .and_then(|c| self.original.iter().position(|id| *id == c.0))
            .map_or(self.original.len(), |p| p + 1);
        self.original.insert(after, entry.0);
        self.items.insert(at, entry);
    }

    pub fn append(&mut self, track: Track) {
        let entry = self.entry(track);
        self.original.push(entry.0);
        self.items.push(entry);
    }

    /// Removes an entry other than the current one.
    pub fn remove(&mut self, index: usize) {
        if index >= self.items.len() || index == self.index {
            return;
        }
        let (id, _) = self.items.remove(index);
        self.original.retain(|o| *o != id);
        if index < self.index {
            self.index -= 1;
        }
    }

    /// Drops everything after the current track.
    pub fn clear_upcoming(&mut self) {
        self.items.truncate(self.index + 1);
        let items = &self.items;
        self.original.retain(|id| items.iter().any(|e| e.0 == *id));
    }
}

/// Leaves out the explicit songs of a list that is to be played from `start`. A start that
/// is left out itself becomes the first song.
pub fn without_explicit(tracks: Vec<Track>, start: usize) -> (Vec<Track>, usize) {
    let start = match tracks.get(start) {
        Some(track) if !track.is_explicit() => {
            tracks[..start].iter().filter(|t| !t.is_explicit()).count()
        }
        _ => 0,
    };
    let clean = tracks.into_iter().filter(|t| !t.is_explicit()).collect();
    (clean, start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_songs_are_left_out() {
        // Capitals are explicit; "a" is in the list twice.
        let list = |ids: &str| -> Vec<Track> {
            ids.chars()
                .map(|c| Track {
                    id: c.to_string(),
                    explicit_status: c.is_uppercase().then(|| "explicit".to_string()),
                    ..Default::default()
                })
                .collect()
        };
        let clean = |ids: &str, start| {
            let (tracks, start) = without_explicit(list(ids), start);
            (tracks.into_iter().map(|t| t.id).collect::<String>(), start)
        };
        assert_eq!(clean("aXbYac", 4), ("abac".into(), 2));
        assert_eq!(clean("aXb", 1), ("ab".into(), 0));
        assert_eq!(clean("ab", 9), ("ab".into(), 0));
        assert_eq!(clean("XY", 1), (String::new(), 0));
    }

    fn tracks(n: usize) -> Vec<Track> {
        (0..n)
            .map(|i| Track {
                id: i.to_string(),
                ..Default::default()
            })
            .collect()
    }

    fn ids(q: &Queue) -> Vec<String> {
        q.tracks().map(|t| t.id.clone()).collect()
    }

    #[test]
    fn repeat_modes_decide_the_next_track() {
        let mut q = Queue::default();
        q.replace(tracks(2), 1);
        assert_eq!(q.peek_next(false), None);
        q.repeat = Repeat::All;
        assert_eq!(q.peek_next(false), Some(0));
        q.repeat = Repeat::One;
        assert_eq!(q.peek_next(false), Some(1));
        assert_eq!(q.peek_next(true), Some(0));
    }

    #[test]
    fn shuffle_keeps_current_and_restores_order() {
        let mut q = Queue::default();
        q.replace(tracks(50), 3);
        q.set_shuffle(true);
        assert_eq!(q.current().unwrap().id, "3");
        q.set_shuffle(false);
        assert_eq!(q.index(), 3);
        assert_eq!(ids(&q), (0..50).map(|i| i.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn editing_the_queue() {
        let mut q = Queue::default();
        q.replace(tracks(3), 1);
        q.play_next(Track {
            id: "x".into(),
            ..Default::default()
        });
        q.append(Track {
            id: "y".into(),
            ..Default::default()
        });
        assert_eq!(ids(&q), ["0", "1", "x", "2", "y"]);
        q.remove(0);
        assert_eq!(q.current().unwrap().id, "1");
        q.clear_upcoming();
        assert_eq!(ids(&q), ["1"]);
    }
}
