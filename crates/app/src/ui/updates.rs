//! The notice about a new version and its rows in the settings.
use velosonic_core::l10n::{t, tf};
use windows_reactor::*;

use super::settings::{card, section, switch};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::updates::{UpdateState, UpdateStep, VERSION, by_store};

/// What there is to say about it, and whether the update can be installed.
fn status(app: &VeloSonic) -> (String, bool) {
    let found = app.updates.release.as_ref();
    let found = found.map(|r| tf("windows.update.available %@", &[&r.version]));
    let text = match app.updates.state {
        UpdateState::Unknown => String::new(),
        UpdateState::Checking => t("windows.update.checking").into(),
        UpdateState::Current => t("windows.update.current").into(),
        UpdateState::CheckFailed => t("windows.update.check_failed").into(),
        UpdateState::Found => return (found.unwrap_or_default(), true),
        UpdateState::Loading(percent) => {
            tf("windows.update.loading %@", &[&format!("{percent} %")])
        }
        UpdateState::LoadFailed => return (t("windows.update.failed").into(), true),
    };
    (text, false)
}

fn buttons(emit: &Emit) -> Vec<View> {
    vec![
        Button::new()
            .on_click(send(emit, Message::Update(UpdateStep::News)))
            .content(t("windows.update.news").to_string())
            .into(),
        Button::new()
            .style(ButtonStyle::Accent)
            .on_click(send(emit, Message::Update(UpdateStep::Install)))
            .content(t("windows.update.install").to_string())
            .into(),
    ]
}

/// Shown above every page but the one that has the rows below.
pub fn notice(app: &VeloSonic, emit: &Emit) -> Option<View> {
    let (text, ready) = status(app);
    if app.updates.release.is_none() || app.updates.hidden || text.is_empty() {
        return None;
    }
    let mut controls = Vec::new();
    if ready {
        controls = buttons(emit);
        controls.push(icon_button(
            "\u{E711}",
            t("import.close"),
            send(emit, Message::Update(UpdateStep::Hide)),
        ));
    }
    let view = Border::new()
        .margin(Thickness::new(0.0, 16.0, 0.0, 0.0))
        .content(card(&text, "", row(8.0, controls)));
    Some(view.into())
}

pub fn rows(app: &VeloSonic, emit: &Emit) -> Vec<View> {
    if by_store() {
        let version = dim(format!("VeloSonic {VERSION}"))
            .horizontal_alignment(HorizontalAlignment::Center)
            .margin(Thickness::new(0.0, 20.0, 0.0, 0.0));
        return vec![version.into()];
    }
    let (text, ready) = status(app);
    let busy = matches!(
        app.updates.state,
        UpdateState::Checking | UpdateState::Loading(_)
    );
    let controls = if ready {
        buttons(emit)
    } else {
        vec![
            Button::new()
                .is_enabled(!busy && !app.settings.offline)
                .on_click(send(emit, Message::Update(UpdateStep::Check)))
                .content(t("windows.update.check").to_string())
                .into(),
        ]
    };
    vec![
        section(t("windows.update.title")),
        card(&format!("VeloSonic {VERSION}"), &text, row(8.0, controls)),
        card(
            t("windows.update.auto"),
            t("windows.update.auto_footer"),
            switch(app.settings.check_updates, emit, |on| {
                Message::Update(UpdateStep::Automatic(on))
            }),
        ),
    ]
}
