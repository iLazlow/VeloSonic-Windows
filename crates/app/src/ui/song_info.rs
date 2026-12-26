//! Everything known about a song.
use serde_json::Value;
use velosonic_core::l10n::t;
use velosonic_core::models::{Track, format_duration};
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover;
use super::settings::section;
use super::widgets::*;
use crate::app::VeloSonic;

/// A value as text: lists joined, objects by their name.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Array(all) => {
            let all: Vec<String> = all.iter().map(text).filter(|t| !t.is_empty()).collect();
            all.join(", ")
        }
        Value::Object(fields) => fields.get("name").map(text).unwrap_or_default(),
        Value::Null | Value::Bool(_) => String::new(),
    }
}

/// Servers say 0 for what they do not know.
fn number(value: &Value) -> String {
    let text = text(value);
    if text == "0" { String::new() } else { text }
}

fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1_000_000.0;
    if megabytes >= 1.0 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1000.0)
    }
}

fn row(name: &str, value: String) -> View {
    Grid::new()
        .columns([GridLength::Pixel(150.0), GridLength::STAR])
        .column_spacing(16.0)
        .margin(Thickness::new(0.0, 2.0, 0.0, 2.0))
        .children((
            dim(name).text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .grid_column(1)
                .text(value)
                .is_text_selection_enabled(true)
                .text_wrapping(TextWrapping::Wrap),
        ))
        .into()
}

/// A heading and its rows, or nothing if all of them are empty.
fn part(name: &str, rows: Vec<(&'static str, String)>) -> Vec<View> {
    let rows = rows.into_iter().filter(|(_, value)| !value.is_empty());
    let mut views: Vec<View> = rows.map(|(name, value)| row(t(name), value)).collect();
    if !views.is_empty() {
        views.insert(0, section(name));
    }
    views
}

/// What the library knows, overlaid with what the server says now.
fn merged(track: &Track, server: &Value) -> Value {
    let mut all = serde_json::to_value(track).unwrap_or_default();
    if let (Some(all), Some(server)) = (all.as_object_mut(), server.as_object()) {
        all.extend(server.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    all
}

pub fn content(app: &VeloSonic, track: &Track) -> View {
    let key = (track.server, track.id.clone());
    let details = app.song_details.as_ref().filter(|d| d.key == key);
    let song = merged(track, details.map_or(&Value::Null, |d| &d.server));
    let plain = |name: &str| text(&song[name]);
    let counted = |name: &str| number(&song[name]);
    let with = |value: String, unit: &str| {
        if value.is_empty() {
            value
        } else {
            format!("{value} {unit}")
        }
    };
    let stars = app.ratings.get(&key).copied().unwrap_or(0).min(5);
    let stars_text = "\u{2605}".repeat(stars.into()) + &"\u{2606}".repeat((5 - stars).into());

    let mut facts: Vec<String> = Vec::new();
    facts.extend(track.year.filter(|y| *y > 0).map(|y| y.to_string()));
    facts.push(format_duration(track.duration));
    let mut head: Vec<View> = vec![
        line(romaji::title(track))
            .font_size(16.0)
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
        dim(track.artist.clone()).into(),
        dim(facts.join(" • ")).into(),
    ];
    if stars > 0 {
        head.push(line(&stars_text).foreground(ThemeBrush::Accent).into());
    }
    let picture = app.cover(track.server, track.cover_art.as_deref());
    let mut rows: Vec<View> = vec![
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(14.0)
            .children((
                cover::cover(picture, 80.0),
                Border::new().grid_column(1).content(column(2.0, head)),
            ))
            .into(),
    ];

    rows.extend(part(
        t("song_info.section.basic"),
        vec![
            ("song_info.field.id", plain("id")),
            ("song_info.field.title", plain("title")),
            ("song_info.field.parent", plain("parent")),
            ("song_info.field.album", plain("album")),
            ("song_info.field.artist", plain("artist")),
            ("song_info.field.album_id", plain("albumId")),
            ("song_info.field.artist_id", plain("artistId")),
            ("song_info.field.genre", plain("genre")),
            ("song_info.field.genres", plain("genres")),
            ("song_info.field.track", counted("track")),
            ("song_info.field.year", counted("year")),
        ],
    ));
    rows.extend(part(
        t("song_info.section.audio"),
        vec![
            ("song_info.field.content_type", plain("contentType")),
            ("song_info.field.suffix", plain("suffix")),
            ("song_info.field.bitrate", with(counted("bitRate"), "kbps")),
            ("song_info.field.bit_depth", counted("bitDepth")),
            (
                "song_info.field.size",
                song["size"].as_u64().map(size).unwrap_or_default(),
            ),
            ("song_info.field.duration", format_duration(track.duration)),
            ("song_info.field.path", plain("path")),
            ("song_info.field.created", plain("created")),
            ("song_info.field.played", plain("played")),
            ("song_info.field.starred", plain("starred")),
            ("song_info.field.play_count", counted("playCount")),
            (
                "song_info.field.user_rating",
                if stars > 0 {
                    stars.to_string()
                } else {
                    String::new()
                },
            ),
        ],
    ));
    if let Some(file) = details.and_then(|d| d.file.as_ref()) {
        let kbps = file.size * 8 / 1000 / u64::from(track.duration.max(1));
        rows.extend(part(
            t("song_info.section.local_file"),
            vec![
                (
                    "song_info.field.local_storage",
                    t(if file.downloaded {
                        "song_info.value.downloaded"
                    } else {
                        "song_info.value.cached"
                    })
                    .to_string(),
                ),
                ("song_info.field.local_format", file.format.clone()),
                ("song_info.field.local_bitrate", format!("≈ {kbps} kbps")),
                ("song_info.field.local_size", size(file.size)),
            ],
        ));
    }
    let sound = app.features(track);
    rows.extend(part(
        t("song_info.section.extended"),
        vec![
            (
                "song_info.field.sampling_rate",
                with(counted("samplingRate"), "Hz"),
            ),
            ("song_info.field.channel_count", counted("channelCount")),
            ("song_info.field.comment", plain("comment")),
            ("song_info.field.sort_name", plain("sortName")),
            ("song_info.field.musicbrainz_id", plain("musicBrainzId")),
            (
                "song_info.field.bpm",
                sound
                    .filter(|s| s.bpm > 0.0)
                    .map_or_else(|| counted("bpm"), |s| s.bpm.round().to_string()),
            ),
            (
                "analysis.feature.key_mode",
                sound
                    .and_then(|s| s.key)
                    .map(|k| k.name())
                    .unwrap_or_default(),
            ),
            ("song_info.field.display_artist", plain("displayArtist")),
            (
                "song_info.field.display_album_artist",
                plain("displayAlbumArtist"),
            ),
            ("song_info.field.display_composer", plain("displayComposer")),
            ("song_info.field.explicit_status", plain("explicitStatus")),
            ("song_info.field.isrc", plain("isrc")),
        ],
    ));
    ScrollViewer::new()
        .max_height(520.0)
        .content(
            Border::new()
                .padding(Thickness::new(0.0, 0.0, 18.0, 0.0))
                .content(column(0.0, rows)),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_server_adds_to_what_the_library_knows() {
        let track = Track {
            title: "Old".into(),
            genre: Some("Pop".into()),
            bit_rate: Some(320),
            ..Track::default()
        };
        let server = json!({
            "title": "New", "bpm": 0, "isrc": ["A", "B"], "genres": [{"name": "X"}, {"name": "Y"}],
        });
        let song = merged(&track, &server);
        assert_eq!(text(&song["title"]), "New");
        assert_eq!(text(&song["genre"]), "Pop");
        assert_eq!(number(&song["bitRate"]), "320");
        assert_eq!(text(&song["isrc"]), "A, B");
        assert_eq!(text(&song["genres"]), "X, Y");
        assert_eq!(number(&song["bpm"]), "");
        assert_eq!(text(&song["comment"]) + &text(&song["nothing"]), "");
        assert_eq!(text(&merged(&track, &Value::Null)["title"]), "Old");
    }
}
