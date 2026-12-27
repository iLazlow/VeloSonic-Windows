//! Lists, grids and headers shared by the pages, styled like the C# version.
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use velosonic_core::l10n::{joined, right_to_left, t, tf};
use velosonic_core::models::*;
use velosonic_core::romaji;
use windows_reactor::*;

use super::backdrop::{self, backdrop};
use super::bars::bars;
use super::cover::cover;
use super::moving::{self, Place, moving_cover};
use super::scroller::scroller;
use super::status_icon::{Status, status_icon};
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::collections::{Collection, CollectionAction};
use crate::server_tools::{ShareForm, ShareKind};
use crate::state::*;

pub type CoverSource = Option<(String, PathBuf)>;

/// `e.square.fill` of iOS: a filled square with the letter cut out, on a 14×14 field.
const EXPLICIT: &str = concat!(
    "M3,0 H11 A3,3 0 0 1 14,3 V11 A3,3 0 0 1 11,14 H3 A3,3 0 0 1 0,11 V3 A3,3 0 0 1 3,0 Z ",
    "M4,3 V11 H10.5 V9.2 H6 V7.9 H10 V6.1 H6 V4.8 H10.5 V3 Z",
);

/// The same with the letter the wrong way round: mirrored layouts turn shapes over.
const EXPLICIT_MIRRORED: &str = concat!(
    "M3,0 H11 A3,3 0 0 1 14,3 V11 A3,3 0 0 1 11,14 H3 A3,3 0 0 1 0,11 V3 A3,3 0 0 1 3,0 Z ",
    "M10,3 V11 H3.5 V9.2 H8 V7.9 H4 V6.1 H8 V4.8 H3.5 V3 Z",
);

pub fn explicit_badge() -> View {
    Border::new()
        .vertical_alignment(VerticalAlignment::Center)
        .content(
            PathIcon::new()
                .data(if right_to_left() {
                    EXPLICIT_MIRRORED
                } else {
                    EXPLICIT
                })
                .width(14.0)
                .height(14.0)
                .opacity(0.65),
        )
        .into()
}

/// The badge behind a title. The title still trims, the badge stays visible.
fn badged(name: TextBlock, explicit: bool) -> View {
    if !explicit {
        return name.into();
    }
    // Left aligned, the star column is only as wide as the title needs.
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(6.0)
        .horizontal_alignment(HorizontalAlignment::Left)
        .keyed_children(keyed_list([
            name.into(),
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .content(explicit_badge())
                .into(),
        ]))
        .into()
}

pub fn title(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(28.0)
        .font_weight(FontWeight::BOLD)
        .vertical_alignment(VerticalAlignment::Center)
}

pub fn heading(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(20.0)
        .font_weight(FontWeight::SEMI_BOLD)
}

pub fn line(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_trimming(TextTrimming::CharacterEllipsis)
}

/// A longer text over as many lines as it needs.
pub fn wrapped(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new()
        .text(text)
        .text_wrapping(TextWrapping::Wrap)
}

pub fn dim(text: impl AsRef<str>) -> TextBlock {
    line(text).opacity(0.6).font_size(12.0)
}

/// Keys a list of views by position.
pub fn keyed_list(views: impl IntoIterator<Item = View>) -> impl Iterator<Item = KeyedView> {
    views
        .into_iter()
        .enumerate()
        .map(|(i, v)| KeyedView::new(i as u64, v))
}

pub fn row(spacing: f64, views: Vec<View>) -> View {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(spacing)
        .keyed_children(keyed_list(views))
        .into()
}

pub fn column(spacing: f64, views: Vec<View>) -> View {
    StackPanel::new()
        .spacing(spacing)
        .keyed_children(keyed_list(views))
        .into()
}

pub fn empty(text: &str) -> View {
    TextBlock::new()
        .text(text)
        .opacity(0.6)
        .text_wrapping(TextWrapping::Wrap)
        .horizontal_alignment(HorizontalAlignment::Center)
        .margin(48.0)
        .into()
}

/// The sync notice of the C# version: an informational InfoBar with the progress bar
/// inside. Built by hand, as the reactor's InfoBar takes no content.
pub fn sync_card(done: usize, total: usize) -> View {
    let mut heading = vec![
        TextBlock::new()
            .text(t("sync.live_activity.title"))
            .font_weight(FontWeight::SEMI_BOLD)
            .into(),
    ];
    if total > 0 {
        heading.push(TextBlock::new().text(format!("{done} / {total}")).into());
    }
    // The filled "i" of an InfoBar: a disc with the letter on top.
    let icon = Grid::new()
        .vertical_alignment(VerticalAlignment::Top)
        .margin(Thickness::new(0.0, 2.0, 0.0, 0.0))
        .keyed_children(keyed_list([
            glyph("\u{F136}", 16.0)
                .foreground(ThemeBrush::Accent)
                .into(),
            glyph("\u{F13F}", 16.0)
                .foreground(ThemeBrush::SolidBackground)
                .into(),
        ]));
    let text = StackPanel::new().grid_column(1).spacing(12.0).children((
        row(12.0, heading),
        ProgressBar::new()
            .width(240.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .maximum(total.max(1) as f64)
            .value(done.min(total) as f64)
            .is_indeterminate(total == 0 || done >= total),
    ));
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(4.0)
        .padding(Thickness::new(16.0, 14.0, 16.0, 18.0))
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(14.0)
                .keyed_children(keyed_list([icon.into(), text.into()])),
        )
        .into()
}

pub fn glyph(code: &str, size: f64) -> FontIcon {
    // Fonts are not mirrored: "further" points the other way in mirrored layouts.
    let code = match code {
        "\u{E76B}" if right_to_left() => "\u{E76C}",
        "\u{E76C}" if right_to_left() => "\u{E76B}",
        code => code,
    };
    FontIcon::new().glyph(code).font_size(size)
}

pub fn icon_button(code: &str, tip: &str, on_click: impl Fn() + 'static) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .automation_name(tip)
        .on_click(on_click)
        .content(glyph(code, 16.0))
        .tooltip(tip)
}

/// Header above a body that scrolls on its own.
pub fn page(header: impl Into<View>, body: impl Into<View>) -> View {
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .padding(Thickness::new(0.0, 0.0, 24.0, 12.0))
                .content(header),
            Border::new().grid_row(1).content(body),
        ))
        .into()
}

/// The usual page header: a big title and optional buttons on the right.
pub fn header(name: &str, actions: Vec<View>) -> View {
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            title(name),
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .content(row(8.0, actions)),
        ))
        .into()
}

pub fn scroll(body: impl Into<View>) -> View {
    ScrollViewer::new()
        .content(
            Border::new()
                .padding(Thickness::new(0.0, 0.0, 24.0, 24.0))
                .content(body),
        )
        .into()
}

/// A long list whose rows are built as they scroll into view. `layout` tells apart what the
/// revision does not, such as the column widths.
///
/// The source is kept until then: the app renders several times a second while music plays,
/// and a new source would rebuild every row in view each time, which moves the scroll position.
pub fn virtual_list(
    app: &VeloSonic,
    layout: u64,
    len: usize,
    row: impl Fn(usize) -> View + 'static,
) -> View {
    let key = format!("list {:?} {layout} {len}", app.base_page());
    let source = app.memo.get(app.revision, &key, || {
        VirtualSource::new(app.revision, len, |i| i as u64, row)
    });
    let source = VirtualSource::clone(&source);
    scroller(
        ItemsRepeater::new()
            .margin(Thickness::new(0.0, 0.0, 24.0, 24.0))
            .virtual_source(source),
        app.scrolled(),
    )
}

/// The rounded card every list row sits on.
pub fn card_row(body: impl Into<View>) -> Border {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .corner_radius(8.0)
        .margin(Thickness::new(0.0, 0.0, 0.0, 3.0))
        .content(body)
}

/// How far something running in the background has come.
pub fn progress_card(heading: &str, facts: &[String], done: usize, total: usize) -> View {
    let bar = ProgressBar::new()
        .minimum(0.0)
        .maximum(total.max(1) as f64)
        .value(done as f64);
    card_row(
        Border::new()
            .padding(Thickness::new(16.0, 12.0, 16.0, 14.0))
            .content(column(
                6.0,
                vec![
                    line(heading).into(),
                    dim(joined(facts, right_to_left())).into(),
                    bar.into(),
                ],
            )),
    )
    .into()
}

/// A whole card row that reacts to clicks.
pub fn clickable_row(body: impl Into<View>, on_click: impl Fn() + 'static) -> View {
    // A clicked row does not take the focus: WinUI may scroll a focused row back into view
    // when the list is rebuilt, for instance at the next song. The Tab key still reaches it.
    card_row(
        Button::new()
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(12.0, 8.0, 12.0, 8.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .on_click(on_click)
            .content(body),
    )
    .allow_focus_on_interaction(false)
    .into()
}

// ---- artists ------------------------------------------------------------

/// "A • B" where every name leads to its artist page. Names beyond about `length` characters
/// move into a "+2" menu.
pub fn artist_links(
    emit: &Emit,
    server: i64,
    artists: &[ArtistRef],
    size: f64,
    opacity: f64,
    length: usize,
) -> View {
    links(emit, server, artists, size, opacity, length, None)
}

fn links(
    emit: &Emit,
    server: i64,
    artists: &[ArtistRef],
    size: f64,
    opacity: f64,
    length: usize,
    color: Option<ThemeBrush>,
) -> View {
    let fitting = artist_lines(artists, length)[0].len();
    let (artists, rest) = artists.split_at(fitting);
    let text = |content: &str| {
        let block = TextBlock::new()
            .text(content)
            .font_size(size)
            .opacity(opacity)
            .vertical_alignment(VerticalAlignment::Center);
        match color {
            Some(color) => block.foreground(color),
            None => block,
        }
    };
    let mut parts: Vec<View> = Vec::new();
    for (i, artist) in artists.iter().enumerate() {
        if i > 0 {
            parts.push(text("\u{2022}").into());
        }
        parts.push(if artist.id.is_empty() {
            text(&artist.name)
                .margin(Thickness::new(2.0, 0.0, 2.0, 0.0))
                .into()
        } else {
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(Thickness::new(2.0, 0.0, 2.0, 0.0))
                .on_click(send(
                    emit,
                    Message::Navigate(Page::Artist(server, artist.id.clone())),
                ))
                .content(text(&artist.name))
                .into()
        });
    }
    if !rest.is_empty() {
        let items: Vec<MenuItem> = rest
            .iter()
            .map(|a| MenuItem::item(a.id.as_str(), a.name.as_str()))
            .collect();
        let targets: Vec<(Key, String)> = rest
            .iter()
            .map(|a| (a.id.as_str().into(), a.id.clone()))
            .collect();
        let emit = emit.clone();
        parts.push(
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(Thickness::new(4.0, 0.0, 4.0, 0.0))
                .content(text(&format!("+{}", rest.len())))
                .menu(Menu::new(items, move |key: Key| {
                    if let Some((_, id)) = targets.iter().find(|t| t.0 == key) {
                        emit.call(Message::Navigate(Page::Artist(server, id.clone())));
                    }
                })),
        );
    }
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(3.0)
        .margin(Thickness::new(-2.0, 0.0, 0.0, 0.0))
        .horizontal_alignment(HorizontalAlignment::Left)
        .keyed_children(keyed_list(parts))
        .into()
}

/// Splits long artist lists into lines of about `length` characters.
pub fn artist_lines(artists: &[ArtistRef], length: usize) -> Vec<&[ArtistRef]> {
    let mut lines = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, artist) in artists.iter().enumerate() {
        let width = artist.name.chars().count() + 3;
        if i > start && used + width > length {
            lines.push(&artists[start..i]);
            (start, used) = (i, 0);
        }
        used += width;
    }
    lines.push(&artists[start..]);
    lines
}

// ---- buttons with icon and label ---------------------------------------

/// A header button, described as data so that virtualized rows can rebuild it.
#[derive(Clone)]
pub struct Action {
    pub glyph: &'static str,
    /// Empty: an icon-only button that shows `tip`.
    pub label: String,
    pub tip: String,
    pub accent: bool,
    pub enabled: bool,
    pub message: Message,
    /// If set, the button opens these choices instead of sending `message`. One without a
    /// name is a line between others.
    pub menu: Vec<(String, Message)>,
}

impl Action {
    pub fn labeled(glyph: &'static str, label: &str, message: Message) -> Self {
        Self {
            glyph,
            label: label.to_string(),
            tip: String::new(),
            accent: false,
            enabled: true,
            message,
            menu: Vec::new(),
        }
    }

    pub fn icon(glyph: &'static str, tip: &str, message: Message) -> Self {
        Self {
            tip: tip.to_string(),
            ..Self::labeled(glyph, "", message)
        }
    }

    pub fn view(&self, emit: &Emit) -> View {
        let content: View = if self.label.is_empty() {
            glyph(self.glyph, 14.0).into()
        } else {
            row(
                8.0,
                vec![
                    glyph(self.glyph, 14.0).into(),
                    TextBlock::new().text(&self.label).into(),
                ],
            )
        };
        let mut button = Button::new().height(32.0).is_enabled(self.enabled);
        if self.menu.is_empty() {
            button = button.on_click(send(emit, self.message.clone()));
        }
        if self.accent {
            button = button.style(ButtonStyle::Accent);
        }
        if self.label.is_empty() {
            // A symbol alone tells a screen reader nothing.
            button = button.automation_name(&self.tip);
        }
        let button = button.content(content);
        let button: View = if self.menu.is_empty() {
            button.into()
        } else {
            let items: Vec<MenuItem> = self
                .menu
                .iter()
                .enumerate()
                .map(|(i, choice)| match choice.0.as_str() {
                    "" => MenuItem::separator(i.to_string().as_str()),
                    name => MenuItem::item(i.to_string().as_str(), name),
                })
                .collect();
            let choices = self.menu.clone();
            let emit = emit.clone();
            button.menu(Menu::new(items, move |key: Key| {
                let chosen = (0..choices.len()).find(|i| Key::from(i.to_string().as_str()) == key);
                if let Some(i) = chosen {
                    emit.call(choices[i].1.clone());
                }
            }))
        };
        if self.tip.is_empty() {
            button
        } else {
            button.tooltip(&self.tip)
        }
    }
}

/// Opens the dialog for a public link.
pub fn share_action(tip: &str, server: i64, kind: ShareKind, id: &str, name: &str) -> Action {
    let form = ShareForm::new(server, kind, id.to_string(), name.to_string());
    Action::icon(
        "\u{E72D}",
        tip,
        Message::ShowDialog(Dialog::Share(Box::new(form))),
    )
}

/// "Play All" and "Shuffle" for a list of tracks.
pub fn play_actions(tracks: &Arc<Vec<Track>>) -> Vec<Action> {
    let mut play = Action::labeled(
        "\u{E768}",
        t("windows.play_all"),
        Message::Play(tracks.clone(), 0),
    );
    play.accent = true;
    play.enabled = !tracks.is_empty();
    let mut shuffle = Action::labeled(
        "\u{E8B1}",
        t("windows.shuffle"),
        Message::PlayShuffled(tracks.clone()),
    );
    shuffle.enabled = !tracks.is_empty();
    vec![play, shuffle]
}

// ---- banner -------------------------------------------------------------

/// The large header card of albums, playlists and artists.
#[derive(Clone)]
pub struct Banner {
    pub backdrop: Option<backdrop::Source>,
    pub art: CoverSource,
    /// What the cover can show moving.
    pub motion: Option<moving::Source>,
    /// The picture is a round avatar showing this name's initial.
    pub round: Option<String>,
    pub title: String,
    /// Artists under the title, with their server.
    pub artists: Option<(i64, Vec<ArtistRef>)>,
    pub facts: String,
    /// The server's name, if there are several.
    pub badge: Option<String>,
    pub actions: Vec<Action>,
}

/// Which server something is from, as a small capsule.
pub fn badge(name: impl AsRef<str>) -> View {
    Grid::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .vertical_alignment(VerticalAlignment::Center)
        .children((
            Border::new()
                .corner_radius(9.0)
                .background(ThemeBrush::Accent)
                .opacity(0.15),
            line(name)
                .font_size(11.0)
                .foreground(ThemeBrush::AccentText)
                .margin(Thickness::new(8.0, 1.0, 8.0, 2.0)),
        ))
        .into()
}

pub const BANNER_HEIGHT: f64 = 236.0;

pub fn banner(data: &Banner, emit: &Emit) -> View {
    let art = match &data.round {
        Some(name) => super::cover::avatar(data.art.clone(), name, 180.0),
        None => moving_cover(data.art.clone(), data.motion.clone(), 180.0),
    };
    let mut text: Vec<View> = vec![
        TextBlock::new()
            .text(&data.title)
            .font_size(30.0)
            .font_weight(FontWeight::BOLD)
            .text_wrapping(TextWrapping::Wrap)
            .text_trimming(TextTrimming::CharacterEllipsis)
            .max_lines(2)
            .into(),
    ];
    if let Some((server, artists)) = &data.artists {
        text.push(links(
            emit,
            *server,
            artists,
            15.0,
            1.0,
            70,
            Some(ThemeBrush::AccentText),
        ));
    }
    // One row, as the banner has no room for another.
    let mut facts: Vec<View> = data.badge.iter().map(badge).collect();
    if !data.facts.is_empty() {
        facts.push(
            line(&data.facts)
                .opacity(0.75)
                .font_size(13.0)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        );
    }
    text.push(row(8.0, facts));
    text.push(
        Border::new()
            .margin(Thickness::new(0.0, 10.0, 0.0, 0.0))
            .content(row(
                10.0,
                data.actions.iter().map(|a| a.view(emit)).collect(),
            ))
            .into(),
    );
    let body = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(24.0)
        .margin(28.0)
        .children((
            art,
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(6.0)
                .keyed_children(keyed_list(text)),
        ));
    // The fixed height keeps the square backdrop picture from stretching the card.
    Border::new()
        .height(BANNER_HEIGHT)
        .corner_radius(16.0)
        .background(ThemeBrush::CardBackground)
        .margin(Thickness::new(0.0, 0.0, 0.0, 20.0))
        .content(
            Grid::new().children((
                backdrop(data.backdrop.clone()),
                Border::new()
                    .background(ThemeBrush::SolidBackground)
                    .opacity(0.45),
                body,
            )),
        )
        .into()
}

// ---- tracks -------------------------------------------------------------

/// Cover URL and cache file of a track.
type CoverOf = Rc<dyn Fn(&Track) -> CoverSource>;

/// What a track list needs to know about the app, captured for the virtualized rows.
#[derive(Clone)]
pub struct RowContext {
    pub emit: Emit,
    covers: CoverOf,
    current: Option<ItemKey>,
    starred: Rc<HashSet<ItemKey>>,
    downloads: Rc<HashSet<ItemKey>>,
    /// Songs waiting for or being downloaded.
    downloading: Rc<HashSet<ItemKey>>,
    cached: Rc<HashSet<String>>,
    playlists: Rc<Vec<Playlist>>,
    ratings: Rc<HashMap<ItemKey, u8>>,
    sfw: bool,
    pub sounding: Rc<Cell<bool>>,
}

impl RowContext {
    pub fn cover(&self, track: &Track) -> CoverSource {
        (self.covers)(track)
    }
}

pub fn row_context(app: &VeloSonic, emit: &Emit) -> RowContext {
    let cached = app
        .memo
        .get(app.revision, "rows", || build_row_context(app, emit));
    RowContext::clone(&cached)
}

fn build_row_context(app: &VeloSonic, emit: &Emit) -> RowContext {
    let clients = app.clients.clone();
    let offline = app.settings.offline;
    RowContext {
        emit: emit.clone(),
        covers: Rc::new(move |track: &Track| {
            let id = track.cover_art.as_deref()?;
            let client = clients.get(&track.server)?;
            let url = if offline {
                String::new()
            } else {
                client.cover_url(id, 320)
            };
            let path = velosonic_core::paths::artwork_dir()
                .join(velosonic_core::paths::file_key(track.server, id));
            Some((url, path))
        }),
        current: app.current().map(|t| (t.server, t.id.clone())),
        starred: Rc::new(app.starred.clone()),
        downloads: Rc::new(app.downloads.clone()),
        downloading: Rc::new(
            app.transfers
                .waiting
                .iter()
                .chain(app.transfers.active.iter().map(|a| &a.track))
                .map(crate::transfers::key)
                .collect(),
        ),
        cached: Rc::new(app.cached.clone()),
        ratings: Rc::new(app.ratings.clone()),
        sfw: app.settings.sfw,
        sounding: app.sounding.clone(),
        playlists: Rc::new(
            app.remote
                .playlists
                .iter()
                .filter(|p| p.readonly != Some(true))
                .cloned()
                .collect(),
        ),
    }
}

/// Downloading, downloaded (full) or cached (faded), like the C# version.
pub fn storage_mark(cx: &RowContext, track: &Track) -> View {
    let key = (track.server, track.id.clone());
    if cx.downloading.contains(&key) {
        status_icon(Status::Downloading, t("home.downloading"))
    } else if cx.downloads.contains(&key) {
        status_icon(Status::Downloaded, t("library.downloads"))
    } else if cx
        .cached
        .contains(&velosonic_core::paths::file_key(track.server, &track.id))
    {
        status_icon(Status::Cached, t("windows.cached"))
    } else {
        StackPanel::new().into()
    }
}

/// Width of the album table's artist column: a share of the space the titles leave.
pub fn artist_column(app: &VeloSonic) -> u16 {
    let pane = if app.width >= 1008.0 { 320.0 } else { 48.0 };
    let fixed = if app.wide() { 516.0 } else { 316.0 };
    // Rounded so that resizing does not rebuild the list for every pixel.
    let width = ((app.width - pane - fixed) * 0.5).clamp(180.0, 440.0);
    (width / 20.0) as u16 * 20
}

/// The context menu of a track, also used by the "more" buttons.
pub fn track_menu(cx: &RowContext, track: &Track, index: usize, removable: bool) -> Menu {
    let key = (track.server, track.id.clone());
    let starred = cx.starred.contains(&key);
    let mut items = vec![
        MenuItem::item("next", t("track.play_next")),
        MenuItem::item("queue", t("windows.add_to_queue")),
        MenuItem::item("mix", t("track.instant_mix")),
        MenuItem::separator("s1"),
        MenuItem::item(
            "star",
            t(if starred {
                "track.unlike"
            } else {
                "track.like"
            }),
        ),
        if cx.downloads.contains(&key) {
            MenuItem::item("undl", t("common.action.remove_download"))
        } else {
            MenuItem::item("dl", t("common.action.download"))
        },
    ];
    let stars = cx.ratings.get(&key).copied().unwrap_or(0);
    let stars_text = |n: u8| "\u{2605}".repeat(n.into()) + &"\u{2606}".repeat(5 - usize::from(n));
    let mut name = t("song_info.field.user_rating").to_string();
    if (1..=5).contains(&stars) {
        name = format!("{name}  {}", stars_text(stars));
    }
    items.push(MenuItem::submenu(
        "rate",
        name.as_str(),
        (0..=5)
            .rev()
            .map(|n| MenuItem::item(format!("rate:{n}").as_str(), stars_text(n).as_str()))
            .collect::<Vec<_>>(),
    ));
    let lists: Vec<MenuItem> = cx
        .playlists
        .iter()
        .filter(|p| p.server == track.server)
        .map(|p| MenuItem::item(format!("pl:{}", p.id).as_str(), p.name.as_str()))
        .collect();
    if !lists.is_empty() {
        items.push(MenuItem::submenu("add", t("track.add_to_playlist"), lists));
    }
    if removable {
        items.push(MenuItem::item("remove", t("common.action.remove")));
    }
    items.push(MenuItem::separator("s2"));
    items.push(MenuItem::item("album", t("player.menu.go_to_album")));
    items.push(MenuItem::item("artist", t("player.menu.go_to_artist")));
    items.push(MenuItem::separator("s3"));
    items.push(MenuItem::item("share", t("track.share_song")));
    items.push(MenuItem::item("info", t("song_info.title")));

    // The menu reports only the chosen key, so build the key → action table up front.
    let mut actions: Vec<(Key, TrackAction)> = vec![
        ("next".into(), TrackAction::PlayNext),
        ("queue".into(), TrackAction::Enqueue),
        ("mix".into(), TrackAction::Mix),
        ("star".into(), TrackAction::ToggleStar),
        ("dl".into(), TrackAction::Download),
        ("undl".into(), TrackAction::RemoveDownload),
        ("album".into(), TrackAction::GoToAlbum),
        ("artist".into(), TrackAction::GoToArtist),
        ("share".into(), TrackAction::Share),
        ("info".into(), TrackAction::Info),
        ("remove".into(), TrackAction::RemoveFromPlaylist(index)),
    ];
    actions.extend((0..=5).map(|n| {
        (
            Key::from(format!("rate:{n}").as_str()),
            TrackAction::Rate(n),
        )
    }));
    actions.extend(cx.playlists.iter().map(|p| {
        (
            Key::from(format!("pl:{}", p.id).as_str()),
            TrackAction::AddToPlaylist(p.id.clone()),
        )
    }));
    let emit = cx.emit.clone();
    let chosen = track.clone();
    Menu::new(items, move |key: Key| {
        if let Some((_, action)) = actions.iter().find(|a| a.0 == key) {
            emit.call(Message::TrackMenu(Box::new(chosen.clone()), action.clone()));
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum RowStyle {
    /// Cover, title above artist, duration.
    List,
    /// The album page's table; `wide` adds year and genre columns, `artists` is the width
    /// of the artist column.
    Table { wide: bool, artists: u16 },
}

fn cell(column: i32, text: impl AsRef<str>, opacity: f64) -> View {
    line(text)
        .grid_column(column)
        .opacity(opacity)
        .vertical_alignment(VerticalAlignment::Center)
        .into()
}

/// Greys out what the SFW mode does not let the user play.
pub fn blocked(view: View) -> View {
    Border::new()
        .opacity(0.4)
        .is_hit_test_visible(false)
        .content(view)
        .into()
}

/// One track: click plays, right click opens the menu.
pub fn track_row(
    cx: &RowContext,
    tracks: &Arc<Vec<Track>>,
    index: usize,
    style: RowStyle,
    removable: bool,
) -> View {
    let track = &tracks[index];
    let key = (track.server, track.id.clone());
    let playing = cx.current.as_ref() == Some(&key);
    let starred = cx.starred.contains(&key);

    let mut name = line(romaji::title(track));
    if playing {
        name = name
            .foreground(ThemeBrush::AccentText)
            .font_weight(FontWeight::SEMI_BOLD);
    }
    let name = badged(name, track.is_explicit());
    let check = storage_mark(cx, track);
    let artists = |size: f64, opacity: f64, length: usize| {
        artist_links(
            &cx.emit,
            track.server,
            &romaji::track_artists(track),
            size,
            opacity,
            length,
        )
    };
    let heart: View = if starred {
        glyph("\u{EB52}", 12.0)
            .foreground(Color::argb(255, 255, 69, 58))
            .into()
    } else {
        StackPanel::new().into()
    };
    let marks = |column: i32, view: View| {
        View::from(
            Border::new()
                .grid_column(column)
                .vertical_alignment(VerticalAlignment::Center)
                .content(view),
        )
    };
    let duration = |column: i32| {
        View::from(
            TextBlock::new()
                .grid_column(column)
                .text(format_duration(track.duration))
                .opacity(0.55)
                .horizontal_alignment(HorizontalAlignment::Right)
                .vertical_alignment(VerticalAlignment::Center),
        )
    };

    let body: View = match style {
        RowStyle::List => {
            let art: View = if playing {
                Border::new()
                    .width(44.0)
                    .height(44.0)
                    .content(
                        Border::new()
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(bars(&cx.sounding)),
                    )
                    .into()
            } else {
                cover((cx.covers)(track), 44.0)
            };
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Pixel(56.0),
                    GridLength::Pixel(20.0),
                ])
                .column_spacing(14.0)
                .keyed_children(keyed_list([
                    art,
                    StackPanel::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .spacing(2.0)
                        .children((name, artists(12.0, 0.6, 60)))
                        .into(),
                    marks(2, heart),
                    duration(3),
                    marks(4, check),
                ]))
                .into()
        }
        RowStyle::Table {
            wide,
            artists: width,
        } => {
            let number: View = if playing {
                bars(&cx.sounding)
            } else {
                TextBlock::new()
                    .text(track.track.map(|n| n.to_string()).unwrap_or_default())
                    .opacity(0.5)
                    .into()
            };
            let (year, genre) = if wide { (60.0, 140.0) } else { (0.0, 0.0) };
            Grid::new()
                .columns([
                    GridLength::Pixel(32.0),
                    GridLength::STAR,
                    GridLength::Pixel(f64::from(width)),
                    GridLength::Pixel(year),
                    GridLength::Pixel(genre),
                    GridLength::Pixel(16.0),
                    GridLength::Pixel(56.0),
                    GridLength::Pixel(20.0),
                ])
                .column_spacing(16.0)
                .height(22.0)
                .keyed_children(keyed_list([
                    marks(0, number),
                    marks(1, name),
                    View::from(
                        Border::new()
                            .grid_column(2)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(artists(14.0, 0.7, usize::from(width) / 9)),
                    ),
                    cell(
                        3,
                        if wide {
                            track.year.map(|y| y.to_string()).unwrap_or_default()
                        } else {
                            String::new()
                        },
                        0.5,
                    ),
                    cell(
                        4,
                        if wide {
                            track.genre.clone().unwrap_or_default()
                        } else {
                            String::new()
                        },
                        0.5,
                    ),
                    marks(5, heart),
                    duration(6),
                    marks(7, check),
                ]))
                .into()
        }
    };
    if cx.sfw && track.is_explicit() {
        return blocked(clickable_row(body, || {}));
    }
    let row = clickable_row(body, send(&cx.emit, Message::Play(tracks.clone(), index)));
    Border::new()
        .content(row)
        .menu(track_menu(cx, track, index, removable))
}

pub fn track_list(app: &VeloSonic, emit: &Emit, tracks: Arc<Vec<Track>>) -> View {
    let cx = row_context(app, emit);
    virtual_list(app, 0, tracks.len(), move |i| {
        track_row(&cx, &tracks, i, RowStyle::List, false)
    })
}

/// What follows below the songs.
pub type Foot = std::rc::Rc<dyn Fn() -> View>;

/// A banner that scrolls away with the virtualized tracks below it.
#[allow(clippy::too_many_arguments)]
pub fn banner_list(
    app: &VeloSonic,
    emit: &Emit,
    head: Banner,
    foot: Option<Foot>,
    tracks: Arc<Vec<Track>>,
    style: RowStyle,
    removable: bool,
    nothing: &'static str,
) -> View {
    let all = (0..tracks.len()).collect();
    found_list(
        app, emit, head, foot, tracks, all, style, removable, nothing,
    )
}

/// A playlist with a field to look for its songs. A found one plays within the whole list.
pub fn searched_list(
    app: &VeloSonic,
    emit: &Emit,
    head: Banner,
    tracks: Arc<Vec<Track>>,
    style: RowStyle,
    removable: bool,
    nothing: &'static str,
) -> View {
    let changed = emit.clone();
    let field = TextBox::new()
        .placeholder_text(tf("playlist_detail.search_in %@", &[&head.title]))
        .text(app.page_search.clone())
        .on_text_changed(move |v: std::rc::Rc<str>| {
            changed.call(Message::SearchPage(v.to_string()));
        });
    let wanted = app.page_search.trim().to_lowercase();
    let found = app.memo.get(app.revision, &format!("found {wanted}"), || {
        matching(&tracks, &wanted)
    });
    let nothing = if wanted.is_empty() {
        nothing
    } else {
        t("common.status.not_found")
    };
    let found = found.to_vec();
    page(
        field,
        found_list(
            app, emit, head, None, tracks, found, style, removable, nothing,
        ),
    )
}

/// The positions of the songs with this text in the title or an artist's name.
fn matching(tracks: &[Track], wanted: &str) -> Vec<usize> {
    let has = |text: &str| text.to_lowercase().contains(wanted);
    let found = tracks.iter().enumerate().filter(|(_, track)| {
        wanted.is_empty()
            || has(&track.title)
            || has(&track.artist)
            || has(&romaji::title(track))
            || has(&romaji::track_artist(track))
    });
    found.map(|(i, _)| i).collect()
}

#[allow(clippy::too_many_arguments)]
fn found_list(
    app: &VeloSonic,
    emit: &Emit,
    head: Banner,
    foot: Option<Foot>,
    tracks: Arc<Vec<Track>>,
    found: Vec<usize>,
    style: RowStyle,
    removable: bool,
    nothing: &'static str,
) -> View {
    let cx = row_context(app, emit);
    let emit = emit.clone();
    let songs = found.len().max(1) + 1;
    let count = songs + usize::from(foot.is_some());
    // Rows depend on the column widths, which follow the window.
    let layout = match style {
        RowStyle::List => 0,
        RowStyle::Table { wide, artists } => u64::from(artists) * 2 + u64::from(wide),
    };
    // So do the arrows of the shelves.
    let layout = match foot {
        Some(_) => layout + 4 * columns(app) as u64,
        None => layout,
    };
    virtual_list(app, layout, count, move |i| {
        if i == 0 {
            banner(&head, &emit)
        } else if let Some(&position) = found.get(i - 1) {
            track_row(&cx, &tracks, position, style, removable)
        } else if let Some(foot) = foot.as_ref().filter(|_| i == songs) {
            foot()
        } else {
            empty(nothing)
        }
    })
}

/// Track rows inside a page that scrolls as a whole (short lists only).
/// At most `shown` of them, though all are played.
pub fn track_column(app: &VeloSonic, emit: &Emit, tracks: Arc<Vec<Track>>, shown: usize) -> View {
    let cx = row_context(app, emit);
    let views = (0..tracks.len().min(shown))
        .map(|i| track_row(&cx, &tracks, i, RowStyle::List, false))
        .collect();
    column(0.0, views)
}

// ---- tiles --------------------------------------------------------------

pub const TILE: f64 = 160.0;
/// A tile with its button padding, border and the gap to the next one.
const PITCH: f64 = TILE + 32.0;

#[derive(Clone)]
pub struct Tile {
    pub cover: CoverSource,
    pub name: String,
    pub detail: String,
    pub explicit: bool,
    pub badge: Option<String>,
    pub motion: Option<moving::Source>,
    pub target: Message,
    pub menu: Option<TileMenu>,
}

/// What the context menu of an album or playlist offers beyond playing it.
#[derive(Clone)]
pub struct TileMenu {
    item: Collection,
    starred: bool,
    pub pinned: bool,
    edit: bool,
    delete: bool,
}

impl TileMenu {
    pub fn view(&self, emit: &Emit) -> Menu {
        use CollectionAction as A;
        let playlist = matches!(self.item, Collection::Playlist(..));
        let mut groups = vec![
            vec![
                (A::Play, t("common.action.play")),
                (A::Shuffle, t("windows.shuffle")),
                (A::PlayNext, t("album.play_next")),
                (A::Enqueue, t("windows.add_to_queue")),
            ],
            vec![(A::Download, t("common.action.download"))],
        ];
        if playlist {
            let pin = if self.pinned {
                "playlists.unpin"
            } else {
                "playlists.pin"
            };
            groups[1].insert(0, (A::Pin, t(pin)));
            groups[1].push((A::Share, t("playlists.share")));
            let mut own = Vec::new();
            if self.edit {
                own.push((A::Edit, t("common.action.edit")));
            }
            if self.delete {
                own.push((A::Delete, t("common.action.delete")));
            }
            groups.push(own);
        } else {
            let star = if self.starred {
                "album.unlike"
            } else {
                "album.like"
            };
            groups[1].insert(0, (A::Star, t(star)));
            groups[1].push((A::AddToPlaylist, t("album.add_to_playlist")));
            groups.push(vec![
                (A::Artist, t("player.menu.go_to_artist")),
                (A::Share, t("album.share")),
                (A::Info, t("album.show_info")),
            ]);
        }
        let mut items = Vec::new();
        for (i, group) in groups.iter().filter(|g| !g.is_empty()).enumerate() {
            if i > 0 {
                items.push(MenuItem::separator(format!("s{i}").as_str()));
            }
            items.extend(
                group
                    .iter()
                    .map(|(action, name)| MenuItem::item(format!("{action:?}").as_str(), *name)),
            );
        }
        let (emit, item) = (emit.clone(), self.item.clone());
        Menu::new(items, move |key: Key| {
            let mut all = groups.iter().flatten();
            if let Some((action, _)) = all.find(|a| Key::from(format!("{:?}", a.0).as_str()) == key)
            {
                emit.call(Message::Collection(item.clone(), *action));
            }
        })
    }
}

pub fn playlist_menu(app: &VeloSonic, playlist: &Playlist) -> TileMenu {
    let item = Collection::Playlist(playlist.server, playlist.id.clone());
    TileMenu {
        starred: false,
        pinned: app.pinned.contains(&item.key()),
        edit: app.owns(playlist) || app.owns_smart(playlist),
        delete: app.may_delete(playlist),
        item,
    }
}

pub fn album_tile(app: &VeloSonic, album: &Album) -> Tile {
    let artist = romaji::album_artist(album);
    let detail = match album.year {
        Some(year) if year > 0 => format!("{artist} • {year}"),
        _ => artist,
    };
    Tile {
        cover: app.cover(album.server, album.cover_art.as_deref()),
        name: romaji::album(album),
        detail,
        explicit: album.explicit_status.as_deref() == Some("explicit"),
        badge: app.server_badge(album.server),
        motion: app.motion(
            album.server,
            album.cover_art.as_deref(),
            Some(&album.id),
            Place::Grid,
        ),
        target: Message::Navigate(Page::Album(album.server, album.id.clone())),
        menu: Some(TileMenu {
            item: Collection::Album(album.server, album.id.clone()),
            starred: app.is_starred(album.server, &album.id),
            pinned: false,
            edit: false,
            delete: false,
        }),
    }
}

pub fn pinned_name(name: View) -> View {
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR])
        .column_spacing(6.0)
        .children((
            glyph("\u{E718}", 12.0)
                .foreground(ThemeBrush::AccentText)
                .vertical_alignment(VerticalAlignment::Center),
            Border::new().grid_column(1).content(name),
        ))
        .into()
}

fn tile(emit: &Emit, tile: &Tile) -> View {
    let pinned = tile.menu.as_ref().is_some_and(|m| m.pinned);
    let name = badged(
        line(&tile.name)
            .font_size(15.0)
            .font_weight(FontWeight::SEMI_BOLD),
        tile.explicit,
    );
    let name = if pinned { pinned_name(name) } else { name };
    let button = Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .on_click(send(emit, tile.target.clone()))
        .content(StackPanel::new().width(TILE).spacing(2.0).children((
            moving_cover(tile.cover.clone(), tile.motion.clone(), TILE),
            name,
            line(&tile.detail).font_size(13.0).opacity(0.6),
            match &tile.badge {
                Some(name) => badge(name),
                None => StackPanel::new().into(),
            },
        )));
    // A button would open its menu with the left click.
    let frame = Border::new()
        .margin(Thickness::new(0.0, 0.0, 14.0, 8.0))
        .vertical_alignment(VerticalAlignment::Top)
        .content(button);
    match &tile.menu {
        Some(menu) => frame.menu(menu.view(emit)),
        None => frame.into(),
    }
}

/// A large button on a card of its own.
pub fn card_button(body: impl Into<View>, on_click: impl Fn() + 'static) -> View {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .corner_radius(12.0)
        .margin(Thickness::new(0.0, 0.0, 0.0, 20.0))
        .content(
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(14.0)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .on_click(on_click)
                .content(body),
        )
        .into()
}

pub fn row_of<'a>(emit: &Emit, tiles: impl Iterator<Item = &'a Tile>) -> View {
    row(0.0, tiles.map(|t| tile(emit, t)).collect())
}

/// Number of tiles that fit next to the navigation pane.
pub fn columns(app: &VeloSonic) -> usize {
    // Below this width the navigation view shrinks its pane to icons.
    let pane = if app.width >= 1008.0 { 320.0 } else { 48.0 };
    (((app.width - pane - 40.0) / PITCH) as usize).max(2)
}

/// A virtualized grid: each list row holds as many tiles as fit.
pub fn grid<T: 'static>(
    app: &VeloSonic,
    emit: &Emit,
    items: Arc<Vec<T>>,
    make: impl Fn(&T) -> Tile + 'static,
) -> View {
    let columns = columns(app);
    let emit = emit.clone();
    virtual_list(
        app,
        columns as u64,
        items.len().div_ceil(columns),
        move |row| {
            let tiles: Vec<Tile> = items
                .iter()
                .skip(row * columns)
                .take(columns)
                .map(&make)
                .collect();
            row_of(&emit, tiles.iter())
        },
    )
}

/// A wrapping grid for short lists inside a scrolling page.
pub fn tiles(app: &VeloSonic, emit: &Emit, all: Vec<Tile>) -> View {
    let rows = all
        .chunks(columns(app))
        .map(|chunk| row_of(emit, chunk.iter()))
        .collect();
    column(0.0, rows)
}

fn arrow(code: &str, side: HorizontalAlignment, emit: &Emit, message: Message) -> View {
    Border::new()
        .width(32.0)
        .height(32.0)
        .corner_radius(16.0)
        .background(ThemeBrush::SolidBackground)
        .horizontal_alignment(side)
        .vertical_alignment(VerticalAlignment::Center)
        .opacity(0.85)
        .content(
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(0.0)
                .width(32.0)
                .height(32.0)
                .on_click(send(emit, message))
                .content(glyph(code, 12.0)),
        )
        .into()
}

/// A titled, horizontally scrolling row of albums with arrow buttons.
pub struct Shelf {
    kind: &'static str,
    name: String,
    target: Page,
    tiles: Vec<Tile>,
    place: Option<ElementRef<ScrollView>>,
    arrows: bool,
}

impl Shelf {
    pub fn new(
        app: &VeloSonic,
        kind: &'static str,
        name: &str,
        target: Page,
        tiles: Vec<Tile>,
    ) -> Self {
        Self {
            kind,
            name: name.to_string(),
            target,
            place: app.shelves.get(kind).map(|state| state.view.clone()),
            arrows: tiles.len() > columns(app),
            tiles,
        }
    }

    /// Nothing at all without tiles.
    pub fn view(&self, emit: &Emit) -> View {
        if self.tiles.is_empty() {
            return StackPanel::new().into();
        }
        let head = Button::new()
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(8.0, 2.0, 8.0, 2.0))
            .horizontal_alignment(HorizontalAlignment::Left)
            .on_click(send(emit, Message::Navigate(self.target.clone())))
            .content(row(
                8.0,
                vec![
                    heading(&self.name).into(),
                    glyph("\u{E76C}", 12.0)
                        .opacity(0.5)
                        .vertical_alignment(VerticalAlignment::Center)
                        .into(),
                ],
            ));
        let mut scroller = ScrollView::new()
            .content_orientation(ScrollingContentOrientation::Horizontal)
            .horizontal_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .vertical_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden);
        if let Some(place) = &self.place {
            scroller = scroller.element_ref(place);
        }
        let tiles = row_of(emit, self.tiles.iter());
        let mut layers: Vec<View> = vec![scroller.content(tiles).into()];
        if self.arrows {
            layers.push(arrow(
                "\u{E76B}",
                HorizontalAlignment::Left,
                emit,
                Message::ScrollShelf(self.kind, -1.0),
            ));
            layers.push(arrow(
                "\u{E76C}",
                HorizontalAlignment::Right,
                emit,
                Message::ScrollShelf(self.kind, 1.0),
            ));
        }
        StackPanel::new()
            .spacing(6.0)
            .margin(Thickness::new(0.0, 0.0, 0.0, 20.0))
            .children((head, Grid::new().keyed_children(keyed_list(layers))))
            .into()
    }
}

pub fn shelf(
    app: &VeloSonic,
    emit: &Emit,
    kind: &'static str,
    name: &str,
    target: Page,
    tiles: Vec<Tile>,
) -> View {
    Shelf::new(app, kind, name, target, tiles).view(emit)
}

/// The scrolling body of a dialog full of facts.
pub fn info_page(rows: Vec<View>) -> View {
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
mod search_tests {
    use super::*;

    #[test]
    fn songs_are_found_by_title_and_artist() {
        let track = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        };
        let tracks = [
            track("Über uns", "A"),
            track("B", "Die Ärzte"),
            track("C", "D"),
        ];
        assert_eq!(matching(&tracks, "über"), [0]);
        assert_eq!(matching(&tracks, "ärzte"), [1]);
        assert_eq!(matching(&tracks, ""), [0, 1, 2]);
        assert!(matching(&tracks, "nothing").is_empty());
    }
}
