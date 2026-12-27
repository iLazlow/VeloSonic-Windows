//! The content pages.
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use velosonic_core::l10n::{joined, right_to_left, t, tf};
use velosonic_core::models::*;
use velosonic_core::playlist_sort::{self, LikedField, LikedSort, PlaylistSort, SortField};
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover::{avatar, cover};
use super::moving::Place;
use super::widgets::*;
use super::{Emit, send, sort_album};
use crate::app::{Message, VeloSonic};
use crate::playlist_tools::{ImportStep, SmartEdit};
use crate::server_tools::ShareKind;
use crate::state::*;

/// Every album's tracks in play order, grouped once per library revision.
type ByAlbum = HashMap<(i64, String), Vec<Track>>;

fn by_album(app: &VeloSonic) -> std::rc::Rc<ByAlbum> {
    app.memo.get(app.revision, "by-album", || {
        let mut groups = ByAlbum::new();
        for t in app.library.tracks.iter() {
            if let Some(album) = &t.album_id {
                groups
                    .entry((t.server, album.clone()))
                    .or_default()
                    .push(t.clone());
            }
        }
        groups.values_mut().for_each(|g| sort_album(g));
        groups
    })
}

/// Tracks of an album from the local library.
pub fn album_tracks(app: &VeloSonic, server: i64, id: &str) -> Vec<Track> {
    by_album(app)
        .get(&(server, id.to_string()))
        .cloned()
        .unwrap_or_default()
}

/// A title, play buttons and a virtualized track list.
fn track_page(app: &VeloSonic, emit: &Emit, name: &str, tracks: Arc<Vec<Track>>) -> View {
    let body = if tracks.is_empty() {
        empty(t("playlist_detail.no_tracks"))
    } else {
        track_list(app, emit, tracks.clone())
    };
    let actions = play_actions(&tracks).iter().map(|a| a.view(emit)).collect();
    page(header(name, actions), body)
}

const SHELVES: [(&str, &str); 4] = [
    ("recent", "home.recently_played"),
    ("newest", "home.recently_added"),
    ("frequent", "home.frequently_played"),
    ("random", "home.surprise_me"),
];

fn shelf_albums<'a>(app: &'a VeloSonic, kind: &str) -> &'a [Album] {
    let home = &app.remote.home;
    match kind {
        "recent" => &home.recent,
        "newest" => &home.newest,
        "frequent" => &home.frequent,
        _ => &home.random,
    }
}

/// "Up next" and "downloading" cards at the top of the start page.
fn home_card(label: &str, name: &str, detail: String, art: View, page: Page, emit: &Emit) -> View {
    let body = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(12.0)
        .children((
            art,
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(2.0)
                .children((
                    line(label.to_uppercase())
                        .font_size(11.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .foreground(ThemeBrush::AccentText),
                    line(name).font_weight(FontWeight::SEMI_BOLD),
                    dim(detail),
                )),
            glyph("\u{E76C}", 14.0)
                .opacity(0.5)
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center),
        ));
    card_button(body, send(emit, Message::Navigate(page)))
}

pub fn home(app: &VeloSonic, emit: &Emit) -> View {
    let mut blocks: Vec<View> = Vec::new();
    if app.sync_visible() {
        let (done, total) = app.sync_progress;
        blocks.push(
            Border::new()
                .margin(Thickness::new(0.0, 0.0, 24.0, 20.0))
                .content(sync_card(done, total))
                .into(),
        );
    }
    let upcoming = app.queue.len().saturating_sub(app.queue.index() + 1);
    if upcoming > 0
        && let Some(next) = app.queue.tracks().nth(app.queue.index() + 1)
    {
        blocks.push(home_card(
            t("home.up_next"),
            &romaji::title(next),
            tf("album_detail.track_count", &[&upcoming.to_string()]),
            cover(app.cover(next.server, next.cover_art.as_deref()), 44.0),
            Page::Queue,
            emit,
        ));
    }
    if app.transfers.left() > 0 {
        blocks.push(super::transfers::home_card(app, emit));
    }
    let visible = |id: i64| app.servers.iter().any(|s| s.id == id && s.visible);
    blocks.push(shelf(
        app,
        emit,
        "playlists",
        t("home.recent_playlists"),
        Page::Playlists,
        app.recent_playlists
            .iter()
            .filter(|p| visible(p.server))
            .map(|p| Tile {
                cover: app.cover(p.server, p.cover_art.as_deref()),
                name: p.name.clone(),
                detail: String::new(),
                explicit: false,
                badge: None,
                motion: None,
                target: Message::Navigate(Page::Playlist(p.server, p.id.clone())),
                menu: app
                    .remote
                    .playlists
                    .iter()
                    .find(|known| known.server == p.server && known.id == p.id)
                    .map(|known| playlist_menu(app, known)),
            })
            .collect(),
    ));
    for (kind, key) in SHELVES {
        blocks.push(shelf(
            app,
            emit,
            kind,
            t(key),
            Page::Section(kind),
            shelf_albums(app, kind)
                .iter()
                .map(|a| album_tile(app, a))
                .collect(),
        ));
    }
    let resync = Action::labeled("\u{E895}", t("common.action.resync"), Message::Sync);
    let mut fetch = Action::labeled("\u{E896}", t("up_next.refetch"), Message::FetchQueue);
    fetch.enabled = !app.fetching_queue;
    page(
        header("VeloSonic", vec![fetch.view(emit), resync.view(emit)]),
        scroll(column(0.0, blocks)),
    )
}

/// Everything behind one start-page heading.
pub fn section(app: &VeloSonic, emit: &Emit, kind: &str) -> View {
    let name = SHELVES.iter().find(|s| s.0 == kind).map_or("", |s| t(s.1));
    let albums: Arc<Vec<Album>> = match &app.section {
        Some((loaded, albums)) if *loaded == kind => albums.clone(),
        _ => Arc::new(shelf_albums(app, kind).to_vec()),
    };
    let tiles = Arc::new(
        albums
            .iter()
            .map(|a| album_tile(app, a))
            .collect::<Vec<_>>(),
    );
    page(
        header(name, Vec::new()),
        grid(app, emit, tiles, Tile::clone),
    )
}

pub fn artists(app: &VeloSonic, emit: &Emit) -> View {
    let artists = app.library.artists.clone();
    let body = if artists.is_empty() {
        empty(t("library.artists.empty_description"))
    } else {
        let emit = emit.clone();
        let clients = app.clients.clone();
        let offline = app.settings.offline;
        virtual_list(app, 0, artists.len(), move |i| {
            let a = &artists[i];
            let letter = |name: &str| {
                let first = name.chars().next().unwrap_or('#');
                if first.is_alphabetic() {
                    first.to_uppercase().to_string()
                } else {
                    "#".to_string()
                }
            };
            let art = a.cover_art.as_deref().and_then(|id| {
                let client = clients.get(&a.server)?;
                let url = if offline {
                    String::new()
                } else {
                    client.cover_url(id, 320)
                };
                let path = velosonic_core::paths::artwork_dir()
                    .join(velosonic_core::paths::file_key(a.server, id));
                Some((url, path))
            });
            let entry = clickable_row(
                row(
                    14.0,
                    vec![
                        avatar(art, &a.name, 50.0),
                        line(romaji::artist(a.server, &a.id, &a.name))
                            .font_size(14.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .into(),
                    ],
                ),
                send(
                    &emit,
                    Message::Navigate(Page::Artist(a.server, a.id.clone())),
                ),
            );
            let own = letter(&a.name);
            if i == 0 || letter(&artists[i - 1].name) != own {
                column(
                    0.0,
                    vec![
                        line(own)
                            .font_size(13.0)
                            .font_weight(FontWeight::BOLD)
                            .opacity(0.5)
                            .margin(Thickness::new(4.0, 12.0, 0.0, 4.0))
                            .into(),
                        entry,
                    ],
                )
            } else {
                entry
            }
        })
    };
    page(header(t("library.artists"), Vec::new()), body)
}

pub fn albums(app: &VeloSonic, emit: &Emit) -> View {
    let albums = &app.library.albums;
    let body = if albums.is_empty() {
        empty(t("library.albums.empty_description"))
    } else {
        let tiles = app.memo.get(app.revision, "albums", || {
            Arc::new(
                albums
                    .iter()
                    .map(|a| album_tile(app, a))
                    .collect::<Vec<_>>(),
            )
        });
        grid(app, emit, Arc::clone(&tiles), Tile::clone)
    };
    page(header(t("library.albums"), Vec::new()), body)
}

pub fn songs(app: &VeloSonic, emit: &Emit) -> View {
    track_page(app, emit, t("library.songs"), app.library.tracks.clone())
}

/// A card row with a title, a detail line and a chevron.
fn link_row(name: &str, detail: String, server: Option<String>, target: Page, emit: &Emit) -> View {
    clickable_row(
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                StackPanel::new().spacing(2.0).children((
                    line(name).font_size(14.0),
                    dim(detail),
                    match server {
                        Some(name) => badge(name),
                        None => StackPanel::new().into(),
                    },
                )),
                glyph("\u{E76C}", 12.0)
                    .opacity(0.5)
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center),
            )),
        send(emit, Message::Navigate(target)),
    )
}

pub fn genres(app: &VeloSonic, emit: &Emit) -> View {
    let genres = Arc::new(app.library.genres.clone());
    let emit = emit.clone();
    let len = genres.len();
    page(
        header(t("library.genres"), Vec::new()),
        virtual_list(app, 0, len, move |i| {
            let (name, count) = &genres[i];
            link_row(
                name,
                tf("album_detail.track_count", &[&count.to_string()]),
                None,
                Page::Genre(name.clone()),
                &emit,
            )
        }),
    )
}

pub fn genre(app: &VeloSonic, emit: &Emit, name: &str) -> View {
    let tracks = app.memo.get(app.revision, &format!("genre:{name}"), || {
        Arc::new(app.db.genre_tracks(name).unwrap_or_default())
    });
    track_page(app, emit, name, Arc::clone(&tracks))
}

pub fn radio(app: &VeloSonic, emit: &Emit) -> View {
    let stations = &app.remote.stations;
    let body: View = if stations.is_empty() {
        empty(t("library.radio.empty"))
    } else {
        let rows = stations
            .iter()
            .map(|s| {
                let playing = app
                    .radio
                    .as_ref()
                    .is_some_and(|r| r.server == s.server && r.id == s.id);
                let logo: View = match app.station_art(s) {
                    Some(art) => cover(Some(art), 48.0),
                    None => Border::new()
                        .width(48.0)
                        .height(48.0)
                        .corner_radius(8.0)
                        .background(ThemeBrush::Accent)
                        .content(glyph("\u{E7F3}", 18.0).foreground(ThemeBrush::SolidBackground))
                        .into(),
                };
                let detail = match (&app.radio_title, &s.home_page_url) {
                    (Some(title), _) if playing => title.as_str(),
                    (_, Some(home)) if !home.is_empty() => home.as_str(),
                    _ => t("library.radio.live_stream"),
                };
                let mut action = glyph(if playing { "\u{E769}" } else { "\u{E768}" }, 18.0)
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Center);
                if playing {
                    action = action.foreground(ThemeBrush::AccentText);
                }
                clickable_row(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                        .column_spacing(14.0)
                        .children((
                            logo,
                            StackPanel::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Center)
                                .spacing(2.0)
                                .children((
                                    line(&s.name).font_size(14.0),
                                    dim(detail),
                                    match app.server_badge(s.server) {
                                        Some(name) => badge(name),
                                        None => StackPanel::new().into(),
                                    },
                                )),
                            action,
                        )),
                    send(emit, Message::PlayStation(s.server, s.id.clone())),
                )
            })
            .collect();
        scroll(column(0.0, rows))
    };
    page(header(t("library.radio"), Vec::new()), body)
}

pub fn favorites(app: &VeloSonic, emit: &Emit) -> View {
    let starred = &app.remote.starred;
    let tracks = Arc::clone(
        &app.memo
            .get(app.revision, "starred", || Arc::new(starred.tracks.clone())),
    );
    if starred.artists.is_empty() && starred.albums.is_empty() && tracks.is_empty() {
        return page(
            header(t("library.favorites"), Vec::new()),
            empty(t("library.favorites.empty_description")),
        );
    }
    let artists = starred
        .artists
        .iter()
        .map(|a| {
            link_row(
                &romaji::artist(a.server, &a.id, &a.name),
                t("common.label.artist").to_string(),
                app.server_badge(a.server),
                Page::Artist(a.server, a.id.clone()),
                emit,
            )
        })
        .collect();
    let albums = starred.albums.iter().map(|a| album_tile(app, a)).collect();
    let actions = play_actions(&tracks).iter().map(|a| a.view(emit)).collect();
    page(
        header(t("library.favorites"), actions),
        scroll(column(
            12.0,
            vec![
                column(0.0, artists),
                tiles(app, emit, albums),
                track_column(app, emit, tracks),
            ],
        )),
    )
}

pub fn downloads(app: &VeloSonic, emit: &Emit) -> View {
    let tracks = app.memo.get(app.revision, "downloads", || {
        Arc::new(app.db.downloaded_tracks().unwrap_or_default())
    });
    let mut actions = play_actions(&tracks);
    actions.push(Action::labeled(
        "\u{E896}",
        t("downloads.queue_title"),
        Message::Navigate(Page::DownloadQueue),
    ));
    let actions = actions.iter().map(|a| a.view(emit)).collect();
    let body = if tracks.is_empty() {
        empty(t("library.downloads.no_songs_desc"))
    } else {
        track_list(app, emit, Arc::clone(&tracks))
    };
    page(header(t("library.downloads"), actions), body)
}

pub fn playlists(app: &VeloSonic, emit: &Emit) -> View {
    let server = app.servers.iter().find(|s| s.visible).map_or(0, |s| s.id);
    let new = Action::labeled(
        "\u{E710}",
        t("playlists.new_playlist"),
        Message::ShowDialog(Dialog::NewPlaylist {
            name: String::new(),
            server,
        }),
    );
    let smart = Action::labeled(
        "\u{E945}",
        t("playlists.smart.type_toggle"),
        Message::Smart(SmartEdit::New),
    );
    let import = Action::labeled(
        "\u{E8B5}",
        t("playlists.import_playlist"),
        Message::Import(ImportStep::Open),
    );
    let liked = liked_tracks(app);
    let summary = |count: usize, seconds: u32| {
        format!(
            "{} • {}",
            tf("album_detail.track_count", &[&count.to_string()]),
            format_duration(seconds)
        )
    };
    let mut all = vec![Tile {
        cover: liked_cover(),
        name: t("playlists.liked_songs").to_string(),
        detail: summary(liked.len(), liked.iter().map(|t| t.duration).sum()),
        explicit: false,
        badge: None,
        motion: None,
        target: Message::Navigate(Page::Liked),
        menu: None,
    }];
    let mut playlists: Vec<&Playlist> = app.remote.playlists.iter().collect();
    // Stable, so both parts keep the order of the server.
    playlists.sort_by_key(|p| !app.pinned.contains(&(p.server, p.id.clone())));
    all.extend(playlists.into_iter().map(|p| Tile {
        cover: app.cover(p.server, p.cover_art.as_deref()),
        name: p.name.clone(),
        detail: summary(p.song_count as usize, p.duration),
        explicit: false,
        badge: None,
        motion: None,
        target: Message::Navigate(Page::Playlist(p.server, p.id.clone())),
        menu: Some(playlist_menu(app, p)),
    }));
    page(
        header(
            t("tab.playlists"),
            vec![new.view(emit), smart.view(emit), import.view(emit)],
        ),
        scroll(tiles(app, emit, all)),
    )
}

/// The white heart the liked songs have on iOS, too.
fn liked_cover() -> CoverSource {
    let path = velosonic_core::paths::data_dir().join("liked.png");
    if !path.exists() {
        std::fs::write(&path, include_bytes!("../../assets/liked.png")).ok()?;
    }
    Some((String::new(), path))
}

fn liked_tracks(app: &VeloSonic) -> Arc<Vec<Track>> {
    let sorted = app.memo.get(app.revision, "liked", || {
        let shown = |id: i64| app.servers.iter().any(|s| s.id == id && s.visible);
        let mut tracks = app.remote.starred.tracks.clone();
        tracks.retain(|t| shown(t.server) && !app.liked_hidden.contains(&t.server));
        playlist_sort::sort_liked(&mut tracks, app.liked_sort);
        Arc::new(tracks)
    });
    Arc::clone(&sorted)
}

/// All liked songs as if they were a playlist.
pub fn liked(app: &VeloSonic, emit: &Emit) -> View {
    let tracks = liked_tracks(app);
    let mut actions = play_actions(&tracks);
    actions.push(Action::icon(
        "\u{E896}",
        t("common.action.download"),
        Message::DownloadAll(tracks.clone()),
    ));
    let sort = app.liked_sort;
    let mut order = Action::icon("\u{E8CB}", t("playlist_detail.sort"), Message::Dismiss);
    order.menu = [
        (LikedField::Added, "liked_songs.sort.date_added"),
        (LikedField::Title, "playlist_detail.sort.title"),
        (LikedField::Artist, "liked_songs.sort.artist"),
        (LikedField::Duration, "playlist_detail.sort.duration"),
    ]
    .map(|(field, name)| {
        (
            checked(t(name), sort.field == field),
            Message::SortLiked(LikedSort { field, ..sort }),
        )
    })
    .into();
    for (name, ascending) in [
        ("playlists.smart.ascending", true),
        ("playlists.smart.descending", false),
    ] {
        order.menu.push((
            checked(t(name), sort.ascending == ascending),
            Message::SortLiked(LikedSort { ascending, ..sort }),
        ));
    }
    actions.push(order);
    actions.push(Action::icon(
        "\u{E71B}",
        t("playlists.liked_songs.copy_link"),
        Message::Copy(velosonic_core::links::LIKED.to_string()),
    ));
    let servers: Vec<&Server> = app.servers.iter().filter(|s| s.visible).collect();
    if servers.len() > 1 {
        let mut filter = Action::icon("\u{E71C}", t("playlists.server_picker"), Message::Dismiss);
        filter.menu = servers
            .iter()
            .map(|s| {
                let shown = !app.liked_hidden.contains(&s.id);
                (checked(s.display_name(), shown), Message::HideLiked(s.id))
            })
            .collect();
        actions.push(filter);
    }
    let total: u32 = tracks.iter().map(|t| t.duration).sum();
    let head = Banner {
        backdrop: None,
        art: liked_cover(),
        round: None,
        title: t("playlists.liked_songs").to_string(),
        motion: None,
        badge: None,
        artists: None,
        facts: format!(
            "{} • {}",
            tf("album_detail.track_count", &[&tracks.len().to_string()]),
            format_duration(total)
        ),
        actions,
    };
    searched_list(
        app,
        emit,
        head,
        tracks,
        RowStyle::List,
        false,
        t("playlists.liked_songs.empty_description"),
    )
}

/// A menu entry with a tick if it is the chosen one.
fn checked(name: &str, on: bool) -> String {
    format!("{} {name}", if on { "✓" } else { "\u{2003}" })
}

pub fn playlist(app: &VeloSonic, emit: &Emit, server: i64, id: &str) -> View {
    let Some(playlist) = app
        .playlist
        .as_ref()
        .filter(|p| p.server == server && p.id == id)
    else {
        return ProgressRing::new().is_active(true).into();
    };
    let sort = app.playlist_sort(server, id);
    let key = format!("playlist:{server}:{id}");
    let tracks = Arc::clone(&app.memo.get(app.revision, &key, || {
        Arc::new(
            playlist_sort::order(&playlist.entry, sort)
                .into_iter()
                .map(|i| playlist.entry[i].clone())
                .collect::<Vec<_>>(),
        )
    }));
    let mut actions = play_actions(&tracks);
    actions.push(Action::icon(
        "\u{E896}",
        t("common.action.download"),
        Message::DownloadAll(tracks.clone()),
    ));
    let mut choices: Vec<(String, Message)> = [
        (SortField::Custom, "playlist_detail.sort.custom"),
        (SortField::Title, "playlist_detail.sort.title"),
        (SortField::Duration, "playlist_detail.sort.duration"),
    ]
    .map(|(field, name)| {
        let next = PlaylistSort { field, ..sort };
        (
            checked(t(name), sort.field == field),
            Message::SortPlaylist(server, id.to_string(), next),
        )
    })
    .into();
    let flipped = PlaylistSort {
        reversed: !sort.reversed,
        ..sort
    };
    choices.push((
        checked(t("playlist_detail.sort.reversed"), sort.reversed),
        Message::SortPlaylist(server, id.to_string(), flipped),
    ));
    let mut order = Action::icon("\u{E8CB}", t("playlist_detail.sort"), Message::Dismiss);
    order.menu = choices;
    actions.push(order);
    if let Some(edit) = app.edit_message(playlist) {
        actions.push(Action::icon("\u{E70F}", t("common.action.edit"), edit));
    }
    let editable = playlist.readonly != Some(true);
    if app.may_delete(playlist) {
        actions.push(Action::icon(
            "\u{E74D}",
            t("playlists.delete"),
            Message::ShowDialog(Dialog::DeletePlaylist(
                server,
                id.to_string(),
                playlist.name.clone(),
            )),
        ));
    }
    actions.push(share_action(
        t("playlists.share"),
        server,
        ShareKind::Playlist,
        id,
        &playlist.name,
    ));
    let total: u32 = tracks.iter().map(|t| t.duration).sum();
    let head = Banner {
        backdrop: app.backdrop(server, playlist.cover_art.as_deref()),
        art: app.cover(server, playlist.cover_art.as_deref()),
        round: None,
        title: playlist.name.clone(),
        motion: app.motion(server, playlist.cover_art.as_deref(), None, Place::Page),
        badge: app.server_badge(server),
        artists: None,
        facts: format!(
            "{} • {}",
            tf("album_detail.track_count", &[&tracks.len().to_string()]),
            format_duration(total)
        ),
        actions,
    };
    searched_list(
        app,
        emit,
        head,
        tracks,
        RowStyle::List,
        editable,
        t("playlist_detail.empty_description"),
    )
}

pub fn album(app: &VeloSonic, emit: &Emit, server: i64, id: &str) -> View {
    let album = app.known_album(server, id).cloned().unwrap_or_default();
    let tracks = Arc::clone(
        &app.memo
            .get(app.revision, &format!("album:{server}:{id}"), || {
                Arc::new(album_tracks(app, server, id))
            }),
    );
    let total: u32 = tracks.iter().map(|t| t.duration).sum();
    let facts: Vec<String> = [
        album.genre.clone().filter(|g| !g.is_empty()),
        album.year.filter(|y| *y > 0).map(|y| y.to_string()),
        Some(tf("album_detail.track_count", &[&tracks.len().to_string()])),
        Some(format_duration(total)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let facts = joined(&facts, right_to_left());

    let starred = app.is_starred(server, id);
    let mut actions = play_actions(&tracks);
    actions.push(Action::icon(
        "\u{E896}",
        t("common.action.download"),
        Message::DownloadAll(tracks.clone()),
    ));
    actions.push(Action::icon(
        "\u{E946}",
        t("album.show_info"),
        Message::ShowDialog(Dialog::Info(
            romaji::album(&album),
            format!("{}\n{facts}", romaji::album_artist(&album)),
        )),
    ));
    actions.push(Action::icon(
        if starred { "\u{EB52}" } else { "\u{EB51}" },
        t(if starred {
            "album.unlike"
        } else {
            "album.like"
        }),
        Message::ToggleStar(StarKind::Album, server, id.to_string()),
    ));
    actions.push(share_action(
        t("album.share"),
        server,
        ShareKind::Album,
        id,
        album.display_name(),
    ));
    let head = Banner {
        backdrop: app.backdrop(server, album.cover_art.as_deref()),
        art: app.cover(server, album.cover_art.as_deref()),
        round: None,
        motion: app.motion(server, album.cover_art.as_deref(), Some(id), Place::Page),
        badge: app.server_badge(server),
        title: romaji::album(&album),
        artists: Some((server, romaji::album_artists(&album))),
        facts,
        actions,
    };
    banner_list(
        app,
        emit,
        head,
        tracks,
        RowStyle::Table {
            wide: app.wide(),
            artists: artist_column(app),
        },
        false,
        t("playlist_detail.no_tracks"),
    )
}

/// An artist's own albums and every song naming them, also on other people's albums.
fn appearances(app: &VeloSonic, server: i64, id: &str) -> (Vec<Album>, Arc<Vec<Track>>) {
    let names = |refs: Vec<ArtistRef>| refs.iter().any(|a| a.id == id);
    let library = || app.library.albums.iter().filter(|a| a.server == server);
    let mut albums: Vec<Album> = library()
        .filter(|a| names(a.artist_refs()))
        .cloned()
        .collect();
    albums.sort_by_key(|a| std::cmp::Reverse(a.year));
    let own: HashSet<&str> = albums.iter().map(|a| a.id.as_str()).collect();
    let featured: Vec<Track> = app
        .library
        .tracks
        .iter()
        .filter(|t| t.server == server && names(t.artist_refs()))
        .filter(|t| t.album_id.as_deref().is_none_or(|a| !own.contains(a)))
        .cloned()
        .collect();
    let tracks: Vec<Track> = albums
        .iter()
        .flat_map(|a| album_tracks(app, server, &a.id))
        .chain(featured.iter().cloned())
        .collect();
    let others: HashSet<&str> = featured
        .iter()
        .filter_map(|t| t.album_id.as_deref())
        .collect();
    let mut guest: Vec<Album> = library()
        .filter(|a| others.contains(a.id.as_str()))
        .cloned()
        .collect();
    guest.sort_by_key(|a| std::cmp::Reverse(a.year));
    drop(own);
    albums.extend(guest);
    (albums, Arc::new(tracks))
}

pub fn artist(app: &VeloSonic, emit: &Emit, server: i64, id: &str) -> View {
    let artist = app
        .library
        .artists
        .iter()
        .find(|a| a.server == server && a.id == id);
    let data = app
        .memo
        .get(app.revision, &format!("artist:{server}:{id}"), || {
            appearances(app, server, id)
        });
    // Featured artists are missing from the server's artist list; their songs still name them.
    let name = artist
        .map(|a| a.name.clone())
        .or_else(|| {
            data.1
                .iter()
                .flat_map(|t| t.artist_refs())
                .find(|a| a.id == id)
                .map(|a| a.name)
        })
        .unwrap_or_else(|| t("player.about.unknown_artist").to_string());
    let (albums, tracks) = (&data.0, Arc::clone(&data.1));
    // Navidrome's id for artist pictures, for those without a list entry.
    let fallback = format!("ar-{id}");
    let cover_id = artist
        .and_then(|a| a.cover_art.as_deref())
        .or(Some(fallback.as_str()));
    let starred = app.is_starred(server, id);
    let mut actions = play_actions(&tracks);
    actions.push(Action::icon(
        if starred { "\u{EB52}" } else { "\u{EB51}" },
        t(if starred {
            "track.unlike"
        } else {
            "track.like"
        }),
        Message::ToggleStar(StarKind::Artist, server, id.to_string()),
    ));
    actions.push(share_action(
        t("artist.share"),
        server,
        ShareKind::Artist,
        id,
        &name,
    ));
    let name = romaji::artist(server, id, &name);
    let head = Banner {
        backdrop: app.backdrop(server, cover_id),
        art: app.cover(server, cover_id),
        round: Some(name.clone()),
        motion: None,
        badge: app.server_badge(server),
        title: name,
        artists: None,
        facts: format!(
            "{} • {}",
            tf("album_detail.track_count", &[&tracks.len().to_string()]),
            format_duration(tracks.iter().map(|t| t.duration).sum())
        ),
        actions,
    };
    let albums = albums.iter().map(|a| album_tile(app, a)).collect();
    scroll(column(
        0.0,
        vec![banner(&head, emit), tiles(app, emit, albums)],
    ))
}

pub fn search(app: &VeloSonic, emit: &Emit) -> View {
    let query = app.search.trim().to_lowercase();
    let body: View = if query.is_empty() {
        empty(t("search.find_prompt"))
    } else {
        let hit = |text: &str| text.to_lowercase().contains(&query);
        let latin = app.settings.romaji;
        let artists = app
            .library
            .artists
            .iter()
            .filter(|a| hit(&a.name) || latin && hit(&romaji::artist(a.server, &a.id, &a.name)))
            .take(8)
            .map(|a| {
                link_row(
                    &romaji::artist(a.server, &a.id, &a.name),
                    t("common.label.artist").to_string(),
                    app.server_badge(a.server),
                    Page::Artist(a.server, a.id.clone()),
                    emit,
                )
            })
            .collect::<Vec<_>>();
        let albums: Vec<Tile> = app
            .library
            .albums
            .iter()
            .filter(|a| {
                hit(a.display_name())
                    || hit(&a.artist)
                    || latin && (hit(&romaji::album(a)) || hit(&romaji::album_artist(a)))
            })
            .take(12)
            .map(|a| album_tile(app, a))
            .collect();
        let found = app.memo.get(app.revision, "search", || {
            Arc::new(
                app.library
                    .tracks
                    .iter()
                    .filter(|t| {
                        hit(&t.title)
                            || hit(&t.artist)
                            || latin && (hit(&romaji::title(t)) || hit(&romaji::track_artist(t)))
                    })
                    .take(50)
                    .cloned()
                    .collect::<Vec<Track>>(),
            )
        });
        let tracks = Arc::clone(&found);
        let section = |name: &str, content: View, shown: bool| -> View {
            if shown {
                column(8.0, vec![heading(name).into(), content])
            } else {
                StackPanel::new().into()
            }
        };
        let (some_artists, some_albums, some_tracks) =
            (!artists.is_empty(), !albums.is_empty(), !tracks.is_empty());
        scroll(column(
            20.0,
            vec![
                section(t("library.artists"), column(0.0, artists), some_artists),
                section(t("library.albums"), tiles(app, emit, albums), some_albums),
                section(
                    t("library.songs"),
                    track_column(app, emit, tracks),
                    some_tracks,
                ),
            ],
        ))
    };
    page(header(t("tab.search"), Vec::new()), body)
}
