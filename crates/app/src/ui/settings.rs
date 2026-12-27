//! Login and settings.
use std::rc::Rc;

use velosonic_core::audio::{PLAYABLE, playable};
use velosonic_core::l10n::{t, tf};
use velosonic_core::net::readable;
use velosonic_core::settings::*;
use windows_reactor::*;

use super::upkeep::job;
use super::widgets::*;
use super::{Emit, send};
use crate::app::{
    CACHE_LIMITS, LYRICS_SOURCES, MAX_CROSSFADE, MIX_MODES, Message, PRECACHE_COUNTS,
    TranscodeStep, VeloSonic,
};
use crate::server_tools::ServerStep;
use crate::state::*;
use crate::upkeep::UpkeepStep;

fn field(emit: &Emit, field: Field, label: &str, value: &str, hint: &str) -> View {
    let emit = emit.clone();
    StackPanel::new()
        .spacing(4.0)
        .children((
            line(label),
            TextBox::new()
                .text(value)
                .placeholder_text(hint)
                .on_text_changed(move |v: Rc<str>| emit.call(Message::Field(field, v.to_string()))),
        ))
        .into()
}

pub fn login(app: &VeloSonic, emit: &Emit) -> View {
    let form = &app.login;
    let password = emit.clone();
    let back: View = if app.servers.is_empty() {
        StackPanel::new()
            .spacing(4.0)
            .children((
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(!form.busy && !app.upkeep)
                    .on_click(send(emit, Message::Upkeep(UpkeepStep::PickBackup)))
                    .content(t("login.restore_from_backup").to_string()),
                dim(t("login.restore_from_backup_footer")).text_wrapping(TextWrapping::Wrap),
            ))
            .into()
    } else {
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_click(send(emit, Message::Back))
            .content(t("common.action.cancel").to_string())
            .into()
    };
    let trace: View = if form.trace.is_empty() {
        StackPanel::new().into()
    } else {
        let name = if form.show_trace {
            t("login.hide_logs")
        } else {
            t("login.show_logs")
        };
        let mut views = vec![
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Center)
                .on_click(send(emit, Message::LoginTrace(!form.show_trace)))
                .content(name.to_string())
                .into(),
        ];
        if form.show_trace {
            let text = dim(form.trace.join("\n"))
                .font_family("Consolas")
                .is_text_selection_enabled(true)
                .text_wrapping(TextWrapping::Wrap)
                .margin(Thickness::new(12.0, 8.0, 16.0, 8.0));
            let lines = ScrollViewer::new().max_height(200.0).content(text);
            views.push(card_row(lines).into());
        }
        column(4.0, views)
    };
    let form = StackPanel::new()
        .width(360.0)
        .spacing(12.0)
        .horizontal_alignment(HorizontalAlignment::Center)
        .vertical_alignment(VerticalAlignment::Center)
        .children((
            title(if form.editing.is_some() {
                t("servers.edit_server")
            } else {
                "VeloSonic"
            })
            .horizontal_alignment(HorizontalAlignment::Center),
            field(
                emit,
                Field::Name,
                t("servers.name_optional"),
                &form.name,
                "",
            ),
            field(
                emit,
                Field::Host,
                t("login.server_url"),
                &form.host,
                "https://music.example.com",
            ),
            field(
                emit,
                Field::Username,
                t("login.username"),
                &form.username,
                "",
            ),
            line(t("login.password")),
            PasswordBox::new()
                .placeholder_text(if form.has_password {
                    "••••••••"
                } else {
                    ""
                })
                .on_password_changed(move |v: Rc<str>| {
                    password.call(Message::Field(Field::Password, v.to_string()))
                }),
            InfoBar::new()
                .is_open(form.error.is_some())
                .is_closable(false)
                .severity(InfoBarSeverity::Error)
                .message(form.error.as_deref().map(readable).unwrap_or_default()),
            Button::new()
                .style(ButtonStyle::Accent)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(!form.busy)
                .on_click(send(emit, Message::Login))
                .content(t("login.connect").to_string()),
            trace,
            back,
        ));
    // With the trace open it may be higher than the window.
    ScrollViewer::new().content(form).into()
}

/// One setting: a name, perhaps an explanation, and its control on the right.
pub fn card(name: &str, description: &str, control: impl Into<View>) -> View {
    let mut text: Vec<View> = vec![line(name).into()];
    if !description.is_empty() {
        text.push(dim(description).text_wrapping(TextWrapping::Wrap).into());
    }
    let content = Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(16.0)
        .children((
            Border::new()
                .vertical_alignment(VerticalAlignment::Center)
                .content(column(2.0, text)),
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .content(control),
        ));
    card_row(
        Border::new()
            .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
            .content(content),
    )
    .into()
}

/// A row that leads to a settings page of its own.
pub fn link(emit: &Emit, icon: &str, name: &str, target: Page) -> View {
    let content = Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(16.0)
        .children((
            glyph(icon, 18.0),
            line(name)
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center),
            Border::new()
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center)
                .content(glyph("\u{E76C}", 12.0).opacity(0.5)),
        ));
    clickable_row(
        Border::new()
            .padding(Thickness::new(6.0, 8.0, 6.0, 8.0))
            .content(content),
        send(emit, Message::Navigate(target)),
    )
}

pub fn section(name: &str) -> View {
    line(name)
        .font_size(14.0)
        .font_weight(FontWeight::SEMI_BOLD)
        .margin(Thickness::new(0.0, 14.0, 0.0, 2.0))
        .into()
}

/// Every settings page: a title above a column of limited width.
pub fn settings_page(name: &str, rows: Vec<View>) -> View {
    super::widgets::page(
        title(name),
        scroll(Border::new().max_width(900.0).content(column(4.0, rows))),
    )
}

pub fn switch(on: bool, emit: &Emit, message: fn(bool) -> Message) -> View {
    let emit = emit.clone();
    ToggleSwitch::new()
        .is_on(on)
        .on_content("")
        .off_content("")
        .min_width(0.0)
        .on_toggled(move |v| emit.call(message(v)))
        .into()
}

fn combo(
    items: Vec<String>,
    selected: Option<usize>,
    emit: &Emit,
    message: impl Fn(usize) -> Message + 'static,
) -> View {
    let emit = emit.clone();
    ComboBox::new()
        .width(200.0)
        .items_source(items)
        .placeholder_text(t("settings.eq.preset_none"))
        .selected_index(selected)
        .on_selection_changed(move |i: Option<usize>| {
            if let Some(i) = i {
                emit.call(message(i))
            }
        })
        .into()
}

fn equalizer(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let bands = EQ_FREQUENCIES.iter().enumerate().map(|(i, hz)| {
        let emit = emit.clone();
        let label = if *hz >= 1000.0 {
            format!("{}k", hz / 1000.0)
        } else {
            hz.to_string()
        };
        let column = StackPanel::new().spacing(4.0).width(44.0).children((
            Slider::new()
                .orientation(Orientation::Vertical)
                .height(160.0)
                .horizontal_alignment(HorizontalAlignment::Center)
                .minimum(-12.0)
                .maximum(12.0)
                .step_frequency(0.5)
                .value(f64::from(settings.eq_gains[i]))
                .is_enabled(settings.eq_enabled)
                .on_value_changed(move |v| emit.call(Message::EqBand(i, v))),
            dim(label).horizontal_alignment(HorizontalAlignment::Center),
        ));
        KeyedView::new(i as u64, column)
    });
    let preset = settings.eq_preset();
    let names = EQ_PRESETS
        .iter()
        .map(|p| t(p.0).to_string())
        .chain(settings.eq_presets.iter().map(|p| p.name.clone()))
        .collect();
    let own = preset.and_then(|i| i.checked_sub(EQ_PRESETS.len()));
    let save = Button::new()
        .on_click(send(
            emit,
            Message::ShowDialog(Dialog::SaveEqPreset(String::new())),
        ))
        .content(t("settings.eq.save_as_preset").to_string());
    let delete = Button::new()
        .is_enabled(own.is_some())
        .on_click(send(
            emit,
            Message::DeleteEqPreset(own.unwrap_or(usize::MAX)),
        ))
        .content(t("common.action.delete").to_string());
    let reset = Button::new()
        .is_enabled(settings.eq_enabled)
        .on_click(send(emit, Message::EqPreset(0)))
        .content(t("settings.eq.reset").to_string());
    StackPanel::new()
        .spacing(4.0)
        .children((
            card(
                t("settings.eq.enabled"),
                "",
                switch(settings.eq_enabled, emit, Message::EqEnabled),
            ),
            card(
                t("settings.eq.preset"),
                "",
                combo(names, preset, emit, Message::EqPreset),
            ),
            row(8.0, vec![save.into(), delete.into(), reset.into()]),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .keyed_children(bands),
        ))
        .into()
}

fn servers(app: &VeloSonic, emit: &Emit) -> View {
    let rows = app.servers.iter().map(|server| {
        let id = server.id;
        let toggled = emit.clone();
        let detail = if app.client(id).is_some() {
            format!("{} · {}", server.username, server.host)
        } else {
            format!("⚠ {} · {}", server.username, server.host)
        };
        let visible = ToggleSwitch::new()
            .is_on(server.visible)
            .on_content("")
            .off_content("")
            .min_width(0.0)
            .on_toggled(move |v| toggled.call(Message::ServerVisible(id, v)));
        let delete = Button::new()
            .on_click(send(
                emit,
                Message::ShowDialog(Dialog::DeleteServer(
                    id,
                    tf("servers.delete_confirm %@", &[server.display_name()]),
                )),
            ))
            .content(t("common.action.delete").to_string());
        let open = icon_button(
            "\u{E946}",
            t("server_detail.section.info"),
            send(emit, Message::Navigate(Page::Server(id))),
        );
        let mut controls = vec![visible.into(), open, delete.into()];
        // Backups come without passwords.
        if app.client(id).is_none() {
            let enter = Button::new()
                .style(ButtonStyle::Accent)
                .on_click(send(emit, Message::Server(ServerStep::Edit(id))))
                .content(t("windows.enter_password").to_string());
            controls.insert(0, enter.into());
        }
        let controls = row(16.0, controls);
        let row = card(server.display_name(), &detail, controls);
        KeyedView::new(id as u64, row)
    });
    StackPanel::new()
        .spacing(8.0)
        .children((
            StackPanel::new().spacing(8.0).keyed_children(rows),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .on_click(send(emit, Message::AddServer))
                        .content(t("servers.add_server").to_string()),
                    Button::new()
                        .is_enabled(!app.syncing && !app.settings.offline)
                        .on_click(send(emit, Message::Sync))
                        .content(t("common.action.resync").to_string()),
                    Button::new()
                        .is_enabled(!app.syncing && !app.settings.offline)
                        .on_click(send(emit, Message::FullSync))
                        .content(t("common.action.full_resync").to_string()),
                )),
        ))
        .into()
}

pub fn page(app: &VeloSonic, emit: &Emit) -> View {
    let offline = card(
        t("settings.offline_mode"),
        t("settings.offline_mode_footer"),
        switch(app.settings.offline, emit, Message::Offline),
    );
    settings_page(
        t("tab.settings"),
        vec![
            offline,
            Border::new().height(12.0).into(),
            link(
                emit,
                "\u{E968}",
                t("settings.manage_servers"),
                Page::SettingsServers,
            ),
            link(
                emit,
                "\u{E790}",
                t("settings.appearance"),
                Page::SettingsAppearance,
            ),
            link(
                emit,
                "\u{E768}",
                t("settings.playback"),
                Page::SettingsPlayback,
            ),
            link(emit, "\u{E90A}", t("settings.lyrics"), Page::SettingsLyrics),
            link(
                emit,
                "\u{E74E}",
                t("settings.storage"),
                Page::SettingsStorage,
            ),
            link(
                emit,
                "\u{E9D9}",
                t("settings.audio_analysis"),
                Page::SettingsAnalysis,
            ),
            link(emit, "\u{E8F7}", t("settings.backup"), Page::SettingsBackup),
            link(emit, "\u{E8D7}", t("settings.api"), Page::SettingsApi),
            link(emit, "\u{EBE8}", t("settings.debug"), Page::SettingsDebug),
            dim(format!("VeloSonic {}", env!("CARGO_PKG_VERSION")))
                .horizontal_alignment(HorizontalAlignment::Center)
                .margin(Thickness::new(0.0, 20.0, 0.0, 0.0))
                .into(),
        ],
    )
}

pub fn servers_page(app: &VeloSonic, emit: &Emit) -> View {
    settings_page(
        t("settings.manage_servers"),
        vec![
            servers(app, emit),
            Border::new().height(12.0).into(),
            link(
                emit,
                "\u{E72D}",
                t("settings.servers.manage_shares"),
                Page::Shares,
            ),
            card(
                t("settings.sharing.default_link_type"),
                "",
                super::server_tools::link_type(app, emit).width(200.0),
            ),
        ],
    )
}

/// The rows about what songs are converted to, for streaming or else for downloads.
fn transcoding(app: &VeloSonic, emit: &Emit, streaming: bool) -> Vec<View> {
    let choice = if streaming {
        &app.settings.streaming
    } else {
        &app.settings.downloads
    };
    let change = move |step| Message::Transcode(streaming, step);
    let custom = t("settings.transcoding.custom").to_string();
    let entry = |hint: &str, text: String, step: fn(String) -> TranscodeStep| {
        let changed = emit.clone();
        TextBox::new()
            .width(200.0)
            .placeholder_text(hint)
            .text(text)
            .on_text_changed(move |v: Rc<str>| changed.call(change(step(v.to_string()))))
    };
    let field = |choices: View, own: Option<TextBox>| {
        let mut parts = vec![choices];
        parts.extend(own.map(View::from));
        column(8.0, parts)
    };

    let mut formats = vec![t("common.status.off").to_string()];
    formats.extend(FORMATS.iter().map(|f| f.to_uppercase()));
    formats.push(custom.clone());
    let format = match (&choice.own_format, &choice.format) {
        (Some(_), _) => Some(formats.len() - 1),
        (None, None) => Some(0),
        (None, Some(format)) => FORMATS.iter().position(|f| f == format).map(|i| i + 1),
    };
    let own = choice.own_format.as_deref();
    let refused = own.is_some_and(|own| !own.is_empty() && !playable(Some(own)));
    let about = match (streaming, refused) {
        (_, true) => tf("windows.transcoding.unplayable %@", &[&PLAYABLE.join(", ")]),
        (true, _) => t("settings.playback.transcoding_footer").to_string(),
        (false, _) => t("settings.storage.download_quality_footer").to_string(),
    };
    let own = own.map(|own| {
        entry(
            t("settings.transcoding.custom_placeholder"),
            own.to_string(),
            TranscodeStep::OwnFormat,
        )
    });
    let list = combo(formats, format, emit, move |i| {
        change(TranscodeStep::Format(i))
    });
    let mut rows = vec![card(
        t("settings.transcoding.format"),
        &about,
        field(list, own),
    )];
    if !choice.is_on() {
        return rows;
    }

    let mut rates = vec![t("settings.transcoding.unlimited").to_string()];
    rates.extend(BIT_RATES.iter().map(|kbps| format!("{kbps} kbps")));
    rates.push(custom);
    let rate = match (choice.own_kbps, choice.kbps) {
        (Some(_), _) => Some(rates.len() - 1),
        (None, None) => Some(0),
        (None, Some(kbps)) => BIT_RATES.iter().position(|k| *k == kbps).map(|i| i + 1),
    };
    let own = choice.own_kbps.map(|own| {
        let text = if own == 0 {
            String::new()
        } else {
            own.to_string()
        };
        entry(
            t("settings.transcoding.custom_bitrate_placeholder"),
            text,
            TranscodeStep::OwnBitRate,
        )
    });
    let list = combo(rates, rate, emit, move |i| {
        change(TranscodeStep::BitRate(i))
    });
    rows.push(card(t("common.label.bitrate"), "", field(list, own)));
    if streaming {
        rows.push(card(
            t("settings.transcoding.only_lossless"),
            "",
            switch(choice.only_lossless, emit, |on| {
                Message::Transcode(true, TranscodeStep::OnlyLossless(on))
            }),
        ));
    }
    rows
}

pub fn playback_page(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let gain = match settings.replay_gain {
        ReplayGainMode::Off => 0,
        ReplayGainMode::Track => 1,
        ReplayGainMode::Album => 2,
    };
    let mut rows = vec![
        card(
            t("settings.playback.scrobble"),
            "",
            switch(settings.scrobble, emit, Message::Scrobble),
        ),
        card(
            t("settings.playback.sync_queue"),
            "",
            switch(settings.sync_queue, emit, Message::SyncQueueEnabled),
        ),
        card(
            t("settings.playback.replaygain"),
            "",
            combo(
                vec![
                    t("common.status.off").to_string(),
                    t("song_info.field.track").to_string(),
                    t("common.label.album").to_string(),
                ],
                Some(gain),
                emit,
                Message::ReplayGain,
            ),
        ),
        section(t("settings.playback.transcoding")),
    ];
    rows.extend(transcoding(app, emit, true));
    rows.extend([
        section(t("settings.playback.continuous_playback")),
        card(
            t("settings.playback.continuous_playback"),
            "",
            switch(settings.continuous, emit, Message::Continuous),
        ),
    ]);
    if settings.continuous {
        let modes = MIX_MODES.map(|mode| {
            t(match mode {
                MixMode::Similar => "settings.playback.mode_similar_mix",
                MixMode::Artist => "settings.playback.mode_artist_mix",
                MixMode::Genre => "settings.playback.mode_genre_mix",
                MixMode::Global => "settings.playback.mode_global_mix",
            })
            .to_string()
        });
        rows.push(card(
            t("common.label.mode"),
            "",
            combo(
                modes.to_vec(),
                MIX_MODES
                    .iter()
                    .position(|m| *m == settings.continuous_mode),
                emit,
                Message::ContinuousMode,
            ),
        ));
        rows.push(card(
            t("settings.playback.mix_limit"),
            "",
            combo(
                MIX_LIMITS.iter().map(u32::to_string).collect(),
                MIX_LIMITS.iter().position(|n| *n == settings.mix_limit),
                emit,
                Message::MixLimit,
            ),
        ));
        rows.push(card(
            t("settings.playback.sonic_similar_songs"),
            t("settings.playback.sonic_similar_songs_footer"),
            switch(settings.sonic_similar, emit, Message::SonicSimilar),
        ));
    }
    rows.push(section(t("settings.playback.crossfade")));
    rows.push(card(
        t("settings.playback.crossfade"),
        t("settings.playback.crossfade_footer"),
        switch(settings.crossfade, emit, Message::Crossfade),
    ));
    if settings.crossfade {
        rows.push(card(
            t("settings.playback.crossfade_duration"),
            "",
            combo(
                (1..=MAX_CROSSFADE).map(|n| format!("{n} s")).collect(),
                (settings.crossfade_seconds as usize).checked_sub(1),
                emit,
                Message::CrossfadeSeconds,
            ),
        ));
    }
    rows.push(section(t("settings.playback.sfw_mode")));
    rows.push(card(
        t("settings.playback.sfw_mode"),
        t("settings.playback.sfw_mode_footer"),
        switch(settings.sfw, emit, Message::Sfw),
    ));
    rows.push(section(t("settings.eq")));
    rows.push(equalizer(app, emit));
    if settings.scrobble {
        let names = [
            "settings.playback.percent_10",
            "settings.playback.percent_20",
            "settings.playback.percent_25",
            "settings.playback.percent_50",
            "settings.playback.percent_75",
            "settings.playback.percent_90",
        ];
        rows.insert(
            1,
            card(
                t("settings.playback.scrobble_after"),
                "",
                combo(
                    names.iter().map(|name| t(name).to_string()).collect(),
                    SCROBBLE_AFTER
                        .iter()
                        .position(|n| *n == settings.scrobble_after),
                    emit,
                    Message::ScrobbleAfter,
                ),
            ),
        );
    }
    let waiting = app.waiting_scrobbles.len();
    if waiting > 0 {
        rows.insert(
            1,
            card(
                t("settings.playback.queued_offline"),
                "",
                line(waiting.to_string()),
            ),
        );
    }
    settings_page(t("settings.playback"), rows)
}

pub fn appearance_page(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let mut rows = vec![
        section(t("settings.appearance.player")),
        card(
            t("settings.appearance.show_player_rating"),
            "",
            switch(settings.player_rating, emit, Message::ShowRating),
        ),
        section(t("settings.appearance.romaji")),
        card(
            t("settings.appearance.show_romaji_titles"),
            t("settings.appearance.romaji_footer"),
            switch(settings.romaji, emit, Message::Romaji),
        ),
        link(
            emit,
            "\u{E946}",
            t("settings.appearance.romaji_learn_more"),
            Page::RomajiInfo,
        ),
        section(t("settings.appearance.animated_artwork")),
        card(
            t("settings.appearance.animated_artworks"),
            t("settings.appearance.animated_artwork_footer"),
            switch(settings.animated_covers, emit, Message::AnimatedCovers),
        ),
    ];
    if settings.animated_covers {
        rows.push(card(
            t("settings.appearance.animated_album_grid"),
            "",
            switch(settings.animated_grid, emit, Message::AnimatedGrid),
        ));
        rows.push(section(t("settings.appearance.artwork_api")));
        rows.push(card(
            t("settings.appearance.api_enabled"),
            t("settings.appearance.api_url_footer"),
            switch(settings.artwork_api, emit, Message::ArtworkApi),
        ));
        if settings.artwork_api {
            let changed = emit.clone();
            rows.push(card(
                t("settings.appearance.api_url"),
                "",
                TextBox::new()
                    .width(480.0)
                    .text(settings.artwork_api_url.clone())
                    .on_text_changed(move |v: Rc<str>| {
                        changed.call(Message::ArtworkApiUrl(v.to_string()))
                    }),
            ));
            rows.push(card(
                t("settings.appearance.reset_to_default"),
                "",
                Button::new()
                    .is_enabled(settings.artwork_api_url != velosonic_core::artwork::DEFAULT_API)
                    .on_click(send(emit, Message::ShowDialog(Dialog::ResetArtworkApi)))
                    .content(t("common.action.reset").to_string()),
            ));
        }
    }
    settings_page(t("settings.appearance"), rows)
}

pub fn romaji_page() -> View {
    let mut rows: Vec<View> = [
        (
            "romaji_info.navidrome_only_title",
            "romaji_info.navidrome_only_body",
        ),
        ("romaji_info.setup_title", "romaji_info.setup_body"),
        ("romaji_info.tagging_title", "romaji_info.tagging_body"),
    ]
    .map(|(name, text)| card(t(name), t(text), StackPanel::new()))
    .into();
    rows.push(
        dim(t("romaji_info.fallback_note"))
            .text_wrapping(TextWrapping::Wrap)
            .margin(Thickness::new(16.0, 8.0, 16.0, 0.0))
            .into(),
    );
    settings_page(t("romaji_info.title"), rows)
}

pub fn lyrics_page(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let mut rows = vec![
        card(
            t("settings.lyrics"),
            t("windows.lyrics_hint"),
            switch(settings.show_lyrics, emit, Message::ShowLyrics),
        ),
        section(t("settings.lyrics.radiant_lyrics")),
        card(
            t("settings.lyrics.radiant_lyrics_enabled"),
            t("settings.lyrics.radiant_lyrics_footer"),
            switch(settings.radiant, emit, Message::RadiantEnabled),
        ),
    ];
    if settings.radiant {
        rows.push(card(
            t("settings.lyrics.radiant_lyrics_romanization"),
            "",
            switch(settings.radiant_romanize, emit, Message::RadiantRomanize),
        ));
        rows.push(card(
            t("settings.lyrics.radiant_lyrics_sparkles"),
            "",
            switch(settings.radiant_sparkles, emit, Message::RadiantSparkles),
        ));
        rows.push(card(
            t("settings.lyrics.ai_synthesize"),
            t("settings.lyrics.ai_synthesize_footer"),
            switch(
                settings.radiant_synthesize,
                emit,
                Message::RadiantSynthesize,
            ),
        ));
    }
    rows.push(link(
        emit,
        "\u{E8FD}",
        t("settings.lyrics.cache_list.title"),
        Page::KeptLyricsList,
    ));
    rows.push(card(
        t("settings.lyrics.radiant_lyrics_clear_cache"),
        "",
        clear_button(
            emit,
            Storage::Lyrics,
            t("settings.lyrics.radiant_lyrics_clear_cache"),
            t("settings.lyrics.radiant_lyrics_clear_cache_confirm"),
        ),
    ));
    rows.push(
        HyperlinkButton::new()
            .navigate_uri("https://github.com/meowarex")
            .expect("a valid address")
            .content(t("settings.lyrics.radiant_lyrics_credit").to_string())
            .into(),
    );
    rows.push(section(t("settings.playback.lyrics_source")));
    rows.push(card(
        t("settings.playback.lyrics_source"),
        t("settings.playback.lyrics_source_footer"),
        combo(
            vec![
                t("settings.playback.lyrics_source_auto").to_string(),
                t("settings.playback.lyrics_source_server").to_string(),
                "Lrclib".to_string(),
            ],
            LYRICS_SOURCES
                .iter()
                .position(|s| *s == settings.lyrics_source),
            emit,
            Message::LyricsSource,
        ),
    ));
    rows.extend(super::lyrics_sync::rows(app, emit));
    settings_page(t("settings.lyrics"), rows)
}

pub fn size_text(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes >= 1024.0 {
        format!("{:.1} GB", megabytes / 1024.0)
    } else {
        format!("{megabytes:.0} MB")
    }
}

fn clear_button(emit: &Emit, storage: Storage, name: &str, question: &str) -> View {
    let dialog = Dialog::ClearStorage(storage, name.to_string(), question.to_string());
    Button::new()
        .on_click(send(emit, Message::ShowDialog(dialog)))
        .content(t("common.action.clear").to_string())
        .into()
}

pub fn storage_page(app: &VeloSonic, emit: &Emit) -> View {
    let settings = &app.settings;
    let used = |pick: fn(&StorageUse) -> (usize, u64)| match &app.storage {
        Some(storage) => {
            let (files, bytes) = pick(storage);
            format!("{files} · {}", size_text(bytes))
        }
        None => "…".to_string(),
    };
    let limits = CACHE_LIMITS
        .iter()
        .map(|mb| size_text(u64::from(*mb) * 1024 * 1024))
        .collect();
    let mut rows = vec![
        section(t("settings.storage.information")),
        card(
            t("settings.storage.temp_cache"),
            &used(|s| s.cache),
            clear_button(
                emit,
                Storage::Cache,
                t("settings.storage.clear_temp_cache"),
                t("settings.storage.confirm_clear_cache"),
            ),
        ),
        card(
            t("settings.storage.permanent_downloads"),
            &used(|s| s.downloads),
            clear_button(
                emit,
                Storage::Downloads,
                t("settings.storage.clear_downloads"),
                t("settings.storage.confirm_clear_downloads"),
            ),
        ),
        card(
            t("settings.storage.artwork_cache"),
            &used(|s| s.artwork),
            clear_button(
                emit,
                Storage::Artwork,
                t("settings.storage.clear_artworks"),
                t("settings.storage.confirm_clear_artworks"),
            ),
        ),
        card(
            t("settings.storage.clear_all"),
            "",
            clear_button(
                emit,
                Storage::All,
                t("settings.storage.clear_all"),
                t("settings.storage.confirm_clear_all"),
            ),
        ),
        section(t("settings.storage.maintenance")),
        card(
            t("settings.storage.cleanup_orphans"),
            t("settings.storage.maintenance_footer"),
            job(
                emit,
                t("settings.storage.cleanup_orphans"),
                !app.upkeep,
                UpkeepStep::CleanUp,
            ),
        ),
        card(
            t("settings.storage.verify_playlists"),
            "",
            Button::new()
                .is_enabled(!app.checking_kept && !app.settings.offline)
                .on_click(send(emit, Message::CheckKept))
                .content(t("settings.storage.verify_playlists").to_string()),
        ),
        section(t("settings.storage.cache_limit")),
        card(
            t("settings.storage.cache_limit_label"),
            t("settings.storage.cache_limit_footer"),
            combo(
                limits,
                CACHE_LIMITS
                    .iter()
                    .position(|mb| *mb == settings.cache_limit_mb),
                emit,
                Message::CacheLimit,
            ),
        ),
        section(t("settings.storage.download_quality")),
    ];
    rows.extend(transcoding(app, emit, false));
    rows.extend([
        section(t("settings.storage.pre_caching")),
        card(
            t("settings.storage.pre_caching"),
            t("settings.storage.pre_caching_footer"),
            switch(settings.precache, emit, Message::Precache),
        ),
    ]);
    if settings.precache {
        rows.push(card(
            t("settings.storage.pre_cache_next"),
            "",
            combo(
                PRECACHE_COUNTS.iter().map(u32::to_string).collect(),
                PRECACHE_COUNTS
                    .iter()
                    .position(|n| *n == settings.precache_count),
                emit,
                Message::PrecacheCount,
            ),
        ));
    }
    settings_page(t("settings.storage"), rows)
}
