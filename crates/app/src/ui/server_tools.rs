//! The pages for shares and for one server, and the dialogs for sharing.
use std::rc::Rc;

use velosonic_core::l10n::{t, tf};
use velosonic_core::models::*;
use windows_reactor::*;

use super::settings::{card, section, settings_page};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::dates;
use crate::server_tools::*;
use crate::state::Dialog;

/// The choice between a public and a `velosonic://` link.
pub fn link_type(app: &VeloSonic, emit: &Emit) -> ComboBox {
    let emit = emit.clone();
    ComboBox::new()
        .items_source(
            [
                "settings.sharing.type_public_link",
                "settings.sharing.type_app_link",
            ]
            .map(|key| t(key).to_string()),
        )
        .selected_index(Some(usize::from(app.settings.share_app_link)))
        .on_selection_changed(move |i: Option<usize>| {
            if let Some(i) = i {
                emit.call(Message::Share(ShareEdit::AppLink(i == 1)))
            }
        })
}

pub fn share_dialog(
    app: &VeloSonic,
    base: ContentDialog,
    form: &ShareForm,
    emit: &Emit,
) -> ContentDialog {
    let kind = link_type(app, emit)
        .header(TextBlock::new().text(t("settings.sharing.link_type")))
        .horizontal_alignment(HorizontalAlignment::Stretch);
    let base = base.title(tf("share.share_type %@", &[t(form.kind.label())]));
    let note = |text: &str| -> View { dim(text).text_wrapping(TextWrapping::Wrap).into() };
    if app.settings.share_app_link {
        let rows = vec![
            line(&form.name).into(),
            kind.into(),
            note(t("settings.sharing.app_link_footer")),
        ];
        return base
            .primary_button_text(t("settings.shares.copy_link"))
            .is_primary_button_enabled(true)
            .content(column(12.0, rows));
    }
    if app.settings.offline {
        let rows = vec![
            line(&form.name).into(),
            kind.into(),
            note(t("share.offline_public_link_unavailable")),
        ];
        return base
            .primary_button_text(t("common.action.share"))
            .is_primary_button_enabled(false)
            .content(column(12.0, rows));
    }
    let (described, chosen, picked, allowed) =
        (emit.clone(), emit.clone(), emit.clone(), emit.clone());
    let mut rows: Vec<View> = vec![
        line(&form.name).into(),
        kind.into(),
        TextBox::new()
            .placeholder_text(t("share.description_optional"))
            .text(form.description.clone())
            .on_text_changed(move |v: Rc<str>| {
                described.call(Message::Share(ShareEdit::Description(v.to_string())))
            })
            .into(),
        ComboBox::new()
            .header(TextBlock::new().text(t("share.expires")))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .items_source(EXPIRY.map(|key| t(key).to_string()))
            .selected_index(Some(form.expiry))
            .on_selection_changed(move |i: Option<usize>| {
                if let Some(i) = i {
                    chosen.call(Message::Share(ShareEdit::Expiry(i)))
                }
            })
            .into(),
        ToggleSwitch::new()
            .header(t("share.allow_downloads"))
            .is_on(form.downloads)
            .on_toggled(move |on| allowed.call(Message::Share(ShareEdit::Downloads(on))))
            .into(),
    ];
    if form.expiry == EXPIRY.len() - 1 {
        let mut picker = CalendarDatePicker::new()
            .date(dates::to_picker(&form.until))
            .on_date_changed(move |date: Option<DateTime>| {
                if let Some(date) = date.and_then(dates::from_picker) {
                    picked.call(Message::Share(ShareEdit::Until(date)))
                }
            });
        if let Some(today) = dates::to_picker(&dates::today()) {
            picker = picker.min_date(today);
        }
        rows.push(picker.into());
    }
    rows.push(note(t("settings.sharing.public_link_footer")));
    base.is_primary_button_enabled(true)
        .primary_button_text(t("common.action.share"))
        .content(column(12.0, rows))
}

fn expiry(share: &Share) -> String {
    match share.expires.as_deref().and_then(unix_millis) {
        Some(at) => tf("settings.shares.expires %@", &[&dates::day_text(at)]),
        None => t("settings.shares.no_expiry").to_string(),
    }
}

/// The finished link.
pub fn shared_dialog(base: ContentDialog, share: &Share) -> ContentDialog {
    base.title(t("settings.sharing.type_public_link"))
        .primary_button_text(t("settings.shares.copy_link"))
        .close_button_text(t("common.action.done"))
        .content(column(
            8.0,
            vec![
                TextBox::new().text(share.url.clone()).into(),
                // Servers may set a limit of their own.
                dim(expiry(share)).into(),
            ],
        ))
}

fn share_row(app: &VeloSonic, share: &Share, emit: &Emit) -> View {
    let mut facts: Vec<String> = Vec::new();
    if let [only] = share.entry.as_slice() {
        facts.push(only.artist.clone());
        facts.extend(only.album.clone());
    }
    let note = share.description.clone().unwrap_or_default();
    if note != share.title() {
        facts.push(note);
    }
    facts.push(expiry(share));
    facts.retain(|f| !f.is_empty());
    let server = app.server_badge(share.server).map(badge);
    let mut controls: Vec<View> = server.into_iter().collect();
    controls.extend([
        glyph("\u{E7B3}", 14.0)
            .vertical_alignment(VerticalAlignment::Center)
            .into(),
        line(share.visit_count.to_string())
            .vertical_alignment(VerticalAlignment::Center)
            .into(),
        icon_button(
            "\u{E8C8}",
            t("settings.shares.copy_link"),
            send(emit, Message::Copy(share.url.clone())),
        ),
        icon_button(
            "\u{E74D}",
            t("settings.shares.delete"),
            send(
                emit,
                Message::ShowDialog(Dialog::DeleteShare(share.server, share.id.clone())),
            ),
        ),
    ]);
    card(&share.title(), &facts.join(" • "), row(8.0, controls))
}

pub fn shares(app: &VeloSonic, emit: &Emit) -> View {
    let mut rows: Vec<View> = Vec::new();
    match &app.shares {
        None => rows.push(ProgressRing::new().is_active(true).into()),
        Some(all) if all.is_empty() => {
            rows.push(empty(&format!(
                "{}\n{}",
                t("settings.shares.empty_title"),
                t("settings.shares.empty_description")
            )));
        }
        Some(all) => {
            for server in &app.servers {
                let own: Vec<&Share> = all.iter().filter(|s| s.server == server.id).collect();
                if own.is_empty() {
                    continue;
                }
                rows.push(section(server.display_name()));
                rows.push(
                    StackPanel::new()
                        .spacing(4.0)
                        .keyed_children(
                            own.iter()
                                .map(|s| KeyedView::new(s.id.as_str(), share_row(app, s, emit))),
                        )
                        .into(),
                );
            }
        }
    }
    settings_page(t("settings.shares.my_shares"), rows)
}

// ---- one server ---------------------------------------------------------

fn fact(name: &str, value: impl AsRef<str>) -> View {
    card(name, "", line(value))
}

fn scan_rows(detail: &ServerDetail, emit: &Emit) -> Vec<View> {
    let mut rows = vec![
        section(t("server_detail.section.actions")),
        dim(t("server_detail.section.actions_footer"))
            .text_wrapping(TextWrapping::Wrap)
            .margin(Thickness::new(0.0, 0.0, 0.0, 6.0))
            .into(),
    ];
    let scan = detail.scan.clone().unwrap_or_default();
    if scan.scanning {
        let text = match scan.count {
            Some(n) => tf("server_detail.scan.scanning_count %lld", &[&n.to_string()]),
            None => t("server_detail.scan.scanning").to_string(),
        };
        rows.push(card(
            &text,
            "",
            ProgressRing::new().is_active(true).width(20.0).height(20.0),
        ));
        return rows;
    }
    if let Some(n) = scan.folder_count {
        rows.push(fact(t("server_detail.scan.remote_folders"), n.to_string()));
    }
    if let Some(n) = scan.count {
        rows.push(fact(t("server_detail.scan.remote_songs"), n.to_string()));
    }
    let last = scan.last_scan.as_deref().and_then(unix_millis);
    rows.push(fact(
        t("server_detail.scan.last_scan"),
        last.map_or(t("common.status.never").to_string(), dates::moment_text),
    ));
    let button = |full: bool| {
        Button::new()
            .is_enabled(!detail.starting && detail.online == Some(true))
            .on_click(send(emit, Message::Server(ServerStep::Scan(full))))
            .content(
                t(if full {
                    "server_detail.action.full_scan"
                } else {
                    "server_detail.action.quick_scan"
                })
                .to_string(),
            )
            .into()
    };
    rows.push(row(8.0, vec![button(false), button(true)]));
    rows
}

fn listener(entry: &NowPlaying) -> View {
    let mut facts = vec![
        entry.artist.clone().unwrap_or_default(),
        entry.username.clone(),
    ];
    facts.extend(entry.player_name.clone());
    facts.retain(|f| !f.is_empty());
    let length = entry.duration.unwrap_or(0);
    let time = match entry.position_ms {
        Some(ms) => format!(
            "{} / {}",
            format_duration(((ms.max(0) / 1000) as u32).min(length)),
            format_duration(length)
        ),
        None => format_duration(length),
    };
    card(&entry.title, &facts.join(" • "), line(time))
}

pub fn server(app: &VeloSonic, emit: &Emit, id: i64) -> View {
    let Some(server) = app.servers.iter().find(|s| s.id == id) else {
        return StackPanel::new().into();
    };
    let detail = &app.server_detail;
    let offline = app.settings.offline;
    let state = match detail.online {
        _ if offline => t("server_detail.offline"),
        _ if app.client(id).is_none() => "⚠",
        Some(true) => t("server_detail.online"),
        Some(false) => t("server_detail.offline"),
        None => "…",
    };
    let mut rows = vec![
        section(t("server_detail.section.info")),
        fact(t("common.label.name"), server.display_name()),
        fact(t("server_detail.domain"), &server.host),
        fact(t("login.username"), &server.username),
    ];
    if let Some(kind) = &detail.info.server_type {
        rows.push(fact(t("server_detail.server_type"), kind));
    }
    if let Some(version) = &detail.info.version {
        rows.push(fact(t("server_detail.server_version"), version));
    }
    rows.push(fact(t("server_detail.connection"), state));
    if detail.admin && !offline {
        rows.extend(scan_rows(detail, emit));
        rows.push(section(t("server_detail.section.now_playing")));
        if detail.playing.is_empty() {
            rows.push(dim(t("server_detail.now_playing.empty")).into());
        }
        rows.extend(detail.playing.iter().map(listener));
    }
    let counts = &detail.counts;
    rows.push(section(t("settings.servers.local_database")));
    rows.extend([
        fact(
            t("settings.servers.album_artists"),
            counts.artists.to_string(),
        ),
        fact(t("library.albums"), counts.albums.to_string()),
        fact(t("library.songs"), counts.tracks.to_string()),
        fact(t("library.genres"), counts.genres.to_string()),
    ]);
    // These two are known only for servers that are shown.
    if server.visible {
        let lists = app.remote.playlists.iter().filter(|p| p.server == id);
        let stations = app.remote.stations.iter().filter(|s| s.server == id);
        rows.push(fact(t("tab.playlists"), lists.count().to_string()));
        rows.push(fact(t("library.radio"), stations.count().to_string()));
    }
    rows.push(fact(
        t("settings.servers.downloaded_songs"),
        counts.downloads.to_string(),
    ));
    let edit = Button::new()
        .is_enabled(!offline)
        .on_click(send(emit, Message::Server(ServerStep::Edit(id))))
        .content(t("common.action.edit").to_string());
    let delete = Button::new()
        .on_click(send(
            emit,
            Message::ShowDialog(Dialog::DeleteServer(
                id,
                tf("servers.delete_confirm %@", &[server.display_name()]),
            )),
        ))
        .content(t("server_detail.delete_connection").to_string());
    rows.push(
        Border::new()
            .margin(Thickness::new(0.0, 16.0, 0.0, 0.0))
            .content(row(8.0, vec![edit.into(), delete.into()]))
            .into(),
    );
    settings_page(server.display_name(), rows)
}
