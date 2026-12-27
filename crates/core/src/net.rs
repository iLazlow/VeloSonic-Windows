//! One HTTP setup for the whole app.
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::l10n::t;

/// What servers see in their logs.
pub const USER_AGENT: &str = "VeloSonic-Windows";

/// Certificates are checked the way Windows does it.
pub(crate) fn tls() -> TlsConfig {
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

/// Looks names up like ureq, then sorts out where connecting is worth a try.
#[derive(Debug)]
struct Routed(DefaultResolver);

impl Resolver for Routed {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut tries = self.0.empty();
        for address in tries_for(&found, has_route) {
            tries.push(address);
        }
        Ok(tries)
    }
}

/// Whether Windows knows a way there. This sends nothing.
fn has_route(address: &SocketAddr) -> bool {
    let any: SocketAddr = match address {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    UdpSocket::bind(any).is_ok_and(|socket| socket.connect(address).is_ok())
}

/// Without IPv6 on this PC, a server's IPv6 address fails at once, and that error would hide
/// what went wrong with the other. The first address gets a second chance, as a connection
/// now and then does not come about.
fn tries_for(found: &[SocketAddr], route: impl Fn(&SocketAddr) -> bool) -> Vec<SocketAddr> {
    let mut tries: Vec<SocketAddr> = found.iter().copied().filter(route).collect();
    if tries.is_empty() {
        // Not connected at all; trying tells.
        return found.to_vec();
    }
    if tries.len() < 16 {
        tries.push(tries[0]);
    }
    tries
}

/// What to tell about an error that only a programmer understands. Others stay as they are,
/// and so does whatever stands before it.
pub fn readable(error: &str) -> String {
    let network = error.find("network error: ");
    let Some(start) = network
        .or_else(|| error.find("timeout: "))
        .or_else(|| error.find("io: "))
    else {
        return error.to_string();
    };
    let (before, cause) = error.split_at(start);
    let has = |codes: &[&str]| {
        codes
            .iter()
            .any(|c| cause.contains(&format!("os error {c})")))
    };
    // No route to anywhere, or no name service: Windows is not connected.
    let text = if has(&["10050", "10051", "10065", "11001"]) {
        t("status.no_network")
    } else if cause.contains("timeout: ") || has(&["10053", "10054", "10060", "10061"]) {
        t("windows.server_silent")
    } else {
        return error.to_string();
    };
    format!("{before}{text}")
}

pub fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // A screen full of covers wants many connections, and soon the next screen.
        .max_idle_connections(24)
        .max_idle_connections_per_host(24)
        .middleware(crate::log::request)
        .tls_config(tls())
        .build();
    let resolver = Routed(DefaultResolver::default());
    ureq::Agent::with_parts(config, DefaultConnector::default(), resolver)
}

/// One for all downloads, so that they reuse connections instead of shaking hands anew.
fn downloader() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(agent)
}

/// The "now playing" text a web radio puts into its stream, if it has one.
pub fn stream_title(url: &str) -> Option<String> {
    let response = agent().get(url).header("Icy-MetaData", "1").call().ok()?;
    let interval: usize = response
        .headers()
        .get("icy-metaint")?
        .to_str()
        .ok()?
        .parse()
        .ok()
        .filter(|n| (1..=1024 * 1024).contains(n))?;
    let mut body = response.into_body().into_reader();
    let mut audio = vec![0; interval];
    // Stations send an empty block while the title has not changed, so look at a few.
    for _ in 0..4 {
        body.read_exact(&mut audio).ok()?;
        let mut length = [0];
        body.read_exact(&mut length).ok()?;
        let mut block = vec![0; usize::from(length[0]) * 16];
        body.read_exact(&mut block).ok()?;
        if let Some(title) = parse_stream_title(&block) {
            return Some(title);
        }
    }
    None
}

fn parse_stream_title(block: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(block);
    let rest = text.split_once("StreamTitle='")?.1;
    let title = rest.split_once("';")?.0.trim();
    (!title.is_empty()).then(|| title.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    /// No answer, or one that would be the same for every song.
    Unreachable,
    /// The server does not have this one.
    Refused(String),
}

/// What an answer without sound means. Whoever is not let in may not blame the song.
fn refusal(status: u16, kind: &str, body: &[u8]) -> Option<FetchError> {
    let refused = |code: u64| Some(FetchError::Refused(format!("error {code}")));
    match status {
        404 | 410 | 415 => return refused(status.into()),
        200..=299 => {}
        _ => return Some(FetchError::Unreachable),
    }
    if kind.contains("json") || kind.contains("xml") {
        let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        return match value["subsonic-response"]["error"]["code"].as_u64() {
            // 0 is any trouble, 70 is not found; the others are about account and version.
            Some(code @ (0 | 70)) => refused(code),
            _ => Some(FetchError::Unreachable),
        };
    }
    (body.is_empty() || kind.contains("html")).then_some(FetchError::Unreachable)
}

/// The first `limit` bytes of `url`; the rest is not waited for.
pub fn fetch_part(url: &str, limit: u64) -> Result<Vec<u8>, FetchError> {
    // Leftovers of a song must not end up in a connection that is used again.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(Duration::from_secs(40)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_idle_connections(0)
        .http_status_as_error(false)
        .middleware(crate::log::request)
        .tls_config(tls())
        .build()
        .into();
    let response = agent.get(url).call().map_err(|_| FetchError::Unreachable)?;
    let status = response.status().as_u16();
    let kind = response.headers().get("content-type");
    let kind = kind.and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let mut bytes = Vec::new();
    let body = response.into_body().into_reader();
    body.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|_| FetchError::Unreachable)?;
    refusal(status, &kind, &bytes).map_or(Ok(bytes), Err)
}

/// Writes `url` to `target`, going through a temporary file so a partial download never counts.
pub fn download(url: &str, target: &Path) -> Result<(), String> {
    download_with(url, target, &AtomicBool::new(false), &mut |_, _| {})
}

const REFUSED: &str = "server refused the request";

/// Where a song comes from and the file it goes to.
pub struct Fetched {
    pub url: String,
    pub file: PathBuf,
}

/// Downloads a song and gives its file. `other` is taken if the server does not know the
/// format asked for: it refuses then, or sends one that may not be playable.
pub fn download_song(
    song: Fetched,
    other: Option<Fetched>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let result = download_with(&song.url, &song.file, cancel, progress);
    let Some(other) = other else {
        return result.map(|()| song.file);
    };
    match result {
        Ok(()) if crate::audio::check(&song.file).is_ok() => return Ok(song.file),
        Ok(()) => {
            let _ = std::fs::remove_file(&song.file);
        }
        Err(e) if e == REFUSED => {}
        Err(e) => return Err(e),
    }
    download_with(&other.url, &other.file, cancel, progress).map(|()| other.file)
}

/// Reports the bytes so far and, if the server said so, how many there will be. Ends with an
/// error soon after `cancel` is set, and then leaves nothing behind.
pub fn download_with(
    url: &str,
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let response = downloader().get(url).call().map_err(|e| e.to_string())?;
    // Errors arrive as a successful response holding XML or JSON.
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if kind.contains("json") || kind.contains("xml") {
        return Err(REFUSED.into());
    }
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .filter(|n| *n > 0);
    let temp = target.with_extension(format!("part{:?}", std::thread::current().id()));
    let copy = || -> std::io::Result<()> {
        let mut reader = response.into_body().into_reader();
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut file = std::fs::File::create(&temp)?;
        let mut chunk = vec![0; 64 * 1024];
        let mut done = 0;
        loop {
            let read = reader.read(&mut chunk)?;
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::other("cancelled"));
            }
            if read == 0 {
                break;
            }
            std::io::Write::write_all(&mut file, &chunk[..read])?;
            done += read as u64;
            progress(done, total);
        }
        drop(file);
        std::fs::rename(&temp, target)
    };
    copy().map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    /// Answers one request and gives its head.
    fn heard(ask: impl FnOnce(&str)) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() > 0 {
                head.push(byte[0]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
            String::from_utf8(head).unwrap().to_lowercase()
        });
        ask(&url);
        server.join().unwrap()
    }

    #[test]
    fn servers_are_told_which_app_asks() {
        let expected = "user-agent: velosonic-windows\r\n";
        let plain = heard(|url| drop(super::agent().get(url).call()));
        assert!(plain.contains(expected), "{plain}");
        let part = heard(|url| drop(super::fetch_part(url, 2)));
        assert!(part.contains(expected), "{part}");
    }

    use super::*;

    #[test]
    fn only_addresses_with_a_route_are_tried() {
        let four: SocketAddr = "192.0.2.1:443".parse().unwrap();
        let six: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        assert_eq!(tries_for(&[six, four], |a| a.is_ipv4()), [four, four]);
        assert_eq!(tries_for(&[four, six], |_| true), [four, six, four]);
        assert_eq!(tries_for(&[four, six], |_| false), [four, six]);
        assert!(has_route(&"127.0.0.1:80".parse().unwrap()));
    }

    #[test]
    fn network_errors_are_told_in_plain_words() {
        let silent = t("windows.server_silent");
        assert_eq!(readable("network error: timeout: connect"), silent);
        assert_eq!(
            readable("Song: timeout: receive response"),
            format!("Song: {silent}")
        );
        let lost = "network error: io: Network unreachable. (os error 10051)";
        assert_eq!(readable(lost), t("status.no_network"));
        for other in ["network error: http status: 502", "server error 40: Wrong"] {
            assert_eq!(readable(other), other);
        }
    }

    #[test]
    fn only_a_missing_song_is_blamed_on_the_song() {
        let error = |code: u32| {
            format!(r#"{{"subsonic-response":{{"status":"failed","error":{{"code":{code}}}}}}}"#)
        };
        let json = |code| refusal(200, "application/json", error(code).as_bytes());
        for missing in [json(70), json(0), refusal(404, "text/plain", b"x")] {
            assert!(matches!(missing, Some(FetchError::Refused(_))));
        }
        for closed in [
            json(40),
            json(50),
            refusal(200, "application/json", b"odd"),
            refusal(200, "text/html", b"<html>"),
            refusal(200, "audio/mpeg", b""),
            refusal(401, "text/plain", b"x"),
            refusal(429, "text/plain", b"x"),
            refusal(502, "text/plain", b"x"),
        ] {
            assert_eq!(closed, Some(FetchError::Unreachable));
        }
        assert_eq!(refusal(200, "audio/mpeg", b"ID3"), None);
    }
    #[test]
    fn stream_titles_may_contain_quotes() {
        assert_eq!(
            super::parse_stream_title(b"StreamTitle='Don't Stop';StreamUrl='';\0\0"),
            Some("Don't Stop".to_string())
        );
        assert_eq!(super::parse_stream_title(b"StreamTitle='';"), None);
    }

    #[test]
    fn cut_off_downloads_leave_nothing_behind() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.read(&mut [0; 2048]);
            let head =
                "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 1000\r\n\r\n";
            socket.write_all(head.as_bytes()).unwrap();
            socket.write_all(&[1; 100]).unwrap();
        });
        let target = std::env::temp_dir().join(format!("velosonic-cut-{}", std::process::id()));
        assert!(super::download(&url, &target).is_err());
        assert!(!target.exists());
        server.join().unwrap();
    }

    #[test]
    #[ignore = "takes ten seconds"]
    fn a_silent_server_is_named_as_such() {
        // An address reserved for documentation: nobody answers.
        let error = super::agent().get("http://192.0.2.1/").call().unwrap_err();
        assert_eq!(readable(&error.to_string()), t("windows.server_silent"));
    }

    #[test]
    #[ignore = "needs internet access"]
    fn https_uses_the_windows_certificate_store() {
        let status = super::agent()
            .get("https://example.com/")
            .call()
            .unwrap()
            .status();
        assert_eq!(status.as_u16(), 200);
    }
}
