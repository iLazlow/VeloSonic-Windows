//! Lyrics from outside the music server: Radiant Lyrics (word timing) and LRCLIB.
//! Blocking; call them from background threads only.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::lyrics::{Line, Lyrics, Word, parse_lrc, plain};
use crate::models::Track;
use crate::{log, net, paths};

/// Radiant Lyrics identifies each app by platform and token.
const RADIANT_URL: &str = "https://api.radiant-lyrics.org/rl-api";
const RADIANT_ID: &str = env!("VELOSONIC_RL_ID");
const RADIANT_KEY: &str = env!("VELOSONIC_RL_KEY");
const PLATFORM: &str = "VeloSonic-Windows";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RadiantOptions {
    pub romanize: bool,
    /// Let an AI model on their server time plain lyrics word by word.
    pub synthesize: bool,
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    data: Vec<ResponseLine>,
    /// Whether AI was really used; the service ignores the wish if it has timed lyrics.
    #[serde(default, rename = "_synthesized")]
    synthesized: bool,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ResponseLine {
    text: String,
    start_time: f64,
    syllabus: Option<Vec<Syllable>>,
    romanized: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Syllable {
    text: String,
    time: u64,
    duration: u64,
    is_background: bool,
    romanized: Option<String>,
}

fn convert(response: Response, romanize: bool) -> Lyrics {
    // Text the service has no timing for comes with every line starting at zero.
    let synced = response.data.iter().any(|l| l.start_time > 0.0);
    let chosen = |text: String, romanized: Option<String>| match romanized {
        Some(r) if romanize && !r.trim().is_empty() => r,
        _ => text,
    };
    let lines = response
        .data
        .into_iter()
        .map(|line| {
            // Harmonies overlap the lead in time, so they cannot be highlighted in turn.
            let mut words: Vec<Word> = line
                .syllabus
                .unwrap_or_default()
                .into_iter()
                .filter(|s| !s.is_background)
                .map(|s| {
                    // A piece without a trailing space continues into the next one.
                    let space_after = s.text.ends_with(' ');
                    let text = chosen(s.text, s.romanized);
                    Word {
                        start_ms: s.time,
                        duration_ms: s.duration.max(1),
                        space_after: space_after || text.ends_with(' '),
                        text: text.trim().to_string(),
                    }
                })
                .collect();
            words.sort_by_key(|w| w.start_ms);
            Line {
                start_ms: synced.then(|| (line.start_time * 1000.0).round().max(0.0) as u64),
                text: chosen(line.text, line.romanized),
                words,
            }
        })
        .collect();
    Lyrics {
        synthesized: response.synthesized,
        synced,
        lines,
    }
}

/// Radiant wants one artist, not "A, B" or "A feat. B".
fn first_artist(artist: &str) -> &str {
    const SEPARATORS: [&str; 11] = [
        " • ",
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " featuring ",
        " & ",
        ", ",
        " x ",
        ";",
        "/",
    ];
    // ASCII lowering keeps every byte where it was.
    let lower = artist.to_ascii_lowercase();
    let end = SEPARATORS
        .iter()
        .filter_map(|s| lower.find(s))
        .min()
        .unwrap_or(artist.len());
    artist[..end].trim()
}

fn cache_dir() -> PathBuf {
    paths::data_dir().join("radiant")
}

fn cache_file(track: &Track, options: RadiantOptions) -> PathBuf {
    cache_dir().join(format!(
        "{}_{}{}.json",
        paths::file_key(track.server, &track.id),
        if options.romanize {
            "romanized"
        } else {
            "plain"
        },
        if options.synthesize { "_ai" } else { "" }
    ))
}

/// Word-timed lyrics looked up earlier; they work offline.
pub fn radiant_cached(track: &Track, options: RadiantOptions) -> Option<Lyrics> {
    serde_json::from_slice(&std::fs::read(cache_file(track, options)).ok()?).ok()
}

pub fn clear_radiant_cache() {
    let _ = std::fs::remove_dir_all(cache_dir());
}

pub fn forget_server(server: i64) {
    let prefix = format!("{server}-");
    for entry in std::fs::read_dir(cache_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A file of the lyrics cache. The names are for the list; older files lack them.
#[derive(Default, Deserialize, Serialize)]
struct Kept<T: Default> {
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(flatten)]
    lyrics: T,
}

/// Radiant Lyrics kept on this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptLyrics {
    pub file: String,
    pub title: String,
    pub artist: String,
    pub lyrics: std::sync::Arc<Lyrics>,
    pub romanized: bool,
    /// Milliseconds since 1970.
    pub saved_at: i64,
}

/// All kept lyrics, the newest first. The library names those of older versions.
pub fn kept_lyrics(library: &[Track]) -> Vec<KeptLyrics> {
    list_kept(&cache_dir(), library)
}

fn list_kept(folder: &Path, library: &[Track]) -> Vec<KeptLyrics> {
    let mut all: Vec<KeptLyrics> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let saved_at = entry.metadata().and_then(|m| m.modified()).ok()?;
            let kept: Kept<Lyrics> =
                serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
            Some(KeptLyrics {
                romanized: file.contains("_romanized"),
                file,
                title: kept.title,
                artist: kept.artist,
                lyrics: kept.lyrics.into(),
                saved_at: saved_at
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64),
            })
        })
        .collect();
    if all.iter().any(|l| l.title.is_empty()) {
        let names: std::collections::HashMap<String, &Track> = library
            .iter()
            .map(|t| (paths::file_key(t.server, &t.id), t))
            .collect();
        for lyrics in all.iter_mut().filter(|l| l.title.is_empty()) {
            let key = lyrics.file.split('_').next().unwrap_or_default();
            if let Some(track) = names.get(key) {
                lyrics.title = track.title.clone();
                lyrics.artist = track.artist.clone();
            }
        }
    }
    all.sort_by_key(|l| std::cmp::Reverse(l.saved_at));
    all
}

/// The content of a kept file as it is.
pub fn kept_raw(file: &str) -> Option<String> {
    std::fs::read_to_string(cache_dir().join(file)).ok()
}

pub fn delete_kept(file: &str) {
    let _ = std::fs::remove_file(cache_dir().join(file));
}

fn keep(path: &Path, track: &Track, lyrics: &Lyrics) {
    let kept = Kept {
        title: track.title.clone(),
        artist: track.artist.clone(),
        lyrics: lyrics.clone(),
    };
    if let Ok(json) = serde_json::to_vec(&kept) {
        let _ = std::fs::create_dir_all(cache_dir());
        let _ = std::fs::write(path, json);
    }
}

/// `None` if Radiant has nothing or cannot be reached. A first lookup may take 40 seconds.
pub fn radiant(track: &Track, isrc: Option<&str>, options: RadiantOptions) -> Option<Lyrics> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .tls_config(net::tls())
        .build()
        .into();
    let mut request = agent
        .get(RADIANT_URL)
        .header("P-Access-Token-Id", RADIANT_ID)
        .header("P-Access-Token", RADIANT_KEY)
        .query("title", &track.title)
        .query("artist", first_artist(&track.artist))
        .query("romanize", if options.romanize { "true" } else { "false" })
        .query("platform", PLATFORM);
    if let Some(isrc) = isrc {
        request = request.query("isrc", isrc);
    }
    if options.synthesize {
        request = request.query("synthesize", "true");
    }
    let started = Instant::now();
    let note = |outcome: String| {
        if log::radiant() {
            log::write(|| {
                format!(
                    "[Radiant] GET {RADIANT_URL} title={:?} artist={:?} isrc={} romanize={} \
                     synthesize={} -> {outcome} ({} ms)",
                    track.title,
                    first_artist(&track.artist),
                    isrc.unwrap_or("-"),
                    options.romanize,
                    options.synthesize,
                    started.elapsed().as_millis()
                )
            });
        }
    };
    let text = request
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .map_err(|e| note(format!("failed: {e}")))
        .ok()?;
    let response = serde_json::from_str(&text)
        .map_err(|e| note(format!("unreadable: {e}")))
        .ok()?;
    let lyrics = convert(response, options.romanize);
    note(format!(
        "{} lines, words timed: {}, synthesized: {}",
        lyrics.lines.len(),
        lyrics.lines.iter().any(|l| !l.words.is_empty()),
        lyrics.synthesized
    ));
    if lyrics.lines.is_empty() {
        return None;
    }
    if lyrics.lines.iter().any(|l| !l.words.is_empty()) {
        keep(&cache_file(track, options), track, &lyrics);
    }
    Some(lyrics)
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Lrclib {
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

pub fn lrclib(track: &Track) -> Option<Lyrics> {
    let mut request = net::agent()
        .get("https://lrclib.net/api/get")
        .header("User-Agent", "VeloSonic")
        .query("artist_name", &track.artist)
        .query("track_name", &track.title)
        .query("duration", track.duration.to_string());
    if let Some(album) = &track.album {
        request = request.query("album_name", album);
    }
    let text = request.call().ok()?.body_mut().read_to_string().ok()?;
    let found: Lrclib = serde_json::from_str(&text).ok()?;
    let synced = found.synced_lyrics.map(|lrc| parse_lrc(&lrc));
    synced
        .filter(|l| !l.lines.is_empty())
        .or_else(|| found.plain_lyrics.map(|t| plain(&t)))
        .filter(|l| !l.lines.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_lyrics_know_their_song() {
        let folder = std::env::temp_dir().join(format!("velosonic-kept-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let track = |id: &str| Track {
            server: 1,
            id: id.into(),
            title: format!("title {id}"),
            artist: "artist".into(),
            ..Track::default()
        };
        let lyrics = Lyrics {
            synced: true,
            ..Lyrics::default()
        };
        let name = |id: &str| folder.join(format!("{}_romanized.json", paths::file_key(1, id)));
        // Written by an older version, then by this one.
        std::fs::write(name("old"), serde_json::to_vec(&lyrics).unwrap()).unwrap();
        let json = serde_json::to_vec(&Kept {
            title: "new".to_string(),
            artist: String::new(),
            lyrics: lyrics.clone(),
        });
        std::fs::write(name("new"), json.unwrap()).unwrap();
        // The new form still reads as lyrics alone.
        let read: Lyrics = serde_json::from_slice(&std::fs::read(name("new")).unwrap()).unwrap();
        assert_eq!(read, lyrics);
        let mut titles: Vec<(String, bool, bool)> = list_kept(&folder, &[track("old")])
            .into_iter()
            .map(|l| (l.title, l.romanized, l.lyrics.synced))
            .collect();
        titles.sort();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            titles,
            [
                ("new".to_string(), true, true),
                ("title old".to_string(), true, true)
            ]
        );
    }

    #[test]
    fn syllables_keep_their_timing_and_spacing() {
        let response: Response = serde_json::from_str(
            r#"{"type":"Word","data":[{"text":"Im mer noch","startTime":1.5,"syllabus":[
                {"text":"Im","time":1500,"duration":200,"isBackground":false},
                {"text":"mer ","time":1700,"duration":200,"isBackground":false},
                {"text":"(oh)","time":1600,"duration":100,"isBackground":true},
                {"text":"noch","time":1900,"duration":0,"isBackground":false}]}]}"#,
        )
        .unwrap();
        let line = &convert(response, false).lines[0];
        assert_eq!(line.start_ms, Some(1500));
        let words: Vec<_> = line
            .words
            .iter()
            .map(|w| (w.text.as_str(), w.space_after, w.duration_ms))
            .collect();
        assert_eq!(
            words,
            [("Im", false, 200), ("mer", true, 200), ("noch", false, 1)]
        );
    }

    #[test]
    fn untimed_answers_are_plain_text() {
        let response: Response = serde_json::from_str(
            r#"{"type":"None","data":[{"text":"a","startTime":0},{"text":"b","startTime":0}]}"#,
        )
        .unwrap();
        let lyrics = convert(response, false);
        assert!(!lyrics.synced);
        assert!(lyrics.lines.iter().all(|l| l.start_ms.is_none()));
    }

    #[test]
    fn one_artist_is_sent() {
        assert_eq!(first_artist("A & B feat. C"), "A");
        assert_eq!(first_artist("Ünder Feat. Över"), "Ünder");
        assert_eq!(first_artist("Lil Wayne"), "Lil Wayne");
    }

    /// Talks to the real services: `cargo test -p velosonic-core --lib live_lookup -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_lookup() {
        // SAFETY: the only test of this run; keeps the cache out of the real data folder.
        unsafe { std::env::set_var("VELOSONIC_DATA_DIR", std::env::temp_dir().join("vs-live")) };
        let track = Track {
            id: "live".into(),
            title: "Blinding Lights".into(),
            artist: "The Weeknd".into(),
            album: Some("After Hours".into()),
            duration: 200,
            ..Default::default()
        };
        let lrc = lrclib(&track).expect("LRCLIB");
        println!("lrclib: {} lines, synced {}", lrc.lines.len(), lrc.synced);
        clear_radiant_cache();
        let rl = radiant(&track, Some("USUG11904206"), Default::default()).expect("Radiant");
        let timed = rl.lines.iter().filter(|l| !l.words.is_empty()).count();
        println!("radiant: {} lines, {timed} word-timed", rl.lines.len());
        assert_eq!(
            radiant_cached(&track, Default::default()).is_some(),
            timed > 0
        );
        clear_radiant_cache();
    }
}
