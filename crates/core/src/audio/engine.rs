//! The playback thread. The UI only sends [`Command`]s and receives [`Event`]s.
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use symphonia::default::formats::MpaReader;

use super::dsp::Equalizer;
use super::source::{self, Gauge, Source};

pub enum Command {
    Load {
        source: Source,
        /// Tried if `source` cannot be opened or decoded.
        fallback: Option<Source>,
        /// Linear ReplayGain factor.
        gain: f32,
        play: bool,
        start: f64,
    },
    /// The track to continue with without a gap. Replaces any earlier one.
    Prepare {
        source: Option<(Source, Option<Source>)>,
        gain: f32,
        /// Seconds to crossfade into it, 0 to join without a gap. Only applies if both
        /// tracks are completely there by then.
        fade: f64,
    },
    Play,
    Pause,
    Stop,
    Seek(f64),
    Volume(f32),
    Equalizer {
        enabled: bool,
        gains: [f32; 10],
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Stopped,
    Buffering,
    Playing,
    Paused,
}

#[derive(Clone, Debug)]
pub enum Event {
    State(State),
    /// Seconds into the current track.
    Position(f64),
    /// The prepared track started on its own.
    Advanced,
    /// The track finished and nothing was prepared.
    Ended,
    Error(String),
}

struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    channels: usize,
    gain: f32,
    scratch: Vec<f32>,
    gauge: Gauge,
}

impl Decoder {
    fn open_either(
        source: &Source,
        fallback: Option<&Source>,
        gain: f32,
        pending: &Arc<AtomicUsize>,
    ) -> Result<Box<Self>, String> {
        Self::open(source, gain, pending)
            .or_else(|error| match fallback {
                Some(other) => Self::open(other, gain, pending),
                None => Err(error),
            })
            .map(Box::new)
    }

    fn open(source: &Source, gain: f32, pending: &Arc<AtomicUsize>) -> Result<Self, String> {
        let (media, mut gauge) =
            source::open(source, pending.clone()).map_err(|e| e.to_string())?;
        let stream = MediaSourceStream::new(media, Default::default());
        let mut format = symphonia::default::get_probe()
            .probe(
                &Hint::new(),
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| format!("unsupported format: {e}"))?;
        gauge.opened(format.format_info().short_name == "mp3");
        let length = format
            .default_track(TrackType::Audio)
            .and_then(|t| t.num_frames);
        if gauge.even_mp3() && length.is_none() {
            // Without a header the length follows from the file size, known only now.
            let stream = format.into_inner();
            let reader = MpaReader::try_new(stream, FormatOptions::default())
                .map_err(|e| format!("unsupported format: {e}"))?;
            format = Box::new(reader);
        }
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("no audio track")?;
        let id = track.id;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or("missing codec parameters")?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|e| format!("unsupported codec: {e}"))?;
        let mut this = Self {
            format,
            decoder,
            track: id,
            rate: 0,
            channels: 0,
            gain,
            scratch: Vec::new(),
            gauge,
        };
        // The real rate and channel count are only certain after the first packet (HE-AAC).
        if !this.decode()? {
            return Err("empty stream".into());
        }
        Ok(this)
    }

    /// Fills `scratch` with the next packet. `false` means end of track.
    fn decode(&mut self) -> Result<bool, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buffer) => {
                    self.rate = buffer.spec().rate();
                    self.channels = buffer.spec().channels().count();
                    self.scratch.resize(buffer.samples_interleaved(), 0.0);
                    buffer.copy_to_slice_interleaved(&mut self.scratch);
                    if self.scratch.is_empty() {
                        continue;
                    }
                    return Ok(true);
                }
                Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<(), String> {
        let time = Time::try_from_secs_f64(seconds.max(0.0)).ok_or("invalid position")?;
        let to = || SeekTo::Time {
            time,
            track_id: Some(self.track),
        };
        // An MP3 has no index: the exact way reads all of it up to the position.
        let estimated = self.gauge.estimates() && self.format.seek(SeekMode::Coarse, to()).is_ok();
        if !estimated {
            self.format
                .seek(SeekMode::Accurate, to())
                .map_err(|e| e.to_string())?;
        }
        self.decoder.reset();
        self.scratch.clear();
        Ok(())
    }
}

/// A piece of a song in mono, at about 22 kHz.
pub struct Excerpt {
    pub samples: Vec<f32>,
    pub rate: u32,
}

/// Whether this file can be played, from a look at its beginning.
pub fn check(path: &Path) -> Result<(), String> {
    let pending = Arc::new(AtomicUsize::new(0));
    Decoder::open(&Source::File(path.to_path_buf()), 1.0, &pending).map(drop)
}

/// Reads up to `seconds` of a file from `start` on, or from the beginning if it cannot jump.
pub fn excerpt(path: &Path, start: f64, seconds: f64) -> Result<Excerpt, String> {
    let source = Source::File(path.to_path_buf());
    let pending = Arc::new(AtomicUsize::new(0));
    let mut decoder = Decoder::open(&source, 1.0, &pending)?;
    if start > 0.0 && decoder.seek(start).is_err() {
        decoder = Decoder::open(&source, 1.0, &pending)?;
    }
    let (rate, channels) = (decoder.rate, decoder.channels.max(1));
    let together = (f64::from(rate) / 22_050.0).round().max(1.0) as usize;
    let wanted = (seconds * f64::from(rate)) as usize / together;
    let mut samples = Vec::with_capacity(wanted);
    let mut rest: Vec<f32> = Vec::new();
    while samples.len() < wanted {
        rest.append(&mut decoder.scratch);
        let whole = rest.len() / (together * channels) * (together * channels);
        samples.extend(
            rest.drain(..whole)
                .as_slice()
                .chunks(together * channels)
                .map(|c| c.iter().sum::<f32>() / c.len() as f32),
        );
        // A cut-off file ends with an error; what came before is good.
        match decoder.decode() {
            Ok(true) if (decoder.rate, decoder.channels) == (rate, channels) => {}
            _ => break,
        }
    }
    samples.truncate(wanted);
    if samples.is_empty() {
        return Err("no sound".into());
    }
    Ok(Excerpt {
        samples,
        rate: rate / together as u32,
    })
}

/// What every output obeys, also the one that is fading out.
#[derive(Default)]
struct Controls {
    volume: AtomicU64,
    paused: AtomicBool,
}

/// Samples waiting for the sound card.
#[derive(Default)]
struct Ring {
    samples: Mutex<VecDeque<f32>>,
    controls: Arc<Controls>,
    broken: AtomicBool,
}

impl Ring {
    fn new(controls: &Arc<Controls>) -> Arc<Self> {
        Arc::new(Self {
            controls: controls.clone(),
            ..Default::default()
        })
    }
}

struct Output {
    stream: cpal::Stream,
    rate: u32,
    channels: usize,
}

fn open_output(ring: &Arc<Ring>, rate: u32, channels: usize) -> Result<Output, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no audio output device")?;
    let config = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate: rate,
        buffer_size: cpal::BufferSize::Default,
    };
    let data = ring.clone();
    let errors = ring.clone();
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                out.fill(0.0);
                if data.controls.paused.load(Ordering::Relaxed) {
                    return;
                }
                let volume = f32::from_bits(data.controls.volume.load(Ordering::Relaxed) as u32);
                let mut samples = data.samples.lock().unwrap();
                let n = out.len().min(samples.len());
                for (slot, sample) in out.iter_mut().zip(samples.drain(..n)) {
                    *slot = (sample * volume).clamp(-1.0, 1.0);
                }
            },
            move |_| errors.broken.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(|e| format!("audio output: {e}"))?;
    stream.play().map_err(|e| format!("audio output: {e}"))?;
    Ok(Output {
        stream,
        rate,
        channels,
    })
}

enum Message {
    Command(Command),
    Opened {
        generation: u64,
        result: Result<Box<Decoder>, String>,
        start: f64,
    },
    Prepared {
        generation: u64,
        result: Result<Box<Decoder>, String>,
    },
}

/// Handle to the playback thread.
#[derive(Clone)]
pub struct Engine {
    commands: Sender<Message>,
    controls: Arc<Controls>,
    /// Queued commands that must not wait behind a blocking network read.
    pending: Arc<AtomicUsize>,
}

fn interrupts(command: &Command) -> bool {
    matches!(
        command,
        Command::Load { .. } | Command::Stop | Command::Seek(_)
    )
}

impl Engine {
    pub fn start() -> (Self, Receiver<Event>) {
        let (commands, inbox) = mpsc::channel();
        let (events, outbox) = mpsc::channel();
        let loopback = commands.clone();
        let controls = Arc::new(Controls::default());
        let pending = Arc::new(AtomicUsize::new(0));
        let (shared_controls, shared_pending) = (controls.clone(), pending.clone());
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                Player::new(loopback, events, shared_controls, shared_pending).run(inbox)
            })
            .expect("cannot start the audio thread");
        let engine = Self {
            commands,
            controls,
            pending,
        };
        (engine, outbox)
    }

    pub fn send(&self, command: Command) {
        // Silence at once, even if the audio thread is busy.
        if matches!(command, Command::Pause) {
            self.controls.paused.store(true, Ordering::Relaxed);
        }
        if interrupts(&command) {
            self.pending.fetch_add(1, Ordering::Relaxed);
        }
        let _ = self.commands.send(Message::Command(command));
    }
}

struct Player {
    loopback: Sender<Message>,
    events: Sender<Event>,
    controls: Arc<Controls>,
    ring: Arc<Ring>,
    output: Option<Output>,
    current: Option<Box<Decoder>>,
    next: Option<Box<Decoder>>,
    /// Decoded samples held back, so the end of a track is known before it is heard.
    ahead: VecDeque<f32>,
    /// Seconds to crossfade into `next`.
    fade: f64,
    /// Frames done and total of the current fade-in.
    fade_in: Option<(u64, u64)>,
    /// The previous track while it fades out, on an output of its own.
    outgoing: Option<(Output, Arc<Ring>)>,
    equalizer: Equalizer,
    eq: (bool, [f32; 10]),
    state: State,
    want_play: bool,
    load_generation: u64,
    prepare_generation: u64,
    /// Frames of the current track that were handed to the ring, counted from `base` seconds.
    queued: u64,
    base: f64,
    finished: bool,
    reported: Instant,
    pending: Arc<AtomicUsize>,
    /// Since when playback has been waiting for the network.
    starved: Option<Instant>,
}

impl Player {
    fn new(
        loopback: Sender<Message>,
        events: Sender<Event>,
        controls: Arc<Controls>,
        pending: Arc<AtomicUsize>,
    ) -> Self {
        controls
            .volume
            .store(u64::from(1f32.to_bits()), Ordering::Relaxed);
        Self {
            loopback,
            events,
            ring: Ring::new(&controls),
            controls,
            output: None,
            current: None,
            next: None,
            ahead: VecDeque::new(),
            fade: 0.0,
            fade_in: None,
            outgoing: None,
            equalizer: Equalizer::default(),
            eq: (false, [0.0; 10]),
            state: State::Stopped,
            want_play: false,
            load_generation: 0,
            prepare_generation: 0,
            queued: 0,
            base: 0.0,
            finished: false,
            reported: Instant::now(),
            pending,
            starved: None,
        }
    }

    fn run(mut self, inbox: Receiver<Message>) {
        loop {
            let busy = self.fill();
            let wait = if busy {
                Duration::ZERO
            } else if matches!(self.state, State::Playing | State::Buffering) {
                Duration::from_millis(20)
            } else {
                Duration::from_millis(500)
            };
            match inbox.recv_timeout(wait) {
                Ok(message) => self.handle(message),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            self.report();
        }
    }

    fn set_state(&mut self, state: State) {
        if self.state != state {
            self.state = state;
            let _ = self.events.send(Event::State(state));
        }
    }

    fn buffered_frames(&self) -> u64 {
        let channels = self.output.as_ref().map_or(2, |o| o.channels);
        (self.ring.samples.lock().unwrap().len() / channels) as u64
    }

    fn position(&self) -> f64 {
        let Some(output) = &self.output else {
            return self.base;
        };
        let played = self.queued.saturating_sub(self.buffered_frames());
        self.base + played as f64 / f64::from(output.rate)
    }

    fn report(&mut self) {
        if self.state == State::Playing && self.reported.elapsed() >= Duration::from_millis(250) {
            self.reported = Instant::now();
            let _ = self.events.send(Event::Position(self.position()));
        }
    }

    fn flush(&mut self, base: f64) {
        self.ring.samples.lock().unwrap().clear();
        self.queued = 0;
        self.base = base;
        self.finished = false;
        self.starved = None;
    }

    fn stop(&mut self) {
        self.load_generation += 1;
        self.prepare_generation += 1;
        self.current = None;
        self.next = None;
        self.fade = 0.0;
        self.drop_held();
        self.flush(0.0);
        self.output = None;
        self.set_state(State::Stopped);
    }

    /// Forgets what is held back and any fade under way.
    fn drop_held(&mut self) {
        self.ahead.clear();
        self.fade_in = None;
        self.outgoing = None;
    }

    /// Frames to keep in `ahead`. None for a track that is still arriving.
    fn held_frames(&self, rate: u32) -> u64 {
        match &self.current {
            Some(decoder) if self.fade > 0.0 && decoder.gauge.complete() => {
                (self.fade * f64::from(rate)) as u64
            }
            _ => 0,
        }
    }

    /// Hands the first `count` held samples to the sound card.
    fn feed(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let Some(channels) = self.output.as_ref().map(|o| o.channels) else {
            return;
        };
        let mut samples: Vec<f32> = self.ahead.drain(..count.min(self.ahead.len())).collect();
        self.equalizer.process(&mut samples);
        if let Some((done, total)) = &mut self.fade_in {
            for frame in samples.chunks_mut(channels) {
                let level = (*done as f32 / *total as f32).min(1.0);
                frame.iter_mut().for_each(|s| *s *= level);
                *done += 1;
            }
            if done >= total {
                self.fade_in = None;
            }
        }
        self.queued += (samples.len() / channels) as u64;
        self.ring.samples.lock().unwrap().extend(samples);
    }

    fn fail(&mut self, message: String) {
        self.stop();
        let _ = self.events.send(Event::Error(message));
    }

    /// Makes the output match the current decoder and hands it the first samples.
    fn begin(&mut self) -> Result<(), String> {
        let Some(decoder) = &self.current else {
            return Ok(());
        };
        let (rate, channels) = (decoder.rate, decoder.channels);
        let matches = self
            .output
            .as_ref()
            .is_some_and(|o| o.rate == rate && o.channels == channels)
            && !self.ring.broken.load(Ordering::Relaxed);
        if !matches {
            self.output = None;
            self.ring.broken.store(false, Ordering::Relaxed);
            self.output = Some(open_output(&self.ring, rate, channels)?);
        }
        self.equalizer
            .configure(self.eq.0, &self.eq.1, rate, channels);
        Ok(())
    }

    /// Keeps about half a second with the sound card, plus what a crossfade holds back.
    /// Returns whether more work is waiting.
    fn fill(&mut self) -> bool {
        if self.ring.broken.load(Ordering::Relaxed) && self.current.is_some() {
            // The default device changed or vanished: keep the position and reopen.
            let position = self.position();
            self.output = None;
            self.outgoing = None;
            self.flush(position);
            if let Err(e) = self.begin() {
                self.fail(e);
                return false;
            }
        }
        if self.outgoing.as_ref().is_some_and(|(_, ring)| {
            ring.broken.load(Ordering::Relaxed) || ring.samples.lock().unwrap().is_empty()
        }) {
            self.outgoing = None;
        }
        let Some((rate, channels)) = self.output.as_ref().map(|o| (o.rate, o.channels)) else {
            return false;
        };
        if self.current.is_none() {
            return false;
        }
        if self.finished {
            if self.buffered_frames() == 0 {
                self.stop();
                let _ = self.events.send(Event::Ended);
            }
            return false;
        }
        let target = u64::from(rate / 2);
        let held = self.held_frames(rate);
        let buffered = self.buffered_frames();
        if buffered < target {
            let spare = (self.ahead.len() / channels).saturating_sub(held as usize);
            let mut frames = spare.min((target - buffered) as usize);
            // Running low: what is held back matters less than a dropout.
            let low = u64::from(rate / 10);
            if buffered + (frames as u64) < low {
                frames = (self.ahead.len() / channels).min((low - buffered) as usize);
            }
            self.feed(frames * channels);
        }
        if self.buffered_frames() + (self.ahead.len() / channels) as u64 >= target + held {
            return false;
        }

        let decoder = self.current.as_mut().unwrap();
        if decoder.scratch.is_empty() {
            // Only decode when it cannot block on the network.
            if !decoder.gauge.ready() {
                let since = *self.starved.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(30) {
                    self.fail("the server stopped sending data".into());
                } else if self.want_play && self.buffered_frames() == 0 {
                    self.set_state(State::Buffering);
                }
                return false;
            }
            match decoder.decode() {
                Ok(true) => {}
                Ok(false) => return self.end_of_track(),
                Err(e) => {
                    // A waiting command cut the read short; it decides what happens next.
                    if self.pending.load(Ordering::Relaxed) == 0 {
                        self.fail(e);
                    }
                    return false;
                }
            }
        }
        self.starved = None;
        if self.state == State::Buffering {
            self.set_state(if self.want_play {
                State::Playing
            } else {
                State::Paused
            });
        }
        let decoder = self.current.as_mut().unwrap();
        if decoder.rate != rate {
            // Format changed inside the stream.
            self.ahead.clear();
            if let Err(e) = self.begin() {
                self.fail(e);
            }
            return true;
        }
        let gain = decoder.gain;
        self.ahead
            .extend(decoder.scratch.drain(..).map(|s| s * gain));
        true
    }

    fn end_of_track(&mut self) -> bool {
        let Some((rate, channels)) = self.output.as_ref().map(|o| (o.rate, o.channels)) else {
            return false;
        };
        let complete = |d: &Option<Box<Decoder>>| d.as_ref().is_some_and(|d| d.gauge.complete());
        // A tail of less than a quarter second is not worth fading.
        if self.fade > 0.0
            && complete(&self.current)
            && complete(&self.next)
            && self.ahead.len() / channels >= (rate / 4) as usize
        {
            return self.want_play && self.crossfade();
        }
        self.feed(self.ahead.len());
        let same_format = |a: &Decoder, b: &Decoder| a.rate == b.rate && a.channels == b.channels;
        match (&self.current, &self.next) {
            (Some(a), Some(b)) if same_format(a, b) => {
                let tail = self.buffered_frames();
                // Announce it when it is about to be heard, not seconds before.
                if tail > u64::from(rate / 2) {
                    return false;
                }
                // Gapless: the next samples go straight behind the ones still buffered.
                self.current = self.next.take();
                self.base = -(tail as f64) / f64::from(rate);
                self.queued = tail;
                let _ = self.events.send(Event::Advanced);
                true
            }
            (_, Some(_)) => {
                // Different format: let the buffer drain, then reopen the device.
                if self.buffered_frames() > 0 {
                    return false;
                }
                self.current = self.next.take();
                self.flush(0.0);
                if let Err(e) = self.begin() {
                    self.fail(e);
                    return false;
                }
                let _ = self.events.send(Event::Advanced);
                true
            }
            _ => {
                self.finished = true;
                false
            }
        }
    }

    /// Lets the held tail fade out on the old output while `next` fades in on a new one.
    fn crossfade(&mut self) -> bool {
        let (Some(next), Some(output)) = (&self.next, &self.output) else {
            return false;
        };
        let (old_rate, old_channels) = (output.rate, output.channels);
        let ring = Ring::new(&self.controls);
        let opened = match open_output(&ring, next.rate, next.channels) {
            Ok(opened) => opened,
            Err(_) => {
                // No second output: join them without a fade.
                self.fade = 0.0;
                return true;
            }
        };
        // What the old output still has to play before the tail starts.
        let lead = self.buffered_frames() as f64 / f64::from(old_rate);
        let mut tail: Vec<f32> = self.ahead.drain(..).collect();
        self.equalizer.process(&mut tail);
        let frames = tail.len() / old_channels;
        for (i, frame) in tail.chunks_mut(old_channels).enumerate() {
            let level = 1.0 - i as f32 / frames as f32;
            frame.iter_mut().for_each(|s| *s *= level);
        }
        self.ring.samples.lock().unwrap().extend(tail);

        let (rate, channels) = (opened.rate, opened.channels);
        let silence = (lead * f64::from(rate)) as u64;
        ring.samples
            .lock()
            .unwrap()
            .resize(silence as usize * channels, 0.0);
        let old_ring = std::mem::replace(&mut self.ring, ring);
        self.outgoing = self.output.replace(opened).map(|o| (o, old_ring));
        self.current = self.next.take();
        self.equalizer
            .configure(self.eq.0, &self.eq.1, rate, channels);
        self.queued = silence;
        self.base = -lead;
        let overlap = frames as f64 / f64::from(old_rate);
        self.fade_in = Some((0, (overlap * f64::from(rate)).max(1.0) as u64));
        let _ = self.events.send(Event::Advanced);
        true
    }

    fn outputs(&self) -> impl Iterator<Item = &Output> {
        self.output
            .iter()
            .chain(self.outgoing.iter().map(|(o, _)| o))
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Command(command) => {
                if interrupts(&command) {
                    self.pending.fetch_sub(1, Ordering::Relaxed);
                }
                self.command(command)
            }
            Message::Opened {
                generation,
                result,
                start,
            } => {
                if generation != self.load_generation {
                    return;
                }
                let started = result.and_then(|decoder| {
                    self.current = Some(decoder);
                    self.flush(start);
                    self.controls
                        .paused
                        .store(!self.want_play, Ordering::Relaxed);
                    self.begin()
                });
                match started {
                    Ok(()) => {
                        self.set_state(if self.want_play {
                            State::Playing
                        } else {
                            State::Paused
                        });
                        let _ = self.events.send(Event::Position(start));
                    }
                    Err(e) => self.fail(e),
                }
            }
            Message::Prepared { generation, result } => {
                // A failure here is reported when the track is loaded normally.
                if generation == self.prepare_generation {
                    self.next = result.ok();
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Load {
                source,
                fallback,
                gain,
                play,
                start,
            } => {
                self.stop();
                self.want_play = play;
                self.set_state(State::Buffering);
                let generation = self.load_generation;
                let loopback = self.loopback.clone();
                let pending = self.pending.clone();
                std::thread::spawn(move || {
                    // A resume position may lie far into a download: seek out here, where
                    // waiting for it holds nothing up.
                    let result = Decoder::open_either(&source, fallback.as_ref(), gain, &pending)
                        .and_then(|mut decoder| {
                            if start > 0.0 {
                                decoder.seek(start)?;
                            }
                            decoder.gauge.make_interruptible();
                            Ok(decoder)
                        });
                    let _ = loopback.send(Message::Opened {
                        generation,
                        result,
                        start,
                    });
                });
            }
            Command::Prepare { source, gain, fade } => {
                self.prepare_generation += 1;
                self.next = None;
                self.fade = if source.is_some() { fade } else { 0.0 };
                if let Some((source, fallback)) = source {
                    let generation = self.prepare_generation;
                    let loopback = self.loopback.clone();
                    let pending = self.pending.clone();
                    std::thread::spawn(move || {
                        let result =
                            Decoder::open_either(&source, fallback.as_ref(), gain, &pending);
                        if let Ok(decoder) = &result {
                            decoder.gauge.make_interruptible();
                        }
                        let _ = loopback.send(Message::Prepared { generation, result });
                    });
                }
            }
            Command::Play => {
                self.want_play = true;
                if self.current.is_some() {
                    self.controls.paused.store(false, Ordering::Relaxed);
                    for output in self.outputs() {
                        let _ = output.stream.play();
                    }
                    self.set_state(State::Playing);
                }
            }
            Command::Pause => {
                self.want_play = false;
                if self.current.is_some() {
                    self.controls.paused.store(true, Ordering::Relaxed);
                    for output in self.outputs() {
                        let _ = output.stream.pause();
                    }
                    self.set_state(State::Paused);
                }
            }
            Command::Stop => self.stop(),
            Command::Seek(seconds) => {
                let Some(decoder) = &mut self.current else {
                    return;
                };
                match decoder.seek(seconds) {
                    Ok(()) => {
                        self.drop_held();
                        self.flush(seconds);
                        let _ = self.events.send(Event::Position(seconds));
                    }
                    Err(e) => {
                        if self.pending.load(Ordering::Relaxed) == 0 {
                            let _ = self.events.send(Event::Error(e));
                        }
                    }
                }
            }
            Command::Volume(volume) => {
                // Squared so the slider feels even to the ear.
                let v = volume.clamp(0.0, 1.0);
                self.controls
                    .volume
                    .store(u64::from((v * v).to_bits()), Ordering::Relaxed);
            }
            Command::Equalizer { enabled, gains } => {
                self.eq = (enabled, gains);
                if let Some(output) = &self.output {
                    self.equalizer
                        .configure(enabled, &gains, output.rate, output.channels);
                }
            }
        }
    }
}
