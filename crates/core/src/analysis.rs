//! Tempo, key and character of songs, calculated on this PC, and similar songs found by them.
//!
//! The numbers follow the iOS app. What it takes from models of the operating system
//! (instruments, vocals, style, language) has no counterpart here.
use std::collections::{HashMap, HashSet, VecDeque};
use std::f64::consts::PI;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::api::Client;
use crate::audio::{Excerpt, excerpt};
use crate::models::Track;
use crate::net::{self, FetchError};
use crate::paths;

/// Server and song id.
pub type Key = (i64, String);

/// Songs a server needs before similar ones are looked for among them.
pub const ENOUGH: usize = 20;
/// Seconds of a file on this PC, and of a song that has to be fetched.
const LOCAL_SECONDS: f64 = 30.0;
const REMOTE_SECONDS: f64 = 15.0;
/// Shorter excerpts say too little.
const LEAST_SECONDS: f64 = 5.0;
/// 17.5 s of MP3 at 128 kbps.
const REMOTE_BYTES: u64 = 280_000;
/// So many unanswered requests in a row mean that the server is gone, not the songs.
const GIVE_UP: usize = 10;
/// How often results are stored and shown.
const REPORT: Duration = Duration::from_millis(500);

/// Everything is 0 for songs that are too short to tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Features {
    pub bpm: f32,
    /// 0 to 1
    pub energy: f32,
    pub loudness: f32,
    pub danceability: f32,
    pub acousticness: f32,
    pub key: Option<Tonality>,
}

/// The tonic as a semitone above C.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tonality {
    pub tonic: u8,
    pub minor: bool,
}

impl Tonality {
    /// "F#" or "Am".
    pub fn name(self) -> String {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let minor = if self.minor { "m" } else { "" };
        format!("{}{minor}", NAMES[usize::from(self.tonic % 12)])
    }
}

// ---- calculation ----------------------------------------------------------

/// In-place FFT of a power of two.
fn fft(re: &mut [f32], im: &mut [f32], twiddles: &[(f32, f32)]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut length = 2;
    while length <= n {
        let step = n / length;
        for start in (0..n).step_by(length) {
            for k in 0..length / 2 {
                let (c, s) = twiddles[k * step];
                let (a, b) = (start + k, start + k + length / 2);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                re[a] += x;
                im[a] += y;
            }
        }
        length *= 2;
    }
}

/// Calls `each` with the magnitudes of every window of `size` samples.
fn spectra(samples: &[f32], size: usize, hop: usize, mut each: impl FnMut(&[f32])) {
    let angle = |i: usize| 2.0 * PI * i as f64 / size as f64;
    let window: Vec<f32> = (0..size)
        .map(|i| (0.5 - 0.5 * angle(i).cos()) as f32)
        .collect();
    let twiddles: Vec<(f32, f32)> = (0..size / 2)
        .map(|i| (angle(i).cos() as f32, -angle(i).sin() as f32))
        .collect();
    let (mut re, mut im) = (vec![0.0; size], vec![0.0; size]);
    let mut magnitudes = vec![0.0; size / 2];
    for frame in samples.windows(size).step_by(hop) {
        for i in 0..size {
            re[i] = frame[i] * window[i];
        }
        im.fill(0.0);
        fft(&mut re, &mut im, &twiddles);
        for (i, magnitude) in magnitudes.iter_mut().enumerate() {
            *magnitude = re[i].hypot(im[i]);
        }
        each(&magnitudes);
    }
}

/// Where the peak near `at` really is, between the samples.
fn peak(values: &[f64], at: usize) -> f64 {
    if at == 0 || at + 1 >= values.len() {
        return at as f64;
    }
    let (a, b, c) = (values[at - 1], values[at], values[at + 1]);
    let bend = a - 2.0 * b + c;
    if bend >= 0.0 {
        return at as f64;
    }
    at as f64 + (0.5 * (a - c) / bend).clamp(-0.5, 0.5)
}

/// Beats per minute, and how clear they are from 0 to 1.
fn tempo(samples: &[f32], rate: f64) -> (f64, f64) {
    const SIZE: usize = 1024;
    let hop = (rate * 0.01).round().max(1.0) as usize;
    // How much louder the frequencies get from one moment to the next.
    let mut before: Vec<f32> = Vec::new();
    let mut onsets: Vec<f64> = Vec::new();
    spectra(samples, SIZE, hop, |magnitudes| {
        let now: Vec<f32> = magnitudes
            .iter()
            .map(|m| (1.0 + 10.0 * m * 4.0 / SIZE as f32).ln())
            .collect();
        if !before.is_empty() {
            let rise: f32 = now.iter().zip(&before).map(|(n, b)| (n - b).max(0.0)).sum();
            onsets.push(f64::from(rise));
        }
        before = now;
    });
    // Without the slow changes around them.
    let around = (0.5 * rate / hop as f64) as usize;
    let mut sums = vec![0.0];
    for onset in &onsets {
        sums.push(sums[sums.len() - 1] + onset);
    }
    let flat: Vec<f64> = (0..onsets.len())
        .map(|i| {
            let (from, to) = (i.saturating_sub(around), (i + around + 1).min(onsets.len()));
            (onsets[i] - (sums[to] - sums[from]) / (to - from) as f64).max(0.0)
        })
        .collect();
    // How well the song fits itself when it is moved by so many hops.
    let beat = |bpm: f64| 60.0 * rate / hop as f64 / bpm;
    let longest = ((beat(40.0) * 4.0) as usize + 8).min(flat.len() / 2);
    let mean = flat.iter().sum::<f64>() / flat.len().max(1) as f64;
    let fit: Vec<f64> = (0..=longest)
        .map(|lag| {
            let pairs = flat.len() - lag;
            let sum: f64 = flat.iter().zip(&flat[lag..]).map(|(a, b)| a * b).sum();
            sum / pairs.max(1) as f64 - mean * mean
        })
        .collect();
    if fit[0] <= 1e-9 {
        return (0.0, 0.0);
    }
    let mut best = (0.0, 0);
    for lag in beat(220.0) as usize..=(beat(40.0) as usize).min(longest) {
        let at = |n: usize| {
            let near = (n * lag).saturating_sub(1)..=(n * lag + 1).min(longest);
            near.map(|l| fit[l]).fold(0.0, f64::max)
        };
        // Bars repeat as well. People tap along at about 120.
        let octaves = (beat(120.0) / lag as f64).log2() / 0.9;
        let score = (at(1) + 0.5 * at(2) + 0.25 * at(4)) * (-0.5 * octaves * octaves).exp();
        if score > best.0 {
            best = (score, lag);
        }
    }
    if best.1 == 0 {
        return (0.0, 0.0);
    }
    let mut length = peak(&fit, best.1);
    // Several beats together tell their length more exactly than one.
    for beats in [2.0, 4.0] {
        let expected = length * beats;
        let from = (expected - 2.0).max(0.0) as usize;
        let to = (expected + 3.0) as usize;
        if to < longest {
            let top = (from..=to).max_by(|a, b| fit[*a].total_cmp(&fit[*b]));
            length = top.map_or(length, |top| peak(&fit, top) / beats);
        }
    }
    let bpm = beat(1.0) / length;
    (bpm, (fit[best.1] / fit[0]).clamp(0.0, 1.0))
}

fn correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean = |v: &[f64; 12]| v.iter().sum::<f64>() / 12.0;
    let (x, y) = (mean(a), mean(b));
    let (mut both, mut left, mut right) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        both += (a - x) * (b - y);
        left += (a - x) * (a - x);
        right += (b - y) * (b - y);
    }
    both / (left * right).sqrt().max(1e-12)
}

/// The key, and the share of the middle in the sound.
///
/// iOS adds up all frequencies and compares with the profiles by Krumhansl. On well-known songs
/// that found far fewer keys than the peaks alone with the profiles by Albrecht and Shanahan.
fn harmony(samples: &[f32], rate: f64) -> (Option<Tonality>, f64) {
    const SIZE: usize = 8192;
    const MAJOR: [f64; 12] = [
        0.238, 0.006, 0.111, 0.006, 0.137, 0.094, 0.016, 0.214, 0.009, 0.080, 0.008, 0.081,
    ];
    const MINOR: [f64; 12] = [
        0.220, 0.006, 0.104, 0.123, 0.019, 0.103, 0.012, 0.214, 0.062, 0.022, 0.061, 0.052,
    ];
    let hertz = |bin: f64| bin * rate / SIZE as f64;
    let (mut chroma, mut bass, mut middle) = ([0.0; 12], 0.0, 0.0);
    spectra(samples, SIZE, SIZE / 2, |magnitudes| {
        let mut moment = [0.0; 12];
        for (bin, around) in (1..).zip(magnitudes.windows(3)) {
            let [a, b, c] = [around[0], around[1], around[2]].map(f64::from);
            match hertz(bin as f64) {
                f if f < 250.0 => bass += b * b,
                f if f < 4000.0 => middle += b * b,
                _ => {}
            }
            if b <= a || b < c {
                continue;
            }
            let frequency = hertz(bin as f64 + 0.5 * (a - c) / (a - 2.0 * b + c));
            if !(100.0..=2000.0).contains(&frequency) {
                continue;
            }
            // It may be an overtone of a deeper note.
            let mut weight = b;
            for part in 1..=4 {
                let note = 69.0 + 12.0 * (frequency / f64::from(part) / 440.0).log2();
                let tuned = (PI * (note - note.round())).cos().powi(2);
                moment[(note.round() as i64).rem_euclid(12) as usize] += weight * tuned;
                weight *= 0.6;
            }
        }
        // Quiet moments count as much as loud ones.
        let top = moment.iter().fold(0.0, |a: f64, b| a.max(*b));
        if top > 1e-6 {
            for (sum, note) in chroma.iter_mut().zip(moment) {
                *sum += note / top;
            }
        }
    });
    if bass + middle <= 0.0 {
        return (None, 0.5);
    }
    let mut best = (0.0, None);
    for tonic in 0..12 {
        for (minor, profile) in [(false, MAJOR), (true, MINOR)] {
            let moved = std::array::from_fn(|note| profile[(note + 12 - tonic) % 12]);
            let fit = correlation(&chroma, &moved);
            if fit > best.0 {
                let tonic = tonic as u8;
                best = (fit, Some(Tonality { tonic, minor }));
            }
        }
    }
    (best.1, middle / (bass + middle))
}

pub fn features(sound: &Excerpt) -> Features {
    let rate = f64::from(sound.rate);
    let samples = &sound.samples;
    if (samples.len() as f64) < LEAST_SECONDS * rate {
        return Features::default();
    }
    let power = samples.iter().map(|s| f64::from(s * s)).sum::<f64>() / samples.len() as f64;
    let volume = power.sqrt();
    let energy = (volume * 10.0).min(1.0);
    let (bpm, clear) = tempo(samples, rate);
    let (key, acousticness) = harmony(samples, rate);
    let suits = if (80.0..=160.0).contains(&bpm) {
        1.0
    } else {
        (1.0 - (bpm - 120.0).abs() / 120.0).max(0.0)
    };
    Features {
        bpm: bpm as f32,
        energy: energy as f32,
        loudness: (20.0 * volume.max(0.001).log10()) as f32,
        danceability: (suits * 0.5 + clear * 0.3 + energy * 0.2) as f32,
        acousticness: acousticness as f32,
        key,
    }
}

// ---- going through the library ----------------------------------------------

pub struct Job {
    pub track: Track,
    /// The file on this PC, if there is one.
    pub local: Option<PathBuf>,
    /// Where to fetch the song from otherwise.
    pub client: Option<Client>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done(Features),
    /// This song cannot be analyzed; asking again will not help.
    Unusable(String),
    /// The server did not answer, which says nothing about the song.
    Unreachable,
}

/// What came in since the last report.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub done: Vec<(Key, Features)>,
    /// With the reason.
    pub unusable: Vec<(Key, String)>,
    /// The latest song.
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Finished,
    Stopped,
    Unreachable,
}

fn from_file(path: &std::path::Path, start: f64, seconds: f64) -> Outcome {
    match excerpt(path, start, seconds) {
        Ok(sound) => Outcome::Done(features(&sound)),
        Err(e) => Outcome::Unusable(e),
    }
}

/// Where pieces of songs are kept while they are looked at.
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("velosonic-analysis")
}

/// `cached` looks for a file in the cache, which may be gone by the time it is needed.
pub fn analyze(job: &Job, cached: impl FnOnce() -> Option<PathBuf>) -> Outcome {
    let start = f64::from(job.track.duration) * 0.2;
    let there = job.local.clone().filter(|path| path.exists());
    if let Some(path) = there.or_else(cached) {
        return from_file(&path, start, LOCAL_SECONDS);
    }
    let Some(client) = &job.client else {
        return Outcome::Unreachable;
    };
    // Songs of up to a minute from the beginning.
    let start = if job.track.duration > 60 { start } else { 0.0 };
    let url = client.excerpt_url(&job.track.id, start as u32);
    match net::fetch_part(&url, REMOTE_BYTES) {
        Ok(bytes) => {
            let name = paths::file_key(job.track.server, &job.track.id);
            let folder = temp_dir();
            let _ = std::fs::create_dir_all(&folder);
            let file = folder.join(format!("{}-{name}", std::process::id()));
            let outcome = match std::fs::write(&file, bytes) {
                Ok(()) => from_file(&file, 0.0, REMOTE_SECONDS),
                Err(_) => Outcome::Unreachable,
            };
            let _ = std::fs::remove_file(file);
            outcome
        }
        Err(FetchError::Refused(e)) => Outcome::Unusable(e),
        Err(FetchError::Unreachable) => Outcome::Unreachable,
    }
}

/// Works through the songs with several threads until done or `stop` is set. `prepare` runs
/// at the start of each thread, `report` on this one.
pub fn run(
    jobs: Vec<Job>,
    threads: usize,
    stop: &AtomicBool,
    prepare: impl Fn() + Sync,
    analyze: impl Fn(&Job) -> Outcome + Sync,
    mut report: impl FnMut(Report),
) -> End {
    let jobs = Mutex::new(VecDeque::from(jobs));
    let (results, incoming) = mpsc::channel();
    let gone = AtomicBool::new(false);
    let halted = || stop.load(Ordering::Relaxed) || gone.load(Ordering::Relaxed);
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            let results = results.clone();
            let (jobs, prepare, analyze, halted) = (&jobs, &prepare, &analyze, &halted);
            scope.spawn(move || {
                prepare();
                while !halted() {
                    let Some(job) = jobs.lock().unwrap().pop_front() else {
                        break;
                    };
                    let outcome = analyze(&job);
                    if results.send((job.track, outcome)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(results);
        let mut waiting = Report::default();
        let mut last = Instant::now();
        let mut unanswered = 0;
        loop {
            let ended = match incoming.recv_timeout(REPORT) {
                Ok((track, outcome)) => {
                    let key = (track.server, track.id);
                    waiting.title = track.title;
                    unanswered = match outcome {
                        Outcome::Unreachable => unanswered + 1,
                        _ => 0,
                    };
                    match outcome {
                        Outcome::Done(features) => waiting.done.push((key, features)),
                        Outcome::Unusable(reason) => waiting.unusable.push((key, reason)),
                        Outcome::Unreachable if unanswered >= GIVE_UP => {
                            gone.store(true, Ordering::Relaxed);
                        }
                        Outcome::Unreachable => {}
                    }
                    false
                }
                Err(mpsc::RecvTimeoutError::Timeout) => false,
                Err(mpsc::RecvTimeoutError::Disconnected) => true,
            };
            // Whoever stops this may be about to delete what is stored.
            if stop.load(Ordering::Relaxed) {
                return End::Stopped;
            }
            let news = !waiting.done.is_empty() || !waiting.unusable.is_empty();
            if news && (ended || last.elapsed() >= REPORT) {
                report(std::mem::take(&mut waiting));
                last = Instant::now();
            }
            if ended {
                return if gone.load(Ordering::Relaxed) {
                    End::Unreachable
                } else {
                    End::Finished
                };
            }
        }
    })
}

// ---- similar songs ----------------------------------------------------------

/// Up to 20 points for keys that go together.
fn key_points(a: Option<Tonality>, b: Option<Tonality>) -> f32 {
    let (Some(a), Some(b)) = (a, b) else {
        return 0.0;
    };
    let up = (b.tonic + 12 - a.tonic) % 12;
    match (a.minor, b.minor) {
        (x, y) if x == y && up == 0 => 20.0,
        (false, true) if up == 9 => 15.0,
        (true, false) if up == 3 => 15.0,
        (x, y) if x == y && (up == 5 || up == 7) => 10.0,
        _ if up == 0 => 8.0,
        _ => 0.0,
    }
}

fn points(a: &Features, b: &Features) -> f32 {
    let near = |x: f32, y: f32, most: f32| (most - (x - y).abs() * most).max(0.0);
    let beat = if a.bpm > 0.0 && b.bpm > 0.0 {
        (30.0 - (a.bpm - b.bpm).abs() * 0.6).max(0.0)
    } else {
        0.0
    };
    beat + key_points(a.key, b.key)
        + near(a.energy, b.energy, 20.0)
        + near(a.danceability, b.danceability, 10.0)
        + near(a.acousticness, b.acousticness, 10.0)
}

/// The songs of `pool` that sound most like `seed`, the best first. Empty as long as the seed
/// or too few songs of its server are analyzed.
pub fn similar(
    seed: &Track,
    known: &HashMap<Key, Features>,
    pool: &[Track],
    count: usize,
) -> Vec<Track> {
    let Some(sound) = known.get(&(seed.server, seed.id.clone())) else {
        return Vec::new();
    };
    // Too short to tell.
    if *sound == Features::default() || known.keys().filter(|k| k.0 == seed.server).count() < ENOUGH
    {
        return Vec::new();
    }
    let genre = seed.genre.as_ref().map(|g| g.to_lowercase());
    let mut found: Vec<(f32, &Track)> = pool
        .iter()
        .filter(|t| t.server == seed.server && t.id != seed.id)
        .filter(|t| t.album_id.is_none() || t.album_id != seed.album_id)
        .filter_map(|t| {
            let other = known.get(&(t.server, t.id.clone()))?;
            if *other == Features::default() {
                return None;
            }
            let same = genre.is_some() && t.genre.as_ref().map(|g| g.to_lowercase()) == genre;
            Some((points(sound, other) + if same { 15.0 } else { 0.0 }, t))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    // The same recording is often on several albums.
    let mut seen = HashSet::from([(seed.title.to_lowercase(), seed.artist.to_lowercase())]);
    found
        .into_iter()
        .filter(|(_, t)| seen.insert((t.title.to_lowercase(), t.artist.to_lowercase())))
        .take(count)
        .map(|(_, t)| t.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 22_050;

    fn sound(samples: Vec<f32>) -> Excerpt {
        Excerpt {
            samples,
            rate: RATE,
        }
    }

    /// Short bursts on every beat, softer ones in between.
    fn clicks(bpm: f64) -> Excerpt {
        let mut samples = vec![0.0; RATE as usize * 15];
        let half = 30.0 / bpm * f64::from(RATE);
        let mut beat = 0;
        while ((f64::from(beat) * half) as usize) < samples.len() {
            let start = (f64::from(beat) * half) as usize;
            let loud = if beat % 2 == 0 { 0.8 } else { 0.25 };
            for (i, sample) in samples[start..].iter_mut().take(600).enumerate() {
                let noise = ((i * 7919 + 13) % 101) as f32 / 50.0 - 1.0;
                *sample = noise * loud * (1.0 - i as f32 / 600.0);
            }
            beat += 1;
        }
        sound(samples)
    }

    #[test]
    fn the_tempo_is_neither_halved_nor_doubled() {
        for bpm in [72.0, 90.0, 104.5, 120.0, 128.0, 135.0, 160.0] {
            let found = f64::from(features(&clicks(bpm)).bpm);
            assert!((found - bpm).abs() < 0.7, "{bpm}: {found}");
        }
    }

    fn chords(chords: &[[i32; 3]]) -> Excerpt {
        let samples = (0..RATE * 12)
            .map(|i| {
                let seconds = f64::from(i) / f64::from(RATE);
                let chord = chords[seconds as usize % chords.len()];
                let tone = |note: i32| {
                    let hertz = 440.0 * 2f64.powf(f64::from(note - 69) / 12.0);
                    (2.0 * PI * hertz * seconds).sin()
                };
                chord.iter().map(|n| tone(*n) as f32).sum::<f32>() * 0.2
            })
            .collect();
        sound(samples)
    }

    #[test]
    fn keys_are_named_after_their_tonic() {
        // I–IV–V–I in C, moved up; and i–iv–v–i in A minor.
        for (up, name) in [(0, "C"), (2, "D"), (7, "G"), (10, "A#")] {
            let song = [[60, 64, 67], [65, 69, 72], [67, 71, 74], [60, 64, 67]];
            let song = song.map(|chord| chord.map(|note| note + up));
            assert_eq!(features(&chords(&song)).key.unwrap().name(), name);
        }
        let minor = [[57, 60, 64], [62, 65, 69], [64, 67, 71], [57, 60, 64]];
        assert_eq!(features(&chords(&minor)).key.unwrap().name(), "Am");
    }

    #[test]
    fn silence_and_short_songs_do_no_harm() {
        let silent = features(&sound(vec![0.0; RATE as usize * 10]));
        assert_eq!((silent.bpm, silent.key), (0.0, None));
        let short = features(&sound(vec![0.5; RATE as usize * 2]));
        assert_eq!(short, Features::default());
    }

    /// 16-bit stereo; every second has its number times 0.01 on the left, and nothing on the
    /// right. The header may promise more than there is.
    fn wav(name: &str, rate: u32, seconds: u32, promised: u32) -> PathBuf {
        let mut bytes = Vec::new();
        let size = promised * rate * 4;
        bytes.extend(b"RIFF");
        bytes.extend((size + 36).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * 4).to_le_bytes());
        bytes.extend(b"\x04\0\x10\0data");
        bytes.extend(size.to_le_bytes());
        for i in 0..seconds * rate {
            let left = (f64::from(i / rate) * 0.01 * 32768.0) as i16;
            bytes.extend(left.to_le_bytes());
            bytes.extend([0, 0]);
        }
        let file = format!("velosonic-excerpt-{}-{name}.wav", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn excerpts_begin_where_they_should() {
        for (rate, reduced) in [(44_100, 22_050), (48_000, 24_000), (96_000, 24_000)] {
            let path = wav(&rate.to_string(), rate, 60, 60);
            let sound = excerpt(&path, 12.0, 30.0).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(sound.rate, reduced);
            assert_eq!(sound.samples.len(), 30 * reduced as usize);
            for second in 0..30 {
                let found = sound.samples[(second * reduced + reduced / 2) as usize];
                let expected = (12 + second) as f32 * 0.005;
                assert!((found - expected).abs() < 1e-3, "{second}: {found}");
            }
        }
        // Cut off after 20 of 60 seconds.
        let path = wav("short", 44_100, 20, 60);
        let sound = excerpt(&path, 12.0, 30.0).unwrap();
        std::fs::remove_file(path).unwrap();
        let seconds = sound.samples.len() as f64 / f64::from(sound.rate);
        assert!((7.5..=8.1).contains(&seconds), "{seconds}");
    }

    fn song(id: &str) -> Track {
        Track {
            server: 1,
            id: id.into(),
            title: id.into(),
            album_id: Some(format!("album of {id}")),
            ..Track::default()
        }
    }

    fn jobs(count: usize) -> Vec<Job> {
        (0..count)
            .map(|i| Job {
                track: song(&i.to_string()),
                local: None,
                client: None,
            })
            .collect()
    }

    #[test]
    fn a_run_reports_every_song_once() {
        let mut seen = Vec::new();
        let mut bad = 0;
        let judge = |job: &Job| match job.track.id.as_str() {
            "7" => Outcome::Unusable("odd".into()),
            _ => Outcome::Done(Features::default()),
        };
        let stop = AtomicBool::new(false);
        let end = run(
            jobs(100),
            4,
            &stop,
            || {},
            judge,
            |report| {
                seen.extend(report.done.into_iter().map(|d| d.0));
                bad += report.unusable.len();
            },
        );
        assert_eq!((end, seen.len(), bad), (End::Finished, 99, 1));
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 99);
    }

    #[test]
    fn a_silent_server_ends_the_run_and_blames_no_song() {
        let asked = Mutex::new(0);
        let judge = |_: &Job| {
            *asked.lock().unwrap() += 1;
            std::thread::sleep(Duration::from_millis(1));
            Outcome::Unreachable
        };
        let stop = AtomicBool::new(false);
        let end = run(jobs(1000), 4, &stop, || {}, judge, |_| panic!("no news"));
        assert_eq!(end, End::Unreachable);
        assert!(*asked.lock().unwrap() < 200);
    }

    #[test]
    fn stopping_leaves_the_rest() {
        let stop = AtomicBool::new(false);
        let judge = |job: &Job| {
            if job.track.id == "5" {
                stop.store(true, Ordering::Relaxed);
            }
            Outcome::Done(Features::default())
        };
        let end = run(jobs(1000), 1, &stop, || {}, judge, |_| {});
        assert_eq!(end, End::Stopped);
    }

    #[test]
    fn similar_songs_share_tempo_and_key() {
        let feature = |bpm, tonic| Features {
            bpm,
            energy: 0.5,
            key: Some(Tonality {
                tonic,
                minor: false,
            }),
            ..Features::default()
        };
        let mut pool: Vec<Track> = (0..30).map(|i| song(&i.to_string())).collect();
        let mut known: HashMap<Key, Features> = pool
            .iter()
            .map(|t| ((1, t.id.clone()), feature(80.0, 1)))
            .collect();
        known.insert((1, "0".into()), feature(120.0, 0));
        known.insert((1, "4".into()), feature(121.0, 0));
        known.insert((1, "9".into()), feature(121.0, 7));
        // From the same album.
        known.insert((1, "5".into()), feature(120.0, 0));
        pool[5].album_id = pool[0].album_id.clone();
        let ids = |known: &HashMap<Key, Features>| -> Vec<String> {
            let found = similar(&pool[0], known, &pool, 2);
            found.into_iter().map(|t| t.id).collect()
        };
        assert_eq!(ids(&known), ["4", "9"]);
        known.retain(|key, _| ["0", "4", "9"].contains(&key.1.as_str()));
        assert!(ids(&known).is_empty());
    }
}
