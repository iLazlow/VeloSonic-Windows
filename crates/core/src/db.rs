//! Local copy of the library. Items are stored as JSON; columns exist only for lookups.
use std::collections::{HashMap, HashSet};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::analysis::{Features, Report};
use crate::lyrics::Lyrics;
use crate::models::*;
use crate::romaji::Names;

pub type Result<T> = rusqlite::Result<T>;

pub struct Db(pub(crate) Connection);

/// How much of a server is stored here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub artists: i64,
    pub albums: i64,
    pub tracks: i64,
    pub genres: i64,
    pub downloads: i64,
}

/// A row as the database viewer shows it: columns with their values, `None` for NULL.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: i64,
    pub cells: Vec<(String, Option<String>)>,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS servers(
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT, host TEXT, username TEXT, visible INTEGER,
    synced_at INTEGER);
CREATE TABLE IF NOT EXISTS artists(
    server INTEGER, id TEXT, name TEXT, json TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS albums(
    server INTEGER, id TEXT, artist_id TEXT, name TEXT, json TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS tracks(
    server INTEGER, id TEXT, album_id TEXT, artist_id TEXT, title TEXT, genre TEXT, json TEXT,
    PRIMARY KEY(server, id));
CREATE INDEX IF NOT EXISTS tracks_album ON tracks(server, album_id);
CREATE TABLE IF NOT EXISTS downloads(
    server INTEGER, id TEXT, path TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS romaji(
    server INTEGER, id TEXT, json TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS analysis(
    server INTEGER, id TEXT, json TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS analysis_skips(
    server INTEGER, id TEXT, reason TEXT, PRIMARY KEY(server, id));
CREATE TABLE IF NOT EXISTS lyrics(
    server INTEGER, id TEXT, checked INTEGER, json TEXT, PRIMARY KEY(server, id));
";

const VISIBLE: &str = "server IN (SELECT id FROM servers WHERE visible = 1)";

fn put(
    tx: &Transaction,
    server: i64,
    artists: &[Artist],
    albums: &[Album],
    tracks: &[Track],
) -> Result<()> {
    let mut insert = tx.prepare("INSERT OR REPLACE INTO artists VALUES (?1, ?2, ?3, ?4)")?;
    for a in artists {
        insert.execute(params![server, a.id, a.name, json(a)])?;
    }
    let mut insert = tx.prepare("INSERT OR REPLACE INTO albums VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for a in albums {
        insert.execute(params![
            server,
            a.id,
            a.artist_id,
            a.display_name(),
            json(a)
        ])?;
    }
    let mut insert =
        tx.prepare("INSERT OR REPLACE INTO tracks VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
    for t in tracks {
        insert.execute(params![
            server,
            t.id,
            t.album_id,
            t.artist_id,
            t.title,
            t.genre,
            json(t)
        ])?;
    }
    Ok(())
}

fn touch(db: &Connection, server: i64) -> Result<()> {
    db.execute(
        "UPDATE servers SET synced_at = unixepoch() WHERE id = ?1",
        [server],
    )?;
    Ok(())
}

impl Db {
    pub fn open() -> Result<Self> {
        Self::init(Connection::open(
            crate::paths::data_dir().join("library.db"),
        )?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> Result<Self> {
        connection.busy_timeout(std::time::Duration::from_secs(10))?;
        // Returns a row, so it cannot go through execute_batch with the schema.
        connection
            .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .optional()?;
        connection.execute_batch(SCHEMA)?;
        Ok(Self(connection))
    }

    pub fn servers(&self) -> Result<Vec<Server>> {
        Self::server_list(&self.0)
    }

    fn server_list(db: &Connection) -> Result<Vec<Server>> {
        db.prepare("SELECT id, name, host, username, visible FROM servers ORDER BY id")?
            .query_map([], |r| {
                Ok(Server {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    host: r.get(2)?,
                    username: r.get(3)?,
                    visible: r.get(4)?,
                })
            })?
            .collect()
    }

    pub fn add_server(&self, server: &Server) -> Result<i64> {
        self.0.execute(
            "INSERT INTO servers(name, host, username, visible) VALUES (?1, ?2, ?3, 1)",
            params![server.name, server.host, server.username],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    /// Changes name, address and account; everything stored stays with the server.
    pub fn update_server(&self, server: &Server) -> Result<()> {
        self.0.execute(
            "UPDATE servers SET name = ?2, host = ?3, username = ?4 WHERE id = ?1",
            params![server.id, server.name, server.host, server.username],
        )?;
        Ok(())
    }

    pub fn counts(&self, server: i64) -> Result<Counts> {
        let count = |what: &str, table: &str| {
            let sql = format!("SELECT COUNT({what}) FROM {table} WHERE server = ?1");
            self.0.query_row(&sql, [server], |r| r.get::<_, i64>(0))
        };
        Ok(Counts {
            artists: count("*", "artists")?,
            albums: count("*", "albums")?,
            tracks: count("*", "tracks")?,
            genres: count("DISTINCT NULLIF(genre, '')", "tracks")?,
            downloads: count("*", "downloads")?,
        })
    }

    pub fn set_server_visible(&self, id: i64, visible: bool) -> Result<()> {
        self.0.execute(
            "UPDATE servers SET visible = ?2 WHERE id = ?1",
            params![id, visible],
        )?;
        Ok(())
    }

    pub fn delete_server(&self, id: i64) -> Result<()> {
        for table in [
            "artists",
            "albums",
            "tracks",
            "downloads",
            "romaji",
            "analysis",
            "analysis_skips",
            "lyrics",
        ] {
            self.0
                .execute(&format!("DELETE FROM {table} WHERE server = ?1"), [id])?;
        }
        self.0.execute("DELETE FROM servers WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn synced_at(&self, server: i64) -> Result<Option<i64>> {
        self.0
            .query_row(
                "SELECT synced_at FROM servers WHERE id = ?1",
                [server],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Replaces one server's library in a single transaction, so readers never see a half sync.
    pub fn replace_library(
        &mut self,
        server: i64,
        artists: &[Artist],
        albums: &[Album],
        tracks: &[Track],
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        for table in ["artists", "albums", "tracks"] {
            tx.execute(&format!("DELETE FROM {table} WHERE server = ?1"), [server])?;
        }
        put(&tx, server, artists, albums, tracks)?;
        touch(&tx, server)?;
        tx.commit()
    }

    /// The next sync of the server fetches everything anew, however often it has to be tried.
    pub fn forget_sync(&self, server: i64) -> Result<()> {
        self.0
            .execute(
                "UPDATE servers SET synced_at = NULL WHERE id = ?1",
                [server],
            )
            .map(|_| ())
    }

    /// Notes that a server had nothing new.
    pub fn mark_synced(&self, server: i64) -> Result<()> {
        touch(&self.0, server)
    }

    /// The artists and albums of one server, whether or not it is shown.
    pub fn listed(&self, server: i64) -> Result<(Vec<Artist>, Vec<Album>)> {
        Ok((
            self.items("SELECT json FROM artists WHERE server = ?1", [server])?,
            self.items("SELECT json FROM albums WHERE server = ?1", [server])?,
        ))
    }

    /// Takes over the lists of artists and albums. The songs of the albums in `replaced` make
    /// way for `tracks`, all others stay.
    pub fn update_library(
        &mut self,
        server: i64,
        artists: &[Artist],
        albums: &[Album],
        replaced: &[&str],
        tracks: &[Track],
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        for table in ["artists", "albums"] {
            tx.execute(&format!("DELETE FROM {table} WHERE server = ?1"), [server])?;
        }
        for album in replaced {
            tx.execute(
                "DELETE FROM tracks WHERE server = ?1 AND album_id = ?2",
                params![server, album],
            )?;
        }
        put(&tx, server, artists, albums, tracks)?;
        touch(&tx, server)?;
        tx.commit()
    }

    /// Server, song and what was found. Those of a server deleted meanwhile are left out.
    pub fn add_lyrics(&mut self, found: &[(i64, &str, Option<&Lyrics>)]) -> Result<()> {
        let tx = self.0.transaction()?;
        for (server, id, lyrics) in found {
            tx.execute(
                "INSERT OR REPLACE INTO lyrics SELECT ?1, ?2, unixepoch(), ?3
                 WHERE EXISTS(SELECT 1 FROM servers WHERE id = ?1)",
                params![server, id, lyrics.map(json)],
            )?;
        }
        tx.commit()
    }

    pub fn lyrics(&self, server: i64, id: &str) -> Result<Option<Lyrics>> {
        let found = self.items(
            "SELECT json FROM lyrics WHERE server = ?1 AND id = ?2 AND json IS NOT NULL",
            params![server, id],
        )?;
        Ok(found.into_iter().next())
    }

    /// The songs whose lyrics need not be asked for, with or without a result.
    pub fn lyrics_checked(&self) -> Result<HashSet<(i64, String)>> {
        self.0
            .prepare("SELECT server, id FROM lyrics WHERE checked IS NOT NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    /// Lets the lyrics of the visible servers be asked for again. Until then the old ones stay.
    pub fn recheck_lyrics(&self) -> Result<()> {
        let sql = format!("UPDATE lyrics SET checked = NULL WHERE {VISIBLE}");
        self.0.execute(&sql, []).map(|_| ())
    }

    /// Stores what an analysis found. Songs that worked are no longer skipped; those of a
    /// server deleted meanwhile are left out.
    pub fn add_analysis(&mut self, report: &Report) -> Result<()> {
        let tx = self.0.transaction()?;
        for ((server, id), features) in &report.done {
            tx.execute(
                "INSERT OR REPLACE INTO analysis SELECT ?1, ?2, ?3
                 WHERE EXISTS(SELECT 1 FROM servers WHERE id = ?1)",
                params![server, id, json(features)],
            )?;
            tx.execute(
                "DELETE FROM analysis_skips WHERE server = ?1 AND id = ?2",
                params![server, id],
            )?;
        }
        for ((server, id), reason) in &report.unusable {
            tx.execute(
                "INSERT OR REPLACE INTO analysis_skips SELECT ?1, ?2, ?3
                 WHERE EXISTS(SELECT 1 FROM servers WHERE id = ?1)",
                params![server, id, reason],
            )?;
        }
        tx.commit()
    }

    pub fn analysis(&self) -> Result<HashMap<(i64, String), Features>> {
        let mut statement = self.0.prepare("SELECT server, id, json FROM analysis")?;
        let rows =
            statement.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?)))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(key, j)| Some((key, serde_json::from_str(&j).ok()?)))
            .collect())
    }

    /// Songs that could not be analyzed.
    pub fn analysis_skips(&self) -> Result<HashSet<(i64, String)>> {
        let mut statement = self.0.prepare("SELECT server, id FROM analysis_skips")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// The names of all tables and how many rows they have.
    pub fn tables(&self) -> Result<Vec<(String, i64)>> {
        let names: Vec<String> = self
            .0
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_>>()?;
        names
            .into_iter()
            .map(|name| {
                let count = format!("SELECT COUNT(*) FROM {}", quoted(&name));
                let count = self.0.query_row(&count, [], |r| r.get(0))?;
                Ok((name, count))
            })
            .collect()
    }

    /// Overwrites values of one row: columns and what to write into them. An empty value is NULL
    /// except where a text was. Refuses what the app could not read afterwards.
    pub fn change_row(
        &mut self,
        table: &str,
        id: i64,
        changes: &[(String, String)],
    ) -> std::result::Result<(), String> {
        let failed = |e: rusqlite::Error| e.to_string();
        let tx = self.0.transaction().map_err(failed)?;
        let table = quoted(table);
        for (column, value) in changes {
            if column == "json"
                && let Err(e) = serde_json::from_str::<serde_json::Value>(value)
            {
                return Err(format!("{column}: {e}"));
            }
            let name = quoted(column);
            let kind = || -> Result<String> {
                let sql = format!("SELECT typeof({name}) FROM {table} WHERE rowid = ?1");
                tx.query_row(&sql, [id], |r| r.get(0))
            };
            let before = kind().map_err(failed)?;
            let value = (before == "text" || !value.is_empty()).then_some(value);
            let sql = format!("UPDATE {table} SET {name} = ?1 WHERE rowid = ?2");
            tx.execute(&sql, params![value, id]).map_err(failed)?;
            // The number of a server is the number of its row, which may be another one now.
            let after = match kind() {
                Ok(after) => after,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(format!("{column}: this number cannot be changed"));
                }
                Err(e) => return Err(failed(e)),
            };
            if before == "blob" || (before != "null" && after != "null" && before != after) {
                return Err(format!("{column}: {before} expected"));
            }
        }
        let changed = Self::server_list(&tx).map(|_| ());
        changed.map_err(failed)?;
        tx.commit().map_err(failed)
    }

    /// Up to `limit` rows of any table behind the one numbered `after`.
    pub fn rows(&self, table: &str, after: i64, limit: usize) -> Result<Vec<Row>> {
        let mut statement = self.0.prepare(&format!(
            "SELECT rowid, * FROM {} WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            quoted(table)
        ))?;
        let columns: Vec<String> = statement
            .column_names()
            .skip(1)
            .map(str::to_string)
            .collect();
        let rows = statement.query_map(params![after, limit as i64], |r| {
            let cells = columns.iter().enumerate().map(|(i, column)| {
                let value = match r.get_ref(i + 1)? {
                    ValueRef::Null => None,
                    ValueRef::Integer(n) => Some(n.to_string()),
                    ValueRef::Real(n) => Some(n.to_string()),
                    ValueRef::Text(text) => Some(String::from_utf8_lossy(text).into_owned()),
                    ValueRef::Blob(bytes) => Some(format!("<{} bytes>", bytes.len())),
                };
                Ok((column.clone(), value))
            });
            Ok(Row {
                id: r.get(0)?,
                cells: cells.collect::<Result<_>>()?,
            })
        })?;
        rows.collect()
    }

    /// Forgets the failures, or everything the analysis found.
    pub fn clear_analysis(&self, only_skips: bool) -> Result<()> {
        self.0.execute("DELETE FROM analysis_skips", [])?;
        if !only_skips {
            self.0.execute("DELETE FROM analysis", [])?;
        }
        Ok(())
    }

    /// Replaces the Latin names of one server's songs.
    pub fn replace_romaji(&mut self, server: i64, names: &HashMap<String, Names>) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("DELETE FROM romaji WHERE server = ?1", [server])?;
        {
            let mut insert = tx.prepare("INSERT INTO romaji VALUES (?1, ?2, ?3)")?;
            for (id, names) in names {
                insert.execute(params![server, id, json(names)])?;
            }
        }
        tx.commit()
    }

    pub fn romaji(&self) -> Result<HashMap<(i64, String), Names>> {
        let mut statement = self.0.prepare(&format!(
            "SELECT server, id, json FROM romaji WHERE {VISIBLE}"
        ))?;
        let rows =
            statement.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?)))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(key, j)| Some((key, serde_json::from_str(&j).ok()?)))
            .collect())
    }

    fn items<T: DeserializeOwned>(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<T>> {
        let mut statement = self.0.prepare(sql)?;
        let rows = statement.query_map(args, |r| r.get::<_, String>(0))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    pub fn artists(&self) -> Result<Vec<Artist>> {
        self.items(
            &format!("SELECT json FROM artists WHERE {VISIBLE} ORDER BY name COLLATE NOCASE"),
            [],
        )
    }

    pub fn albums(&self) -> Result<Vec<Album>> {
        self.items(
            &format!("SELECT json FROM albums WHERE {VISIBLE} ORDER BY name COLLATE NOCASE"),
            [],
        )
    }

    pub fn tracks(&self) -> Result<Vec<Track>> {
        self.items(
            &format!("SELECT json FROM tracks WHERE {VISIBLE} ORDER BY title COLLATE NOCASE"),
            [],
        )
    }

    pub fn set_rating(&self, server: i64, id: &str, stars: u8) -> Result<()> {
        let found = self.items::<Track>(
            "SELECT json FROM tracks WHERE server = ?1 AND id = ?2",
            params![server, id],
        )?;
        for mut track in found {
            track.user_rating = (stars > 0).then_some(stars);
            self.0.execute(
                "UPDATE tracks SET json = ?3 WHERE server = ?1 AND id = ?2",
                params![server, id, json(&track)],
            )?;
        }
        Ok(())
    }

    pub fn genres(&self) -> Result<Vec<(String, u32)>> {
        self.0
            .prepare(&format!(
                "SELECT genre, COUNT(*) FROM tracks WHERE {VISIBLE} AND genre <> ''
                 GROUP BY genre ORDER BY genre COLLATE NOCASE"
            ))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub fn genre_tracks(&self, genre: &str) -> Result<Vec<Track>> {
        self.items(
            &format!(
                "SELECT json FROM tracks WHERE {VISIBLE} AND genre = ?1
                 ORDER BY title COLLATE NOCASE"
            ),
            [genre],
        )
    }

    pub fn set_download(&self, track: &Track, path: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO downloads VALUES (?1, ?2, ?3)",
            params![track.server, track.id, path],
        )?;
        Ok(())
    }

    pub fn remove_download(&self, track: &Track) -> Result<()> {
        self.0.execute(
            "DELETE FROM downloads WHERE server = ?1 AND id = ?2",
            params![track.server, track.id],
        )?;
        Ok(())
    }

    pub fn download_path(&self, track: &Track) -> Result<Option<String>> {
        self.0
            .query_row(
                "SELECT path FROM downloads WHERE server = ?1 AND id = ?2",
                params![track.server, track.id],
                |r| r.get(0),
            )
            .optional()
    }

    /// The files of all entered downloads, whatever their server.
    pub fn download_paths(&self) -> Result<Vec<String>> {
        self.0
            .prepare("SELECT path FROM downloads")?
            .query_map([], |r| r.get(0))?
            .collect()
    }

    /// All downloaded songs, also those that are not in the library.
    pub fn download_keys(&self) -> Result<HashSet<(i64, String)>> {
        self.0
            .prepare("SELECT server, id FROM downloads")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    /// Takes out downloads whose file is gone.
    pub fn forget_lost_downloads(&self) -> Result<()> {
        for path in self.download_paths()? {
            // Only if it is certain: a drive may be away for a moment.
            if let Ok(false) = std::path::Path::new(&path).try_exists() {
                self.0
                    .execute("DELETE FROM downloads WHERE path = ?1", [path])?;
            }
        }
        Ok(())
    }

    pub fn downloaded_tracks(&self) -> Result<Vec<Track>> {
        self.items(
            "SELECT t.json FROM tracks t JOIN downloads d ON d.server = t.server AND d.id = t.id
             ORDER BY t.title COLLATE NOCASE",
            [],
        )
    }
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_can_be_looked_at() {
        let db = Db::open_in_memory().unwrap();
        for host in ["http://a", "http://b", "http://c"] {
            let host = host.to_string();
            db.add_server(&Server {
                host,
                ..Server::default()
            })
            .unwrap();
        }
        let tables = db.tables().unwrap();
        assert!(tables.contains(&("servers".into(), 3)));
        for (name, _) in &tables {
            db.rows(name, 0, 10).unwrap();
        }
        let first = db.rows("servers", 0, 2).unwrap();
        assert_eq!(first.len(), 2);
        let cell = |row: &Row, name: &str| {
            let found = row.cells.iter().find(|c| c.0 == name).unwrap();
            found.1.clone()
        };
        assert_eq!(cell(&first[0], "host").as_deref(), Some("http://a"));
        assert_eq!(cell(&first[0], "synced_at"), None);
        let rest = db.rows("servers", first[1].id, 2).unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(cell(&rest[0], "id").as_deref(), Some("3"));
        assert!(db.rows("no\" such", 0, 1).is_err());
    }

    #[test]
    fn a_row_can_be_changed_but_not_broken() {
        let mut db = Db::open_in_memory().unwrap();
        let id = db.add_server(&Server::default()).unwrap();
        let track = Track {
            server: id,
            id: "t".into(),
            ..Track::default()
        };
        db.replace_library(id, &[], &[], &[track]).unwrap();
        let mut change = |table: &str, id, all: &[(&str, &str)]| {
            let all: Vec<_> = all.iter().map(|c| (c.0.into(), c.1.into())).collect();
            db.change_row(table, id, &all)
        };
        change("servers", id, &[("name", "Home's"), ("synced_at", "5")]).unwrap();
        change("servers", id, &[("synced_at", "")]).unwrap();
        change("tracks", 1, &[("genre", "Rock")]).unwrap();
        // All or nothing.
        for (table, row, bad) in [
            ("servers", id, ("visible", "yes")),
            ("servers", id, ("visible", "")),
            ("servers", id, ("id", "7")),
            ("servers", id, ("nothing", "x")),
            ("servers", 99, ("name", "x")),
            ("tracks", 1, ("json", "{")),
        ] {
            let all = [("server", "1"), bad];
            let all = if table == "tracks" {
                &all[..]
            } else {
                &all[1..]
            };
            assert!(change(table, row, all).is_err(), "{bad:?}");
        }
        assert!(change("servers", id, &[("name", "lost"), ("visible", "x")]).is_err());
        let server = &db.servers().unwrap()[0];
        assert_eq!((server.name.as_str(), server.visible), ("Home's", true));
        assert_eq!(db.tracks().unwrap().len(), 1);
        // A text stays one.
        db.change_row("servers", id, &[("name".into(), String::new())])
            .unwrap();
        assert_eq!(db.servers().unwrap()[0].name, "");
    }

    #[test]
    fn library_round_trip_and_visibility() {
        let mut db = Db::open_in_memory().unwrap();
        let id = db.add_server(&Server::default()).unwrap();
        let track = Track {
            server: id,
            id: "t1".into(),
            title: "Song".into(),
            genre: Some("Rock".into()),
            ..Default::default()
        };
        db.replace_library(id, &[], &[], std::slice::from_ref(&track))
            .unwrap();
        assert_eq!(db.tracks().unwrap(), vec![track]);
        assert_eq!(db.genres().unwrap(), vec![("Rock".to_string(), 1)]);
        assert!(db.synced_at(id).unwrap().is_some());
        db.forget_sync(id).unwrap();
        assert_eq!(db.synced_at(id).unwrap(), None);
        db.mark_synced(id).unwrap();
        assert!(db.synced_at(id).unwrap().is_some());
        db.set_rating(id, "t1", 4).unwrap();
        assert_eq!(db.tracks().unwrap()[0].user_rating, Some(4));
        db.set_rating(id, "t1", 0).unwrap();
        assert_eq!(db.tracks().unwrap()[0].user_rating, None);

        db.set_server_visible(id, false).unwrap();
        assert!(db.tracks().unwrap().is_empty());
    }

    #[test]
    fn a_new_address_keeps_the_library() {
        let mut db = Db::open_in_memory().unwrap();
        let mut server = Server {
            host: "http://old".into(),
            username: "me".into(),
            ..Server::default()
        };
        server.id = db.add_server(&server).unwrap();
        let track = |id: &str, genre: Option<&str>| Track {
            server: server.id,
            id: id.into(),
            genre: genre.map(Into::into),
            ..Track::default()
        };
        let tracks = [
            track("a", Some("Rock")),
            track("b", Some("Rock")),
            track("c", None),
        ];
        db.replace_library(server.id, &[], &[], &tracks).unwrap();
        db.set_download(&tracks[0], "x").unwrap();
        // Latin names outlive a sync that could not fetch them again.
        let names = Names {
            title: Some("A".into()),
            ..Names::default()
        };
        db.replace_romaji(server.id, &HashMap::from([("a".to_string(), names)]))
            .unwrap();
        db.replace_library(server.id, &[], &[], &tracks).unwrap();
        let kept = db.romaji().unwrap();
        assert_eq!(
            kept[&(server.id, "a".to_string())].title.as_deref(),
            Some("A")
        );
        server.host = "http://new".into();
        db.update_server(&server).unwrap();
        assert_eq!(db.servers().unwrap()[0].host, "http://new");
        let counts = db.counts(server.id).unwrap();
        assert_eq!((counts.tracks, counts.genres, counts.downloads), (3, 1, 1));
    }
}
