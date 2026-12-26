//! Settings page for the audio analysis.
use velosonic_core::l10n::{joined, right_to_left, t, tf};
use velosonic_core::models::format_duration;
use windows_reactor::*;

use super::settings::{card, section, settings_page, switch};
use super::widgets::*;
use super::{Emit, send};
use crate::analysis::AnalysisStep;
use crate::app::{Message, VeloSonic};
use crate::state::*;

fn button(emit: &Emit, name: String, enabled: bool, message: Message) -> View {
    Button::new()
        .is_enabled(enabled)
        .on_click(send(emit, message))
        .content(name)
        .into()
}

pub fn page(app: &VeloSonic, emit: &Emit) -> View {
    let analysis = &app.analysis;
    let step = Message::Analysis;
    let total = app.library.tracks.len();
    let skipped = analysis.skipped.len();
    let mut rows = vec![section(t("analysis.section.status"))];

    let action = match &analysis.running {
        Some(_) => button(
            emit,
            t("analysis.action.stop").into(),
            true,
            step(AnalysisStep::Stop),
        ),
        None => button(
            emit,
            t("analysis.action.analyze").into(),
            analysis.waiting > 0 && !app.upkeep,
            step(AnalysisStep::Start { failed: false }),
        ),
    };
    let mut state = tf(
        "analysis.live_activity.count",
        &[&analysis.analyzed.to_string(), &total.to_string()],
    );
    if total > 0 && analysis.analyzed == total {
        state = t("analysis.status.up_to_date").into();
    }
    rows.push(card(t("analysis.label.analyzed"), &state, action));

    if let Some(running) = &analysis.running {
        let mut facts = vec![format!("{} / {}", running.done, running.total)];
        facts.extend(
            running
                .left()
                .map(|seconds| format!("≈ {}", format_duration(seconds))),
        );
        facts.extend(Some(running.title.clone()).filter(|title| !title.is_empty()));
        let heading = if running.done == 0 {
            t("analysis.status.preparing")
        } else {
            t("analysis.status.analyzing")
        };
        let bar = ProgressBar::new()
            .minimum(0.0)
            .maximum(running.total.max(1) as f64)
            .value(running.done as f64);
        rows.push(
            card_row(
                Border::new()
                    .padding(Thickness::new(16.0, 12.0, 16.0, 14.0))
                    .content(column(
                        6.0,
                        vec![
                            line(heading).into(),
                            dim(joined(&facts, right_to_left())).into(),
                            bar.into(),
                        ],
                    )),
            )
            .into(),
        );
    }
    if skipped > 0 {
        let count = skipped.to_string();
        let idle = analysis.running.is_none() && !app.upkeep;
        rows.push(card(
            &tf("analysis.label.skipped %lld %lld", &[&count, "1"]),
            "",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    button(
                        emit,
                        tf("analysis.action.scan_skipped %lld", &[&count]),
                        idle,
                        step(AnalysisStep::Start { failed: true }),
                    ),
                    button(
                        emit,
                        t("common.action.clear").into(),
                        idle,
                        Message::ShowDialog(Dialog::ClearAnalysis { only_skips: true }),
                    ),
                )),
        ));
    }

    rows.push(section(t("analysis.section.options")));
    rows.push(card(
        t("analysis.option.non_downloaded"),
        t("analysis.option.non_downloaded_desc"),
        switch(app.settings.analyze_remote, emit, |on| {
            Message::Analysis(AnalysisStep::Remote(on))
        }),
    ));
    let changed = emit.clone();
    rows.push(card(
        &tf(
            "analysis.option.concurrent_songs %lld",
            &[&app.settings.analyze_parallel.to_string()],
        ),
        t("analysis.option.concurrent_songs_desc"),
        Slider::new()
            .width(200.0)
            .minimum(1.0)
            .maximum(16.0)
            .step_frequency(1.0)
            .value(f64::from(app.settings.analyze_parallel))
            .on_value_changed(move |v| {
                changed.call(Message::Analysis(AnalysisStep::Parallel(v)));
            }),
    ));

    let features = [
        "song_info.field.bpm",
        "analysis.feature.key_mode",
        "analysis.feature.energy",
        "analysis.feature.loudness",
        "analysis.feature.danceability",
        "analysis.feature.acousticness",
    ]
    .map(|key| t(key).to_string());
    rows.push(section(t("analysis.section.features")));
    rows.push(card(
        &joined(&features, right_to_left()),
        t("analysis.section.features_footer"),
        StackPanel::new(),
    ));
    rows.push(Border::new().height(12.0).into());
    rows.push(card(
        t("analysis.action.delete_data"),
        "",
        button(
            emit,
            t("common.action.delete").into(),
            analysis.running.is_none() && !(analysis.known.is_empty() && skipped == 0),
            Message::ShowDialog(Dialog::ClearAnalysis { only_skips: false }),
        ),
    ));
    settings_page(t("settings.audio_analysis"), rows)
}
