//! Settings pages for the log and the database viewer.
use velosonic_core::l10n::t;
use velosonic_core::log;
use windows_reactor::*;

use super::settings::{card, section, settings_page, size_text, switch};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::dates;
use crate::debug::{DebugStep, LogOption};
use crate::state::*;

/// Lines on the settings page; all of them have a page of their own.
const PREVIEW: usize = 80;
/// More of a value would only slow down the list.
const SUMMARY: usize = 200;

fn mono(text: impl Into<String>) -> TextBlock {
    TextBlock::new()
        .text(text.into())
        .font_family("Consolas")
        .font_size(12.0)
}

fn button(emit: &Emit, name: &str, message: Message) -> View {
    Button::new()
        .on_click(send(emit, message))
        .content(name.to_string())
        .into()
}

fn copy_shown(emit: &Emit) -> View {
    icon_button(
        "\u{E8C8}",
        t("settings.debug.copy_log"),
        send(emit, Message::Debug(DebugStep::CopyShown)),
    )
}

fn refresh(emit: &Emit) -> View {
    icon_button(
        "\u{E72C}",
        t("settings.debug.refresh"),
        send(emit, Message::Debug(DebugStep::Refresh)),
    )
}

fn filter(app: &VeloSonic, emit: &Emit) -> View {
    let emit = emit.clone();
    TextBox::new()
        .placeholder_text(t("settings.debug.filter_placeholder"))
        .text(app.debug.filter.clone())
        .on_text_changed(move |v: std::rc::Rc<str>| {
            emit.call(Message::Debug(DebugStep::Filter(v.to_string())));
        })
        .into()
}

pub fn settings(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let debug = &app.debug;
    let folder = log::folder().to_string_lossy().into_owned();
    let mut rows = vec![card(
        t("settings.debug.enable_logs"),
        &t("settings.debug.enable_logs_footer").replace("Documents/logs", &folder),
        switch(settings.log, emit, |on| {
            Message::Debug(DebugStep::Set(LogOption::Enabled, on))
        }),
    )];
    if settings.log {
        rows.extend([
            section(t("settings.debug.privacy")),
            card(
                t("settings.debug.redact_host"),
                "",
                switch(settings.log_hide_host, emit, |on| {
                    Message::Debug(DebugStep::Set(LogOption::HideHost, on))
                }),
            ),
            card(
                t("settings.debug.redact_user_details"),
                t("settings.debug.privacy_footer"),
                switch(settings.log_hide_user, emit, |on| {
                    Message::Debug(DebugStep::Set(LogOption::HideUser, on))
                }),
            ),
            Border::new().height(12.0).into(),
            card(
                t("settings.debug.memory_diagnostics"),
                t("settings.debug.memory_diagnostics_footer"),
                switch(settings.log_memory, emit, |on| {
                    Message::Debug(DebugStep::Set(LogOption::Memory, on))
                }),
            ),
            card(
                t("settings.debug.radiant_lyrics_logging"),
                t("settings.debug.radiant_lyrics_logging_footer"),
                switch(settings.log_radiant, emit, |on| {
                    Message::Debug(DebugStep::Set(LogOption::Radiant, on))
                }),
            ),
            card(
                t("settings.debug.radiant_lyrics_timing_logging"),
                t("settings.debug.radiant_lyrics_timing_logging_footer"),
                switch(settings.log_radiant_timing, emit, |on| {
                    Message::Debug(DebugStep::Set(LogOption::RadiantTiming, on))
                }),
            ),
            section(t("settings.debug.current_session")),
        ]);
        // The newest on top, where it is seen without scrolling.
        let preview: Vec<&str> = debug
            .shown
            .iter()
            .rev()
            .take(PREVIEW)
            .map(String::as_str)
            .collect();
        let text: View = if preview.is_empty() {
            dim(t("settings.debug.no_entries")).into()
        } else {
            ScrollViewer::new()
                .max_height(380.0)
                .content(
                    mono(preview.join("\n"))
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .margin(Thickness::new(0.0, 0.0, 16.0, 0.0)),
                )
                .into()
        };
        let tools = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .grid_column(1)
            .children((refresh(emit), copy_shown(emit)));
        let bar = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((filter(app, emit), tools));
        let mut content = vec![bar.into(), text];
        if !debug.session.is_empty() {
            content.push(button(
                emit,
                t("settings.debug.view_full_log"),
                Message::Navigate(Page::Log(debug.session.clone())),
            ));
        }
        rows.push(
            card_row(
                Border::new()
                    .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
                    .content(column(10.0, content)),
            )
            .into(),
        );
    }
    // Files of earlier sessions stay when the log is turned off.
    if !debug.sessions.is_empty() {
        rows.push(section(t("settings.debug.all_logs")));
        for session in debug.sessions.iter() {
            let copy = icon_button(
                "\u{E8C8}",
                t("settings.debug.copy_log"),
                send(
                    emit,
                    Message::Debug(DebugStep::CopySession(session.name.clone())),
                ),
            );
            let note = if session.current {
                format!(" • {}", t("settings.debug.current_session"))
            } else {
                String::new()
            };
            let content = Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    column(
                        2.0,
                        vec![
                            line(&session.name).into(),
                            dim(format!(
                                "{} • {}{note}",
                                dates::moment_text(session.changed),
                                size_text(session.size)
                            ))
                            .into(),
                        ],
                    ),
                    Border::new().grid_column(1).content(copy),
                ));
            rows.push(clickable_row(
                content,
                send(emit, Message::Navigate(Page::Log(session.name.clone()))),
            ));
        }
        rows.push(section(t("settings.debug.share")));
        rows.push(card(
            t("settings.debug.log_file"),
            &folder,
            button(
                emit,
                t("windows.open_folder"),
                Message::Debug(DebugStep::OpenFolder),
            ),
        ));
        rows.push(card(
            t("settings.debug.clear_logs"),
            "",
            button(
                emit,
                t("common.action.clear"),
                Message::ShowDialog(Dialog::ClearLogs),
            ),
        ));
    }
    settings_page(t("settings.debug"), rows)
}

/// One session with all its lines, the newest on top.
pub fn session(app: &VeloSonic, emit: &Emit, name: &str) -> View {
    let lines = app.debug.shown.clone();
    let len = lines.len();
    let body = if len == 0 {
        empty(t("settings.debug.no_entries"))
    } else {
        virtual_list(app, 0, len, move |i| {
            mono(lines.get(len - 1 - i).cloned().unwrap_or_default())
                .is_text_selection_enabled(true)
                .text_wrapping(TextWrapping::Wrap)
                .margin(Thickness::new(4.0, 1.0, 4.0, 1.0))
                .into()
        })
    };
    let head = column(
        8.0,
        vec![
            header(name, vec![refresh(emit), copy_shown(emit)]),
            filter(app, emit),
        ],
    );
    page(head, body)
}

pub fn tables(app: &VeloSonic, emit: &Emit) -> View {
    let Some(tables) = &app.debug.tables else {
        return page(
            header(t("settings.db_viewer"), Vec::new()),
            ProgressRing::new().is_active(true),
        );
    };
    let mut rows = vec![section(t("settings.db_viewer.tables"))];
    rows.extend(tables.iter().map(|(name, count)| {
        let content = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                mono(name.clone()).font_size(14.0),
                dim(count.to_string()).grid_column(1),
            ));
        clickable_row(
            content,
            send(emit, Message::Navigate(Page::Table(name.clone()))),
        )
    }));
    settings_page(t("settings.db_viewer"), rows)
}

pub fn table(app: &VeloSonic, emit: &Emit, name: &str) -> View {
    let rows = app.debug.rows.clone();
    let (len, more) = (rows.len(), app.debug.more_rows);
    let head = header(name, Vec::new());
    let (emit, name) = (emit.clone(), name.to_string());
    page(
        head,
        virtual_list(app, 0, len + usize::from(more), move |i| {
            let Some(row) = rows.get(i) else {
                return button(
                    &emit,
                    t("settings.db_viewer.load_more"),
                    Message::Debug(DebugStep::MoreRows),
                );
            };
            let values = row.cells.iter().map(|(column, value)| {
                let value = value.as_deref().unwrap_or("NULL");
                let short: String = value.chars().take(SUMMARY).collect();
                format!("{column}: {short}")
            });
            let content = column(
                2.0,
                vec![
                    dim(format!("rowid {}", row.id)).into(),
                    mono(values.collect::<Vec<_>>().join("  "))
                        .text_wrapping(TextWrapping::Wrap)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .max_lines(2)
                        .into(),
                ],
            );
            clickable_row(
                content,
                send(
                    &emit,
                    Message::Navigate(Page::TableRow(name.clone(), row.id)),
                ),
            )
        }),
    )
}

pub fn row(app: &VeloSonic, table: &str, id: i64) -> View {
    let found = app.debug.rows.iter().find(|r| r.id == id);
    let Some(row) = found.filter(|_| app.debug.table == table) else {
        return page(
            header(table, Vec::new()),
            empty(t("common.status.not_found")),
        );
    };
    let cells = row.cells.iter().map(|(name, value)| {
        let value = value.as_deref();
        let shown = value.unwrap_or(t("settings.db_viewer.null_value"));
        card_row(
            Border::new()
                .padding(Thickness::new(16.0, 10.0, 16.0, 10.0))
                .content(column(
                    4.0,
                    vec![
                        dim(name.clone()).into(),
                        mono(shown)
                            .opacity(if value.is_some() { 1.0 } else { 0.5 })
                            .is_text_selection_enabled(true)
                            .text_wrapping(TextWrapping::Wrap)
                            .into(),
                    ],
                )),
        )
        .into()
    });
    settings_page(&format!("{table} • rowid {id}"), cells.collect())
}
