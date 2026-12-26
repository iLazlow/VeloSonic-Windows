//! Settings pages for the backup and the kept lyrics.
use std::sync::Arc;

use velosonic_core::l10n::{t, tf};
use velosonic_core::models::format_duration;
use velosonic_core::providers::KeptLyrics;
use windows_reactor::*;

use super::settings::{card, link, section, settings_page, size_text};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::dates;
use crate::state::*;
use crate::upkeep::UpkeepStep;

/// A button that is locked while one of these jobs runs.
pub fn job(emit: &Emit, name: &str, enabled: bool, step: UpkeepStep) -> View {
    Button::new()
        .is_enabled(enabled)
        .on_click(send(emit, Message::Upkeep(step)))
        .content(name.to_string())
        .into()
}

pub fn backup(app: &VeloSonic, emit: &Emit) -> View {
    let size: u64 = ["library.db", "library.db-wal"]
        .iter()
        .filter_map(|name| std::fs::metadata(velosonic_core::paths::data_dir().join(name)).ok())
        .map(|m| m.len())
        .sum();
    settings_page(
        t("settings.backup"),
        vec![
            card(t("settings.backup.db_size"), "", line(size_text(size))),
            card(
                t("settings.backup.export"),
                t("settings.backup.export_footer"),
                job(
                    emit,
                    t("settings.backup.export"),
                    !app.upkeep,
                    UpkeepStep::Export,
                ),
            ),
            card(
                t("settings.backup.import"),
                t("settings.backup.import_footer"),
                job(
                    emit,
                    t("settings.backup.import"),
                    app.can_import(),
                    UpkeepStep::PickBackup,
                ),
            ),
            Border::new().height(12.0).into(),
            link(emit, "\u{E80A}", t("settings.db_viewer"), Page::Tables),
        ],
    )
}

fn facts(lyrics: &KeptLyrics) -> String {
    let mut facts = vec![lyrics.artist.as_str()];
    if lyrics.lyrics.lines.iter().any(|l| !l.words.is_empty()) {
        facts.push(t("player.lyrics.badge.word_by_word"));
    } else {
        facts.push(t("player.lyrics.badge.line_by_line"));
    }
    if lyrics.romanized {
        facts.push(t("settings.lyrics.radiant_lyrics_romanization"));
    }
    if lyrics.lyrics.synthesized {
        facts.push(t("settings.lyrics.ai_synthesize"));
    }
    facts.retain(|f| !f.is_empty());
    facts.join(" • ")
}

/// Songs that are no longer in the library may have no name.
fn name(lyrics: &KeptLyrics) -> &str {
    if lyrics.title.is_empty() {
        t("common.status.not_found")
    } else {
        &lyrics.title
    }
}

pub fn kept_list(app: &VeloSonic, emit: &Emit) -> View {
    let heading = t("settings.lyrics.cache_list.title");
    let Some(all) = app.kept_lyrics.clone() else {
        return page(
            header(heading, Vec::new()),
            ProgressRing::new().is_active(true),
        );
    };
    let clear = Action::labeled(
        "\u{E74D}",
        t("common.action.clear"),
        Message::ShowDialog(Dialog::ClearStorage(
            Storage::Lyrics,
            t("settings.lyrics.radiant_lyrics_clear_cache").into(),
            t("settings.lyrics.radiant_lyrics_clear_cache_confirm").into(),
        )),
    );
    if all.is_empty() {
        return page(
            header(heading, Vec::new()),
            empty(t("settings.lyrics.cache_list.empty")),
        );
    }
    let head = header(heading, vec![clear.view(emit)]);
    let emit = emit.clone();
    let len = all.len();
    page(
        head,
        virtual_list(app, 0, len + 1, move |i| {
            let Some(entry) = all.get(i) else {
                let count = tf("settings.lyrics.cache_list.count %lld", &[&len.to_string()]);
                return dim(count)
                    .margin(Thickness::new(16.0, 8.0, 0.0, 0.0))
                    .into();
            };
            let content = Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(12.0)
                .children((
                    StackPanel::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((
                            line(name(entry)).font_weight(FontWeight::SEMI_BOLD),
                            dim(facts(entry)),
                        )),
                    dim(dates::moment_text(entry.saved_at))
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center),
                    Border::new()
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .content(icon_button(
                            "\u{E74D}",
                            t("common.action.delete"),
                            send(
                                &emit,
                                Message::ShowDialog(Dialog::DeleteKeptLyrics(entry.file.clone())),
                            ),
                        )),
                ));
            clickable_row(
                content,
                send(
                    &emit,
                    Message::Navigate(Page::KeptLyrics(entry.file.clone())),
                ),
            )
        }),
    )
}

pub fn kept(app: &VeloSonic, emit: &Emit, file: &str) -> View {
    let all = app
        .kept_lyrics
        .clone()
        .unwrap_or_else(|| Arc::new(Vec::new()));
    let Some(entry) = all.iter().find(|l| l.file == file) else {
        return page(
            header(t("settings.lyrics.cache_list.title"), Vec::new()),
            empty(t("common.status.not_found")),
        );
    };
    let raw = icon_button(
        "\u{E8C8}",
        t("settings.lyrics.cache_detail.raw_content"),
        send(emit, Message::CopyKeptLyrics(file.to_string())),
    );
    let delete = Button::new()
        .on_click(send(
            emit,
            Message::ShowDialog(Dialog::DeleteKeptLyrics(file.to_string())),
        ))
        .content(t("common.action.delete").to_string());
    let lines = entry.lyrics.lines.iter().map(|l| {
        let time = l
            .start_ms
            .map(|ms| format_duration((ms / 1000) as u32))
            .unwrap_or_default();
        Grid::new()
            .columns([GridLength::Pixel(56.0), GridLength::STAR])
            .margin(Thickness::new(16.0, 2.0, 16.0, 2.0))
            .children((
                dim(time).vertical_alignment(VerticalAlignment::Center),
                TextBlock::new()
                    .grid_column(1)
                    .text(&l.text)
                    .text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    });
    let mut rows = vec![
        card(
            &facts(entry),
            &format!(
                "{}: {} • {}: {}",
                t("settings.lyrics.cache_detail.lines"),
                entry.lyrics.lines.len(),
                t("settings.lyrics.cache_detail.cached_at"),
                dates::moment_text(entry.saved_at)
            ),
            delete,
        ),
        card(t("settings.lyrics.cache_detail.raw_content"), "", raw),
        section(t("settings.lyrics.cache_detail.content")),
    ];
    rows.extend(lines);
    settings_page(name(entry), rows)
}
