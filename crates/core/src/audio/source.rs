//! Byte sources for the decoder.
//!
//! Network data is pulled by a download thread. The reader never blocks on the socket itself,
//! so a stalled server can neither freeze the player nor ignore its commands.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

const STALL: Duration = Duration::from_secs(30);
/// Bytes the decoder wants ahead of it before it continues.
const STREAM_AHEAD: u64 = 128 * 1024;
/// The first request at a new position; more would only slow down searching in a file.
const FIRST_PART: u64 = 64 * 1024;
const LARGEST_PART: u64 = 8 * 1024 * 1024;
/// Closer than this, waiting for the running response beats a new request.
const NEAR: u64 = 512 * 1024;
/// Failed requests in a row until the song is given up.
const ATTEMPTS: u32 = 4;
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

/// The parts of a file that have arrived: sorted, and never touching each other.
#[derive(Default)]
struct Parts(Vec<(u64, u64)>);

impl Parts {
    fn add(&mut self, mut start: u64, mut end: u64) {
        self.0.retain(|&(from, to)| {
            let apart = to < start || from > end;
            if !apart {
                start = start.min(from);
                end = end.max(to);
            }
            apart
        });
        let at = self.0.partition_point(|part| part.0 < start);
        self.0.insert(at, (start, end));
    }

    /// How far the data reaches without a gap; `position` itself if there is none.
    fn end_from(&self, position: u64) -> u64 {
        self.0
            .iter()
            .find(|part| (part.0..part.1).contains(&position))
            .map_or(position, |part| part.1)
    }

    /// The first missing byte at or behind `position`.
    fn missing_from(&self, position: u64, total: u64) -> Option<u64> {
        Some(self.end_from(position)).filter(|end| *end < total)
    }
}

#[derive(Default)]
struct Progress {
    /// Bytes received so far.
    written: u64,
    /// Where the decoder reads next.
    read: u64,
    /// Songs only: what is in the buffer file, and its final size if known.
    parts: Parts,
    total: Option<u64>,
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
    /// The decoder knows the format.
    opened: AtomicBool,
    pending_commands: Arc<AtomicUsize>,
}

impl Shared {
    fn new(pending_commands: Arc<AtomicUsize>) -> Arc<Self> {
        Arc::new(Self {
            progress: Mutex::new(Progress::default()),
            changed: Condvar::new(),
            cancelled: AtomicBool::new(false),
            interruptible: AtomicBool::new(false),
            opened: AtomicBool::new(false),
            pending_commands,
        })
    }

    fn finish(&self, failed: bool) {
        let mut progress = self.progress.lock().unwrap();
        progress.done = true;
        progress.failed = failed;
        self.changed.notify_all();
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
    /// The file a song is buffered in.
    buffer: Option<PathBuf>,
    even_mp3: bool,
}

/// Whether the bit rate of an MP3 never changes. Only then does the time follow from the
/// position in the file.
fn is_even_mp3(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut head = [0; 10];
    file.read_exact(&mut head)?;
    let tag = if head.starts_with(b"ID3") {
        10 + head[6..]
            .iter()
            .fold(0, |size, byte| size << 7 | u64::from(byte & 0x7F))
    } else {
        0
    };
    file.seek(SeekFrom::Start(tag))?;
    let mut start = Vec::new();
    file.take(128 * 1024).read_to_end(&mut start)?;
    Ok(has_even_frames(&start))
}

fn has_even_frames(data: &[u8]) -> bool {
    let first = &data[..data.len().min(200)];
    let says = |tag: &[u8]| first.windows(4).any(|w| w == tag);
    // LAME writes "Info" for a constant and "Xing" for a variable bit rate.
    if says(b"Info") {
        return true;
    }
    if says(b"Xing") || says(b"VBRI") {
        return false;
    }
    // Neither: compare the frames that are here.
    let (mut at, mut frames, mut rate) = (0, 0, None);
    while let Some(header) = data.get(at..at + 4) {
        let Some((kbps, length)) = mp3_frame(header) else {
            return false;
        };
        if *rate.get_or_insert(kbps) != kbps {
            return false;
        }
        at += length;
        frames += 1;
    }
    frames >= 30
}

/// Bit rate and length in bytes of an MP3 frame.
fn mp3_frame(header: &[u8]) -> Option<(usize, usize)> {
    const MPEG1: [usize; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    // Eleven bits to synchronize, then the version and layer III.
    if header[0] != 0xFF || header[1] & 0xE6 != 0xE2 {
        return None;
    }
    let (rates, samples, divisor) = match header[1] >> 3 & 3 {
        3 => (MPEG1, 144, 1),
        2 => (MPEG2, 72, 2),
        0 => (MPEG2, 72, 4),
        _ => return None,
    };
    let kbps = *rates.get(usize::from(header[2] >> 4)).filter(|r| **r > 0)?;
    let hertz = [44_100, 48_000, 32_000].get(usize::from(header[2] >> 2 & 3))? / divisor;
    let padding = usize::from(header[2] >> 1 & 1);
    Some((kbps, samples * kbps * 1000 / hertz + padding))
}

impl Gauge {
    pub(super) fn ready(&self) -> bool {
        self.shared.as_ref().is_none_or(|shared| {
            let p = shared.progress.lock().unwrap();
            if p.done || p.total.is_some_and(|total| p.read >= total) {
                return true;
            }
            if self.buffer.is_none() {
                return p.written.saturating_sub(p.read) >= self.ahead;
            }
            let end = p.parts.end_from(p.read);
            end - p.read >= self.ahead || p.total == Some(end)
        })
    }

    /// Call once the format is known. From then on the size of the file may be told.
    pub(super) fn opened(&mut self, mp3: bool) {
        let (Some(shared), Some(buffer)) = (&self.shared, &self.buffer) else {
            return;
        };
        shared.opened.store(true, Ordering::Relaxed);
        self.even_mp3 = mp3 && is_even_mp3(buffer).unwrap_or(false);
    }

    pub(super) fn even_mp3(&self) -> bool {
        self.even_mp3
    }

    /// Whether to calculate the position in an MP3 instead of reading everything up to it.
    pub(super) fn estimates(&self) -> bool {
        self.even_mp3 && !self.complete()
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
    shared: Arc<Shared>,
}

/// Copies the response into `store` until it ends, fails or nobody listens any more.
fn pump(
    shared: Arc<Shared>,
    mut body: impl Read + Send + 'static,
    mut store: impl FnMut(&Shared, &[u8]) + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut chunk = vec![0u8; 32 * 1024];
        let failed = loop {
            if shared.cancelled.load(Ordering::Relaxed) {
                break false;
            }
            match body.read(&mut chunk) {
                Ok(0) => break false,
                Ok(n) => {
                    store(&shared, &chunk[..n]);
                    shared.changed.notify_all();
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break true,
            }
        };
        shared.finish(failed);
    });
}

type Body = Box<dyn Read + Send>;

/// Downloads a song into its buffer file, first the part the decoder is waiting for.
struct Download {
    shared: Arc<Shared>,
    agent: ureq::Agent,
    url: String,
    file: File,
    total: Option<u64>,
    /// The server sends any part of the file on request.
    ranged: bool,
    /// The running response, where its next byte belongs and where it ends.
    body: Option<Body>,
    at: u64,
    end: u64,
    /// Size of the last part asked for.
    part: u64,
}

impl Download {
    /// Returns whether everything arrived.
    fn run(&mut self) -> Result<bool, ()> {
        let mut chunk = vec![0u8; 32 * 1024];
        let mut failures = 0;
        loop {
            if self.shared.cancelled.load(Ordering::Relaxed) {
                return Ok(false);
            }
            if self.ranged && self.aim()? {
                return Ok(true);
            }
            match self.body.as_mut().map(|body| body.read(&mut chunk)) {
                Some(Ok(n)) if n > 0 => {
                    self.store(&chunk[..n]).map_err(|_| ())?;
                    failures = 0;
                    continue;
                }
                Some(Err(e)) if e.kind() == io::ErrorKind::Interrupted => continue,
                Some(Ok(_)) if !self.ranged => {
                    return Ok(self.total.is_none_or(|total| total == self.at));
                }
                // This part is finished, the next one follows.
                Some(Ok(_)) if self.at >= self.end => {
                    self.body = None;
                    continue;
                }
                _ if !self.ranged => return Err(()),
                _ => {}
            }
            // Cut off or refused: ask again for what is missing.
            self.body = None;
            failures += 1;
            if failures >= ATTEMPTS {
                return Err(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Makes sure the running response brings what is needed next. `true` if nothing is.
    fn aim(&mut self) -> Result<bool, ()> {
        let total = self.total.ok_or(())?;
        let goal = {
            let p = self.shared.progress.lock().unwrap();
            // Behind the decoder first; gaps before it are only wanted for the cache.
            p.parts
                .missing_from(p.read, total)
                .or_else(|| p.parts.missing_from(self.at, total))
                .or_else(|| p.parts.missing_from(0, total))
        };
        let Some(goal) = goal else { return Ok(true) };
        if self.body.is_some() {
            let soon = goal >= self.at && goal - self.at <= NEAR && goal < self.end;
            // Reading a short rest keeps the connection for the next request.
            if soon || self.end.saturating_sub(self.at) <= FIRST_PART {
                return Ok(false);
            }
        }
        let part = if goal == self.at {
            (self.part * 4).min(LARGEST_PART)
        } else {
            FIRST_PART
        };
        let end = (goal + part).min(total);
        match self.request(goal, end, total) {
            Some(body) => {
                (self.body, self.at, self.end, self.part) = (Some(body), goal, end, part);
            }
            // No parts after all: the first response still runs and brings everything.
            None if self.body.is_some() && self.part == 0 => self.ranged = false,
            None => self.body = None,
        }
        Ok(false)
    }

    fn request(&self, from: u64, to: u64, total: u64) -> Option<Body> {
        let response = self
            .agent
            .get(&self.url)
            .header("Range", format!("bytes={from}-{}", to - 1))
            .call()
            .ok()?;
        let range = response.headers().get("content-range")?.to_str().ok()?;
        let expected = format!("bytes {from}-{}/{total}", to - 1);
        (response.status().as_u16() == 206 && range == expected)
            .then(|| Box::new(response.into_body().into_reader()) as Body)
    }

    fn store(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.at))?;
        self.file.write_all(bytes)?;
        let end = self.at + bytes.len() as u64;
        let mut progress = self.shared.progress.lock().unwrap();
        progress.parts.add(self.at, end);
        progress.written += bytes.len() as u64;
        self.at = end;
        self.shared.changed.notify_all();
        Ok(())
    }
}

/// Lets a file have holes. Otherwise Windows writes zeros up to the first byte stored far
/// behind the others, which takes a while in a large file.
fn allow_holes(file: &File) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut std::ffi::c_void,
            code: u32,
            input: *const std::ffi::c_void,
            input_size: u32,
            output: *mut std::ffi::c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    let mut returned = 0;
    // Only an optimisation, so failing is fine.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle().cast(),
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

fn request(agent: &ureq::Agent, url: &str) -> io::Result<ureq::http::Response<ureq::Body>> {
    let response = agent.get(url).call().map_err(io::Error::other)?;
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
        let path = crate::paths::stream_dir().join(format!("{:016x}.part", rand::random::<u64>()));
        Self::start_in(path, url, keep, pending)
    }

    fn start_in(
        path: PathBuf,
        url: &str,
        keep: Option<PathBuf>,
        pending: Arc<AtomicUsize>,
    ) -> io::Result<Self> {
        let agent = crate::net::agent();
        let response = request(&agent, url)?;
        let header = |name: &str| response.headers().get(name)?.to_str().ok();
        let total: Option<u64> = header("content-length").and_then(|v| v.parse().ok());
        let ranged = total.is_some() && header("accept-ranges") == Some("bytes");
        let writer = File::create(&path)?;
        if ranged {
            allow_holes(&writer);
        }
        let file = File::open(&path)?;
        let shared = Shared::new(pending);
        shared.progress.lock().unwrap().total = total;
        let mut download = Download {
            shared: shared.clone(),
            agent,
            url: url.to_string(),
            file: writer,
            total,
            ranged,
            body: Some(Box::new(response.into_body().into_reader())),
            at: 0,
            end: total.unwrap_or(u64::MAX),
            part: 0,
        };
        let buffer = path.clone();
        std::thread::spawn(move || {
            let result = download.run();
            if let (Ok(true), Some(keep)) = (result, keep) {
                let _ = crate::cache::keep(&buffer, &keep);
            }
            download.shared.finish(result.is_err());
        });
        Ok(Self {
            file,
            path,
            position: 0,
            shared,
        })
    }
}

impl Read for Buffered {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let position = self.position;
        let (end, at_end, failed) = {
            let past = |p: &Progress| p.total.is_some_and(|total| position >= total);
            let p = self
                .shared
                .wait(|p| past(p) || p.parts.end_from(position) > position)?;
            (p.parts.end_from(position), past(&p), p.failed)
        };
        if end <= position {
            return if failed && !at_end {
                Err(io::Error::other("download interrupted"))
            } else {
                Ok(0)
            };
        }
        let available = (end - position).min(out.len() as u64) as usize;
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
                let p = self.shared.wait(|p| p.total.is_some())?;
                p.total.unwrap_or(p.written) as i64 + d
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

    /// Unknown until the format is, so probing never goes looking for trailing tags.
    fn byte_len(&self) -> Option<u64> {
        let progress = self.shared.progress.lock().unwrap();
        if self.shared.opened.load(Ordering::Relaxed) && progress.total.is_some() {
            return progress.total;
        }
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
        let response = request(&crate::net::agent(), url)?;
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
            },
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
    let gauge = |shared: Option<&Arc<Shared>>, ahead, buffer| Gauge {
        shared: shared.cloned(),
        ahead,
        buffer,
        even_mp3: false,
    };
    Ok(match source {
        Source::File(path) => (Box::new(File::open(path)?), gauge(None, 0, None)),
        Source::Stream(url, keep) => {
            let buffered = Buffered::start(url, keep.clone(), pending)?;
            let path = Some(buffered.path.clone());
            let gauge = gauge(Some(&buffered.shared), STREAM_AHEAD, path);
            (Box::new(buffered), gauge)
        }
        Source::Radio(url) => {
            let live = Live::start(url, pending)?;
            let gauge = gauge(Some(&live.0), RADIO_AHEAD, None);
            (Box::new(live), gauge)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn parts_join_and_show_their_gaps() {
        let mut parts = Parts::default();
        parts.add(0, 10);
        parts.add(30, 40);
        assert_eq!(parts.end_from(5), 10);
        assert_eq!(parts.end_from(10), 10);
        assert_eq!(parts.missing_from(0, 50), Some(10));
        assert_eq!(parts.missing_from(35, 40), None);
        parts.add(10, 30);
        assert_eq!(parts.0, [(0, 40)]);
        parts.add(5, 50);
        assert_eq!(parts.0, [(0, 50)]);
    }

    #[test]
    fn constant_bit_rates_are_recognised() {
        // MPEG 1 layer III, 44.1 kHz: 128 kbps takes 417 bytes, 160 kbps 522.
        let frame = |rate: u8, length: usize| {
            let mut frame = vec![0; length];
            frame[..3].copy_from_slice(&[0xFF, 0xFB, rate << 4]);
            frame
        };
        let even = frame(9, 417).repeat(40);
        assert!(has_even_frames(&even));
        assert!(!has_even_frames(&even[..5000]), "too little to tell");
        assert!(!has_even_frames(&[even.clone(), frame(10, 522)].concat()));
        let mut tagged = even;
        tagged[36..40].copy_from_slice(b"Xing");
        assert!(!has_even_frames(&tagged));
        tagged[36..40].copy_from_slice(b"Info");
        assert!(has_even_frames(&tagged[..417]));
    }

    /// Serves `data`; a request for all of it crawls, as if the file were huge.
    fn server(data: Arc<Vec<u8>>, ranges: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let (mut socket, data) = (socket.unwrap(), data.clone());
                std::thread::spawn(move || -> io::Result<()> {
                    let mut lines = BufReader::new(socket.try_clone()?);
                    loop {
                        let mut range = None;
                        loop {
                            let mut line = String::new();
                            if lines.read_line(&mut line)? <= 2 {
                                break;
                            }
                            let line = line.trim().to_ascii_lowercase();
                            if let Some(value) = line.strip_prefix("range: bytes=") {
                                let (a, b) = value.split_once('-').unwrap();
                                range = Some((a.parse().unwrap(), b.parse::<usize>().unwrap() + 1));
                            }
                        }
                        let total = data.len();
                        let accept = if ranges {
                            "Accept-Ranges: bytes\r\n"
                        } else {
                            ""
                        };
                        let Some((from, to)) = range.filter(|_| ranges) else {
                            write!(
                                socket,
                                "HTTP/1.1 200 OK\r\n{accept}Content-Length: {total}\r\n\r\n"
                            )?;
                            for part in data.chunks(64 * 1024) {
                                socket.write_all(part)?;
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            continue;
                        };
                        write!(
                            socket,
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\
                             Content-Range: bytes {from}-{}/{total}\r\n\r\n",
                            to - from,
                            to - 1
                        )?;
                        socket.write_all(&data[from..to])?;
                    }
                });
            }
        });
        url
    }

    fn open(url: &str) -> Buffered {
        let path = std::env::temp_dir().join(format!("velosonic-{:x}.part", rand::random::<u64>()));
        Buffered::start_in(path, url, None, Arc::default()).unwrap()
    }

    #[test]
    fn a_jump_does_not_wait_for_what_lies_before_it() {
        // At the server's pace, all of it takes about five seconds.
        let data: Arc<Vec<u8>> =
            Arc::new((0..4 * 1024 * 1024u32).flat_map(u32::to_le_bytes).collect());
        let mut song = open(&server(data.clone(), true));
        let started = Instant::now();
        let mut got = vec![0; 300_000];
        for at in [12_000_000, 5_000_000, 16_400_000] {
            song.seek(SeekFrom::Start(at as u64)).unwrap();
            song.read_exact(&mut got).unwrap();
            assert!(got == data[at..at + got.len()], "wrong bytes at {at}");
        }
        assert!(started.elapsed() < Duration::from_secs(2));
        // At the end there is nothing more, even though gaps remain.
        song.seek(SeekFrom::End(0)).unwrap();
        assert_eq!(song.read(&mut got).unwrap(), 0);
        // Once they are filled the file is the same as the original.
        let progress = song.shared.wait(|_| false).unwrap();
        assert!(progress.done && !progress.failed);
        drop(progress);
        assert!(std::fs::read(&song.path).unwrap() == *data);
    }

    #[test]
    fn servers_without_parts_still_work() {
        let data: Arc<Vec<u8>> = Arc::new((0..512 * 1024u32).flat_map(u32::to_le_bytes).collect());
        let mut song = open(&server(data.clone(), false));
        song.seek(SeekFrom::Start(2_000_000)).unwrap();
        let mut rest = Vec::new();
        song.read_to_end(&mut rest).unwrap();
        assert!(rest == data[2_000_000..]);
    }
}
