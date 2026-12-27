//! The search page: hits by kind, or what was looked for before.
use std::sync::Arc;

use velosonic_core::l10n::t;
use velosonic_core::models::Artist;
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover::avatar;
use super::pages::station_row;
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::search::{FindStep, HitKind};
use crate::state::*;

const TOP_SONGS: usize = 5;
const TOP_STATIONS: usize = 2;

pub fn page(app: &VeloSonic, emit: &Emit) -> View {
    let title = header(t("tab.search"), Vec::new());
    if app.search.trim().is_empty() {
        return super::widgets::page(title, recent(app, emit));
    }
    let list = hits(app, emit);
    // Another kind or text starts at the top.
    let key = format!("{:?} {}", app.finder.kind, app.finder.text);
    let list = Grid::new().keyed_children([KeyedView::new(key, list)]);
    super::widgets::page(column(12.0, vec![title, kinds(app, emit)]), list)
}

fn kinds(app: &VeloSonic, emit: &Emit) -> View {
    let all = [
        (HitKind::Top, "search.top_hits"),
        (HitKind::Artists, "library.artists"),
        (HitKind::Albums, "library.albums"),
        (HitKind::Songs, "library.songs"),
        (HitKind::Radio, "library.radio"),
    ];
    let button = |(kind, name)| {
        let button = Button::new()
            .on_click(send(emit, Message::Find(FindStep::Kind(kind))))
            .content(t(name).to_string());
        if kind == app.finder.kind {
            button.style(ButtonStyle::Accent).into()
        } else {
            button.into()
        }
    };
    row(8.0, all.into_iter().map(button).collect())
}

fn recent(app: &VeloSonic, emit: &Emit) -> View {
    let recent = &app.settings.recent_searches;
    if recent.is_empty() {
        return empty(t("search.find_prompt"));
    }
    let top = Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            heading(t("search.recent_searches")),
            Button::new()
                .grid_column(1)
                .on_click(send(emit, Message::Find(FindStep::Forget(None))))
                .content(t("common.action.clear").to_string()),
        ));
    let mut rows = vec![top.into()];
    rows.extend(recent.iter().map(|text| {
        let open = clickable_row(
            row(
                14.0,
                vec![
                    glyph("\u{E81C}", 14.0)
                        .opacity(0.6)
                        .vertical_alignment(VerticalAlignment::Center)
                        .into(),
                    line(text).font_size(14.0).into(),
                ],
            ),
            send(emit, Message::Search(text.clone())),
        );
        let forget = Message::Find(FindStep::Forget(Some(text.clone())));
        let remove = icon_button("\u{E711}", t("common.action.remove"), send(emit, forget));
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                open,
                Border::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(remove),
            ))
            .into()
    }));
    scroll(column(4.0, rows))
}

fn artist_row(artist: &Artist, art: CoverSource, server: Option<String>, emit: &Emit) -> View {
    let name = romaji::artist(artist.server, &artist.id, &artist.name);
    let mut lines: Vec<View> = vec![
        line(name).font_size(14.0).into(),
        dim(t("common.label.artist")).into(),
    ];
    lines.extend(server.map(badge));
    clickable_row(
        row(
            14.0,
            vec![
                avatar(art, &artist.name, 50.0),
                Border::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(column(2.0, lines))
                    .into(),
            ],
        ),
        send(
            emit,
            Message::Navigate(Page::Artist(artist.server, artist.id.clone())),
        ),
    )
}

fn hits(app: &VeloSonic, emit: &Emit) -> View {
    let hits = app.hits();
    let kind = app.finder.kind;
    let none = match kind {
        HitKind::Top => {
            hits.artists.is_empty()
                && hits.albums.is_empty()
                && hits.tracks.is_empty()
                && hits.stations.is_empty()
        }
        HitKind::Artists => hits.artists.is_empty(),
        HitKind::Albums => hits.albums.is_empty(),
        HitKind::Songs => hits.tracks.is_empty(),
        HitKind::Radio => hits.stations.is_empty(),
    };
    if none {
        // Nothing to say as long as something may still come.
        let waiting = app.finder.asking || app.finder.text.is_empty();
        return if waiting {
            StackPanel::new().into()
        } else {
            empty(t("common.status.not_found"))
        };
    }
    let picture = |a: &Artist| app.cover(a.server, a.cover_art.as_deref());
    match kind {
        HitKind::Top => {
            let mut parts = Vec::new();
            let mut part = |name: &'static str, content: View| {
                parts.push(column(8.0, vec![heading(t(name)).into(), content]));
            };
            if let Some(a) = hits.artists.first() {
                let row = artist_row(a, picture(a), app.server_badge(a.server), emit);
                part("library.artists", row);
            }
            if !hits.albums.is_empty() {
                // One full row.
                let albums = hits.albums.iter().take(columns(app));
                let albums = albums.map(|a| album_tile(app, a)).collect();
                part("library.albums", tiles(app, emit, albums));
            }
            if !hits.tracks.is_empty() {
                let songs = track_column(app, emit, hits.tracks.clone(), TOP_SONGS);
                part("library.songs", songs);
            }
            if !hits.stations.is_empty() {
                let stations = hits.stations.iter().take(TOP_STATIONS);
                let stations = stations.map(|s| station_row(app, emit, s)).collect();
                part("library.radio", column(0.0, stations));
            }
            scroll(column(20.0, parts))
        }
        HitKind::Artists => {
            let rows = app.memo.get(app.revision, "artist-hits", || {
                let row = |a: &Artist| (a.clone(), picture(a), app.server_badge(a.server));
                hits.artists.iter().map(row).collect::<Vec<_>>()
            });
            let emit = emit.clone();
            virtual_list(app, 0, rows.len(), move |i| {
                let (artist, art, server) = &rows[i];
                artist_row(artist, art.clone(), server.clone(), &emit)
            })
        }
        HitKind::Albums => {
            let tiles = app.memo.get(app.revision, "album-hits", || {
                let tiles = hits.albums.iter().map(|a| album_tile(app, a));
                Arc::new(tiles.collect::<Vec<_>>())
            });
            grid(app, emit, Arc::clone(&tiles), Tile::clone)
        }
        HitKind::Songs => track_list(app, emit, hits.tracks.clone()),
        HitKind::Radio => {
            let rows = hits.stations.iter().map(|s| station_row(app, emit, s));
            scroll(column(0.0, rows.collect()))
        }
    }
}
