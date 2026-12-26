//! The download queue, and its card on the start page.
use std::sync::Arc;

use velosonic_core::l10n::t;
use velosonic_core::models::Track;
use velosonic_core::net::readable;
use velosonic_core::romaji;
use windows_reactor::*;

use super::cover::cover;
use super::settings::size_text;
use super::status_icon::{Status, status_icon};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::state::*;
use crate::transfers::{TransferStep, eta_text, key};

/// Percent of the running song, its size and the bar.
fn active_progress(app: &VeloSonic) -> (String, ProgressBar) {
    let Some(active) = &app.transfers.active else {
        return (String::new(), ProgressBar::new());
    };
    let size = |bytes: u64| match bytes {
        // Small steps are visible in the first seconds.
        0..10_485_760 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => size_text(bytes),
    };
    let part = app.transfers.part();
    let text = match active.total {
        Some(total) => format!(
            "{} / {} • {:.0} %",
            size(active.done),
            size(total),
            part * 100.0
        ),
        None => size(active.done),
    };
    let bar = ProgressBar::new()
        .maximum(1.0)
        .value(part)
        .is_indeterminate(active.total.is_none());
    (text, bar)
}

/// How far the running batch is, with the time left.
fn batch_progress(app: &VeloSonic) -> (String, ProgressBar) {
    let (done, total) = app.transfers.batch();
    let mut text = format!("{done} / {total}");
    if let Some(seconds) = app.transfers.eta() {
        text = format!("{text} • ≈ {}", eta_text(seconds));
    }
    let bar = ProgressBar::new()
        .maximum(total.max(1) as f64)
        .value(done as f64 + app.transfers.part());
    (text, bar)
}

pub fn home_card(app: &VeloSonic, emit: &Emit) -> View {
    let (text, bar) = batch_progress(app);
    let name = app.transfers.active.as_ref().map(|a| &a.track);
    let head = Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(12.0)
        .children((
            line(t("home.downloading").to_uppercase())
                .font_size(11.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(ThemeBrush::AccentText),
            dim(text).grid_column(1),
        ));
    let body = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(12.0)
        .children((
            cover(
                name.and_then(|t| app.cover(t.server, t.cover_art.as_deref())),
                44.0,
            ),
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(4.0)
                .children((
                    head,
                    line(name.map(romaji::title).unwrap_or_default())
                        .font_weight(FontWeight::SEMI_BOLD),
                    bar,
                )),
            glyph("\u{E76C}", 14.0)
                .opacity(0.5)
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center),
        ));
    card_button(body, send(emit, Message::Navigate(Page::DownloadQueue)))
}

/// Cover, title and artist, then whatever the state calls for.
fn song(cx: &RowContext, track: &Track, detail: Option<&str>, end: View) -> View {
    let artist = romaji::track_artist(track);
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(14.0)
        .children((
            cover(cx.cover(track), 44.0),
            StackPanel::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(2.0)
                .children((
                    line(romaji::title(track)),
                    dim(detail.map_or(artist, str::to_string)),
                )),
            Border::new()
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center)
                .content(end),
        ))
        .into()
}

fn padded(body: View) -> View {
    card_row(
        Border::new()
            .padding(Thickness::new(12.0, 8.0, 12.0, 8.0))
            .content(body),
    )
    .into()
}

/// The song being fetched. It changes several times a second, so it stands above the list.
fn active_card(app: &VeloSonic, emit: &Emit) -> View {
    let Some(active) = &app.transfers.active else {
        return StackPanel::new().into();
    };
    let (text, bar) = active_progress(app);
    let (whole, _) = batch_progress(app);
    let cx = row_context(app, emit);
    let body = StackPanel::new()
        .spacing(8.0)
        .children((song(&cx, &active.track, None, dim(text).into()), bar));
    StackPanel::new()
        .margin(Thickness::new(0.0, 0.0, 24.0, 12.0))
        .spacing(6.0)
        .children((
            row(
                10.0,
                vec![
                    heading(t("downloads.in_progress")).into(),
                    dim(whole)
                        .vertical_alignment(VerticalAlignment::Center)
                        .into(),
                ],
            ),
            padded(body.into()),
        ))
        .into()
}

enum Line {
    Heading(&'static str, usize),
    Failed(Track, String),
    Waiting(Track),
    Completed(Track),
}

pub fn queue(app: &VeloSonic, emit: &Emit) -> View {
    let transfers = &app.transfers;
    let lines = app.memo.get(app.revision, "transfers", || {
        let mut lines = Vec::new();
        if !transfers.failed.is_empty() {
            lines.push(Line::Heading(t("downloads.failed"), transfers.failed.len()));
            let failed = transfers.failed.iter().cloned();
            lines.extend(failed.map(|(track, why)| Line::Failed(track, why)));
        }
        if !transfers.waiting.is_empty() {
            lines.push(Line::Heading(t("home.up_next"), transfers.waiting.len()));
            lines.extend(transfers.waiting.iter().cloned().map(Line::Waiting));
        }
        if !transfers.completed.is_empty() {
            lines.push(Line::Heading(
                t("downloads.completed"),
                transfers.completed.len(),
            ));
            // The latest first.
            let completed = transfers.completed.iter().rev().cloned();
            lines.extend(completed.map(Line::Completed));
        }
        Arc::new(lines)
    });
    let mut actions = Vec::new();
    if !transfers.failed.is_empty() {
        actions.push(Action::labeled(
            "\u{E72C}",
            t("downloads.retry_all"),
            Message::Transfer(TransferStep::RetryAll),
        ));
    }
    if transfers.left() > 0 {
        actions.push(Action::labeled(
            "\u{E711}",
            t("downloads.cancel_queue"),
            Message::ShowDialog(Dialog::CancelDownloads),
        ));
    }
    if !transfers.failed.is_empty() || !transfers.completed.is_empty() {
        actions.push(Action::labeled(
            "\u{E74D}",
            t("common.action.clear"),
            Message::Transfer(TransferStep::Clear),
        ));
    }
    let actions = actions.iter().map(|a| a.view(emit)).collect();
    let head = header(t("downloads.queue_title"), actions);
    if lines.is_empty() && transfers.active.is_none() {
        return page(head, empty(t("downloads.empty_description")));
    }
    let cx = row_context(app, emit);
    let emit_row = emit.clone();
    let rows = Arc::clone(&lines);
    let list = virtual_list(app, 0, lines.len(), move |i| match &rows[i] {
        Line::Heading(name, count) => row(
            10.0,
            vec![
                heading(name).into(),
                dim(count.to_string())
                    .vertical_alignment(VerticalAlignment::Center)
                    .into(),
            ],
        ),
        Line::Failed(track, why) => {
            let retry = Action::icon(
                "\u{E72C}",
                t("downloads.retry"),
                Message::Transfer(TransferStep::Retry(key(track))),
            );
            padded(song(
                &cx,
                track,
                Some(&readable(why)),
                retry.view(&emit_row),
            ))
        }
        Line::Waiting(track) => {
            let clock = glyph("\u{E823}", 14.0).opacity(0.5);
            padded(song(&cx, track, None, clock.into()))
        }
        Line::Completed(track) => {
            let done = status_icon(Status::Downloaded, t("downloads.completed"));
            padded(song(&cx, track, None, done))
        }
    });
    let body = Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            active_card(app, emit),
            Border::new().grid_row(1).content(list),
        ));
    page(head, body)
}
