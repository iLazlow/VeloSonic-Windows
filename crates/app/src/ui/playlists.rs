//! The overview of all playlists.
use velosonic_core::history::Origin;
use velosonic_core::l10n::{joined, right_to_left, t, tf};
use velosonic_core::models::{Playlist, Track, format_duration};
use velosonic_core::playlist_sort::{ListField, Overview};
use windows_reactor::*;

use super::Emit;
use super::pages::{checked, liked_cover, liked_tracks};
use super::status_icon::{Status, status_icon};
use super::widgets::*;
use crate::app::{Message, VeloSonic};
use crate::playlist_tools::{ImportStep, SmartEdit};
use crate::state::*;

enum Entry {
    Heading(String),
    Row(Box<Row>),
    Tiles(Vec<Tile>),
    Nothing(&'static str),
}

struct Row {
    tile: Tile,
    downloaded: bool,
    /// The music was started from it.
    playing: bool,
}

fn sort_menu(view: &Overview) -> Action {
    let mut sort = Action::icon("\u{E8CB}", t("playlist_detail.sort"), Message::Dismiss);
    sort.menu = [
        (ListField::Name, "playlists.sort.name"),
        (ListField::Created, "playlists.sort.date_created"),
        (ListField::Changed, "playlists.sort.last_modified"),
        (ListField::Duration, "playlists.sort.duration"),
        (ListField::Songs, "playlists.sort.song_count"),
    ]
    .map(|(field, name)| {
        let mark = match (field == view.field, view.ascending) {
            (false, _) => "\u{2003}",
            (true, true) => "↑",
            (true, false) => "↓",
        };
        let sorted = Message::Overview(Box::new(view.sorted_by(field)));
        (format!("{mark} {}", t(name)), sorted)
    })
    .into();
    sort
}

fn filter_menu(app: &VeloSonic, view: &Overview) -> Action {
    let mut owners: Vec<&String> = app
        .remote
        .playlists
        .iter()
        .filter_map(|p| p.owner.as_ref())
        // Even if nothing is left of the chosen one.
        .chain(&view.owner)
        .collect();
    owners.sort();
    owners.dedup();
    let all = t("playlists.filter.all");
    let here = t("playlists.filter.downloaded");
    let active: Vec<String> = [
        view.downloaded.then(|| here.to_string()),
        view.owner.clone(),
    ]
    .into_iter()
    .flatten()
    .collect();
    let tip = if active.is_empty() {
        all.to_string()
    } else {
        joined(&active, right_to_left())
    };
    let mut filter = Action::icon("\u{E71C}", &tip, Message::Dismiss);
    filter.accent = view.filters();
    let with = |change: &dyn Fn(&mut Overview)| {
        let mut view = view.clone();
        change(&mut view);
        Message::Overview(Box::new(view))
    };
    filter.menu = vec![
        (
            checked(all, !view.downloaded),
            with(&|v| v.downloaded = false),
        ),
        (
            checked(here, view.downloaded),
            with(&|v| v.downloaded = true),
        ),
    ];
    if !owners.is_empty() {
        filter.menu.push((String::new(), Message::Dismiss));
        filter.menu.push((
            checked(t("playlists.filter.all_owners"), view.owner.is_none()),
            with(&|v| v.owner = None),
        ));
        for owner in owners {
            filter.menu.push((
                checked(owner, view.owner.as_ref() == Some(owner)),
                with(&|v| v.owner = Some(owner.clone())),
            ));
        }
    }
    filter
}

fn view_switch(view: &Overview) -> Action {
    let (glyph, name) = if view.grid {
        ("\u{EA37}", "playlists.view.list")
    } else {
        ("\u{F0E2}", "playlists.view.grid")
    };
    let other = Overview {
        grid: !view.grid,
        ..view.clone()
    };
    Action::icon(glyph, t(name), Message::Overview(Box::new(other)))
}

pub fn page(app: &VeloSonic, emit: &Emit) -> View {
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
    let view = &app.settings.playlists;
    let actions = [
        new,
        smart,
        import,
        sort_menu(view),
        filter_menu(app, view),
        view_switch(view),
    ];
    let changed = emit.clone();
    let field = TextBox::new()
        .placeholder_text(t("playlists.search_prompt"))
        .text(app.playlist_search.clone())
        .on_text_changed(move |v: std::rc::Rc<str>| {
            changed.call(Message::SearchPlaylists(v.to_string()));
        });
    let head = header(
        t("tab.playlists"),
        actions.iter().map(|a| a.view(emit)).collect(),
    );
    let columns = columns(app);
    let key = format!("overview {columns}");
    let entries = app
        .memo
        .get(app.revision, &key, || entries(app, view, columns));
    let list = {
        let emit = emit.clone();
        let layout = columns as u64 * 2 + u64::from(view.grid);
        virtual_list(app, layout, entries.len(), move |i| match &entries[i] {
            Entry::Heading(name) => Border::new()
                .margin(Thickness::new(4.0, 16.0, 0.0, 8.0))
                .content(heading(name))
                .into(),
            Entry::Row(row) => playlist_row(row, &emit),
            Entry::Tiles(tiles) => row_of(&emit, tiles.iter()),
            Entry::Nothing(text) => empty(text),
        })
    };
    super::widgets::page(column(12.0, vec![head, field.into()]), list)
}

fn summary(songs: usize, seconds: u32) -> String {
    format!(
        "{} • {}",
        tf("album_detail.track_count", &[&songs.to_string()]),
        format_duration(seconds)
    )
}

fn entries(app: &VeloSonic, view: &Overview, columns: usize) -> Vec<Entry> {
    let text = app.playlist_search.trim().to_lowercase();
    let liked_name = t("playlists.liked_songs");
    let liked = liked_name.to_lowercase().contains(&text).then(|| {
        let tracks = liked_tracks(app);
        let detail = summary(tracks.len(), tracks.iter().map(|t| t.duration).sum());
        let here = |t: &Track| app.downloads.contains(&(t.server, t.id.clone()));
        Row {
            tile: Tile {
                cover: liked_cover(),
                name: liked_name.to_string(),
                detail,
                explicit: false,
                badge: None,
                motion: None,
                target: Message::Navigate(Page::Liked),
                menu: None,
            },
            downloaded: !tracks.is_empty() && tracks.iter().all(here),
            playing: is_playing(app, liked_name),
        }
    });
    let here = app.downloaded_playlists();
    let playlists = view.arrange(
        &app.remote.playlists,
        &text,
        |p| app.pinned.contains(&(p.server, p.id.clone())),
        |p| here.contains(&(p.server, p.id.clone())),
    );
    let row = |p: &Playlist| {
        let mut detail = summary(p.song_count as usize, p.duration);
        if !view.grid
            && let Some(owner) = p.owner.as_ref().filter(|_| !app.is_mine(p))
        {
            detail = format!("{detail} • {owner}");
        }
        Row {
            tile: Tile {
                cover: app.cover(p.server, p.cover_art.as_deref()),
                name: p.name.clone(),
                detail,
                explicit: false,
                badge: None,
                motion: None,
                target: Message::Navigate(Page::Playlist(p.server, p.id.clone())),
                menu: Some(playlist_menu(app, p)),
            },
            downloaded: here.contains(&(p.server, p.id.clone())),
            playing: is_playing(app, &p.name),
        }
    };
    let nothing = playlists.is_empty().then(|| {
        if app.remote.playlists.is_empty() {
            t("playlists.empty_title")
        } else {
            t("common.status.not_found")
        }
    });
    // The liked songs found by their name are an answer, too.
    let nothing = nothing.filter(|_| liked.is_none() || view.filters());

    let mut entries = Vec::new();
    if view.grid {
        let tiles: Vec<Tile> = liked
            .into_iter()
            .chain(playlists.into_iter().map(row))
            .map(|row| row.tile)
            .collect();
        let rows = tiles.chunks(columns).map(|c| Entry::Tiles(c.to_vec()));
        entries.extend(rows);
    } else {
        entries.extend(liked.map(|row| Entry::Row(Box::new(row))));
        let servers: Vec<_> = app.servers.iter().filter(|s| s.visible).collect();
        for server in &servers {
            for (mine, name) in [
                (true, "playlists.my_playlists"),
                (false, "playlists.shared_playlists"),
            ] {
                let mut group = playlists
                    .iter()
                    .filter(|p| p.server == server.id && app.is_mine(p) == mine)
                    .peekable();
                if group.peek().is_none() {
                    continue;
                }
                entries.push(Entry::Heading(if servers.len() > 1 {
                    format!("{} – {}", server.display_name(), t(name))
                } else {
                    t(name).to_string()
                }));
                entries.extend(group.map(|p| Entry::Row(Box::new(row(p)))));
            }
        }
    }
    entries.extend(nothing.map(Entry::Nothing));
    entries
}

fn is_playing(app: &VeloSonic, name: &str) -> bool {
    app.current().is_some()
        && matches!(&app.queue_origin, Some(Origin::Playlist(from)) if from == name)
}

fn playlist_row(row: &Row, emit: &Emit) -> View {
    let tile = &row.tile;
    let mut name = line(&tile.name).font_size(14.0);
    if row.playing {
        name = name.foreground(ThemeBrush::AccentText);
    }
    let pinned = tile.menu.as_ref().is_some_and(|m| m.pinned);
    let name: View = if pinned {
        pinned_name(name.into())
    } else {
        name.into()
    };
    let mark: View = if row.downloaded {
        status_icon(Status::Downloaded, t("library.downloads"))
    } else {
        StackPanel::new().into()
    };
    let body = Grid::new()
        .columns([
            GridLength::Auto,
            GridLength::STAR,
            GridLength::Auto,
            GridLength::Auto,
        ])
        .column_spacing(14.0)
        .children((
            super::cover::cover(tile.cover.clone(), 50.0),
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(2.0)
                .children((name, dim(&tile.detail))),
            Border::new()
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center)
                .content(mark),
            glyph("\u{E76C}", 12.0)
                .opacity(0.5)
                .grid_column(3)
                .vertical_alignment(VerticalAlignment::Center),
        ));
    let row = clickable_row(body, super::send(emit, tile.target.clone()));
    // A button would open its menu with the left click.
    let frame = Border::new().content(row);
    match &tile.menu {
        Some(menu) => frame.menu(menu.view(emit)),
        None => frame.into(),
    }
}
