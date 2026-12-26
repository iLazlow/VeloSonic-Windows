//! Copies a server's library into the local database.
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
pub fn all_albums(client: &Client) -> Result<Vec<Album>, ApiError> {
    pages(|offset| client.all_albums(PAGE, offset))
}

/// `progress` receives the number of songs fetched and the number expected.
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
