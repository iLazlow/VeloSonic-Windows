//! Windows "now playing" overlay and media keys (System Media Transport Controls).
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use souvlaki::{MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use velosonic_core::audio::State;
use velosonic_core::models::Track;

use crate::state::External;

/// Plain picture for tracks and radio stations without a cover.
fn placeholder() -> Option<PathBuf> {
    let path = velosonic_core::paths::data_dir().join("no-cover.png");
    if !path.exists() {
        std::fs::write(&path, include_bytes!("../assets/no-cover.png")).ok()?;
    }
    Some(path)
}

pub struct Media {
    controls: Option<MediaControls>,
    /// The shown track while its cover is still being downloaded.
    waiting: Option<(Track, PathBuf)>,
}

impl Media {
    pub fn none() -> Self {
        Self {
            controls: None,
            waiting: None,
        }
    }

    pub fn attach(hwnd: usize, events: Sender<External>) -> Self {
        let config = PlatformConfig {
            dbus_name: "velosonic",
            display_name: "VeloSonic",
            hwnd: Some(hwnd as *mut std::ffi::c_void),
        };
        let controls = MediaControls::new(config).ok().and_then(|mut controls| {
            controls
                .attach(move |event| {
                    let _ = events.send(External::Media(event));
                })
                .ok()?;
            Some(controls)
        });
        Self {
            controls,
            waiting: None,
        }
    }

    pub fn track(&mut self, track: &Track, cover: Option<&Path>) {
        // Text first: a cover Windows cannot load makes the whole update fail.
        self.publish(track, None);
        // Windows keeps the previous picture until it is given another one.
        if let Some(path) = placeholder() {
            self.publish(track, Some(&path));
        }
        self.waiting = cover.map(|path| (track.clone(), path.to_path_buf()));
        self.refresh_cover();
    }

    /// Adds the cover once its file has arrived.
    pub fn refresh_cover(&mut self) {
        if self.waiting.as_ref().is_some_and(|(_, path)| path.exists())
            && let Some((track, path)) = self.waiting.take()
        {
            self.publish(&track, Some(&path));
        }
    }

    fn publish(&mut self, track: &Track, cover: Option<&Path>) {
        let Some(controls) = &mut self.controls else {
            return;
        };
        // Windows only opens files by paths with backslashes.
        let cover = cover.map(|p| format!("file://{}", p.display().to_string().replace('/', "\\")));
        let _ = controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&track.artist),
            album: Some(track.album.as_deref().unwrap_or_default()),
            cover_url: cover.as_deref(),
            duration: (track.duration > 0).then(|| Duration::from_secs(u64::from(track.duration))),
        });
    }

    pub fn playback(&mut self, state: State, position: f64) {
        let Some(controls) = &mut self.controls else {
            return;
        };
        let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
        let _ = controls.set_playback(match state {
            State::Playing | State::Buffering => MediaPlayback::Playing { progress },
            State::Paused => MediaPlayback::Paused { progress },
            State::Stopped => MediaPlayback::Stopped,
        });
    }
}
