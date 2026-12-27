use serde::{Deserialize, Serialize};

use crate::playlist_sort::Overview;

pub const EQ_FREQUENCIES: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Built-in presets, the keys of their names and the values of the iOS app.
pub const EQ_PRESETS: [(&str, [f32; 10]); 9] = [
    ("windows.eq.flat", [0.0; 10]),
    (
        "windows.eq.bass_boost",
        [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    (
        "windows.eq.treble_boost",
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0],
    ),
    (
        "windows.eq.rock",
        [4.0, 3.0, 2.0, 0.0, -1.0, 0.0, 2.0, 3.0, 3.0, 3.0],
    ),
    (
        "windows.eq.pop",
        [-1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0, -1.0, -1.0],
    ),
    (
        "windows.eq.jazz",
        [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0],
    ),
    (
        "windows.eq.classical",
        [3.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 3.0],
    ),
    (
        "windows.eq.electronic",
        [4.0, 3.0, 1.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0],
    ),
    (
        "windows.eq.vocal_boost",
        [-1.0, -1.0, 0.0, 2.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0],
    ),
];

/// An equalizer setting the user has saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqPreset {
    pub name: String,
    pub gains: [f32; 10],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

/// Sizes of one continuous playback batch, as on iOS.
pub const MIX_LIMITS: [u32; 6] = [1, 5, 10, 20, 50, 100];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum MixMode {
    #[default]
    Similar,
    Artist,
    Genre,
    Global,
}

/// Where lyrics come from when Radiant Lyrics has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LyricsSource {
    /// The server, then LRCLIB.
    #[default]
    Auto,
    Server,
    Lrclib,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub volume: f32,
    pub eq_enabled: bool,
    pub eq_gains: [f32; 10],
    /// The user's own, listed after the built-in ones.
    pub eq_presets: Vec<EqPreset>,
    pub replay_gain: ReplayGainMode,
    /// `None` streams the original file.
    pub stream_format: Option<String>,
    pub stream_kbps: Option<u32>,
    /// The same for permanent downloads.
    pub download_format: Option<String>,
    pub download_kbps: Option<u32>,
    /// Stars in the now-playing view.
    pub player_rating: bool,
    /// Japanese names in Latin letters where the server knows them.
    pub romaji: bool,
    pub animated_covers: bool,
    /// Also in the album grids.
    pub animated_grid: bool,
    /// Ask `artwork_api_url` for animated covers the server does not have.
    pub artwork_api: bool,
    pub artwork_api_url: String,
    pub scrobble: bool,
    pub offline: bool,
    /// Sharing gives a `velosonic://` link instead of a public one.
    pub share_app_link: bool,
    pub show_lyrics: bool,
    /// Explicit songs are greyed out and never played.
    pub sfw: bool,
    /// The audio analysis may fetch pieces of songs from the server.
    pub analyze_remote: bool,
    pub analyze_parallel: u32,
    /// Keep a log file of every session.
    pub log: bool,
    pub log_hide_host: bool,
    pub log_hide_user: bool,
    pub log_memory: bool,
    pub log_radiant: bool,
    /// Every sung word as well.
    pub log_radiant_timing: bool,
    /// Save the queue on the server, so another device can resume it.
    pub sync_queue: bool,
    pub cache_limit_mb: u32,
    pub precache: bool,
    pub precache_count: u32,
    /// Keep playing once the queue runs out.
    pub continuous: bool,
    pub continuous_mode: MixMode,
    pub mix_limit: u32,
    pub sonic_similar: bool,
    pub crossfade: bool,
    pub crossfade_seconds: u32,
    pub lyrics_source: LyricsSource,
    pub radiant: bool,
    /// Every sync also fetches the lyrics of all songs not looked at yet.
    pub lyrics_sync: bool,
    pub radiant_romanize: bool,
    pub radiant_synthesize: bool,
    /// Sparks where the singing has got to.
    pub radiant_sparkles: bool,
    /// How the playlists are listed.
    pub playlists: Overview,
    /// The latest first.
    pub recent_searches: Vec<String>,
}

/// How many searches are remembered, as on iOS.
const RECENT_SEARCHES: usize = 10;

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 0.8,
            eq_enabled: false,
            eq_gains: [0.0; 10],
            eq_presets: Vec::new(),
            replay_gain: ReplayGainMode::Off,
            stream_format: None,
            stream_kbps: None,
            download_format: None,
            download_kbps: None,
            player_rating: false,
            romaji: false,
            animated_covers: true,
            animated_grid: false,
            artwork_api: true,
            artwork_api_url: crate::artwork::DEFAULT_API.to_string(),
            scrobble: true,
            offline: false,
            share_app_link: false,
            show_lyrics: false,
            sfw: false,
            analyze_remote: true,
            analyze_parallel: 4,
            log: false,
            log_hide_host: true,
            log_hide_user: true,
            log_memory: false,
            log_radiant: false,
            log_radiant_timing: false,
            sync_queue: false,
            cache_limit_mb: 500,
            precache: false,
            precache_count: 3,
            continuous: false,
            continuous_mode: MixMode::Similar,
            mix_limit: 20,
            sonic_similar: false,
            crossfade: false,
            crossfade_seconds: 5,
            lyrics_source: LyricsSource::Auto,
            radiant: false,
            lyrics_sync: false,
            radiant_romanize: false,
            radiant_synthesize: false,
            radiant_sparkles: true,
            playlists: Overview::default(),
            recent_searches: Vec::new(),
        }
    }
}

impl Settings {
    fn path() -> std::path::PathBuf {
        crate::paths::data_dir().join("settings.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Which preset the equalizer is set to, counting the user's own after the built-in ones.
    pub fn eq_preset(&self) -> Option<usize> {
        let own = self
            .eq_presets
            .iter()
            .position(|p| p.gains == self.eq_gains);
        own.map(|i| i + EQ_PRESETS.len())
            .or_else(|| EQ_PRESETS.iter().position(|p| p.1 == self.eq_gains))
    }

    /// Keeps the current equalizer setting; an own preset of that name is replaced.
    pub fn save_eq_preset(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let gains = self.eq_gains;
        match self.eq_presets.iter_mut().find(|p| p.name == name) {
            Some(preset) => preset.gains = gains,
            None => self.eq_presets.push(EqPreset {
                name: name.to_string(),
                gains,
            }),
        }
    }

    /// Whether the list is another one now.
    pub fn remember_search(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() || self.recent_searches.first().is_some_and(|s| s == text) {
            return false;
        }
        let lower = text.to_lowercase();
        self.recent_searches.retain(|s| s.to_lowercase() != lower);
        self.recent_searches.insert(0, text.to_string());
        self.recent_searches.truncate(RECENT_SEARCHES);
        true
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let temp = Self::path().with_extension("tmp");
            if std::fs::write(&temp, json).is_ok() {
                let _ = std::fs::rename(temp, Self::path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_remembered_once() {
        let mut settings = Settings::default();
        assert!(settings.playlists.ascending);
        for i in 0..12 {
            assert!(settings.remember_search(&format!("Search {i}")));
        }
        assert_eq!(settings.recent_searches.len(), RECENT_SEARCHES);
        assert!(settings.remember_search(" search 5 "));
        assert!(!settings.remember_search("search 5") && !settings.remember_search("  "));
        assert_eq!(settings.recent_searches[..2], ["search 5", "Search 11"]);
        assert_eq!(settings.recent_searches.len(), RECENT_SEARCHES);
    }

    #[test]
    fn own_presets_follow_the_built_in_ones() {
        // Settings of an older version lack the new fields.
        let mut settings: Settings = serde_json::from_str(r#"{"volume":0.5}"#).unwrap();
        assert_eq!(settings.eq_preset(), Some(0));
        assert!(settings.animated_covers && settings.artwork_api);
        assert!(!settings.animated_grid && !settings.romaji);
        assert_eq!(settings.artwork_api_url, crate::artwork::DEFAULT_API);
        settings.eq_gains[3] = 2.5;
        assert_eq!(settings.eq_preset(), None);
        settings.save_eq_preset("  ");
        assert!(settings.eq_presets.is_empty());
        settings.save_eq_preset(" Mine ");
        assert_eq!(settings.eq_preset(), Some(EQ_PRESETS.len()));
        settings.eq_gains[3] = 5.0;
        settings.save_eq_preset("Mine");
        assert_eq!(settings.eq_presets.len(), 1);
        assert_eq!(settings.eq_presets[0].gains[3], 5.0);
    }
}
