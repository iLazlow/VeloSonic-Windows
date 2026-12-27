//! Copies a server's library into the local database.
use std::collections::{HashMap, HashSet};

use crate::api::{ApiError, Client};
use crate::db::Db;
use crate::models::*;

const PAGE: u32 = 500;

fn pages<T>(mut fetch: impl FnMut(u32) -> Result<Vec<T>, ApiError>) -> Result<Vec<T>, ApiError> {
    let mut all = Vec::new();
    loop {
        let page = fetch(all.len() as u32)?;
        let done = page.len() < PAGE as usize;
        all.extend(page);
        if done {
            return Ok(all);
        }
    }
}

/// Fetches the names in Latin letters. Whatever fails keeps those from last time: other servers
/// than Navidrome have none, and are not sent the password.
pub fn romaji(client: &Client, password: &str, db: &mut Db) {
    let kind = client.ping().ok().and_then(|info| info.server_type);
    if kind.is_some_and(|k| k.eq_ignore_ascii_case("navidrome"))
        && let Ok(names) = client.romaji(password)
    {
        let _ = db.replace_romaji(client.server, &names);
    }
}

/// Every album of a server, without its songs.
fn all_albums(client: &Client) -> Result<Vec<Album>, ApiError> {
    pages(|offset| client.all_albums(PAGE, offset))
}

/// Fetching an album takes about as long as this many songs of the complete list.
const ALBUM_COST: usize = 50;

/// Whether the songs of an album may differ. Its star and kind say nothing about them.
fn differs(before: &Album, now: &Album) -> bool {
    let alike = Album {
        starred: before.starred.clone(),
        release_types: before.release_types.clone(),
        ..now.clone()
    };
    *before != alike
}

fn same<T: PartialEq>(before: &[T], now: &[T], id: impl Fn(&T) -> &str) -> bool {
    let known: HashMap<&str, &T> = before.iter().map(|item| (id(item), item)).collect();
    known.len() == now.len() && now.iter().all(|item| known.get(id(item)) == Some(&item))
}

/// The albums whose songs have to be fetched, and those that are gone.
fn changes<'a>(before: &'a [Album], now: &'a [Album]) -> (Vec<&'a Album>, Vec<&'a str>) {
    let known: HashMap<&str, &Album> = before.iter().map(|a| (a.id.as_str(), a)).collect();
    let listed: HashSet<&str> = now.iter().map(|a| a.id.as_str()).collect();
    let new = |a: &&Album| known.get(a.id.as_str()).is_none_or(|b| differs(b, a));
    let gone = before.iter().map(|a| a.id.as_str());
    (
        now.iter().filter(new).collect(),
        gone.filter(|id| !listed.contains(id)).collect(),
    )
}

/// Fetches only the songs of albums that are new or were changed. `false` if there was nothing
/// new at all. What a server changes without touching the album, such as ratings given on
/// another device, takes a full [`sync`]. `progress` is only called if songs are fetched.
pub fn update(
    client: &Client,
    db: &mut Db,
    progress: &dyn Fn(usize, usize),
) -> Result<bool, String> {
    let text = |e: ApiError| e.to_string();
    let local = |e: rusqlite::Error| e.to_string();
    let server = client.server;
    let (known_artists, known_albums) = db.listed(server).map_err(local)?;
    if known_albums.is_empty() || db.synced_at(server).map_err(local)?.is_none() {
        return sync(client, db, progress).map(|_| true);
    }
    let artists = client.artists().map_err(text)?;
    let albums = all_albums(client).map_err(text)?;
    let (fetch, gone) = changes(&known_albums, &albums);
    crate::log::write(|| {
        let (new, gone) = (fetch.len(), gone.len());
        format!("[Sync] albums new or changed: {new}, gone: {gone}")
    });
    let songs = |album: &Album| album.song_count.unwrap_or(0) as usize;
    if fetch.len() * ALBUM_COST > albums.iter().map(songs).sum() {
        return sync(client, db, progress).map(|_| true);
    }
    if fetch.is_empty()
        && gone.is_empty()
        && same(&known_artists, &artists, |a| &a.id)
        && same(&known_albums, &albums, |a| &a.id)
    {
        db.mark_synced(server).map_err(local)?;
        return Ok(false);
    }
    let expected = fetch.iter().map(|a| songs(a)).sum();
    let mut tracks = Vec::new();
    for album in &fetch {
        progress(tracks.len(), expected);
        match client.album(&album.id) {
            Ok((_, songs)) => tracks.extend(songs),
            // A server at odds with its own list.
            Err(ApiError::Server { .. }) => return sync(client, db, progress).map(|_| true),
            Err(e) => return Err(e.to_string()),
        }
    }
    let replaced: Vec<&str> = fetch.iter().map(|a| a.id.as_str()).chain(gone).collect();
    db.update_library(server, &artists, &albums, &replaced, &tracks)
        .map_err(local)?;
    Ok(true)
}

/// Fetches the whole library anew. `progress` receives the number of songs fetched and the
/// number expected.
pub fn sync(
    client: &Client,
    db: &mut Db,
    progress: &dyn Fn(usize, usize),
) -> Result<usize, String> {
    let text = |e: ApiError| e.to_string();
    let artists = client.artists().map_err(text)?;
    let albums = all_albums(client).map_err(text)?;
    let expected: usize = albums
        .iter()
        .map(|a| a.song_count.unwrap_or(0) as usize)
        .sum();
    let mut tracks = pages(|offset| {
        progress(offset as usize, expected);
        client.all_songs(PAGE, offset)
    })
    .map_err(text)?;
    // Servers that reject an empty search query still list songs per album.
    if tracks.is_empty() {
        for album in &albums {
            tracks.extend(client.album(&album.id).map_err(text)?.1);
        }
    }
    db.replace_library(client.server, &artists, &albums, &tracks)
        .map_err(|e| e.to_string())?;
    Ok(tracks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, songs: u32) -> Album {
        Album {
            id: id.into(),
            song_count: Some(songs),
            ..Album::default()
        }
    }

    #[test]
    fn only_new_and_changed_albums_are_fetched() {
        let before = [album("same", 2), album("grown", 2), album("gone", 1)];
        let starred = Album {
            starred: Some("2026-01-01".into()),
            release_types: vec!["Album".into()],
            ..album("same", 2)
        };
        let now = [starred.clone(), album("grown", 3), album("new", 1)];
        let (fetch, gone) = changes(&before, &now);
        let ids: Vec<&str> = fetch.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["grown", "new"]);
        assert_eq!(gone, ["gone"]);

        // The order does not matter, but the star has to be stored.
        let turned = [album("grown", 2), album("gone", 1), album("same", 2)];
        assert!(same(&before, &turned, |a| &a.id));
        assert!(!same(&before[..1], &[starred], |a| &a.id));
        assert!(!same(&before, &before[..2], |a| &a.id));
    }

    #[test]
    fn an_update_leaves_the_other_songs_alone() {
        let mut db = Db::open_in_memory().unwrap();
        let server = db.add_server(&Server::default()).unwrap();
        let track = |id: &str, album: &str| Track {
            server,
            id: id.into(),
            title: id.into(),
            album_id: Some(album.into()),
            ..Track::default()
        };
        let songs = [track("1", "same"), track("2", "grown"), track("3", "gone")];
        let before = [album("same", 1), album("grown", 1), album("gone", 1)];
        db.replace_library(server, &[], &before, &songs).unwrap();
        db.set_rating(server, "1", 5).unwrap();
        let now = [album("same", 1), album("grown", 2)];
        // One song has moved, and one of its album is new.
        let fetched = [track("3", "grown"), track("4", "grown")];
        db.update_library(server, &[], &now, &["grown", "gone"], &fetched)
            .unwrap();
        let tracks = db.tracks().unwrap();
        let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["1", "3", "4"]);
        assert_eq!(tracks[0].user_rating, Some(5));
        assert_eq!(db.listed(server).unwrap().1.len(), 2);
    }
}
