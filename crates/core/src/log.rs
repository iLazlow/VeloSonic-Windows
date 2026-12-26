//! A log file per session, for finding faults. Off until the user turns it on.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Instant, SystemTime};

use ureq::middleware::MiddlewareNext;
use ureq::{Body, SendBody, http};

use crate::settings::Settings;

static ENABLED: AtomicBool = AtomicBool::new(false);
static RADIANT: AtomicBool = AtomicBool::new(false);
static TIMING: AtomicBool = AtomicBool::new(false);
static MEMORY: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Log> = Mutex::new(Log {
    file: None,
    path: None,
    secrets: Secrets {
        hosts: Vec::new(),
        users: Vec::new(),
        hide_hosts: true,
        hide_users: true,
    },
});

struct Log {
    file: Option<File>,
    path: Option<PathBuf>,
    secrets: Secrets,
}

struct Secrets {
    hosts: Vec<String>,
    /// Names and passwords.
    users: Vec<String>,
    hide_hosts: bool,
    hide_users: bool,
}

/// Values of these never appear, whatever they are.
const PRIVATE: [&str; 9] = [
    "u", "p", "t", "s", "apikey", "api_key", "token", "jwt", "password",
];

/// Replaces `secret` where it stands on its own, so that a short name does not tear up words.
fn hide(text: &str, secret: &str, with: &str) -> String {
    let (lower, wanted) = (text.to_ascii_lowercase(), secret.to_ascii_lowercase());
    let mut result = String::with_capacity(text.len());
    let mut kept = 0;
    let mut from = 0;
    while let Some(found) = lower[from..].find(&wanted) {
        let (start, end) = (from + found, from + found + wanted.len());
        let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if alone(text[..start].chars().next_back()) && alone(text[end..].chars().next()) {
            result += &text[kept..start];
            result += with;
            kept = end;
        }
        from = end;
    }
    result + &text[kept..]
}

/// Takes name and password out of addresses like `http://name:password@host`.
fn hide_logins(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        result += &rest[..at + 3];
        rest = &rest[at + 3..];
        let end = rest
            .find(|c: char| matches!(c, '/' | '?' | '#' | '"') || c.is_whitespace())
            .unwrap_or(rest.len());
        if let Some(login) = rest[..end].rfind('@') {
            result += "[REDACTED]";
            rest = &rest[login..];
        }
    }
    result + rest
}

/// Empties the private parameters of all addresses in the text.
fn hide_parameters(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['?', '&']) {
        result += &rest[..=at];
        rest = &rest[at + 1..];
        let end = rest
            .find(|c: char| c == '&' || c == '#' || c == '"' || c.is_whitespace())
            .unwrap_or(rest.len());
        if let Some((name, _)) = rest[..end].split_once('=')
            && PRIVATE.contains(&name.to_ascii_lowercase().as_str())
        {
            result += name;
            result += "=[REDACTED]";
            rest = &rest[end..];
        }
    }
    result + rest
}

impl Secrets {
    fn apply(&self, text: &str) -> String {
        let mut text = text.to_string();
        if self.hide_users {
            text = hide_parameters(&hide_logins(&text));
        }
        if self.hide_hosts {
            for host in &self.hosts {
                text = hide(&text, host, "[REDACTED_HOST]");
            }
        }
        if self.hide_users {
            for secret in &self.users {
                text = hide(&text, secret, "[REDACTED]");
            }
        }
        text
    }

    fn add(&mut self, address: &str, user: &str, password: &str) {
        let place = address.split_once("://").map_or(address, |(_, rest)| rest);
        let place = place.split(['/', '?']).next().unwrap_or(place);
        let place = place.rsplit_once('@').map_or(place, |(_, host)| host);
        let name = match place.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => place,
        };
        let add = |all: &mut Vec<String>, secret: &str| {
            if !secret.is_empty() && !all.iter().any(|s| s == secret) {
                all.push(secret.to_string());
                // A longer one may contain a shorter one.
                all.sort_by_key(|s| std::cmp::Reverse(s.len()));
            }
        };
        add(&mut self.hosts, place);
        add(&mut self.hosts, name);
        add(&mut self.users, user);
        add(&mut self.users, password);
    }
}

fn log() -> MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

/// What must not end up in the log. Called for every server before it is asked anything.
pub fn keep_secret(address: &str, user: &str, password: &str) {
    log().secrets.add(address, user, password);
}

pub fn folder() -> PathBuf {
    crate::paths::data_dir().join("logs")
}

#[repr(C)]
#[derive(Default)]
struct LocalTime {
    year: u16,
    month: u16,
    week_day: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milli: u16,
}

fn local_time() -> LocalTime {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut LocalTime);
    }
    let mut time = LocalTime::default();
    unsafe { GetLocalTime(&mut time) };
    time
}

/// The time of day as in the log.
pub fn clock() -> String {
    let t = local_time();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t.hour, t.minute, t.second, t.milli
    )
}

impl Log {
    fn begin(&mut self) {
        let t = local_time();
        let name = format!(
            "session_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}.log",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        );
        let _ = std::fs::create_dir_all(folder());
        let path = folder().join(name);
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        self.path = self.file.is_some().then_some(path);
    }

    fn put(&mut self, text: &str) {
        let Some(file) = &mut self.file else { return };
        let t = local_time();
        // One entry is one line, or filtering would show halves.
        let text = self.secrets.apply(text).replace(['\r', '\n'], " ");
        let line = format!(
            "[{:02}:{:02}:{:02}.{:03}] {text}\n",
            t.hour, t.minute, t.second, t.milli
        );
        let _ = file.write_all(line.as_bytes());
    }
}

/// Follows the settings. Turning the log on begins a new session.
pub fn configure(settings: &Settings) {
    let on = settings.log;
    let mut log = log();
    log.secrets.hide_hosts = settings.log_hide_host;
    log.secrets.hide_users = settings.log_hide_user;
    RADIANT.store(on && settings.log_radiant, Ordering::Relaxed);
    TIMING.store(on && settings.log_radiant_timing, Ordering::Relaxed);
    MEMORY.store(on && settings.log_memory, Ordering::Relaxed);
    if !on {
        log.file = None;
    } else if log.file.is_none() {
        log.begin();
    }
    ENABLED.store(on, Ordering::Relaxed);
}

/// The text is only put together if someone wants it.
pub fn write(text: impl FnOnce() -> String) {
    if ENABLED.load(Ordering::Relaxed) {
        let text = text();
        log().put(&text);
    }
}

pub fn radiant() -> bool {
    RADIANT.load(Ordering::Relaxed)
}

pub fn radiant_timing() -> bool {
    TIMING.load(Ordering::Relaxed)
}

/// Lets a crash leave a trace.
pub fn watch_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // It may have happened while something was being written.
        if ENABLED.load(Ordering::Relaxed)
            && let Ok(mut log) = LOG.try_lock()
        {
            log.put(&format!("[Panic] {info}"));
        }
        before(info);
    }));
}

/// Notes how much memory the app takes, every 5 seconds while that is wanted.
pub fn watch_memory() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            if MEMORY.load(Ordering::Relaxed)
                && let Some((now, most, private)) = memory()
            {
                write(|| {
                    let mb = |bytes: usize| bytes / (1024 * 1024);
                    format!(
                        "[Memory] working set {} MB (peak {} MB), private {} MB",
                        mb(now),
                        mb(most),
                        mb(private)
                    )
                });
            }
        }
    });
}

/// Bytes in memory now, at most so far, and allocated.
fn memory() -> Option<(usize, usize, usize)> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        peak_working_set: usize,
        working_set: usize,
        pools: [usize; 4],
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut Counters,
            size: u32,
        ) -> i32;
    }
    let size = size_of::<Counters>() as u32;
    let mut counters = Counters {
        size,
        ..Counters::default()
    };
    let done = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (done != 0).then_some((
        counters.working_set,
        counters.peak_working_set,
        counters.pagefile,
    ))
}

/// Notes every request with its outcome. Headers and bodies stay out: they hold passwords
/// and keys.
pub fn request(
    request: http::Request<SendBody>,
    next: MiddlewareNext,
) -> Result<http::Response<Body>, ureq::Error> {
    if !ENABLED.load(Ordering::Relaxed) {
        return next.handle(request);
    }
    let what = format!("{} {}", request.method(), request.uri());
    let started = Instant::now();
    let result = next.handle(request);
    write(|| {
        let outcome = match &result {
            Ok(response) => response.status().as_u16().to_string(),
            Err(e) => format!("failed: {e}"),
        };
        let took = started.elapsed().as_millis();
        format!("[HTTP] {what} -> {outcome} ({took} ms)")
    });
    result
}

// ---- reading ------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub name: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub changed: i64,
    pub current: bool,
}

/// The latest first.
pub fn sessions() -> Vec<Session> {
    let current = log().path.clone();
    list(&folder(), current.as_deref())
}

fn list(folder: &Path, current: Option<&Path>) -> Vec<Session> {
    let mut found: Vec<Session> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let known = name.starts_with("session_") && name.ends_with(".log");
            let info = entry.metadata().ok().filter(|m| known && m.is_file())?;
            let since = info.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH);
            Some(Session {
                current: Some(entry.path().as_path()) == current,
                size: info.len(),
                changed: since.map_or(0, |d| d.as_millis() as i64),
                name,
            })
        })
        .collect();
    // The names tell when they began.
    found.sort_by(|a, b| b.name.cmp(&a.name));
    found
}

pub fn read(session: &str) -> Vec<String> {
    let bytes = std::fs::read(folder().join(session)).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    text.lines().map(str::to_string).collect()
}

/// Deletes all sessions; a running one begins anew.
pub fn clear() {
    let mut log = log();
    let on = log.file.take().is_some();
    log.path = None;
    for session in list(&folder(), None) {
        let _ = std::fs::remove_file(folder().join(session.name));
    }
    if on {
        log.begin();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> Secrets {
        let mut secrets = Secrets {
            hosts: Vec::new(),
            users: Vec::new(),
            hide_hosts: true,
            hide_users: true,
        };
        secrets.add("https://music.example.com:4533/sub", "al", "p?ss w0rd");
        secrets
    }

    #[test]
    fn nothing_private_is_written() {
        let url = "https://Music.example.com:4533/sub/rest/stream?id=1&u=al&t=abc&s=xyz&v=1.16";
        assert_eq!(
            secrets().apply(&format!("GET {url} failed")),
            "GET https://[REDACTED_HOST]/sub/rest/stream\
             ?id=1&u=[REDACTED]&t=[REDACTED]&s=[REDACTED]&v=1.16 failed"
        );
        // Names of others that contain it stay whole.
        assert_eq!(
            secrets().apply("dns music.example.com, user Al, album p?ss w0rd"),
            "dns [REDACTED_HOST], user [REDACTED], album [REDACTED]"
        );
        assert_eq!(secrets().apply("x?U=a%20b"), "x?U=[REDACTED]");
        // Radio stations may have a login of their own.
        let mut open = secrets();
        open.add("http://me:pw@radio.example.com/x", "", "");
        assert_eq!(
            open.apply("GET http://me:pw@radio.example.com/x and http://a.b/c@d"),
            "GET http://[REDACTED]@[REDACTED_HOST]/x and http://a.b/c@d"
        );
        open.hide_hosts = false;
        assert_eq!(
            open.apply("http://me:pw@radio.example.com"),
            "http://[REDACTED]@radio.example.com"
        );
    }

    #[test]
    fn hiding_can_be_turned_off_and_survives_odd_text() {
        let mut open = secrets();
        open.hide_users = false;
        assert_eq!(open.apply("music.example.com?u=al"), "[REDACTED_HOST]?u=al");
        open.hide_hosts = false;
        assert_eq!(open.apply("music.example.com"), "music.example.com");
        for text in ["ä?ü&ö=", "al", "éalé al", "?", "&u=", "日本al語 al"] {
            secrets().apply(text);
        }
        assert_eq!(secrets().apply("日本al語 al"), "日本al語 [REDACTED]");
    }

    #[test]
    fn memory_can_be_measured() {
        let (now, most, private) = memory().unwrap();
        assert!(now > 1024 * 1024 && most >= now && private > 1024 * 1024);
    }
}
