//! The page of an artist.
use std::collections::HashSet;
use std::sync::Arc;

use velosonic_core::l10n::{t, tf};
use velosonic_core::links;
use velosonic_core::models::*;
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover::avatar;
use super::pages::album_tracks;
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::more::{MoreStep, ReleaseFilter};
use crate::server_tools::ShareKind;
use crate::state::*;

/// How many of the most played songs are listed. All of them are played.
const TOP: usize = 5;
/// Lines of a biography before it is opened.
const LINES: i32 = 6;

struct Works {
    albums: Vec<Album>,
    /// Other people's albums with songs naming the artist.
    guest: Vec<Album>,
    /// The songs of the own albums.
    own: Arc<Vec<Track>>,
    all: Arc<Vec<Track>>,
    /// Those played most on this account, for when the server has no charts.
    played: Arc<Vec<Track>>,
}

fn works(app: &VeloSonic, server: i64, id: &str) -> Works {
    let names = |refs: Vec<ArtistRef>| refs.iter().any(|a| a.id == id);
    let library = || app.library.albums.iter().filter(|a| a.server == server);
    let mut albums: Vec<Album> = library()
        .filter(|a| names(a.artist_refs()))
        .cloned()
        .collect();
    albums.sort_by_key(|a| std::cmp::Reverse(a.year));
    let ids: HashSet<&str> = albums.iter().map(|a| a.id.as_str()).collect();
    let featured: Vec<Track> = app
        .library
        .tracks
        .iter()
        .filter(|t| t.server == server && names(t.artist_refs()))
        .filter(|t| t.album_id.as_deref().is_none_or(|a| !ids.contains(a)))
        .cloned()
        .collect();
    let own: Vec<Track> = albums
        .iter()
        .flat_map(|a| album_tracks(app, server, &a.id))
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
    let all: Vec<Track> = own.iter().chain(&featured).cloned().collect();
    let plays = |t: &Track| t.play_count.unwrap_or(0);
    let mut played: Vec<Track> = all
        .iter()
        .filter(|t| plays(t) > 0 && names(t.artist_refs()))
        .cloned()
        .collect();
    played.sort_by_key(|t| std::cmp::Reverse(plays(t)));
    played.truncate(10);
    Works {
        albums,
        guest,
        own: Arc::new(own),
        all: Arc::new(all),
        played: Arc::new(played),
    }
}

fn part(name: &str, body: Vec<View>) -> View {
    let mut views: Vec<View> = vec![heading(name).into()];
    views.extend(body);
    Border::new()
        .margin(Thickness::new(0.0, 24.0, 24.0, 0.0))
        .content(column(12.0, views))
        .into()
}

fn filters(app: &VeloSonic, emit: &Emit) -> View {
    let all = [
        (ReleaseFilter::All, "artist.albums_filter.all"),
        (ReleaseFilter::Albums, "artist.albums_filter.albums"),
        (ReleaseFilter::Singles, "artist.albums_filter.singles"),
    ];
    let button = |(filter, name)| {
        let button = Button::new()
            .on_click(send(emit, Message::More(MoreStep::Filter(filter))))
            .content(t(name).to_string());
        if filter == app.more.filter {
            button.style(ButtonStyle::Accent).into()
        } else {
            button.into()
        }
    };
    row(8.0, all.into_iter().map(button).collect())
}

/// Room for the content beside the navigation pane.
fn width(app: &VeloSonic) -> f64 {
    let pane = if app.width >= 1008.0 { 320.0 } else { 48.0 };
    (app.width - pane - 60.0).max(300.0)
}

fn biography(app: &VeloSonic, emit: &Emit, text: &str) -> Vec<View> {
    let whole = app.more.whole_biography;
    let mut block = TextBlock::new()
        .text(text)
        .opacity(0.85)
        .text_wrapping(TextWrapping::Wrap)
        .text_trimming(TextTrimming::CharacterEllipsis);
    if !whole {
        block = block.max_lines(LINES);
    }
    let mut views: Vec<View> = vec![block.into()];
    // A letter takes about seven pixels.
    if text.chars().count() as f64 > f64::from(LINES) * width(app) / 7.0 {
        let name = if whole {
            "player.about.bio_show_less"
        } else {
            "player.about.bio_show_more"
        };
        views.push(
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(send(emit, Message::More(MoreStep::WholeBiography(!whole))))
                .content(t(name).to_string())
                .into(),
        );
    }
    views
}

fn similar(app: &VeloSonic, emit: &Emit, artists: &[Artist]) -> View {
    const SIZE: f64 = 100.0;
    let tile = |artist: &Artist| -> View {
        let name = romaji::artist(artist.server, &artist.id, &artist.name);
        let picture = app.cover(artist.server, artist.cover_art.as_deref());
        Button::new()
            .style(ButtonStyle::Subtle)
            .padding(8.0)
            .vertical_alignment(VerticalAlignment::Top)
            .on_click(send(
                emit,
                Message::Navigate(Page::Artist(artist.server, artist.id.clone())),
            ))
            .content(
                StackPanel::new().width(SIZE).spacing(6.0).children((
                    avatar(picture, &name, SIZE),
                    line(&name)
                        .font_size(13.0)
                        .font_weight(FontWeight::SEMI_BOLD),
                )),
            )
            .into()
    };
    let columns = ((width(app) / (SIZE + 26.0)) as usize).max(2);
    let rows = artists
        .chunks(columns)
        .map(|chunk| row(8.0, chunk.iter().map(tile).collect()))
        .collect();
    column(8.0, rows)
}

pub fn page(app: &VeloSonic, emit: &Emit, server: i64, id: &str) -> View {
    let artist = app
        .library
        .artists
        .iter()
        .find(|a| a.server == server && a.id == id);
    let works = app
        .memo
        .get(app.revision, &format!("artist:{server}:{id}"), || {
            Arc::new(works(app, server, id))
        });
    let original = app
        .memo
        .get(app.revision, &format!("artist-name:{server}:{id}"), || {
            app.artist_name(server, id)
        });
    let original = original
        .as_ref()
        .clone()
        .unwrap_or_else(|| t("player.about.unknown_artist").to_string());
    let name = romaji::artist(server, id, &original);
    // Navidrome's id for artist pictures, for those without a list entry.
    let fallback = format!("ar-{id}");
    let cover_id = artist
        .and_then(|a| a.cover_art.as_deref())
        .or(Some(fallback.as_str()));

    let mut actions = play_actions(&works.all);
    let own = &works.own;
    let here = |t: &Track| app.downloads.contains(&(t.server, t.id.clone()));
    if !own.is_empty() && own.iter().all(here) {
        actions.push(Action::icon(
            "\u{E74D}",
            t("artist.remove_downloads"),
            Message::ShowDialog(Dialog::RemoveDownloads(name.clone(), own.clone())),
        ));
    } else {
        let mut download = Action::icon(
            "\u{E896}",
            t("artist.download"),
            Message::DownloadAll(own.clone()),
        );
        download.enabled = !own.is_empty();
        actions.push(download);
    }
    let starred = app.is_starred(server, id);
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
        &original,
    ));
    let web = |address: String| Message::More(MoreStep::Web(address));
    let mut elsewhere = Action::icon("\u{E774}", t("artist.view_on_lastfm"), Message::Dismiss);
    elsewhere.menu = vec![
        (
            t("artist.view_on_lastfm").to_string(),
            web(links::lastfm(&original)),
        ),
        (
            t("artist.view_on_spotify").to_string(),
            web(links::spotify(&original)),
        ),
    ];
    elsewhere.tip = "Last.fm, Spotify".into();
    actions.push(elsewhere);

    let head = Banner {
        backdrop: app.backdrop(server, cover_id),
        art: app.cover(server, cover_id),
        round: Some(name.clone()),
        motion: None,
        badge: app.server_badge(server),
        title: name.clone(),
        artists: None,
        facts: format!(
            "{} • {}",
            tf("album_detail.track_count", &[&works.all.len().to_string()]),
            format_duration(works.all.iter().map(|t| t.duration).sum())
        ),
        actions,
    };
    let mut blocks = vec![banner(&head, emit)];
    let more = app.more.artists.get(&(server, id.to_string()));
    let top = match more {
        Some(more) if !more.top.is_empty() => &more.top,
        _ => &works.played,
    };
    if !top.is_empty() {
        blocks.push(part(
            t("artist.top_tracks"),
            vec![track_column(app, emit, top.clone(), TOP)],
        ));
    }
    if !works.albums.is_empty() {
        let mut body = Vec::new();
        // Without that knowledge both choices would be empty.
        let known = works.albums.iter().any(|a| !a.release_types.is_empty());
        if known {
            body.push(filters(app, emit));
        }
        let shown = works.albums.iter();
        let shown = shown.filter(|a| !known || app.more.filter.shows(a));
        body.push(tiles(
            app,
            emit,
            shown.map(|a| album_tile(app, a)).collect(),
        ));
        blocks.push(part(t("library.albums"), body));
    }
    if !works.guest.is_empty() {
        let all = works.guest.iter().map(|a| album_tile(app, a)).collect();
        blocks.push(part(
            t("artist.appears_also_in"),
            vec![tiles(app, emit, all)],
        ));
    }
    if let Some(more) = more {
        if !more.biography.is_empty() {
            blocks.push(part(
                &tf("artist.about %@", &[&name]),
                biography(app, emit, &more.biography),
            ));
        }
        if !more.similar.is_empty() {
            blocks.push(part(
                t("artist.similar"),
                vec![similar(app, emit, &more.similar)],
            ));
        }
    }
    scroll(column(0.0, blocks))
}
