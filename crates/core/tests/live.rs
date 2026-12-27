//! Checks the client against a real server, using a throwaway account.
//!
//! `VELOSONIC_TEST_LOGIN` points to a file with `Address=`, `Username=` and `Password=` lines.
//! Everything the test changes on the server it changes back.
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use velosonic_core::analysis::{self, Outcome, analyze};
use velosonic_core::api::Client;
use velosonic_core::audio::{Command, Engine, Event, Source, playable};
use velosonic_core::db::Db;
use velosonic_core::lyrics_sync::{self, Job};
use velosonic_core::models::{Server, Track};
use velosonic_core::net::{Fetched, download_song};
use velosonic_core::playlist_adds::{self, PlaylistAdd};
use velosonic_core::settings::Settings;
use velosonic_core::{kept, log, sync};

pub fn login() -> (Server, String) {
    let path = std::env::var("VELOSONIC_TEST_LOGIN").expect("VELOSONIC_TEST_LOGIN");
    let text = std::fs::read_to_string(path).unwrap();
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("{key} missing"))
            .to_string()
    };
    let server = Server {
        id: 1,
        name: "live".into(),
        host: get("Address"),
        username: get("Username"),
        visible: true,
    };
    (server, get("Password"))
}

fn report<T>(
    what: &str,
    result: velosonic_core::api::Result<T>,
    size: impl Fn(&T) -> usize,
) -> Option<T> {
    match result {
        Ok(value) => {
            println!("ok   {what}: {}", size(&value));
            Some(value)
        }
        Err(e) => {
            println!("FAIL {what}: {e}");
            None
        }
    }
}

#[test]
#[ignore = "needs a real server"]
fn live_server() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let info = client.ping().expect("ping");
    println!("server: {:?} {:?}", info.server_type, info.version);
    assert!(
        Client::new(&server, "wrong password").ping().is_err(),
        "a wrong password must be rejected"
    );

    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    let started = Instant::now();
    let count = sync::sync(&client, &mut db, &|_, _| {}).expect("sync");
    println!("ok   sync: {count} tracks in {:?}", started.elapsed());
    let tracks = db.tracks().unwrap();
    let albums = db.albums().unwrap();
    let artists = db.artists().unwrap();
    println!("     {} artists, {} albums", artists.len(), albums.len());
    assert_eq!(tracks.len(), count, "tracks lost between sync and database");

    let mut suffixes = BTreeMap::<String, usize>::new();
    for t in &tracks {
        *suffixes
            .entry(t.suffix.clone().unwrap_or_default())
            .or_default() += 1;
    }
    println!("     formats: {suffixes:?}");
    let artist_ids: std::collections::HashSet<_> = artists.iter().map(|a| &a.id).collect();
    println!(
        "     albums whose artist is not in the artist list: {}",
        albums
            .iter()
            .filter(|a| a
                .artist_id
                .as_ref()
                .is_none_or(|id| !artist_ids.contains(id)))
            .count()
    );
    println!(
        "     tracks without album / cover / duration / replay gain: {} / {} / {} / {}",
        tracks.iter().filter(|t| t.album_id.is_none()).count(),
        tracks.iter().filter(|t| t.cover_art.is_none()).count(),
        tracks.iter().filter(|t| t.duration == 0).count(),
        tracks.iter().filter(|t| t.replay_gain.is_none()).count(),
    );

    for kind in ["newest", "recent", "frequent", "random"] {
        report(kind, client.album_list(kind, 20, 0), Vec::len);
    }
    report("starred", client.starred(), |s| s.tracks.len());
    report("radio", client.radio_stations(), Vec::len);
    let lists = report("playlists", client.playlists(), Vec::len).unwrap_or_default();
    if let Some(list) = lists.first() {
        report("playlist", client.playlist(&list.id), |p| p.entry.len());
    }
    let album = &albums[0];
    report("album", client.album(&album.id), |a| a.1.len());
    if let Some(id) = &album.artist_id {
        report("artist albums", client.artist_albums(id), Vec::len);
    }
    report("similar", client.similar_songs(&tracks[0].id, 5), Vec::len);

    let mut with_lyrics = 0;
    let mut synced = 0;
    for t in tracks.iter().step_by((tracks.len() / 40).max(1)) {
        match client.lyrics(&t.id) {
            Ok(l) => {
                with_lyrics += usize::from(!l.lines.is_empty());
                synced += usize::from(l.synced);
            }
            Err(e) => {
                println!("FAIL lyrics: {e}");
                break;
            }
        }
    }
    println!("ok   lyrics sample: {with_lyrics} with text, {synced} synced");

    // Writes, all undone again.
    let track = &tracks[0];
    let was_starred = track.starred.is_some();
    if !was_starred {
        client.set_star("id", &track.id, true).expect("star");
        let stars = client.starred().unwrap();
        assert!(stars.tracks.iter().any(|t| t.id == track.id));
        client.set_star("id", &track.id, false).expect("unstar");
        println!("ok   star / unstar");
    }
    let name = "VeloSonic Selbsttest";
    client.create_playlist(name).expect("create playlist");
    let created = client
        .playlists()
        .unwrap()
        .into_iter()
        .find(|p| p.name == name && p.owner.as_deref() == Some(server.username.as_str()))
        .expect("new playlist is listed");
    let added = client
        .add_to_playlist(&created.id, &[&tracks[0].id])
        .and_then(|()| client.add_to_playlist(&created.id, &[&tracks[1].id]))
        .and_then(|()| client.remove_from_playlist(&created.id, 0))
        .and_then(|()| client.playlist(&created.id));
    client
        .delete_playlist(&created.id)
        .expect("delete playlist");
    let entries = added.expect("edit playlist").entry;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, tracks[1].id);
    println!("ok   playlist create / add / remove / delete");
}

/// Plays one track of every format in the library and every radio station, silently.
#[test]
#[ignore = "needs a real server and an audio device"]
fn live_playback() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    sync::sync(&client, &mut db, &|_, _| {}).expect("sync");
    let tracks = db.tracks().unwrap();

    let (engine, events) = Engine::start();
    engine.send(Command::Volume(0.0));
    let mut failures = Vec::new();

    let mut picks = BTreeMap::new();
    for t in tracks.iter().filter(|t| t.duration > 90) {
        picks
            .entry(t.suffix.clone().unwrap_or_default())
            .or_insert(t);
    }
    // The largest file is the hardest case for seeking while it still downloads.
    if let Some(longest) = tracks.iter().max_by_key(|t| t.duration) {
        picks.insert("longest".into(), longest);
    }
    for (label, track) in &picks {
        let format = (!playable(track.suffix.as_deref())).then_some("mp3");
        let source = Source::Stream(client.stream_url(&track.id, format, None), None);
        let what = format!(
            "{label} ({:?}, {} s, {:?} kbps)",
            track.suffix, track.duration, track.bit_rate
        );
        let target = f64::from(track.duration) * 0.7;
        let outcome = start(&engine, &events, source).and_then(|first| {
            engine.send(Command::Seek(target));
            let seek = until(
                &events,
                60,
                |e| matches!(e, Event::Position(p) if *p > target + 0.5 && *p < target + 5.0),
            )?;
            engine.send(Command::Seek(5.0));
            let back = until(
                &events,
                20,
                |e| matches!(e, Event::Position(p) if *p > 5.5 && *p < 10.0),
            )?;
            Ok(format!(
                "start {first:.1?}, seek {seek:.1?}, back {back:.1?}"
            ))
        });
        match outcome {
            Ok(times) => println!("ok   {what}: {times}"),
            Err(e) => {
                println!("FAIL {what}: {e}");
                failures.push(what);
            }
        }
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
    }

    for station in client.radio_stations().unwrap() {
        let source = Source::Radio(station.stream_url.clone());
        match start(&engine, &events, source) {
            Ok(first) => println!("ok   radio {}: start {first:.1?}", station.name),
            Err(e) => println!("FAIL radio {} ({}): {e}", station.name, station.stream_url),
        }
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// Waits for a matching event and says how long it took.
fn until(
    events: &Receiver<Event>,
    secs: u64,
    wanted: impl Fn(&Event) -> bool,
) -> Result<Duration, String> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(secs) {
        match events.recv_timeout(Duration::from_millis(100)) {
            Ok(e) if wanted(&e) => return Ok(started.elapsed()),
            Ok(Event::Error(e)) => return Err(e),
            _ => {}
        }
    }
    Err(format!("nothing after {secs} s"))
}

fn start(engine: &Engine, events: &Receiver<Event>, source: Source) -> Result<Duration, String> {
    engine.send(Command::Load {
        source,
        fallback: None,
        gain: 1.0,
        play: true,
        start: 0.0,
    });
    until(events, 30, |e| matches!(e, Event::Position(p) if *p > 0.5))
}

/// Saves a queue, reads it back and leaves the server without one.
#[test]
#[ignore = "needs a real server; overwrites the account's saved queue"]
fn live_play_queue() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(50_000, 0).expect("songs");
    for count in [3, songs.len()] {
        let ids: Vec<&str> = songs[..count].iter().map(|s| s.id.as_str()).collect();
        client
            .save_play_queue(&ids, Some(ids[1]), 4200)
            .expect("save");
        let saved = client.play_queue().expect("read").expect("a queue");
        assert_eq!((saved.entry.len(), saved.index()), (count.min(5000), 1));
        assert_eq!(saved.position, 4200);
        println!("ok   play queue of {count} songs");
    }
    client.save_play_queue(&[], None, 0).expect("clear");
    assert!(client.play_queue().expect("read").is_none());
}

/// Rates a song that has no rating yet and takes the rating away again.
#[test]
#[ignore = "needs a real server"]
fn live_rating() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(200, 0).expect("songs");
    let song = songs
        .iter()
        .find(|s| s.album_id.is_some() && s.user_rating.unwrap_or(0) == 0)
        .expect("a song without a rating");
    let rating = || {
        let album = client.album(song.album_id.as_ref().unwrap()).unwrap();
        let found = album.1.into_iter().find(|s| s.id == song.id).unwrap();
        found.user_rating.unwrap_or(0)
    };
    client.set_rating(&song.id, 4).expect("rate");
    let rated = rating();
    client.set_rating(&song.id, 0).expect("take back");
    assert_eq!((rated, rating()), (4, 0));
    println!("ok   rating set and taken away");
}

/// Downloads a song in every quality of the settings and plays the files, silently.
#[test]
#[ignore = "needs a real server and an audio device"]
fn live_download_qualities() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(500, 0).expect("songs");
    let song = songs
        .iter()
        .find(|s| s.suffix.as_deref() == Some("flac") && (120..300).contains(&s.duration))
        .expect("a FLAC song");
    let (engine, events) = Engine::start();
    engine.send(Command::Volume(0.0));
    let folder = std::env::temp_dir().join(format!("velosonic-quality-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut failures = Vec::new();
    for (format, suffix, kbps) in [
        ("raw", "flac", None),
        ("mp3", "mp3", Some(320)),
        ("mp3", "mp3", Some(128)),
        ("aac", "aac", Some(256)),
    ] {
        let file = folder.join(format!("song-{}.{suffix}", kbps.unwrap_or(0)));
        let url = client.stream_url(&song.id, Some(format), kbps);
        velosonic_core::net::download(&url, &file).expect("download");
        let size = std::fs::metadata(&file).unwrap().len();
        let target = f64::from(song.duration) * 0.7;
        let outcome = start(&engine, &events, Source::File(file)).and_then(|_| {
            engine.send(Command::Seek(target));
            until(
                &events,
                20,
                |e| matches!(e, Event::Position(p) if *p > target + 0.5 && *p < target + 5.0),
            )
        });
        let real = size * 8 / 1000 / u64::from(song.duration);
        println!("{format} {kbps:?}: {size} bytes, {real} kbps, {outcome:?}");
        if outcome.is_err() {
            failures.push((format, kbps));
        }
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
    }
    drop(engine);
    let _ = std::fs::remove_dir_all(folder);
    assert!(failures.is_empty(), "{failures:?}");
}

/// Formats a server need not know: the player goes on with MP3 then, as the app asks it to.
#[test]
#[ignore = "needs a real server and an audio device"]
fn live_other_formats() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(500, 0).expect("songs");
    let song = songs
        .iter()
        .find(|s| s.suffix.as_deref() == Some("flac") && (120..300).contains(&s.duration))
        .expect("a FLAC song");
    let (engine, events) = Engine::start();
    engine.send(Command::Volume(0.0));
    let mut failures = Vec::new();
    for format in ["m4a", "ogg", "flac", "wav"] {
        let url = |format, kbps| client.stream_url(&song.id, Some(format), Some(kbps));
        let direct = start(&engine, &events, Source::Stream(url(format, 480), None));
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
        engine.send(Command::Load {
            source: Source::Stream(url(format, 480), None),
            fallback: Some(Source::Stream(url("mp3", 320), None)),
            gain: 1.0,
            play: true,
            start: 0.0,
        });
        let played = until(&events, 20, |e| matches!(e, Event::Position(p) if *p > 0.5));
        println!("{format}: alone {direct:?}, with MP3 behind it {played:?}");
        let folder = std::env::temp_dir().join(format!("velosonic-other-{}", std::process::id()));
        let fetched = |format, kbps| Fetched {
            url: url(format, kbps),
            file: folder.join(format!("song.{format}")),
        };
        let file = download_song(
            fetched(format, 480),
            Some(fetched("mp3", 320)),
            &AtomicBool::new(false),
            &mut |_, _| {},
        );
        let kept = std::fs::read_dir(&folder).map_or(0, Iterator::count);
        let good = file
            .as_ref()
            .is_ok_and(|f| velosonic_core::audio::check(f).is_ok());
        println!(
            "  downloaded {:?}",
            file.map(|f| f.extension().map(|e| e.to_owned()))
        );
        let _ = std::fs::remove_dir_all(&folder);
        if played.is_err() || !good || kept != 1 {
            failures.push(format);
        }
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// Jumps far into the longest song of each kind while it has only begun to load, silently.
#[test]
#[ignore = "needs a real server and an audio device"]
fn live_far_jumps() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(50_000, 0).expect("songs");
    let (engine, events) = Engine::start();
    engine.send(Command::Volume(0.0));
    let mut failures = Vec::new();
    for suffix in ["mp3", "flac", "wav", "m4a"] {
        let Some(song) = songs
            .iter()
            .filter(|s| s.suffix.as_deref() == Some(suffix))
            .max_by_key(|s| s.duration)
        else {
            continue;
        };
        let source = Source::Stream(client.stream_url(&song.id, None, None), None);
        let first = start(&engine, &events, source);
        for part in [0.7, 0.2, 0.95] {
            let target = f64::from(song.duration) * part;
            engine.send(Command::Seek(target));
            let took = until(
                &events,
                30,
                |e| matches!(e, Event::Position(p) if *p > target + 0.3 && *p < target + 5.0),
            );
            println!(
                "{suffix} {} s, start {first:.1?}, to {part}: {took:.1?}",
                song.duration
            );
            if took.is_err() {
                failures.push((suffix, part));
            }
        }
        engine.send(Command::Stop);
        while events.recv_timeout(Duration::from_millis(300)).is_ok() {}
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "needs a real server"]
fn live_smart_playlists_and_import() {
    use velosonic_core::import::{Index, parse_csv};
    use velosonic_core::smart::{Criteria, Rule, Value};

    let (server, password) = login();
    let client = Client::new(&server, &password);
    let smart = |id: &str| client.playlist(id).unwrap();
    let mut made: Vec<String> = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut criteria = Criteria::default();
        let first = criteria.rules[0].0;
        let rule = criteria.rule(first).unwrap();
        rule.set_value(Value::Text("love".into()));
        criteria.limit = Some(7);
        let id = client
            .create_smart_playlist(&password, "VeloSonic test smart", false, &criteria.json())
            .unwrap();
        made.push(id.clone());
        let list = smart(&id);
        assert_eq!((list.entry.len(), list.readonly), (7, Some(true)));
        assert!(
            list.entry
                .iter()
                .all(|t| t.title.to_lowercase().contains("love"))
        );

        let mut read = Criteria::read(&client.smart_rules(&password, &id).unwrap()).unwrap();
        assert_eq!(read, criteria);
        let rule = read.rule(0).unwrap();
        rule.set_field(5, "2026-01-01");
        rule.set_operator(4, "2026-01-01");
        rule.set_value(Value::Range(Some(2000.0), Some(2002.0)));
        assert!(matches!(rule, Rule::Known { .. }));
        client
            .update_smart_playlist(
                &password,
                &id,
                "VeloSonic test smart 2",
                false,
                &read.json(),
            )
            .unwrap();
        let list = smart(&id);
        assert_eq!(list.name, "VeloSonic test smart 2");
        assert!(
            list.entry
                .iter()
                .all(|t| (2000..=2002).contains(&t.year.unwrap()))
        );
        client.delete_playlist(&id).unwrap();
        made.clear();
        assert!(client.playlists().unwrap().iter().all(|p| p.id != id));

        // More songs than one request carries, through a CSV file and back.
        let library = client.all_songs(2000, 0).unwrap();
        let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut csv = String::from("Track Name,Artist Name(s),Album Name,Duration (ms)\n");
        for t in &library[..450] {
            let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
            let album = t.album.as_deref().unwrap_or("");
            csv.push_str(&format!(
                "{},{},{},{}\n",
                quoted(&t.title),
                quoted(&artists.join(";")),
                quoted(album),
                t.duration * 1000
            ));
        }
        let source = parse_csv(csv.as_bytes(), "VeloSonic test import".into()).unwrap();
        let start = Instant::now();
        let index = Index::new(library.iter());
        let found: Vec<_> = source.tracks.iter().map(|t| index.find(t)).collect();
        let right = found
            .iter()
            .zip(&library)
            .filter(|(f, t)| f.is_some_and(|f| f.id == t.id))
            .count();
        println!(
            "{} of {} found, {right} the very same file, {:?}",
            found.iter().flatten().count(),
            source.tracks.len(),
            start.elapsed()
        );
        assert!(right > 420);
        let ids: Vec<&str> = library[..450].iter().map(|t| t.id.as_str()).collect();
        let entries = |id: &str| -> Vec<String> {
            let list = client.playlist(id).unwrap();
            list.entry.into_iter().map(|t| t.id).collect()
        };
        let id = client.write_playlist(None, &source.name, &ids).unwrap();
        made.push(id.clone());
        assert_eq!(entries(&id), ids);
        let turned: Vec<&str> = ids.iter().rev().take(401).copied().collect();
        let same = client
            .write_playlist(Some(&id), &source.name, &turned)
            .unwrap();
        assert_eq!(same, id);
        assert_eq!(entries(&id), turned);
    }));
    for id in made {
        client.delete_playlist(&id).unwrap();
    }
    assert!(
        client
            .playlists()
            .unwrap()
            .iter()
            .all(|p| !p.name.starts_with("VeloSonic test"))
    );
    result.unwrap();
}

#[test]
#[ignore = "needs a real server"]
fn live_shares_and_server_state() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    println!("admin: {}", client.is_admin().unwrap());
    println!("scan: {:?}", client.scan_status().unwrap());
    println!("playing: {}", client.now_playing().unwrap().len());

    let before = client.shares().unwrap().len();
    let song = client.all_songs(1, 0).unwrap().remove(0);
    let tomorrow = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        + 86_400_000;
    let mut made = Vec::new();
    let mut lists = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for (expires, downloads) in [(Some(tomorrow), true), (None, false)] {
            let share = client
                .create_share(&password, &song.id, "VeloSonic test", expires, downloads)
                .unwrap();
            made.push(share.id.clone());
            assert!(share.url.starts_with("http"));
            assert_eq!(share.title(), song.title);
            let all = client.shares().unwrap();
            let kept = all.iter().find(|s| s.id == share.id).unwrap();
            assert_eq!(kept.description.as_deref(), Some("VeloSonic test"));
            let until = kept
                .expires
                .as_deref()
                .and_then(velosonic_core::models::unix_millis);
            println!("expires: {:?}", kept.expires.as_deref().map(|e| &e[..10]));
            if let Some(expires) = expires {
                assert!((until.unwrap() - expires).abs() < 1000);
            }
        }
        let album = song.album_id.clone().unwrap();
        let artist = song.artist_id.clone().unwrap();
        let list = client
            .write_playlist(None, "VeloSonic test share", &[&song.id])
            .unwrap();
        lists.push(list.clone());
        for id in [album, artist, list] {
            let share = client
                .create_share(&password, &id, "", None, false)
                .unwrap();
            made.push(share.id.clone());
            let all = client.shares().unwrap();
            let kept = all.iter().find(|s| s.id == share.id).unwrap();
            assert!(!kept.title().is_empty());
        }
    }));
    for id in lists {
        client.delete_playlist(&id).unwrap();
    }
    for id in made {
        client.delete_share(&id).unwrap();
    }
    assert_eq!(client.shares().unwrap().len(), before);
    result.unwrap();
}

#[test]
#[ignore = "needs a real server"]
fn live_romaji() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let start = Instant::now();
    let names = client.romaji(&password).unwrap();
    let count = |pick: fn(&velosonic_core::romaji::Names) -> bool| {
        names.values().filter(|n| pick(n)).count()
    };
    println!(
        "{} songs in {:?}: {} titles, {} artists, {} albums",
        names.len(),
        start.elapsed(),
        count(|n| n.title.is_some()),
        count(|n| !n.artists.is_empty()),
        count(|n| n.album.is_some())
    );
    assert!(client.romaji("wrong password").is_err());
    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    sync::romaji(&client, &password, &mut db);
    assert_eq!(db.romaji().unwrap().len(), names.len());
}

#[test]
#[ignore = "asks the public artwork service"]
fn live_animated_cover() {
    use velosonic_core::artwork::*;
    let song = |album: &str| Song {
        artist: "Taylor Swift".into(),
        album: album.into(),
        title: "Lavender Haze".into(),
        isrc: String::new(),
    };
    let url = find(DEFAULT_API, &song("Midnights")).unwrap().unwrap();
    let target = std::env::temp_dir().join(format!("velosonic-video-{}.mp4", std::process::id()));
    download(&url, &target).unwrap();
    let bytes = std::fs::read(&target).unwrap();
    std::fs::remove_file(&target).unwrap();
    println!("{} bytes", bytes.len());
    assert_eq!(&bytes[4..8], b"ftyp");
    let nothing = Song {
        artist: "Nobody Qwxyz".into(),
        album: "Nothing Qwxyz".into(),
        title: "None Qwxyz".into(),
        isrc: String::new(),
    };
    assert_eq!(find(DEFAULT_API, &nothing).unwrap(), None);
}

#[test]
#[ignore = "needs a real server"]
fn live_backup() {
    use velosonic_core::backup;
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let folder = std::env::temp_dir().join(format!("velosonic-live-{}", std::process::id()));
    let downloads = folder.join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    sync::sync(&client, &mut db, &|_, _| {}).unwrap();
    let file = folder.join("backup.db");
    let start = Instant::now();
    backup::export(&db, &folder, &file).unwrap();
    println!(
        "exported {} bytes in {:?}",
        std::fs::metadata(&file).unwrap().len(),
        start.elapsed()
    );
    // Holds the account name, but never the password.
    let bytes = std::fs::read(&file).unwrap();
    assert!(
        !bytes
            .windows(password.len())
            .any(|w| w == password.as_bytes())
    );
    let mut other = Db::open_in_memory().unwrap();
    // The same account, so everything keeps its number.
    other.add_server(&server).unwrap();
    let start = Instant::now();
    backup::import(&mut other, &folder, &downloads, &file).unwrap();
    println!("imported in {:?}", start.elapsed());
    assert_eq!(other.tracks().unwrap(), db.tracks().unwrap());
    assert_eq!(other.albums().unwrap(), db.albums().unwrap());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Fetches pieces of a few well-known songs. Whether the numbers are right is for the reader.
#[test]
#[ignore = "needs a real server"]
fn live_analysis() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    sync::sync(&client, &mut db, &|_, _| {}).expect("sync");
    let tracks = db.tracks().unwrap();
    let mut found = Vec::new();
    for (artist, title, facts) in [
        ("Billie Eilish", "bad guy", "135, Gm"),
        ("The Weeknd", "Blinding Lights", "171, Fm"),
        ("Michael Jackson", "Billie Jean", "117, F#m"),
        ("Adele", "Rolling in the Deep", "105, Cm"),
        ("Adele", "Someone Like You", "68, A"),
    ] {
        let hit = tracks
            .iter()
            .find(|t| t.title.eq_ignore_ascii_case(title) && t.artist.contains(artist));
        found.extend(hit.map(|track| (track.clone(), facts)));
    }
    let job = |track: Track| analysis::Job {
        track,
        local: None,
        client: Some(client.clone()),
    };
    for (track, facts) in found {
        let name = format!("{} – {}", track.artist, track.title);
        let started = Instant::now();
        let outcome = analyze(&job(track), || None);
        println!("{name}: expected {facts}; {:?}", started.elapsed());
        match outcome {
            Outcome::Done(f) => println!("    {f:?} {:?}", f.key.map(|k| k.name())),
            other => panic!("{other:?}"),
        }
    }
    let nothing = Track {
        id: "does-not-exist".into(),
        ..Track::default()
    };
    let outcome = analyze(&job(nothing), || None);
    println!("{outcome:?}");
    assert!(matches!(outcome, Outcome::Unusable(_)));
}

/// What a log of real requests gives away. Needs `VELOSONIC_DATA_DIR`, where it writes.
#[test]
#[ignore = "needs a real server"]
fn live_log() {
    std::env::var("VELOSONIC_DATA_DIR").expect("VELOSONIC_DATA_DIR");
    let settings = Settings {
        log: true,
        log_radiant: true,
        ..Settings::default()
    };
    log::configure(&settings);
    let (server, password) = login();
    let client = Client::new(&server, &password);
    client.ping().unwrap();
    let song = client.all_songs(1, 0).unwrap().remove(0);
    let stream = client.stream_url(&song.id, Some("mp3"), Some(128));
    velosonic_core::net::fetch_part(&stream, 1000).unwrap();
    let _ = Client::new(&server, "wrong password").ping();
    let _ = velosonic_core::providers::radiant(&song, None, Default::default());
    let gone = Server {
        host: "https://nowhere.invalid:1234".into(),
        ..server.clone()
    };
    let error = Client::new(&gone, &password).ping().unwrap_err();
    log::write(|| format!("[Notice] {error}"));
    // The hooks see it as well.
    log::watch_panics();
    let _ = std::thread::spawn(|| panic!("on purpose")).join();
    log::configure(&Settings::default());
    log::write(|| "after the end".into());

    let sessions = log::sessions();
    let lines = log::read(&sessions[0].name);
    let host = server.host.split("://").last().unwrap();
    let name = host.split([':', '/']).next().unwrap();
    let token = stream
        .split("t=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    for line in &lines {
        for secret in [name, &server.username, &password, token, "nowhere.invalid"] {
            assert!(!line.contains(secret), "a secret got into the log");
        }
        println!("{line}");
    }
    let count = |what: &str| lines.iter().filter(|l| l.contains(what)).count();
    assert!(count("[HTTP]") >= 5 && count("[Radiant]") == 1);
    assert_eq!((count("[Panic]"), count("after the end")), (1, 0));
    log::clear();
    assert!(log::sessions().is_empty());
}

/// Only reads: the details of a song, and which songs of a playlist are missing here.
#[test]
#[ignore = "needs a real server"]
fn live_song_and_kept_playlists() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let playlists = client.playlists().unwrap();
    let small = |p: &&velosonic_core::models::Playlist| (3..500).contains(&p.song_count);
    let known = playlists.iter().find(small).expect("a playlist");
    let playlist = client.playlist(&known.id).unwrap();
    let song = client.song(&playlist.entry[0].id).unwrap();
    let mut fields: Vec<&String> = song.as_object().unwrap().keys().collect();
    fields.sort();
    println!("{fields:?}");
    assert_eq!(song["title"].as_str(), Some(&*playlist.entry[0].title));

    let key = |id: &str| (server.id, id.to_string());
    let mut have: HashSet<_> = playlist.entry.iter().map(|t| key(&t.id)).collect();
    let songs = have.len();
    let check = |kept: &HashSet<_>, have: &HashSet<_>| {
        let cached = |k: &(i64, String)| (k.1 == known.id).then(|| playlist.clone());
        kept::check(kept, &playlists, have, cached, |_| Some(client.clone()))
    };
    let found = check(&HashSet::new(), &have);
    assert_eq!(found.completed, [key(&known.id)]);
    assert!(found.missing.is_empty() && found.error.is_none());
    have.remove(&key(&playlist.entry[0].id));
    let found = check(&HashSet::from([key(&known.id), key("no-such-id")]), &have);
    println!(
        "{songs} songs, gone {}, error {:?}",
        found.gone.len(),
        found.error
    );
    assert_eq!(found.missing.len(), 1);
    assert_eq!(found.missing[0].id, playlist.entry[0].id);
    assert_eq!(found.gone.len(), 1);
}

#[test]
#[ignore = "needs a real server"]
fn live_playlist_cover() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(40, 0).expect("songs");
    let song = &songs[0];
    let folder = std::env::temp_dir().join("velosonic-cover-test");
    std::fs::create_dir_all(&folder).unwrap();
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(600, 600, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let jpeg = jpeg.into_inner();

    let id = client
        .write_playlist(None, "VeloSonic cover test", &[&song.id])
        .expect("playlist");
    let cover = || {
        let playlists = client.playlists().expect("playlists");
        let found = playlists.into_iter().find(|p| p.id == id);
        found.and_then(|p| p.cover_art).unwrap_or_default()
    };
    let before = cover();
    let load = |id: &str, name: &str| {
        let path = folder.join(name);
        velosonic_core::net::download(&client.cover_url(id, 320), &path)
            .map(|()| std::fs::read(&path).unwrap())
    };
    let old = load(&before, "old");
    let sent = client.upload_playlist_image(&id, &password, &jpeg);
    let after = cover();
    let new = load(&after, "new");
    client.delete_playlist(&id).expect("delete");
    let _ = std::fs::remove_dir_all(&folder);
    println!("upload: {sent:?}\ncover id: {before} -> {after}");
    println!(
        "sizes: {:?} -> {:?}",
        old.as_ref().map(Vec::len),
        new.as_ref().map(Vec::len)
    );
    sent.expect("upload");
    // The server may be too busy to deliver pictures; that says nothing about the upload.
    if let (Ok(old), Ok(new)) = (old, new) {
        assert_ne!(old, new, "the cover stays the same");
    }
}

/// Creates a playlist, adds waiting songs to it and deletes it again.
#[test]
#[ignore = "needs a server login"]
fn live_playlist_adds() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(3, 0).expect("songs");
    let add = |playlist: &str, song: usize| PlaylistAdd {
        server: client.server,
        playlist: playlist.into(),
        song: songs[song].id.clone(),
    };
    let id = client
        .write_playlist(None, "VeloSonic waiting test", &[&songs[0].id])
        .expect("playlist");
    // The first arrived already; the other playlist does not exist.
    let waiting = [add(&id, 0), add("gone", 1), add(&id, 1), add(&id, 2)];
    let flushed = playlist_adds::flush(&client, &waiting);
    let again = playlist_adds::flush(&client, &waiting);
    let found = client.playlist(&id);
    client.delete_playlist(&id).expect("delete");
    println!("refused: {:?}", flushed.refused);
    assert_eq!(flushed.finished.len(), 4);
    assert_eq!(again.finished.len(), 4);
    assert!(flushed.refused.is_some());
    let ids: Vec<String> = found.unwrap().entry.into_iter().map(|t| t.id).collect();
    let wanted: Vec<String> = songs.iter().take(3).map(|t| t.id.clone()).collect();
    assert_eq!(ids, wanted);
}

/// A sync for what is new, right after a complete one and after a few made-up differences.
#[test]
#[ignore = "needs a server login"]
fn live_update() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let mut db = Db::open_in_memory().unwrap();
    db.add_server(&server).unwrap();
    let quiet = |_, _| {};
    let started = Instant::now();
    assert!(sync::update(&client, &mut db, &quiet).expect("first"));
    println!("complete: {:?}", started.elapsed());
    let (artists, albums) = db.listed(1).unwrap();
    let tracks = db.tracks().unwrap();
    println!("{} albums, {} songs", albums.len(), tracks.len());

    let started = Instant::now();
    let changed = sync::update(&client, &mut db, &quiet).expect("second");
    println!("nothing new: {:?}", started.elapsed());
    assert!(!changed);

    // Two albums are missing, one has fewer songs, one is gone on the server.
    let mut old = albums.clone();
    let lost: Vec<String> = old.drain(..2).map(|a| a.id).collect();
    old[0].song_count = Some(0);
    let gone = velosonic_core::models::Album {
        id: "gone".into(),
        ..old[1].clone()
    };
    old.push(gone);
    let mut kept = tracks.clone();
    kept.retain(|t| t.album_id.as_ref().is_none_or(|a| !lost.contains(a)));
    db.replace_library(1, &artists, &old, &kept).unwrap();
    let started = Instant::now();
    assert!(sync::update(&client, &mut db, &quiet).expect("third"));
    println!("three albums: {:?}", started.elapsed());
    let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id.clone()).collect::<HashSet<_>>();
    assert_eq!(ids(&db.tracks().unwrap()), ids(&tracks));
    assert_eq!(db.albums().unwrap().len(), albums.len());
}

/// Lyrics of a small part of the library.
#[test]
#[ignore = "needs a server login"]
fn live_lyrics_sync() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let songs = client.all_songs(60, 0).expect("songs");
    let job = |t: &Track| Job {
        server: 1,
        id: t.id.clone(),
        title: t.title.clone(),
    };
    let mut jobs: Vec<Job> = songs.iter().map(job).collect();
    jobs.push(Job {
        id: "does-not-exist".into(),
        ..jobs[0].clone()
    });
    let started = Instant::now();
    let mut found = Vec::new();
    let end = lyrics_sync::run(
        jobs,
        || false,
        |j| client.lyrics(&j.id),
        |lot| found.extend(lot),
    );
    let with = found.iter().filter(|f| f.1.is_some()).count();
    println!(
        "{end:?}: {} songs, {with} with lyrics, {:?}",
        found.len(),
        started.elapsed()
    );
    assert_eq!(end, lyrics_sync::End::Finished);
    assert_eq!(found.len(), songs.len() + 1);
}

#[test]
#[ignore = "needs a server login"]
fn live_search() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let found = client.search("adele").expect("search");
    println!(
        "{} artists, {} albums, {} songs",
        found.artists.len(),
        found.albums.len(),
        found.tracks.len()
    );
    assert!(found.artists.iter().any(|a| a.name == "Adele"));
    assert!(found.tracks.iter().all(|t| t.server == client.server));
    let nothing = client.search("qzxqzxqzxqzx").expect("search");
    assert!(nothing.artists.is_empty() && nothing.tracks.is_empty());
    let playlists = client.playlists().expect("playlists");
    let dated = playlists.iter().filter(|p| p.created.is_some()).count();
    println!("{} playlists, {dated} with a date", playlists.len());
}

/// What the pages of an artist and an album ask for.
#[test]
#[ignore = "needs a server login"]
fn live_artist_page() {
    let (server, password) = login();
    let client = Client::new(&server, &password);
    let artists = client.artists().expect("artists");
    let artist = artists.iter().find(|a| a.name == "Adele").expect("Adele");
    let top = client.top_songs(&artist.name, 10).expect("top songs");
    let info = client.artist_info(&artist.id, 20).expect("info");
    println!(
        "{} top songs, {} similar artists, biography: {} bytes",
        top.len(),
        info.similar_artist.len(),
        info.biography.unwrap_or_default().len()
    );
    assert!(!top.is_empty() && top.iter().all(|t| t.server == client.server));
    let albums = client.all_albums(500, 2000).expect("albums");
    let kind = |k: &str| albums.iter().filter(|a| a.is_release(&[k])).count();
    println!("{} albums, {} singles", kind("album"), kind("single"));
    assert!(kind("album") > 0 && kind("single") > 0);
    let details = client.album_details(&albums[0].id).expect("details");
    assert_eq!(details["id"], albums[0].id.as_str());
    assert!(details.get("song").is_none());
}

/// Finds the latest release on GitHub and downloads its installer without running it.
#[test]
#[ignore]
fn live_app_release() {
    use velosonic_core::update;
    let release = update::newer_than("0.0.1").unwrap().expect("a release");
    println!("latest: {}", release.version);
    assert_eq!(update::newer_than(&release.version), Ok(None));
    let file = update::download(&release, &mut |_, _| {}).unwrap();
    println!("{} bytes", std::fs::metadata(&file).unwrap().len());
    update::clean();
    assert!(!file.exists());
}
