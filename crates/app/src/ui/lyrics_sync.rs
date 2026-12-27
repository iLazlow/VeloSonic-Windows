//! The part of the lyrics settings about fetching those of the whole library.
use velosonic_core::l10n::{joined, right_to_left, t};
use windows_reactor::*;

use super::settings::{card, section, switch};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::lyrics_sync::LyricsStep;
use crate::state::Dialog;

pub fn rows(app: &VeloSonic, emit: &Emit) -> Vec<View> {
    let sync = &app.lyrics_sync;
    let offline = app.settings.offline;
    let button = |name: &str, enabled: bool, message: Message| {
        Button::new()
            .is_enabled(enabled)
            .on_click(send(emit, message))
            .content(name.to_string())
    };
    let controls: View = if sync.running.is_some() {
        button(
            t("lyrics_sync.action.stop"),
            true,
            Message::Lyrics(LyricsStep::Stop),
        )
        .into()
    } else {
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                button(
                    t("lyrics_sync.action.sync"),
                    sync.waiting > 0 && !offline,
                    Message::Lyrics(LyricsStep::Start),
                ),
                button(
                    t("lyrics_sync.action.full_resync"),
                    sync.known > 0 && !offline,
                    Message::ShowDialog(Dialog::RecheckLyrics),
                ),
            ))
            .into()
    };
    let mut state = format!("{} / {}", sync.known, app.library.tracks.len());
    if offline {
        let why = t("settings.servers.offline_mode_active").to_string();
        state = joined(&[state, why], right_to_left());
    }
    let mut rows = vec![
        section(t("settings.lyrics_sync")),
        card(
            t("settings.lyrics_sync.auto_enabled"),
            t("lyrics_sync.section.status_footer"),
            switch(app.settings.lyrics_sync, emit, |on| {
                Message::Lyrics(LyricsStep::Auto(on))
            }),
        ),
        card(t("lyrics_sync.label.checked"), &state, controls),
    ];
    if let Some(running) = &sync.running {
        let mut facts = vec![format!("{} / {}", running.done, running.total)];
        facts.extend(Some(running.title.clone()).filter(|title| !title.is_empty()));
        let heading = if running.done == 0 {
            t("lyrics_sync.status.preparing")
        } else {
            t("lyrics_sync.status.syncing")
        };
        rows.push(progress_card(heading, &facts, running.done, running.total));
    }
    rows
}
