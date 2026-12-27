//! Everything known about an album.
use serde_json::Value;
use velosonic_core::l10n::{joined, right_to_left, t, tf};
use velosonic_core::models::{Album, format_duration};
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover;
use super::song_info::{merged, number, part, text};
use super::widgets::*;
use crate::app::VeloSonic;

pub fn content(app: &VeloSonic, album: &Album) -> View {
    let key = (album.server, album.id.clone());
    let details = app.more.details.as_ref().filter(|d| d.0 == key);
    let all = merged(album, details.map_or(&Value::Null, |d| &d.1));
    let plain = |name: &str| text(&all[name]);
    let counted = |name: &str| number(&all[name]);
    let duration = |value: &Value| {
        let seconds = value.as_u64().and_then(|s| u32::try_from(s).ok());
        seconds
            .filter(|s| *s > 0)
            .map(format_duration)
            .unwrap_or_default()
    };

    let mut facts = vec![counted("year")];
    if let Some(count) = album.song_count {
        facts.push(tf("album_detail.track_count", &[&count.to_string()]));
    }
    facts.push(duration(&all["duration"]));
    facts.retain(|f| !f.is_empty());
    let mut head: Vec<View> = vec![
        line(romaji::album(album))
            .font_size(16.0)
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
        dim(romaji::album_artist(album)).into(),
        dim(joined(&facts, right_to_left())).into(),
    ];
    let stars = all["userRating"].as_u64().unwrap_or(0).min(5) as usize;
    if stars > 0 {
        let stars = "\u{2605}".repeat(stars) + &"\u{2606}".repeat(5 - stars);
        head.push(line(&stars).foreground(ThemeBrush::Accent).into());
    }
    let picture = app.cover(album.server, album.cover_art.as_deref());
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
        t("album_info.section.basic"),
        vec![
            ("album_info.field.id", plain("id")),
            ("album_info.field.name", album.display_name().to_string()),
            ("album_info.field.artist", plain("artist")),
            ("album_info.field.year", counted("year")),
            ("album_info.field.genre", plain("genre")),
            ("album_info.field.display_artist", plain("displayArtist")),
            ("album_info.field.sort_name", plain("sortName")),
            ("album_info.field.musicbrainz_id", plain("musicBrainzId")),
            ("album_info.field.artist_id", plain("artistId")),
        ],
    ));
    let compilation = all["isCompilation"] == Value::Bool(true);
    rows.extend(part(
        t("album_info.section.playback"),
        vec![
            ("album_info.field.played", plain("played")),
            ("album_info.field.play_count", counted("playCount")),
            ("album_info.field.created", plain("created")),
            ("album_info.field.user_rating", counted("userRating")),
            ("album_info.field.starred", plain("starred")),
            ("album_info.field.song_count", counted("songCount")),
            ("album_info.field.duration", duration(&all["duration"])),
            (
                "album_info.field.compilation",
                if compilation { "✓" } else { "" }.to_string(),
            ),
        ],
    ));
    rows.extend(part(
        t("album_info.section.extended"),
        vec![
            ("album_info.field.artists", plain("artists")),
            ("album_info.field.genres", plain("genres")),
            ("album_info.field.moods", plain("moods")),
            ("album_info.field.release_types", plain("releaseTypes")),
            ("album_info.field.explicit_status", plain("explicitStatus")),
        ],
    ));
    info_page(rows)
}
