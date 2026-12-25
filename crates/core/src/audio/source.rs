//! Byte sources for the decoder.
//!
//! Network data is pulled by a download thread. The reader never blocks on the socket itself,
//! so a stalled server can neither freeze the player nor ignore its commands.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

const STALL: Duration = Duration::from_secs(30);
/// Bytes the decoder wants ahead of it before it continues.
const STREAM_AHEAD: u64 = 128 * 1024;
const RADIO_AHEAD: u64 = 32 * 1024;
const RADIO_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Source {
    /// A downloaded track.
    File(PathBuf),
    /// A track streamed from the server, buffered into a temporary file. A complete buffer
    /// is kept at the given path.
    Stream(String, Option<PathBuf>),
    /// An endless web radio stream.
    Radio(String),
}

#[derive(Default)]
struct Progress {
    written: u64,
    read: u64,
    /// Radio only: bytes not yet consumed.
    live: VecDeque<u8>,
    done: bool,
    failed: bool,
}

pub(super) struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
    cancelled: AtomicBool,
    /// Set once the decoder runs on the audio thread, where waits must yield to commands.
    interruptible: AtomicBool,
    pending_commands: Arc<AtomicUsize>,
}

impl Shared {
    fn new(pending_commands: Arc<AtomicUsize>) -> Arc<Self> {
        Arc::new(Self {
            progress: Mutex::new(Progress::default()),
            changed: Condvar::new(),
            cancelled: AtomicBool::new(false),
            interruptible: AtomicBool::new(false),
            pending_commands,
        })
    }

    /// Waits until `ready` holds or the download ended.
    fn wait(&self, ready: impl Fn(&Progress) -> bool) -> io::Result<MutexGuard<'_, Progress>> {
        let mut progress = self.progress.lock().unwrap();
        let mut seen = progress.written;
        let mut since = Instant::now();
        while !ready(&progress) && !progress.done {
            if self.interruptible.load(Ordering::Relaxed)
                && self.pending_commands.load(Ordering::Relaxed) > 0
            {
                return Err(io::Error::other("interrupted by a command"));
            }
            if progress.written != seen {
                seen = progress.written;
                since = Instant::now();
            } else if since.elapsed() > STALL {
                return Err(io::Error::other("the server stopped sending data"));
            }
            progress = self
                .changed
                .wait_timeout(progress, Duration::from_millis(50))
                .unwrap()
                .0;
        }
        Ok(progress)
    }
}

/// Tells the engine whether decoding now would have to wait for the network.
pub(super) struct Gauge {
    shared: Option<Arc<Shared>>,
    ahead: u64,
}

impl Gauge {
    pub(super) fn ready(&self) -> bool {
        self.shared.as_ref().is_none_or(|shared| {
            let p = shared.progress.lock().unwrap();
            p.done || p.written.saturating_sub(p.read) >= self.ahead
        })
    }

    /// Whether the whole track is here: a file, or a finished download.
    pub(super) fn complete(&self) -> bool {
        self.shared.as_ref().is_none_or(|shared| {
            let p = shared.progress.lock().unwrap();
            p.done && !p.failed
        })
    }

    pub(super) fn make_interruptible(&self) {
        if let Some(shared) = &self.shared {
            shared.interruptible.store(true, Ordering::Relaxed);
        }
    }
}

/// Reads a file that is still being downloaded, waiting for bytes that have not arrived yet.
struct Buffered {
    file: File,
    path: PathBuf,
    position: u64,
    /// `Content-Length`, when the server sent one.
    total: Option<u64>,
    shared: Arc<Shared>,
}

/// Copies the response into `store` until it ends, fails or nobody listens any more.
/// `complete` runs only if the whole response arrived.
fn pump(
    shared: Arc<Shared>,
    mut body: impl Read + Send + 'static,
    mut store: impl FnMut(&Shared, &[u8]) -> io::Result<()> + Send + 'static,
    complete: impl FnOnce(&Shared) + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut chunk = vec![0u8; 32 * 1024];
        let mut ended = false;
        let failed = loop {
            if shared.cancelled.load(Ordering::Relaxed) {
                break false;
            }
            match body.read(&mut chunk) {
                Ok(0) => {
                    ended = true;
                    break false;
                }
                Ok(n) => {
                    if store(&shared, &chunk[..n]).is_err() {
                        break true;
                    }
                    shared.changed.notify_all();
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break true,
            }
        };
        if ended {
            complete(&shared);
        }
        let mut progress = shared.progress.lock().unwrap();
        progress.done = true;
        progress.failed = failed;
        shared.changed.notify_all();
    });
}

fn request(url: &str) -> io::Result<ureq::http::Response<ureq::Body>> {
    let response = crate::net::agent()
        .get(url)
        .call()
        .map_err(io::Error::other)?;
    // Subsonic reports errors as a normal 200 response with a JSON or XML body.
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if kind.contains("json") || kind.contains("xml") {
        return Err(io::Error::other("server refused the stream"));
    }
    Ok(response)
}

impl Buffered {
    fn start(url: &str, keep: Option<PathBuf>, pending: Arc<AtomicUsize>) -> io::Result<Self> {
        let response = request(url)?;
        let total = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let path = crate::paths::stream_dir().join(format!("{:016x}.part", rand::random::<u64>()));
        let mut writer = File::create(&path)?;
        let file = File::open(&path)?;
        let shared = Shared::new(pending);
        let buffer = path.clone();
        pump(
            shared.clone(),
            response.into_body().into_reader(),
            move |shared, bytes| {
                writer.write_all(bytes)?;
                shared.progress.lock().unwrap().written += bytes.len() as u64;
                Ok(())
            },
            move |shared| {
                let written = shared.progress.lock().unwrap().written;
                if let Some(keep) = keep
                    && total.is_none_or(|total| total == written)
                {
                    let _ = crate::cache::keep(&buffer, &keep);
                }
            },
        );
        Ok(Self {
            file,
            path,
            position: 0,
            total,
            shared,
        })
    }
}

impl Read for Buffered {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let position = self.position;
        let (written, failed) = {
            let progress = self.shared.wait(|p| p.written > position)?;
            (progress.written, progress.failed)
        };
        if written <= position {
            return if failed {
                Err(io::Error::other("download interrupted"))
            } else {
                Ok(0)
            };
        }
        let available = (written - position).min(out.len() as u64) as usize;
        self.file.seek(SeekFrom::Start(position))?;
        let n = self.file.read(&mut out[..available])?;
        self.position += n as u64;
        self.shared.progress.lock().unwrap().read = self.position;
        Ok(n)
    }
}

impl Seek for Buffered {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => self.position as i64 + d,
            SeekFrom::End(d) => {
                // Without a length from the server only the finished download knows the end.
                let end = match self.total {
                    Some(total) => total,
                    None => self.shared.wait(|_| false)?.written,
                };
                end as i64 + d
            }
        };
        self.position = u64::try_from(target)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek before start"))?;
        self.shared.progress.lock().unwrap().read = self.position;
        Ok(self.position)
    }
}

impl MediaSource for Buffered {
    fn is_seekable(&self) -> bool {
        true
    }

    /// Unknown until complete, so probing never goes looking for trailing tags.
    fn byte_len(&self) -> Option<u64> {
        let progress = self.shared.progress.lock().unwrap();
        (progress.done && !progress.failed).then_some(progress.written)
    }
}

impl Drop for Buffered {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
        // Windows allows deleting while the writer still holds its handle.
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Live(Arc<Shared>);

impl Live {
    fn start(url: &str, pending: Arc<AtomicUsize>) -> io::Result<Self> {
        let response = request(url)?;
        let shared = Shared::new(pending);
        pump(
            shared.clone(),
            response.into_body().into_reader(),
            |shared, bytes| {
                let mut progress = shared.progress.lock().unwrap();
                // While paused nobody reads: stop pulling instead of growing without limit.
                while progress.live.len() > RADIO_LIMIT && !shared.cancelled.load(Ordering::Relaxed)
                {
                    progress = shared
                        .changed
                        .wait_timeout(progress, Duration::from_millis(100))
                        .unwrap()
                        .0;
                }
                progress.written += bytes.len() as u64;
                progress.live.extend(bytes);
                Ok(())
            },
            |_| {},
        );
        Ok(Self(shared))
    }
}

impl Read for Live {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut progress = self.0.wait(|p| !p.live.is_empty())?;
        let n = progress.live.read(out)?;
        progress.read += n as u64;
        Ok(n)
    }
}

impl Seek for Live {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "live stream"))
    }
}

impl MediaSource for Live {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(super) fn open(
    source: &Source,
    pending: Arc<AtomicUsize>,
) -> io::Result<(Box<dyn MediaSource>, Gauge)> {
    let gauge = |shared: &Arc<Shared>, ahead| Gauge {
        shared: Some(shared.clone()),
        ahead,
    };
    Ok(match source {
        Source::File(path) => (
            Box::new(File::open(path)?),
            Gauge {
                shared: None,
                ahead: 0,
            },
        ),
        Source::Stream(url, keep) => {
            let buffered = Buffered::start(url, keep.clone(), pending)?;
            let gauge = gauge(&buffered.shared, STREAM_AHEAD);
            (Box::new(buffered), gauge)
        }
        Source::Radio(url) => {
            let live = Live::start(url, pending)?;
            let gauge = gauge(&live.0, RADIO_AHEAD);
            (Box::new(live), gauge)
        }
    })
}
