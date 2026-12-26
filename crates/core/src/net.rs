//! One HTTP setup for the whole app.
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};

/// Certificates are checked the way Windows does it.
pub(crate) fn tls() -> TlsConfig {
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // A screen full of covers wants many connections, and soon the next screen.
        .max_idle_connections(24)
        .max_idle_connections_per_host(24)
        .middleware(crate::log::request)
        .tls_config(tls())
        .build()
        .into()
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
        return Err("server refused the request".into());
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
    use super::*;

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
