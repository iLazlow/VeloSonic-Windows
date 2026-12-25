//! One HTTP setup for the whole app.
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};

/// Certificates are checked against the Windows store, so private CAs work.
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

/// Writes `url` to `target`, going through a temporary file so a partial download never counts.
pub fn download(url: &str, target: &Path) -> Result<(), String> {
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
    let temp = target.with_extension(format!("part{:?}", std::thread::current().id()));
    let copy = || -> std::io::Result<()> {
        let mut reader = response.into_body().into_reader();
        let mut file = std::fs::File::create(&temp)?;
        let mut chunk = vec![0; 64 * 1024];
        loop {
            match reader.read(&mut chunk)? {
                0 => break,
                n => std::io::Write::write_all(&mut file, &chunk[..n])?,
            }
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
