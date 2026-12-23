//! Drives the playback engine against real files and a deliberately bad server.
//!
//! Needs an audio device (played at volume 0), a folder with `a.{wav,mp3,m4a,flac}`,
//! `alac.m4a` and `short48.wav`, and the server it was written against:
//! `VELOSONIC_TEST_MEDIA` = folder, `VELOSONIC_TEST_SERVER` = base URL.
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use velosonic_core::audio::{Command, Engine, Event, Source, State};

/// Waits for an event the predicate accepts; panics on errors and on timeout.
fn wait(events: &Receiver<Event>, what: &str, secs: u64, mut wanted: impl FnMut(&Event) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
            if wanted(&event) {
                return;
            }
            assert!(!matches!(event, Event::Error(_)), "{what}: {event:?}");
        }
    }
    panic!("timed out waiting for {what}");
}

fn load(engine: &Engine, source: Source) {
    engine.send(Command::Load {
        source,
        fallback: None,
        gain: 1.0,
        play: true,
        start: 0.0,
    });
}

fn past(seconds: f64) -> impl FnMut(&Event) -> bool {
    move |e| matches!(e, Event::Position(p) if *p > seconds && *p < seconds + 3.0)
}

fn state(wanted: State) -> impl FnMut(&Event) -> bool {
    move |e| matches!(e, Event::State(s) if *s == wanted)
}

#[test]
#[ignore = "needs an audio device and test media"]
fn engine_end_to_end() {
    let media = PathBuf::from(std::env::var("VELOSONIC_TEST_MEDIA").unwrap());
    let server = std::env::var("VELOSONIC_TEST_SERVER").unwrap();
    let url = |mode: &str, name: &str| format!("{server}/{mode}/{name}");
    let (engine, events) = Engine::start();
    engine.send(Command::Volume(0.0));

    for name in ["a.wav", "a.mp3", "a.m4a", "a.flac", "alac.m4a"] {
        for source in [
            Source::File(media.join(name)),
            Source::Stream(url("fast", name), None),
            Source::Stream(url("slow", name), None),
        ] {
            let what = format!("{name} {source:?}");
            println!("{what}");
            load(&engine, source);
            wait(&events, &what, 20, past(0.3));
            engine.send(Command::Pause);
            wait(&events, &what, 5, state(State::Paused));
            engine.send(Command::Play);
            wait(&events, &what, 5, state(State::Playing));
            engine.send(Command::Seek(12.0));
            wait(&events, &what, 20, past(12.3));
            engine.send(Command::Seek(3.0));
            wait(&events, &what, 20, past(3.3));
            engine.send(Command::Stop);
            wait(&events, &what, 5, state(State::Stopped));
        }
    }

    println!("gapless and format change");
    load(&engine, Source::File(media.join("short48.wav")));
    engine.send(Command::Prepare {
        source: Some((Source::File(media.join("short48.wav")), None)),
        gain: 1.0,
    });
    wait(&events, "gapless", 10, |e| matches!(e, Event::Advanced));
    engine.send(Command::Prepare {
        source: Some((Source::File(media.join("a.mp3")), None)),
        gain: 1.0,
    });
    wait(&events, "48 to 44.1 kHz", 10, |e| {
        matches!(e, Event::Advanced)
    });
    wait(&events, "after the change", 10, past(0.5));

    println!("fallback");
    engine.send(Command::Load {
        source: Source::Stream(url("fast", "../slow.py"), None),
        fallback: Some(Source::Stream(url("fast", "a.mp3"), None)),
        gain: 1.0,
        play: true,
        start: 0.0,
    });
    wait(&events, "fallback", 10, past(0.3));

    println!("stalled server");
    load(&engine, Source::Stream(url("stall", "a.wav"), None));
    wait(&events, "start of stalled stream", 10, past(0.3));
    wait(&events, "buffering", 20, state(State::Buffering));
    let asked = Instant::now();
    engine.send(Command::Pause);
    wait(&events, "pause while buffering", 5, |_| true);
    engine.send(Command::Seek(18.0));
    std::thread::sleep(Duration::from_millis(300));
    load(&engine, Source::File(media.join("a.wav")));
    wait(&events, "next track despite the stall", 5, past(0.3));
    assert!(asked.elapsed() < Duration::from_secs(5));

    println!("radio that drops");
    load(&engine, Source::Radio(url("radio", "a.mp3")));
    wait(&events, "radio", 10, past(1.0));
    wait(&events, "radio end", 20, |e| matches!(e, Event::Ended));
}
