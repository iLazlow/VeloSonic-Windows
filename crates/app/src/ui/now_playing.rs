//! The full-window now-playing view: player, song info and similar music.
use velosonic_core::audio::State;
use velosonic_core::l10n::t;
use velosonic_core::models::*;
use velosonic_core::romaji;
use windows_reactor::*;

use super::backdrop::backdrop;
use super::cover::{avatar, cover};
use super::lyrics::{LyricsInput, lyrics_pane};
use super::marquee::{MarqueeInput, marquee};
use super::moving::{Place, moving_cover};
use super::player::{progress, transport};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::state::*;

pub fn view(app: &VeloSonic, emit: &Emit) -> View {
    let track = app.current();
    let art = match &app.radio {
        Some(station) => app.backdrop(station.server, station.art_id().as_deref()),
        None => track.and_then(|t| app.backdrop(t.server, t.cover_art.as_deref())),
    };
    let body: View = if let Some(station) = &app.radio {
        let (name, detail) = match &app.radio_title {
            Some(title) => (title.as_str(), station.name.as_str()),
            None => (station.name.as_str(), t("library.radio.live_stream")),
        };
        centered(column(
            16.0,
            vec![
                middle(moving_cover(
                    app.station_art(station),
                    app.motion(
                        station.server,
                        station.art_id().as_deref(),
                        None,
                        Place::Player,
                    ),
                    320.0,
                )),
                marquee(MarqueeInput {
                    text: name.to_string(),
                    size: 26.0,
                    weight: FontWeight::BOLD,
                    width: 640.0,
                    centered: true,
                }),
                line(detail)
                    .opacity(0.6)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .into(),
                Border::new()
                    .width(340.0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .content(progress(app, emit))
                    .into(),
                Border::new()
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .content(transport(app, emit, 56.0, 20.0))
                    .into(),
            ],
        ))
    } else if let Some(track) = track {
        // Below this width song info and similar music share one column.
        let three = app.width >= 1190.0;
        let mut columns = vec![player_column(app, emit, track)];
        let at_top = |index: i32, content: View| {
            View::from(
                Border::new()
                    .grid_column(index)
                    .vertical_alignment(VerticalAlignment::Top)
                    .content(content),
            )
        };
        let widths = if three {
            vec![340.0, 300.0, 400.0]
        } else {
            vec![340.0, 380.0]
        };
        if app.settings.show_lyrics {
            columns.push(
                Border::new()
                    .grid_column(1)
                    .grid_column_span(widths.len() as i32 - 1)
                    // The columns beside the player, including the gap between them.
                    .content(lyrics(app, emit, track, if three { 732.0 } else { 380.0 }))
                    .into(),
            );
        } else if three {
            columns.push(at_top(1, info_column(app, emit, track)));
            columns.push(at_top(2, similar_column(app, emit, track)));
        } else {
            columns.push(at_top(
                1,
                column(
                    20.0,
                    vec![
                        info_column(app, emit, track),
                        similar_column(app, emit, track),
                    ],
                ),
            ));
        }
        centered(
            Grid::new()
                .columns(
                    widths
                        .into_iter()
                        .map(GridLength::Pixel)
                        .collect::<Vec<_>>(),
                )
                .column_spacing(32.0)
                .keyed_children(keyed_list(columns))
                .into(),
        )
    } else {
        empty(t("player.about.nothing_playing"))
    };
    Grid::new()
        .background(ThemeBrush::SolidBackground)
        .children((
            backdrop(art),
            Border::new()
                .background(ThemeBrush::SolidBackground)
                .opacity(0.55),
            Grid::new()
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    Border::new()
                        .padding(Thickness::new(20.0, 12.0, 0.0, 0.0))
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .content(icon_button(
                            "\u{E70D}",
                            t("windows.back"),
                            send(emit, Message::Back),
                        )),
                    Border::new().grid_row(1).content(body),
                )),
        ))
        .into()
}

/// Centered while it fits, scrolling once it does not.
fn centered(content: View) -> View {
    ScrollViewer::new()
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .content(
            Border::new()
                .padding(Thickness::new(40.0, 12.0, 40.0, 24.0))
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center)
                .content(content),
        )
        .into()
}

fn middle(content: View) -> View {
    Border::new()
        .horizontal_alignment(HorizontalAlignment::Center)
        .content(content)
        .into()
}

fn player_column(app: &VeloSonic, emit: &Emit, track: &Track) -> View {
    let starred = app.is_starred(track.server, &track.id);
    let mut heart = glyph(if starred { "\u{EB52}" } else { "\u{EB51}" }, 18.0);
    if starred {
        heart = heart.foreground(ThemeBrush::AccentText);
    }
    let like_name = t(if starred {
        "track.unlike"
    } else {
        "track.like"
    });
    let like = Button::new()
        .style(ButtonStyle::Subtle)
        .automation_name(like_name)
        .padding(8.0)
        .on_click(send(
            emit,
            Message::ToggleStar(StarKind::Track, track.server, track.id.clone()),
        ))
        .content(heart)
        .tooltip(like_name);
    let mut lyrics_icon = glyph("\u{E90A}", 18.0);
    if app.settings.show_lyrics {
        lyrics_icon = lyrics_icon.foreground(ThemeBrush::AccentText);
    }
    let words = Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .automation_name(t("settings.lyrics"))
        .on_click(send(emit, Message::ToggleLyrics))
        .content(lyrics_icon)
        .tooltip(t("settings.lyrics"));
    let more = Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .automation_name(t("windows.more"))
        .content(glyph("\u{E712}", 18.0))
        .menu(track_menu(&row_context(app, emit), track, 0, false));

    let refs = romaji::track_artists(track);
    let artists = column(
        2.0,
        artist_lines(&refs, 36)
            .into_iter()
            .map(|names| {
                middle(artist_links(
                    emit,
                    track.server,
                    names,
                    16.0,
                    0.65,
                    usize::MAX / 2,
                ))
            })
            .collect(),
    );
    let mut items: Vec<View> = vec![
        Border::new()
            .horizontal_alignment(HorizontalAlignment::Center)
            .margin(Thickness::new(0.0, 0.0, 0.0, 20.0))
            .content(moving_cover(
                app.cover(track.server, track.cover_art.as_deref()),
                app.motion(
                    track.server,
                    track.cover_art.as_deref(),
                    track.album_id.as_deref(),
                    Place::Player,
                ),
                320.0,
            ))
            .into(),
        marquee(MarqueeInput {
            text: romaji::title(track),
            size: 26.0,
            weight: FontWeight::BOLD,
            width: 320.0,
            centered: true,
        }),
        artists,
        middle(row(8.0, vec![like, words, more])),
        if app.settings.player_rating {
            middle(rating(app, emit, track))
        } else {
            StackPanel::new().into()
        },
        Border::new()
            .margin(Thickness::new(0.0, 16.0, 0.0, 0.0))
            .content(progress(app, emit))
            .into(),
        middle(transport(app, emit, 56.0, 20.0)),
    ];
    let quality = format_detail(track);
    if !quality.is_empty() {
        items.push(
            Border::new()
                .horizontal_alignment(HorizontalAlignment::Center)
                .margin(Thickness::new(0.0, 14.0, 0.0, 0.0))
                .padding(Thickness::new(14.0, 6.0, 14.0, 6.0))
                .corner_radius(12.0)
                .background(ThemeBrush::CardBackground)
                .content(line(quality).font_size(12.0).opacity(0.85))
                .into(),
        );
    }
    column(8.0, items)
}

/// Five stars; a click on the last filled one takes the rating away.
fn rating(app: &VeloSonic, emit: &Emit, track: &Track) -> View {
    let stars = app.rating(track);
    let star = |n: u8| {
        let filled = n <= stars;
        let mut icon = glyph(if filled { "\u{E735}" } else { "\u{E734}" }, 16.0);
        icon = if filled {
            icon.foreground(Color::argb(255, 245, 190, 40))
        } else {
            icon.opacity(0.4)
        };
        let chosen = if n == stars { 0 } else { n };
        let name = format!("{}: {n}", t("song_info.field.user_rating"));
        Button::new()
            .automation_name(&name)
            .style(ButtonStyle::Subtle)
            .padding(6.0)
            .on_click(send(
                emit,
                Message::Rate((track.server, track.id.clone()), chosen),
            ))
            .content(icon)
            .tooltip(name)
    };
    row(2.0, (1..=5).map(star).collect())
}

/// "FLAC • 1707 kbps • 24-bit • 44.1 kHz", as far as the server knows.
fn format_detail(track: &Track) -> String {
    let parts = [
        track.suffix.as_ref().map(|s| s.to_uppercase()),
        track
            .bit_rate
            .filter(|b| *b > 0)
            .map(|b| format!("{b} kbps")),
        track
            .bit_depth
            .filter(|b| *b > 0)
            .map(|b| format!("{b}-bit")),
        track
            .sampling_rate
            .filter(|r| *r > 0)
            .map(|r| format!("{} kHz", f64::from(r) / 1000.0)),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" • ")
}

fn card(title: &str, rows: Vec<View>) -> View {
    let mut all: Vec<View> = vec![
        line(title)
            .font_size(16.0)
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
    ];
    all.extend(rows);
    Border::new()
        .corner_radius(16.0)
        .padding(20.0)
        .background(ThemeBrush::CardBackground)
        .content(column(12.0, all))
        .into()
}

fn info_row(label: &str, value: String) -> View {
    Grid::new()
        .columns([GridLength::Pixel(100.0), GridLength::STAR])
        .column_spacing(12.0)
        .children((
            wrapped(label).font_size(13.0).opacity(0.55),
            TextBlock::new()
                .grid_column(1)
                .text(value)
                .text_wrapping(TextWrapping::Wrap),
        ))
        .into()
}

fn info_column(app: &VeloSonic, emit: &Emit, track: &Track) -> View {
    let sound = app.features(track);
    let mut rows: Vec<View> = [
        ("player.about.album", romaji::track_album(track)),
        (
            "player.about.year",
            track.year.filter(|y| *y > 0).map(|y| y.to_string()),
        ),
        ("player.about.genre", track.genre.clone()),
        (
            "player.about.format",
            Some(format_detail(track)).filter(|f| !f.is_empty()),
        ),
        (
            "player.about.play_count",
            track.play_count.filter(|c| *c > 0).map(|c| c.to_string()),
        ),
        (
            "song_info.field.bpm",
            sound
                .filter(|s| s.bpm > 0.0)
                .map(|s| s.bpm.round().to_string()),
        ),
        (
            "analysis.feature.key_mode",
            sound.and_then(|s| s.key).map(|key| key.name()),
        ),
        ("player.about.comment", track.comment.clone()),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.filter(|v| !v.is_empty()).map(|v| info_row(t(key), v)))
    .collect();
    let all = Message::TrackMenu(Box::new(track.clone()), TrackAction::Info);
    rows.push(
        Button::new()
            .on_click(send(emit, all))
            .content(t("song_info.title").to_string())
            .into(),
    );
    let mut cards = vec![card(t("player.about.song_info"), rows)];
    if let Some(about) = app.about_current()
        && !about.biography.is_empty()
    {
        cards.push(card(
            t("player.about.about_artist"),
            vec![
                TextBlock::new()
                    .text(&about.biography)
                    .opacity(0.85)
                    .text_wrapping(TextWrapping::Wrap)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .max_lines(10)
                    .into(),
            ],
        ));
    }
    column(20.0, cards)
}

fn section_title(text: &str) -> View {
    line(text)
        .font_size(16.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .into()
}

/// A tile of the similar-music grids.
fn small_tile(art: View, name: &str, detail: &str, on_click: impl Fn() + 'static) -> View {
    let mut text: Vec<View> = vec![
        art,
        line(name)
            .font_size(12.0)
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
    ];
    if !detail.is_empty() {
        text.push(line(detail).font_size(11.0).opacity(0.6).into());
    }
    Button::new()
        .style(ButtonStyle::Subtle)
        .padding(4.0)
        .vertical_alignment(VerticalAlignment::Top)
        .on_click(on_click)
        .content(
            StackPanel::new()
                .width(82.0)
                .spacing(4.0)
                .keyed_children(keyed_list(text)),
        )
        .into()
}

fn four_wide(mut tiles: Vec<View>) -> View {
    let mut rows = Vec::new();
    while !tiles.is_empty() {
        let rest = tiles.split_off(tiles.len().min(4));
        rows.push(row(4.0, std::mem::replace(&mut tiles, rest)));
    }
    column(8.0, rows)
}

fn similar_column(app: &VeloSonic, emit: &Emit, track: &Track) -> View {
    let Some(about) = app.about_current() else {
        return if app.settings.offline {
            StackPanel::new().into()
        } else {
            ProgressRing::new().is_active(true).into()
        };
    };
    let mut blocks = vec![section_title(t("player.about.similar_songs"))];
    if about.songs.is_empty() {
        blocks.push(dim(t("player.about.no_similar_songs")).into());
    } else {
        let tiles = about
            .songs
            .iter()
            .map(|song| {
                let tile = small_tile(
                    cover(app.cover(song.server, song.cover_art.as_deref()), 82.0),
                    &romaji::title(song),
                    &romaji::track_artist(song),
                    send(
                        emit,
                        Message::Play(std::sync::Arc::new(vec![song.clone()]), 0),
                    ),
                );
                if app.blocked(song) {
                    blocked(tile)
                } else {
                    tile
                }
            })
            .collect();
        blocks.push(four_wide(tiles));
    }
    if !about.artists.is_empty() && track.artist_id.is_some() {
        blocks.push(section_title(t("player.about.similar_artists")));
        let tiles = about
            .artists
            .iter()
            .map(|artist| {
                small_tile(
                    avatar(
                        app.cover(artist.server, artist.cover_art.as_deref()),
                        &artist.name,
                        70.0,
                    ),
                    &artist.name,
                    "",
                    send(
                        emit,
                        Message::Navigate(Page::Artist(artist.server, artist.id.clone())),
                    ),
                )
            })
            .collect();
        blocks.push(four_wide(tiles));
    }
    column(10.0, blocks)
}

fn lyrics(app: &VeloSonic, emit: &Emit, track: &Track, width: f64) -> View {
    let seek = emit.clone();
    let Some(state) = app
        .lyrics
        .as_ref()
        .filter(|l| l.key.track.0 == track.server && l.key.track.1 == track.id)
    else {
        return dim(t("lyrics.loading")).into();
    };
    if state.lyrics.lines.is_empty() {
        return dim(t("lyrics.not_available")).into();
    }
    lyrics_pane(LyricsInput {
        lyrics: state.lyrics.clone(),
        origin: state.origin,
        position: app.position,
        playing: app.state == State::Playing,
        sparkles: app.settings.radiant_sparkles,
        dark: app.dark,
        width,
        // What is left of the window below the title bar and the back button.
        height: (app.height - 150.0).clamp(420.0, 1100.0),
        seek: Callback::new(move |seconds| seek.call(Message::Seek(seconds))),
    })
}
