//! Animated covers as frames: videos are decoded with Media Foundation. An animated WebP, which
//! costs much more to decode, is turned into a video once.
use std::collections::HashSet;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::webp::WebPDecoder;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Error, GUID, HSTRING, Result};

/// Side of converted covers; no page shows them larger.
const SIDE: u32 = 480;
const BITRATE: u32 = 1_500_000;
/// Longer animations are cut off.
const LONGEST: Duration = Duration::from_secs(60);
/// Frames kept ready. The decoder waits once they are not taken.
const AHEAD: usize = 2;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// COM and Media Foundation for the current thread.
struct Session;

impl Session {
    fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(error);
            }
        }
        Ok(Self)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// One picture, as rows of blue, green, red and an unused byte.
pub struct Frame {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// When it is due, counted from the start and through all repetitions.
    pub at: Duration,
}

fn pair(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn video_type(format: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, format)?;
        Ok(kind)
    }
}

/// Decodes the video over and over until nobody takes the frames anymore.
pub fn play(path: PathBuf) -> Receiver<Frame> {
    let (frames, taken) = sync_channel(AHEAD);
    std::thread::spawn(move || {
        // From memory, so that the file can be deleted meanwhile.
        if let Ok(bytes) = fs::read(path)
            && let Ok(_session) = Session::start()
        {
            let _ = decode(&bytes, &frames);
        }
    });
    taken
}

fn decode(bytes: &[u8], frames: &SyncSender<Frame>) -> Result<()> {
    unsafe {
        let stream = SHCreateMemStream(Some(bytes)).ok_or_else(Error::empty)?;
        let stream = MFCreateMFByteStreamOnStream(&stream)?;
        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        let options = options.ok_or_else(Error::empty)?;
        options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromByteStream(&stream, &options)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        reader.SetCurrentMediaType(VIDEO, None, &video_type(&MFVideoFormat_RGB32)?)?;
        let mut format = Format::of(&reader)?;

        let mut round = Duration::ZERO;
        loop {
            let (mut first, mut last, mut step) = (None, Duration::ZERO, Duration::ZERO);
            loop {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(Error::empty());
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    format = Format::of(&reader)?;
                }
                if let Some(sample) = sample {
                    let time = Duration::from_nanos(time.max(0) as u64 * 100);
                    let at = time.saturating_sub(*first.get_or_insert(time));
                    step = at.saturating_sub(last);
                    last = at;
                    let frame = Frame {
                        pixels: format.pixels(&sample)?,
                        width: format.width,
                        height: format.height,
                        at: round + at,
                    };
                    if frames.send(frame).is_err() {
                        return Ok(());
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            // Nothing decoded, or a single picture: no reason to go on.
            if last.is_zero() {
                return Ok(());
            }
            round += last + step;
            reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))?;
        }
    }
}

/// The visible part of the pictures. Decoders pad them to multiples of 16.
struct Format {
    left: usize,
    top: usize,
    width: u32,
    height: u32,
    /// Of the padded picture.
    rows: usize,
    /// Bytes per row; negative if the last row comes first.
    stride: i32,
}

impl Format {
    fn of(reader: &IMFSourceReader) -> Result<Self> {
        unsafe {
            let kind = reader.GetCurrentMediaType(VIDEO)?;
            let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (width, height) = ((size >> 32) as u32, size as u32);
            let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE);
            let mut full = Self {
                left: 0,
                top: 0,
                width,
                height,
                rows: height as usize,
                stride: stride.map_or(width as i32 * 4, |s| s as i32),
            };
            // An `MFVideoArea`: two offsets, each a fraction and a whole number, and the size.
            let mut area = [0; 16];
            if kind
                .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None)
                .is_ok()
            {
                let offset = |at| u32::from(u16::from_le_bytes([area[at], area[at + 1]]));
                let size =
                    |at| u32::from_le_bytes([area[at], area[at + 1], area[at + 2], area[at + 3]]);
                let (left, top) = (offset(2), offset(6));
                let (inner, tall) = (size(8), size(12));
                let fits = |from: u32, size: u32, all: u32| {
                    size > 0 && from.checked_add(size).is_some_and(|end| end <= all)
                };
                if fits(left, inner, width) && fits(top, tall, height) {
                    full.left = left as usize;
                    full.top = top as usize;
                    full.width = inner;
                    full.height = tall;
                }
            }
            Ok(full)
        }
    }

    fn pixels(&self, sample: &IMFSample) -> Result<Vec<u8>> {
        let row = self.width as usize * 4;
        let stride = self.stride.unsigned_abs() as usize;
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            // SAFETY: the locked buffer holds `length` bytes until it is unlocked.
            let all = std::slice::from_raw_parts(data, length as usize);
            let height = self.height as usize;
            let first = if self.stride > 0 {
                self.top
            } else {
                self.rows - self.top - height
            };
            let from = self.left * 4;
            let rows = all.chunks(stride.max(1)).skip(first).take(height);
            let mut pixels = Vec::with_capacity(row * height);
            let fits = rows.clone().all(|r| r.len() >= from + row);
            if fits && self.stride > 0 {
                rows.for_each(|r| pixels.extend_from_slice(&r[from..from + row]));
            } else if fits {
                rows.rev()
                    .for_each(|r| pixels.extend_from_slice(&r[from..from + row]));
            }
            buffer.Unlock()?;
            if pixels.len() != row * height {
                return Err(Error::empty());
            }
            Ok(pixels)
        }
    }
}

/// Whether the file is a WebP with more than one picture.
pub fn is_animated(path: &Path) -> bool {
    let mut head = [0; 21];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head[..4] == b"RIFF"
        && &head[8..16] == b"WEBPVP8X"
        && head[20] & 2 != 0
}

/// Where the video made from an animated cover is kept.
pub fn converted(cover: &Path) -> PathBuf {
    cover.with_extension("mp4")
}

/// The converted video, unless the cover has changed since.
pub fn ready(cover: &Path) -> Option<PathBuf> {
    let video = converted(cover);
    let changed = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
    (changed(&video)? >= changed(cover)?).then_some(video)
}

/// Covers that could not be converted; trying again would only fail again.
static FAILED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

/// Makes a video of an animated cover. Takes some seconds; one at a time.
pub fn convert(cover: &Path) -> Option<PathBuf> {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    // Somebody else may have done it while this waited.
    if let Some(video) = ready(cover) {
        return Some(video);
    }
    if failed.contains(cover) {
        return None;
    }
    let video = converted(cover);
    // The extension tells Media Foundation which kind of file to write.
    let temp = cover.with_extension("part.mp4");
    let written = Session::start().and_then(|_session| encode(cover, &temp));
    if written.is_ok() && fs::rename(&temp, &video).is_ok() {
        return Some(video);
    }
    let _ = fs::remove_file(&temp);
    failed.insert(cover.to_path_buf());
    None
}

fn encode(cover: &Path, target: &Path) -> Result<()> {
    let bad = |_| Error::empty();
    let file = BufReader::new(fs::File::open(cover)?);
    let mut frames = WebPDecoder::new(file)
        .map_err(bad)?
        .into_frames()
        .peekable();
    let duration = |frame: &image::Frame| {
        let (time, parts) = frame.delay().numer_denom_ms();
        // Browsers show frames without a time this long, too.
        match time / parts.max(1) {
            0..=10 => 100,
            ms => ms,
        }
    };
    let Some(Ok(first)) = frames.peek() else {
        return Err(Error::empty());
    };
    let (width, height) = first.buffer().dimensions();
    let scale = (f64::from(SIDE) / f64::from(width.min(height))).min(1.0);
    // The encoder wants even numbers.
    let even = |side: u32| ((f64::from(side) * scale).round() as u32 & !1).max(2);
    let (width, height) = (even(width), even(height));
    let rate = pair(1000, duration(first));

    unsafe {
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(target), None, None)?;
        let describe = |format| -> Result<IMFMediaType> {
            let kind = video_type(format)?;
            kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
            kind.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            Ok(kind)
        };
        let output = describe(&MFVideoFormat_H264)?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, BITRATE)?;
        let stream = writer.AddStream(&output)?;
        let input = describe(&MFVideoFormat_RGB32)?;
        // The first row comes first.
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
        writer.SetInputMediaType(stream, &input, None)?;
        writer.BeginWriting()?;
        let mut at = 0;
        for frame in frames {
            let frame = frame.map_err(bad)?;
            let length = i64::from(duration(&frame)) * 10_000;
            let mut picture = image::imageops::thumbnail(frame.buffer(), width, height);
            picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
            let size = width * height * 4;
            let buffer = MFCreateMemoryBuffer(size)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            // SAFETY: the buffer was made with exactly this size.
            data.copy_from_nonoverlapping(picture.as_ptr(), size as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(size)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at)?;
            sample.SetSampleDuration(length)?;
            writer.WriteSample(stream, &sample)?;
            at += length;
            if at as u128 * 100 > LONGEST.as_nanos() {
                break;
            }
        }
        writer.Finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container of still pictures: red above blue, then green above blue. Their sides are
    /// no multiple of 16, so the decoder pads them.
    fn animation() -> Vec<u8> {
        let chunk = |name: &[u8], body: &[u8]| {
            let mut out = name.to_vec();
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(body);
            out.resize(out.len().next_multiple_of(2), 0);
            out
        };
        let mut frames = Vec::new();
        for top in [[255, 0, 0], [0, 255, 0]].repeat(5) {
            let picture = image::RgbImage::from_fn(60, 60, |_, y| {
                image::Rgb(if y < 32 { top } else { [0, 0, 255] })
            });
            let mut file = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut file)
                .encode(&picture, 60, 60, image::ExtendedColorType::Rgb8)
                .unwrap();
            // Offsets, sizes less one and the duration, three bytes each, and flags.
            let mut body = vec![0, 0, 0, 0, 0, 0, 59, 0, 0, 59, 0, 0, 200, 0, 0, 0];
            body.extend(&file[12..]);
            frames.extend(chunk(b"ANMF", &body));
        }
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &[2, 0, 0, 0, 59, 0, 0, 59, 0, 0]));
        body.extend(chunk(b"ANIM", &[0; 6]));
        body.extend(frames);
        chunk(b"RIFF", &body)
    }

    #[test]
    fn animated_covers_become_videos_that_repeat() {
        let folder = std::env::temp_dir().join(format!("velosonic-motion-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let cover = folder.join("1-abc");
        fs::write(&cover, animation()).unwrap();
        assert!(is_animated(&cover));
        assert!(ready(&cover).is_none());
        let video = convert(&cover).expect("a video");
        assert_eq!(ready(&cover), Some(video.clone()));

        let frames: Vec<Frame> = play(video).into_iter().take(13).collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(frames.len(), 13);
        let color = |frame: &Frame, y: usize| {
            let at = (y * frame.width as usize + 59) * 4;
            let p = &frame.pixels[at..at + 3];
            (0..3).max_by_key(|&i| p[i]).unwrap()
        };
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!((frame.width, frame.height), (60, 60));
            let off = frame.at.as_millis() as i64 - i as i64 * 200;
            assert!(off.abs() < 40, "frame {i} at {:?}", frame.at);
            // Blue, green, red: the top changes, the bottom stays, also in the second round.
            assert_eq!((color(frame, 8), color(frame, 59)), (2 - i % 2, 0));
        }
    }

    #[test]
    fn other_files_are_not_animated() {
        let path = std::env::temp_dir().join(format!("velosonic-still-{}", std::process::id()));
        fs::write(&path, b"RIFF\0\0\0\0WEBPVP8 ............").unwrap();
        assert!(!is_animated(&path));
        assert!(convert(&path).is_none());
        fs::remove_file(&path).unwrap();
        assert!(!is_animated(&path));
    }

    #[test]
    #[ignore = "needs VELOSONIC_TEST_COVER, an animated WebP"]
    fn real_cover() {
        let source = PathBuf::from(std::env::var_os("VELOSONIC_TEST_COVER").unwrap());
        let cover = std::env::temp_dir().join(format!("velosonic-real-{}", std::process::id()));
        fs::copy(&source, &cover).unwrap();
        let start = std::time::Instant::now();
        let video = convert(&cover).unwrap();
        println!(
            "{} bytes in {:?}",
            fs::metadata(&video).unwrap().len(),
            start.elapsed()
        );
        let start = std::time::Instant::now();
        let last = play(video.clone()).into_iter().take(300).last().unwrap();
        println!(
            "300 frames until {:?} decoded in {:?}",
            last.at,
            start.elapsed()
        );
        fs::remove_file(video).unwrap();
        fs::remove_file(cover).unwrap();
    }
}
