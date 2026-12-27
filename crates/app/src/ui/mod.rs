//! Views. They read the state and emit [`Message`]s; they never change anything themselves.
mod album_info;
mod analysis;
mod artist;
mod bars;
mod debug;
mod now_playing;
mod pages;
mod player;
mod playlist_tools;
mod playlists;
mod scroller;
mod search;
mod server_tools;
mod settings;
mod song_info;
mod status_icon;
mod transfers;
mod updates;
mod upkeep;

pub mod backdrop;
pub mod cover;
mod lyrics;
mod lyrics_paint;
mod lyrics_sync;
mod marquee;
pub mod moving;
pub mod widgets;

pub use pages::album_tracks;

use windows_reactor::*;

use crate::app::{Message, VeloSonic};
use crate::search::FindStep;
use crate::state::*;
use velosonic_core::l10n::{right_to_left, t, tf};
use velosonic_core::models::Track;
use velosonic_core::net::readable;

pub type Emit = Callback<Message>;

/// A click handler that sends a fixed message.
pub fn send(emit: &Emit, message: Message) -> impl Fn() + 'static {
    let emit = emit.clone();
    move || emit.call(message.clone())
}

fn nav_item(app: &VeloSonic, page: Page, label: &str) -> NavigationViewItem {
    NavigationViewItem::new()
        .tag(page.nav_tag().unwrap_or_default())
        .content(label.to_string())
        .is_selected(*app.base_page() == page)
}

/// The title bar with the search box, above everything else.
fn title_bar(app: &VeloSonic, emit: &Emit) -> View {
    let back = emit.clone();
    let mut bar = TitleBar::new()
        .title("VeloSonic")
        .is_back_button_visible(*app.page() != Page::Login && !right_to_left())
        .is_back_button_enabled(app.pages.len() > 1)
        .on_back_requested(move || back.call(Message::Back));
    // The arrow of the title bar's own button points to the left even in mirrored layouts.
    if *app.page() != Page::Login && right_to_left() {
        bar = bar.left_header(
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(Thickness::new(12.0, 8.0, 12.0, 8.0))
                .is_enabled(app.pages.len() > 1)
                .automation_name(t("windows.back"))
                .on_click(send(emit, Message::Back))
                .content(FontIcon::new().glyph("\u{E72A}").font_size(14.0))
                .tooltip(t("windows.back")),
        );
    }
    if *app.page() != Page::Login {
        let changed = emit.clone();
        let entered = emit.clone();
        let keys = RoutedCallback::new(move |key: KeyEventInfo| {
            if key.key == VirtualKey::ENTER {
                entered.call(Message::Find(FindStep::Entered));
            }
            false
        });
        bar = bar.content(
            // As small as the box: the window is moved by what lies around it.
            Border::new()
                .width(380.0)
                .vertical_alignment(VerticalAlignment::Center)
                .on_preview_key_down(keys)
                .content(
                    AutoSuggestBox::new()
                        .placeholder_text(t("tab.search"))
                        .query_icon(Symbol::Find)
                        .text(app.search.clone())
                        .on_text_changed(move |v: std::rc::Rc<str>| {
                            changed.call(Message::Search(v.to_string()))
                        }),
                ),
        );
    }
    bar.into()
}

pub fn root(app: &VeloSonic, emit: Emit) -> View {
    let body = if *app.page() == Page::Login {
        settings::login(app, &emit)
    } else {
        let main = Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .children((
                navigation(app, &emit),
                Border::new().grid_row(1).content(player::bar(app, &emit)),
            ));
        // Now playing lies on top, so the page below keeps its scroll position.
        let overlay: View = if *app.page() == Page::NowPlaying {
            now_playing::view(app, &emit)
        } else {
            StackPanel::new().into()
        };
        let cover_all = *app.page() == Page::NowPlaying;
        let layers: Vec<View> = if cover_all {
            vec![main.into(), overlay]
        } else {
            vec![main.into()]
        };
        Grid::new()
            .keyed_children(widgets::keyed_list(layers))
            .content_dialog(dialog(app, &emit))
    };
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            title_bar(app, &emit),
            Border::new().grid_row(1).content(body),
        ))
        .into()
}

fn navigation(app: &VeloSonic, emit: &Emit) -> View {
    let library = NavigationViewItem::new()
        .content(t("tab.library").to_string())
        .icon(Symbol::Audio)
        .selects_on_invoked(false)
        .is_expanded(true)
        .menu_items((
            nav_item(app, Page::Artists, t("library.artists")),
            nav_item(app, Page::Albums, t("library.albums")),
            nav_item(app, Page::Songs, t("library.songs")),
            nav_item(app, Page::Genres, t("library.genres")),
            nav_item(app, Page::Radio, t("library.radio")),
            nav_item(app, Page::Favorites, t("library.favorites")),
            nav_item(app, Page::Downloads, t("library.downloads")),
        ));
    let selected = emit.clone();
    NavigationView::new()
        .is_settings_visible(false)
        .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
        .open_pane_length(320.0)
        .menu_items((
            nav_item(app, Page::Home, t("tab.home")).icon(Symbol::Home),
            library,
            nav_item(app, Page::Playlists, t("tab.playlists")).icon(Symbol::List),
            nav_item(app, Page::Search, t("tab.search")).icon(Symbol::Find),
        ))
        .footer_menu_items(
            (nav_item(app, Page::Settings, t("tab.settings")).icon(Symbol::Setting),),
        )
        .on_selected_tag_changed(move |tag: Option<std::rc::Rc<str>>| {
            selected.call(Message::NavSelected(tag.map(|t| t.to_string())))
        })
        .content(content(app, emit))
        .into()
}

fn content(app: &VeloSonic, emit: &Emit) -> View {
    app.forget_scrolls();
    let page = match app.base_page() {
        Page::Login | Page::NowPlaying => StackPanel::new().into(),
        Page::Home => pages::home(app, emit),
        Page::Section(kind) => pages::section(app, emit, kind),
        Page::Artists => pages::artists(app, emit),
        Page::Albums => pages::albums(app, emit),
        Page::Songs => pages::songs(app, emit),
        Page::Genres => pages::genres(app, emit),
        Page::Genre(name) => pages::genre(app, emit, name),
        Page::Radio => pages::radio(app, emit),
        Page::Favorites => pages::favorites(app, emit),
        Page::Downloads => pages::downloads(app, emit),
        Page::DownloadQueue => transfers::queue(app, emit),
        Page::Liked => pages::liked(app, emit),
        Page::Playlists => playlists::page(app, emit),
        Page::Playlist(server, id) => pages::playlist(app, emit, *server, id),
        Page::SmartPlaylist => playlist_tools::smart(app, emit),
        Page::ImportPlaylist => playlist_tools::import(app, emit),
        Page::Album(server, id) => pages::album(app, emit, *server, id),
        Page::Artist(server, id) => artist::page(app, emit, *server, id),
        Page::Search => search::page(app, emit),
        Page::Queue => player::queue(app, emit),
        Page::QueueHistory => player::history(app, emit),
        Page::Settings => settings::page(app, emit),
        Page::SettingsServers => settings::servers_page(app, emit),
        Page::Server(id) => server_tools::server(app, emit, *id),
        Page::Shares => server_tools::shares(app, emit),
        Page::SettingsAppearance => settings::appearance_page(app, emit),
        Page::RomajiInfo => settings::romaji_page(),
        Page::SettingsPlayback => settings::playback_page(app, emit),
        Page::SettingsLyrics => settings::lyrics_page(app, emit),
        Page::SettingsBackup => upkeep::backup(app, emit),
        Page::SettingsAnalysis => analysis::page(app, emit),
        Page::SettingsDebug => debug::settings(app, emit),
        Page::Log(name) => debug::session(app, emit, name),
        Page::Tables => debug::tables(app, emit),
        Page::Table(name) => debug::table(app, emit, name),
        Page::TableRow(table, id) => debug::row(app, emit, table, *id),
        Page::KeptLyricsList => upkeep::kept_list(app, emit),
        Page::KeptLyrics(file) => upkeep::kept(app, emit, file),
        Page::SettingsStorage => settings::storage_page(app, emit),
        Page::SettingsApi => playlist_tools::api_settings(app, emit),
    };
    // The start page shows the sync below its heading, as the C# version does.
    let mut status: Vec<View> = Vec::new();
    if *app.base_page() != Page::Settings {
        status.extend(updates::notice(app, emit));
    }
    let running: View = if app.sync_visible() && *app.page() != Page::Home {
        let (done, total) = app.sync_progress;
        Border::new()
            .margin(Thickness::new(0.0, 16.0, 0.0, 0.0))
            .content(widgets::sync_card(done, total))
            .into()
    } else if app.transfers.left() > 0
        && !matches!(app.base_page(), Page::Home | Page::DownloadQueue)
    {
        InfoBar::new()
            .is_open(true)
            .is_closable(false)
            .message({
                let (done, total) = app.transfers.batch();
                format!("{} · {done} / {total}", t("home.downloading"))
            })
            .into()
    } else {
        StackPanel::new().into()
    };
    status.push(running);
    let notice = InfoBar::new()
        .is_open(app.notice.is_some())
        .severity(InfoBarSeverity::Error)
        .message(app.notice.as_deref().map(readable).unwrap_or_default())
        .on_closed(send(emit, Message::Dismiss));

    Grid::new()
        .rows([GridLength::Auto, GridLength::Auto, GridLength::STAR])
        .children((
            Border::new()
                .padding(Thickness::new(24.0, 0.0, 24.0, 0.0))
                .content(widgets::column(0.0, status)),
            Border::new().grid_row(1).content(notice),
            Border::new()
                .grid_row(2)
                .padding(Thickness::new(24.0, 20.0, 0.0, 0.0))
                // Each page gets its own elements; shared ones would keep the scroll position
                // of the page before.
                .content(Grid::new().keyed_children([KeyedView::new(app.visit(), page)])),
        ))
        .into()
}

fn dialog(app: &VeloSonic, emit: &Emit) -> ContentDialog {
    let closed = emit.clone();
    let base = ContentDialog::new()
        .is_open(app.dialog.is_some())
        .close_button_text(t("common.action.cancel"))
        .default_button(ContentDialogButton::Primary)
        .on_closed(move |result| closed.call(Message::DialogClosed(result)));
    match &app.dialog {
        None => base,
        Some(Dialog::NewPlaylist { name, server }) => {
            let changed = emit.clone();
            let chosen = emit.clone();
            let picker: View = if app.servers.len() > 1 {
                ComboBox::new()
                    .items_source(app.servers.iter().map(|s| s.display_name().to_string()))
                    .selected_index(app.servers.iter().position(|s| s.id == *server))
                    .on_selection_changed(move |i: Option<usize>| {
                        if let Some(i) = i {
                            chosen.call(Message::DialogServer(i))
                        }
                    })
                    .into()
            } else {
                StackPanel::new().into()
            };
            base.title(t("tab.playlists"))
                .primary_button_text(t("common.action.create"))
                .content(
                    StackPanel::new().spacing(12.0).children((
                        TextBox::new()
                            .placeholder_text(t("common.label.name"))
                            .text(name.clone())
                            .on_text_changed(move |v: std::rc::Rc<str>| {
                                changed.call(Message::DialogName(v.to_string()))
                            }),
                        picker,
                    )),
                )
        }
        Some(Dialog::EditPlaylist {
            name,
            public,
            image,
            ..
        }) => {
            let changed = emit.clone();
            let toggled = emit.clone();
            let chosen = image
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            base.title(t("playlists.edit_playlist"))
                .primary_button_text(t("common.action.save"))
                .content(
                    StackPanel::new().spacing(12.0).children((
                        TextBox::new()
                            .placeholder_text(t("common.label.name"))
                            .text(name.clone())
                            .on_text_changed(move |v: std::rc::Rc<str>| {
                                changed.call(Message::DialogName(v.to_string()))
                            }),
                        ToggleSwitch::new()
                            .header(t("common.status.public"))
                            .is_on(*public)
                            .on_toggled(move |on| toggled.call(Message::DialogPublic(on))),
                        Button::new()
                            .on_click(send(emit, Message::PickCover))
                            .content(TextBlock::new().text(t("playlists.artwork"))),
                        widgets::line(chosen).opacity(0.6),
                    )),
                )
        }
        Some(Dialog::SaveEqPreset(name)) => {
            let changed = emit.clone();
            base.title(t("settings.eq.save_preset_title"))
                .primary_button_text(t("common.action.save"))
                .content(
                    TextBox::new()
                        .placeholder_text(t("settings.eq.preset_name_placeholder"))
                        .text(name.clone())
                        .on_text_changed(move |v: std::rc::Rc<str>| {
                            changed.call(Message::DialogName(v.to_string()))
                        }),
                )
        }
        Some(Dialog::ClearStorage(_, title, question)) => base
            .title(title.as_str())
            .primary_button_text(t("common.action.clear"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(question.clone())),
        Some(Dialog::CancelDownloads) => base
            .title(t("downloads.cancel_queue"))
            .primary_button_text(t("downloads.cancel_queue"))
            // "Cancel" next to it could mean either.
            .close_button_text(t("windows.back"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t("downloads.cancel_queue_confirm"))),
        Some(Dialog::AddToPlaylist { server, chosen, .. }) => {
            let base = base.title(t("album.add_to_playlist"));
            let playlists = app.open_playlists(*server);
            if playlists.is_empty() {
                base.content(widgets::wrapped(t("track.create_playlist_first")))
            } else {
                let picked = emit.clone();
                base.primary_button_text(t("common.action.save")).content(
                    ComboBox::new()
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .items_source(playlists.iter().map(|p| p.name.clone()))
                        .selected_index(Some(*chosen))
                        .on_selection_changed(move |i: Option<usize>| {
                            if let Some(i) = i {
                                picked.call(Message::DialogServer(i))
                            }
                        }),
                )
            }
        }
        Some(Dialog::DeletePlaylist(_, _, name) | Dialog::DeleteServer(_, name)) => base
            .title(t("common.action.delete"))
            .primary_button_text(t("common.action.delete"))
            .content(widgets::wrapped(name.clone())),
        Some(Dialog::Share(form)) => server_tools::share_dialog(app, base, form, emit),
        Some(Dialog::Shared(share)) => server_tools::shared_dialog(base, share),
        Some(Dialog::DeleteShare(..)) => base
            .title(t("settings.shares.delete"))
            .primary_button_text(t("common.action.delete"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t("settings.shares.delete_confirm"))),
        Some(Dialog::ImportBackup(_)) => base
            .title(t("settings.backup.import_confirm_title"))
            .primary_button_text(t("settings.backup.import_confirm_action"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t(
                "settings.backup.import_confirm_message",
            ))),
        Some(Dialog::DeleteKeptLyrics(_)) => base
            .title(t("settings.lyrics.cache_detail.delete_confirm_title"))
            .primary_button_text(t("common.action.delete"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t(
                "settings.lyrics.cache_detail.delete_confirm_message",
            ))),
        Some(Dialog::RecheckLyrics) => base
            .title(t("lyrics_sync.action.full_resync"))
            .primary_button_text(t("lyrics_sync.action.sync"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t(
                "lyrics_sync.full_resync_confirm_message",
            ))),
        Some(Dialog::ClearAnalysis { only_skips: false }) => base
            .title(t("analysis.action.delete_data"))
            .primary_button_text(t("common.action.delete"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t("analysis.delete_confirm_message"))),
        Some(Dialog::ClearAnalysis { only_skips: true }) => base
            .title(t("analysis.action.clear_skipped"))
            .primary_button_text(t("common.action.clear"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(tf(
                "analysis.clear_skipped_confirm_message %lld",
                &[&app.analysis.skipped.len().to_string()],
            ))),
        Some(Dialog::Song(track)) => base
            .title(t("song_info.title"))
            .close_button_text(t("common.action.done"))
            .content(song_info::content(app, track)),
        Some(Dialog::Album(album)) => base
            .title(t("album_info.title"))
            .close_button_text(t("common.action.done"))
            .content(album_info::content(app, album)),
        Some(Dialog::RemoveDownloads(name, _)) => base
            .title(t("artist.remove_downloads"))
            .primary_button_text(t("common.action.delete"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(tf(
                "playlist_detail.remove_downloads_confirm %@",
                &[name],
            ))),
        Some(Dialog::ClearLogs) => base
            .title(t("settings.debug.clear_logs"))
            .primary_button_text(t("common.action.clear"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t("settings.debug.clear_logs_confirm"))),
        Some(Dialog::EditRow) => base
            .title(t("settings.db_viewer.enable_editing_title"))
            .primary_button_text(t("settings.db_viewer.enable_editing_confirm"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t(
                "settings.db_viewer.enable_editing_message",
            ))),
        Some(Dialog::SaveRow) => base
            .title(t("settings.db_viewer.save_confirm_title"))
            .primary_button_text(t("settings.db_viewer.save_confirm_action"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t(
                "settings.db_viewer.save_confirm_message",
            ))),
        Some(Dialog::ResetArtworkApi) => base
            .title(t("settings.appearance.reset_to_default"))
            .primary_button_text(t("common.action.reset"))
            .default_button(ContentDialogButton::Close)
            .content(widgets::wrapped(t("settings.appearance.reset_confirm"))),
        Some(Dialog::Info(title, text)) => base
            .title(title.as_str())
            .close_button_text(t("common.action.done"))
            .content(widgets::wrapped(text.clone())),
    }
}

/// Tracks of one album in disc and track order.
pub fn sort_album(tracks: &mut [Track]) {
    tracks.sort_by_key(|t| (t.disc_number.unwrap_or(1), t.track.unwrap_or(0)));
}
