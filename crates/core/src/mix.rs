//! Picks what continuous playback adds once the queue runs out.
use std::collections::HashSet;

use rand::seq::SliceRandom;

use crate::models::Track;
use crate::settings::MixMode;

/// Songs this close to the end of the queue are not picked again, like on iOS.
const RECENT: usize = 11;

/// `seed` is the last queued song and `queued` the ids of the queue in play order.
/// `similar` holds the server's suggestions, `library` the playable songs of its server.
pub fn pick(
    mode: MixMode,
    seed: &Track,
    queued: &[&str],
    similar: Vec<Track>,
    library: &[Track],
    limit: usize,
) -> Vec<Track> {
    let recent: HashSet<&str> = queued.iter().rev().take(RECENT).copied().collect();
    let fresh = |t: &&Track| !recent.contains(t.id.as_str()) && t.id != seed.id;
    let shuffled = |wanted: &dyn Fn(&Track) -> bool| {
        let mut songs: Vec<&Track> = library.iter().filter(fresh).filter(|t| wanted(t)).collect();
        songs.shuffle(&mut rand::rng());
        songs.into_iter().take(limit).cloned().collect::<Vec<_>>()
    };
    let by_artist = |t: &Track| match &seed.artist_id {
        Some(id) => t.artist_id.as_ref() == Some(id),
        None => t.artist == seed.artist,
    };
    let picked: Vec<Track> = match mode {
        MixMode::Similar => {
            // The server's order says how similar they are.
            let suggested: Vec<Track> = similar.iter().filter(fresh).take(limit).cloned().collect();
            if suggested.is_empty() {
                shuffled(&by_artist)
            } else {
                suggested
            }
        }
        MixMode::Artist => shuffled(&by_artist),
        MixMode::Genre => match &seed.genre {
            Some(genre) => shuffled(&|t| {
                t.genre
                    .as_ref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(genre))
            }),
            None => shuffled(&by_artist),
        },
        MixMode::Global => Vec::new(),
    };
    if !picked.is_empty() {
        return picked;
    }
    let anything = shuffled(&|_| true);
    if !anything.is_empty() {
        return anything;
    }
    // A tiny library: repeating beats falling silent.
    let mut rest: Vec<Track> = library
        .iter()
        .filter(|t| t.id != seed.id)
        .cloned()
        .collect();
    rest.shuffle(&mut rand::rng());
    rest.truncate(limit);
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str, genre: &str) -> Track {
        Track {
            id: id.into(),
            artist: artist.into(),
            genre: Some(genre.into()),
            ..Default::default()
        }
    }

    fn ids(tracks: &[Track]) -> Vec<&str> {
        let mut ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn modes_fallbacks_and_repeats() {
        let library = [
            song("1", "a", "Rock"),
            song("2", "a", "Pop"),
            song("3", "b", "rock"),
            song("4", "c", "Jazz"),
        ];
        let seed = &library[0];
        let run = |mode, queued: &[&str], similar| pick(mode, seed, queued, similar, &library, 10);
        assert_eq!(ids(&run(MixMode::Artist, &["1"], vec![])), ["2"]);
        assert_eq!(ids(&run(MixMode::Genre, &["1"], vec![])), ["3"]);
        assert_eq!(ids(&run(MixMode::Global, &["1"], vec![])), ["2", "3", "4"]);
        let server = vec![library[3].clone(), library[0].clone()];
        assert_eq!(ids(&run(MixMode::Similar, &["1"], server)), ["4"]);
        assert_eq!(ids(&run(MixMode::Similar, &["1"], vec![])), ["2"]);
        // Nothing left by this artist: anything else.
        assert_eq!(ids(&run(MixMode::Artist, &["2", "1"], vec![])), ["3", "4"]);
        // Everything was just played: repeat rather than stop.
        assert_eq!(
            ids(&run(MixMode::Global, &["2", "3", "4", "1"], vec![])),
            ["2", "3", "4"]
        );
        assert!(pick(MixMode::Global, seed, &["1"], vec![], &library[..1], 10).is_empty());
    }
}
