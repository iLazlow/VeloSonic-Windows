//! The library, servers and settings as one file. Passwords stay in the Credential Manager.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use rusqlite::types::Value as Cell;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::Value;

use crate::api::normalize_host;
use crate::db::Db;
use crate::models::Server;

const SETTINGS: &str = "settings.json";
const PLAYLIST_SORT: &str = "playlist_sort.json";
/// What else belongs into a backup. Waiting scrobbles do not: an older state would report
/// listens a second time.
const FILES: [&str; 7] = [
    SETTINGS,
    PLAYLIST_SORT,
    "queue.json",
    "queue_origin.json",
    "queue_history.json",
    "recent.json",
    "remote.json",
];

/// The tables, their columns after `server`, and which of those holds JSON.
const TABLES: [(&str, &[&str], usize); 5] = [
    ("artists", &["id", "name", "json"], 2),
    ("albums", &["id", "artist_id", "name", "json"], 3),
    (
        "tracks",
        &["id", "album_id", "artist_id", "title", "genre", "json"],
        5,
    ),
    ("romaji", &["id", "json"], 1),
    ("analysis", &["id", "json"], 1),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Not a backup of this app.
    Invalid,
    Failed(String),
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

type Result<T> = std::result::Result<T, Error>;

/// Writes everything to `target`; an existing file is only replaced by a complete one.
pub fn export(db: &Db, folder: &Path, target: &Path) -> Result<()> {
    let failed = |e: std::io::Error| Error::Failed(e.to_string());
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let temp = target.with_file_name(name);
    let _ = fs::remove_file(&temp);
    let write = || -> Result<()> {
        let path = temp
            .to_str()
            .ok_or_else(|| Error::Failed("unusable file name".into()))?;
        db.0.execute("VACUUM INTO ?1", [path])?;
        let copy = Connection::open(&temp)?;
        copy.execute_batch(
            "CREATE TABLE velosonic_backup(version INTEGER);
             INSERT INTO velosonic_backup VALUES (1);
             CREATE TABLE files(name TEXT PRIMARY KEY, data TEXT);",
        )?;
        for name in FILES {
            if let Ok(text) = fs::read_to_string(folder.join(name)) {
                copy.execute("INSERT INTO files VALUES (?1, ?2)", params![name, text])?;
            }
        }
        copy.close().map_err(|(_, e)| e)?;
        fs::rename(&temp, target).map_err(failed)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

fn open(source: &Path) -> Result<Connection> {
    let backup = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let version = backup.query_row("SELECT version FROM velosonic_backup", [], |r| {
        r.get::<_, i64>(0)
    });
    match version {
        Ok(1) => Ok(backup),
        _ => Err(Error::Invalid),
    }
}

/// Whether the file is a backup this version can read.
pub fn check(source: &Path) -> Result<()> {
    open(source).map(|_| ())
}

fn servers(db: &Connection) -> Result<Vec<(Server, Option<i64>)>> {
    let mut statement =
        db.prepare("SELECT id, name, host, username, visible, synced_at FROM servers ORDER BY id")?;
    let rows = statement.query_map([], |r| {
        let server = Server {
            id: r.get(0)?,
            name: r.get(1)?,
            host: r.get(2)?,
            username: r.get(3)?,
            visible: r.get(4)?,
        };
        Ok((server, r.get(5)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Which id each server of the backup gets here. Downloads and covers are filed under the id,
/// so a known account keeps its own, and the others get ones that were never in use.
fn new_ids(db: &Transaction, ours: &[Server], theirs: &[Server]) -> Result<HashMap<i64, i64>> {
    let used: Option<i64> = db
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'servers'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let known = ours.iter().chain(theirs).map(|s| s.id);
    let mut next = known.chain(used).max().unwrap_or(0) + 1;
    let mut taken = HashSet::new();
    let mut ids = HashMap::new();
    for server in theirs {
        let same = ours.iter().find(|s| {
            s.username == server.username
                && normalize_host(&s.host) == normalize_host(&server.host)
                && !taken.contains(&s.id)
        });
        let id = match same {
            Some(same) => same.id,
            None => {
                next += 1;
                next - 1
            }
        };
        taken.insert(id);
        ids.insert(server.id, id);
    }
    Ok(ids)
}

/// Rewrites the server ids: a `server` field, or a pair of server and item id.
fn renumber(value: &mut Value, ids: &HashMap<i64, i64>) {
    // An unknown server stays unknown instead of becoming somebody else's.
    let new = |old: i64| Value::from(ids.get(&old).copied().unwrap_or(0));
    match value {
        Value::Object(fields) => {
            for (name, field) in fields {
                match field.as_i64() {
                    Some(old) if name == "server" => *field = new(old),
                    _ => renumber(field, ids),
                }
            }
        }
        Value::Array(items) => {
            if let [server, Value::String(_)] = items.as_mut_slice()
                && let Some(old) = server.as_i64()
            {
                *server = new(old);
            } else {
                items.iter_mut().for_each(|item| renumber(item, ids));
            }
        }
        _ => {}
    }
}

/// The orders of playlists are filed under `server:id`.
fn renumber_keys(value: Value, ids: &HashMap<i64, i64>) -> Value {
    let Value::Object(fields) = value else {
        return value;
    };
    let fields = fields.into_iter().filter_map(|(key, value)| {
        let (server, id) = key.split_once(':')?;
        let server = ids.get(&server.parse().ok()?)?;
        Some((format!("{server}:{id}"), value))
    });
    Value::Object(fields.collect())
}

/// Replaces the servers, library and settings with those of the backup.
pub fn import(db: &mut Db, folder: &Path, downloads: &Path, source: &Path) -> Result<()> {
    let backup = open(source)?;
    let theirs = servers(&backup)?;
    let ours: Vec<Server> = servers(&db.0)?.into_iter().map(|s| s.0).collect();

    // Read before anything changes, so that a damaged file does no harm.
    let mut files: HashMap<String, Value> = HashMap::new();
    let mut statement = backup.prepare("SELECT name, data FROM files")?;
    let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (name, text) = row?;
        if let Ok(value) = serde_json::from_str(&text) {
            files.insert(name, value);
        }
    }

    let tx = db.0.transaction()?;
    let their_servers: Vec<Server> = theirs.iter().map(|s| s.0.clone()).collect();
    let ids = new_ids(&tx, &ours, &their_servers)?;

    tx.execute("DELETE FROM servers", [])?;
    for (server, synced_at) in &theirs {
        tx.execute(
            "INSERT INTO servers(id, name, host, username, visible, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                ids[&server.id],
                server.name,
                server.host,
                server.username,
                server.visible,
                synced_at
            ],
        )?;
    }
    for (table, columns, json) in TABLES {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
        // Backups of older versions do not have all of them.
        let there: bool = backup.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get(0),
        )?;
        if !there {
            continue;
        }
        let names = columns.join(", ");
        let places = "?, ".repeat(columns.len()) + "?";
        let mut read = backup.prepare(&format!("SELECT server, {names} FROM {table}"))?;
        let mut write = tx.prepare(&format!(
            "INSERT OR REPLACE INTO {table}(server, {names}) VALUES ({places})"
        ))?;
        let mut rows = read.query([])?;
        while let Some(row) = rows.next()? {
            let Some(&server) = ids.get(&row.get::<_, i64>(0)?) else {
                continue;
            };
            let mut cells = vec![Cell::Integer(server)];
            for i in 0..columns.len() {
                let mut cell: Cell = row.get(i + 1)?;
                if i == json
                    && let Cell::Text(text) = &cell
                {
                    let Ok(mut value) = serde_json::from_str(text) else {
                        return Err(Error::Invalid);
                    };
                    renumber(&mut value, &ids);
                    cell = Cell::Text(value.to_string());
                }
                cells.push(cell);
            }
            write.execute(params_from_iter(cells))?;
        }
    }
    // They are about the servers of before.
    tx.execute("DELETE FROM analysis_skips", [])?;
    // What is downloaded here counts, and from the backup only what is here as well. Paths
    // outside our folder are refused: the app would delete such a file some day.
    tx.execute(
        "DELETE FROM downloads WHERE server NOT IN (SELECT id FROM servers)",
        [],
    )?;
    let mut read = backup.prepare("SELECT server, id, path FROM downloads")?;
    let mut rows = read.query([])?;
    while let Some(row) = rows.next()? {
        let (server, id, path): (i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let file = Path::new(&path);
        if let Some(server) = ids.get(&server)
            && file.parent() == Some(downloads)
            && file.is_file()
        {
            tx.execute(
                "INSERT OR IGNORE INTO downloads VALUES (?1, ?2, ?3)",
                params![server, id, path],
            )?;
        }
    }
    tx.commit()?;

    for name in FILES {
        let path = folder.join(name);
        match files.remove(name) {
            Some(mut value) => {
                if name == PLAYLIST_SORT {
                    value = renumber_keys(value, &ids);
                } else if name != SETTINGS {
                    renumber(&mut value, &ids);
                }
                fs::write(path, value.to_string()).map_err(|e| Error::Failed(e.to_string()))?;
            }
            // Those here speak of servers that may be gone.
            None if name != SETTINGS => {
                let _ = fs::remove_file(path);
            }
            None => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{Features, Report};
    use crate::models::Track;

    fn server(host: &str) -> Server {
        Server {
            host: host.into(),
            username: "me".into(),
            ..Server::default()
        }
    }

    fn track(server: i64, id: &str) -> Track {
        Track {
            server,
            id: id.into(),
            title: id.to_uppercase(),
            ..Track::default()
        }
    }

    #[test]
    fn a_backup_moves_to_a_pc_with_other_servers() {
        let folder = std::env::temp_dir().join(format!("velosonic-backup-{}", std::process::id()));
        let (old, new) = (folder.join("old"), folder.join("new"));
        let downloads = new.join("downloads");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&downloads).unwrap();
        let file = |name: &str| {
            let path = downloads.join(name);
            fs::write(&path, "x").unwrap();
            path.to_string_lossy().into_owned()
        };

        // Server 1 is A there, and B is 2.
        let mut db = Db::open_in_memory().unwrap();
        for (host, id) in [("http://a", 1), ("http://b", 2)] {
            assert_eq!(db.add_server(&server(host)).unwrap(), id);
            db.replace_library(id, &[], &[], &[track(id, "s"), track(id, "t")])
                .unwrap();
        }
        let stray = folder.join("stray");
        fs::write(&stray, "x").unwrap();
        db.set_download(&track(2, "s"), &file("b-s.mp3")).unwrap();
        db.set_download(&track(1, "s"), &stray.to_string_lossy())
            .unwrap();
        db.set_download(&track(2, "t"), "C:\\gone.mp3").unwrap();
        fs::write(old.join(SETTINGS), r#"{"volume":0.25}"#).unwrap();
        fs::write(old.join(PLAYLIST_SORT), r#"{"1:p":1,"2:p":2}"#).unwrap();
        fs::write(old.join("queue.json"), r#"[1,[{"server":2,"id":"s"}]]"#).unwrap();
        fs::write(
            old.join("queue_history.json"),
            r#"[{"cover":[1,"c"],"index":1,"songs":[[2,"s"]]}]"#,
        )
        .unwrap();
        let sound = Features {
            bpm: 120.5,
            ..Features::default()
        };
        db.add_analysis(&Report {
            done: vec![((2, "s".into()), sound)],
            unusable: vec![((2, "t".into()), "odd".into())],
            ..Report::default()
        })
        .unwrap();
        let target = folder.join("Sicherung ü.db");
        fs::write(&target, "older").unwrap();
        export(&db, &old, &target).unwrap();
        check(&target).unwrap();

        // Here B is 1, and 2 was a server that has been deleted.
        let mut db = Db::open_in_memory().unwrap();
        db.add_server(&server("http://b/")).unwrap();
        let gone = db.add_server(&server("http://c")).unwrap();
        db.delete_server(gone).unwrap();
        db.replace_library(1, &[], &[], &[track(1, "other")])
            .unwrap();
        db.set_download(&track(1, "t"), &file("1-t.mp3")).unwrap();
        fs::write(new.join("recent.json"), "[]").unwrap();
        import(&mut db, &new, &downloads, &target).unwrap();

        let found: Vec<(i64, String)> = db
            .servers()
            .unwrap()
            .into_iter()
            .map(|s| (s.id, s.host))
            .collect();
        assert_eq!(found, [(1, "http://b".into()), (3, "http://a".into())]);
        let mut songs: Vec<(i64, String)> = db
            .tracks()
            .unwrap()
            .into_iter()
            .map(|t| (t.server, t.id))
            .collect();
        songs.sort();
        let pair = |server, id: &str| (server, id.to_string());
        assert_eq!(
            songs,
            [pair(1, "s"), pair(1, "t"), pair(3, "s"), pair(3, "t")]
        );
        let kept = |t: &Track| db.download_path(t).unwrap();
        assert!(kept(&track(1, "s")).unwrap().ends_with("b-s.mp3"));
        assert!(kept(&track(1, "t")).unwrap().ends_with("1-t.mp3"));
        assert_eq!(kept(&track(3, "s")), None);

        let read = |name: &str| -> Value {
            serde_json::from_str(&fs::read_to_string(new.join(name)).unwrap()).unwrap()
        };
        assert_eq!(read(SETTINGS)["volume"], 0.25);
        assert_eq!(read(PLAYLIST_SORT), serde_json::json!({"3:p":1,"1:p":2}));
        assert_eq!(
            read("queue.json"),
            serde_json::json!([1, [{"server":1,"id":"s"}]])
        );
        assert_eq!(
            read("queue_history.json"),
            serde_json::json!([{"cover":[3,"c"],"index":1,"songs":[[1,"s"]]}])
        );
        assert!(!new.join("recent.json").exists());
        assert_eq!(
            db.analysis().unwrap(),
            HashMap::from([(pair(1, "s"), sound)])
        );
        assert!(db.analysis_skips().unwrap().is_empty());

        // Backups from before the analysis have no table for it.
        let backup = Connection::open(&target).unwrap();
        backup
            .execute_batch("DROP TABLE analysis; DROP TABLE analysis_skips;")
            .unwrap();
        backup.close().unwrap();
        check(&target).unwrap();
        import(&mut db, &new, &downloads, &target).unwrap();
        assert_eq!(db.tracks().unwrap().len(), 4);

        // Anything else changes nothing.
        fs::write(&target, "no database").unwrap();
        assert!(check(&target).is_err());
        assert!(import(&mut db, &new, &downloads, &target).is_err());
        assert_eq!(db.tracks().unwrap().len(), 4);
        drop(db);
        fs::remove_dir_all(&folder).unwrap();
    }
}
