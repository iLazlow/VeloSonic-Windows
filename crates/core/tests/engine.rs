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
        fade: 0.0,
    });
    wait(&events, "gapless", 10, |e| matches!(e, Event::Advanced));
    engine.send(Command::Prepare {
        source: Some((Source::File(media.join("a.mp3")), None)),
        gain: 1.0,
        fade: 0.0,
    });
    wait(&events, "48 to 44.1 kHz", 10, |e| {
        matches!(e, Event::Advanced)
    });
    wait(&events, "after the change", 10, past(0.5));

    println!("crossfade");
    let prepare = |name: &str, fade: f64| {
        engine.send(Command::Prepare {
            source: Some((Source::File(media.join(name)), None)),
            gain: 1.0,
            fade,
        });
    };
    let advanced = |e: &Event| matches!(e, Event::Advanced);
    // a.* last 20 s; with 4 s of fade the next one starts after about 15.5 s.
    for (from, into) in [("a.wav", "a.mp3"), ("a.mp3", "short48.wav")] {
        load(&engine, Source::File(media.join(from)));
        prepare(into, 4.0);
        wait(&events, "start before the fade", 10, past(0.3));
        engine.send(Command::Seek(12.0));
        let asked = Instant::now();
        wait(&events, "crossfade", 10, advanced);
        let after = asked.elapsed().as_secs_f64();
        assert!(
            (2.5..5.0).contains(&after),
            "{from}: advanced after {after}"
        );
        wait(&events, "after the fade", 10, past(0.5));
    }

    println!("pause, seek and stop during a fade");
    for command in ["pause", "seek", "stop"] {
        load(&engine, Source::File(media.join("a.wav")));
        prepare("a.flac", 5.0);
        wait(&events, command, 10, past(0.3));
        engine.send(Command::Seek(13.0));
        wait(&events, command, 10, advanced);
        std::thread::sleep(Duration::from_millis(800));
        match command {
            "pause" => {
                engine.send(Command::Pause);
                wait(&events, command, 5, state(State::Paused));
                std::thread::sleep(Duration::from_secs(1));
                engine.send(Command::Play);
                wait(&events, command, 5, state(State::Playing));
                wait(&events, command, 10, past(2.0));
            }
            "seek" => {
                engine.send(Command::Seek(10.0));
                wait(&events, command, 5, past(10.3));
            }
            _ => {
                engine.send(Command::Stop);
                wait(&events, command, 5, state(State::Stopped));
            }
        }
    }

    println!("crossfade prepared late, and taken back");
    load(&engine, Source::File(media.join("a.wav")));
    wait(&events, "late", 10, past(0.3));
    engine.send(Command::Seek(10.0));
    prepare("a.mp3", 4.0);
    wait(&events, "late crossfade", 15, advanced);
    wait(&events, "late", 10, past(0.5));
    engine.send(Command::Seek(10.0));
    prepare("a.mp3", 4.0);
    std::thread::sleep(Duration::from_secs(1));
    engine.send(Command::Prepare {
        source: None,
        gain: 1.0,
        fade: 0.0,
    });
    wait(&events, "nothing left to advance to", 20, |e| {
        assert!(!matches!(e, Event::Advanced));
        matches!(e, Event::Ended)
    });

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
