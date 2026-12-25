//! The pages for smart playlists, the playlist import and the Spotify access.
use std::rc::Rc;
use std::sync::Arc;

use velosonic_core::l10n::{t, tf};
use velosonic_core::smart::{Criteria, FIELDS, MAX_LIMIT, Rule, Value};
use windows_reactor::*;

use super::settings::{card, section, settings_page};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::dates;
use crate::playlist_tools::*;
use crate::state::Page;

const WIDTH: f64 = 900.0;

fn combo(
    items: Vec<String>,
    selected: Option<usize>,
    width: f64,
    chosen: impl Fn(usize) + 'static,
) -> View {
    ComboBox::new()
        .width(width)
        .items_source(items)
        .selected_index(selected)
        .on_selection_changed(move |i: Option<usize>| {
            if let Some(i) = i {
                chosen(i)
            }
        })
        .into()
}

fn toggle(on: bool, toggled: impl Fn(bool) + 'static) -> View {
    ToggleSwitch::new()
        .is_on(on)
        .on_content("")
        .off_content("")
        .min_width(0.0)
        .on_toggled(toggled)
        .into()
}

fn number(value: Option<f64>, hint: &str, changed: impl Fn(Option<f64>) + 'static) -> View {
    NumberBox::new()
        .width(96.0)
        .value(value)
        .header(dim(hint))
        .on_value_changed(changed)
        .into()
}

fn target_server(app: &VeloSonic, server: i64, chosen: impl Fn(usize) + 'static) -> View {
    let servers = app.target_servers();
    combo(
        servers
            .iter()
            .map(|s| s.display_name().to_string())
            .collect(),
        servers.iter().position(|s| s.id == server),
        220.0,
        chosen,
    )
}

// ---- smart playlists ----------------------------------------------------

/// The box for what a rule compares with.
fn value_box(emit: &Emit, id: u64, value: &Value) -> View {
    let emit = emit.clone();
    let set = move |value| emit.call(Message::Smart(SmartEdit::Value(id, value)));
    match value {
        Value::Text(text) => TextBox::new()
            .width(200.0)
            .placeholder_text(t("playlists.smart.value_placeholder"))
            .text(text.clone())
            .on_text_changed(move |v: Rc<str>| set(Value::Text(v.to_string())))
            .into(),
        Value::Number(n) => NumberBox::new()
            .width(120.0)
            .value(*n)
            .on_value_changed(move |n| set(Value::Number(n)))
            .into(),
        Value::Range(min, max) => {
            let (min, max) = (*min, *max);
            let other = set.clone();
            row(
                8.0,
                vec![
                    number(min, t("playlists.smart.range_min"), move |n| {
                        set(Value::Range(n, max))
                    }),
                    number(max, t("playlists.smart.range_max"), move |n| {
                        other(Value::Range(min, n))
                    }),
                ],
            )
        }
        Value::Bool(on) => combo(
            vec![
                t("playlists.smart.value_true").to_string(),
                t("playlists.smart.value_false").to_string(),
            ],
            Some(usize::from(!on)),
            140.0,
            move |i| set(Value::Bool(i == 0)),
        ),
        Value::Days(n) => row(
            8.0,
            vec![
                NumberBox::new()
                    .width(120.0)
                    .minimum(1.0)
                    .value(*n)
                    .on_value_changed(move |n| set(Value::Days(n)))
                    .into(),
                line(t("playlists.smart.days"))
                    .vertical_alignment(VerticalAlignment::Center)
                    .into(),
            ],
        ),
        Value::Date(date) => CalendarDatePicker::new()
            .date(dates::to_picker(date))
            .on_date_changed(move |date: Option<DateTime>| {
                if let Some(date) = date.and_then(dates::from_picker) {
                    set(Value::Date(date))
                }
            })
            .into(),
    }
}

fn warning(shown: bool) -> View {
    glyph("\u{E7BA}", 16.0)
        .opacity(if shown { 1.0 } else { 0.0 })
        .vertical_alignment(VerticalAlignment::Center)
        .into()
}

fn rule_row(emit: &Emit, id: u64, rule: &Rule, mark: bool) -> View {
    let mut parts: Vec<KeyedView> = Vec::new();
    match rule {
        Rule::Known { field, op, value } => {
            let kind = FIELDS[*field].kind;
            let chosen = emit.clone();
            parts.push(KeyedView::new(
                "field",
                combo(
                    FIELDS.iter().map(|f| t(f.label).to_string()).collect(),
                    Some(*field),
                    170.0,
                    move |i| chosen.call(Message::Smart(SmartEdit::Field(id, i))),
                ),
            ));
            // New controls where the choices or the kind of value change.
            let chosen = emit.clone();
            let operators = kind.operators();
            parts.push(KeyedView::new(
                format!("op {kind:?}"),
                combo(
                    operators.iter().map(|o| t(o.label).to_string()).collect(),
                    Some(*op),
                    160.0,
                    move |i| chosen.call(Message::Smart(SmartEdit::Operator(id, i))),
                ),
            ));
            parts.push(KeyedView::new(
                format!("value {kind:?} {op}"),
                value_box(emit, id, value),
            ));
        }
        Rule::Other(json) => parts.push(KeyedView::new(
            "other",
            column(
                2.0,
                vec![
                    line(json.to_string())
                        .text_wrapping(TextWrapping::Wrap)
                        .max_width(520.0)
                        .into(),
                    dim(t("playlists.smart.foreign_rule")).into(),
                ],
            ),
        )),
    }
    let content = Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(parts),
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .content(row(
                    12.0,
                    vec![
                        warning(mark && !rule.complete()),
                        icon_button(
                            "\u{E74D}",
                            t("common.action.remove"),
                            send(emit, Message::Smart(SmartEdit::RemoveRule(id))),
                        ),
                    ],
                )),
        ));
    card_row(
        Border::new()
            .padding(Thickness::new(16.0, 10.0, 12.0, 10.0))
            .content(content),
    )
    .into()
}

fn criteria_rows(emit: &Emit, criteria: &Criteria, mark: bool) -> Vec<View> {
    let sent = |edit: fn(usize) -> SmartEdit| {
        let emit = emit.clone();
        move |i| emit.call(Message::Smart(edit(i)))
    };
    let text = |key| {
        line(t(key))
            .vertical_alignment(VerticalAlignment::Center)
            .into()
    };
    let matching = row(
        8.0,
        vec![
            text("playlists.smart.match_prefix"),
            combo(
                vec![
                    t("playlists.smart.match_all").to_string(),
                    t("playlists.smart.match_any").to_string(),
                ],
                Some(usize::from(!criteria.all)),
                140.0,
                sent(|i| SmartEdit::MatchAll(i == 0)),
            ),
            text("playlists.smart.match_suffix"),
        ],
    );
    let rules = criteria
        .rules
        .iter()
        .map(|(id, rule)| KeyedView::new(*id, rule_row(emit, *id, rule, mark)));
    let orders = std::iter::once(t("playlists.smart.sort_random"))
        .chain(FIELDS.iter().map(|f| t(f.label)))
        .map(str::to_string)
        .collect();
    let limited = emit.clone();
    let mut rows = vec![
        section(t("playlists.smart.rules")),
        matching,
        StackPanel::new()
            .margin(Thickness::new(0.0, 6.0, 0.0, 0.0))
            .keyed_children(rules)
            .into(),
        Action::labeled(
            "\u{E710}",
            t("playlists.smart.add_rule"),
            Message::Smart(SmartEdit::AddRule),
        )
        .view(emit),
        section(t("playlists.smart.sort")),
        card(
            t("playlists.smart.sort_by"),
            // An order made elsewhere that is not among the choices.
            if criteria.sort_index().is_none() {
                &criteria.sort
            } else {
                ""
            },
            combo(orders, criteria.sort_index(), 220.0, sent(SmartEdit::Sort)),
        ),
        card(
            t("playlists.smart.sort_order"),
            "",
            combo(
                vec![
                    t("playlists.smart.ascending").to_string(),
                    t("playlists.smart.descending").to_string(),
                ],
                Some(usize::from(criteria.descending)),
                220.0,
                sent(|i| SmartEdit::Descending(i == 1)),
            ),
        ),
        card(
            t("playlists.smart.limit_results"),
            &criteria.limit.map_or(String::new(), |n| {
                tf("playlists.smart.limit_count", &[&n.to_string()])
            }),
            toggle(criteria.limit.is_some(), move |on| {
                limited.call(Message::Smart(SmartEdit::Limited(on)))
            }),
        ),
    ];
    if let Some(limit) = criteria.limit {
        let changed = emit.clone();
        rows.push(
            NumberBox::new()
                .width(180.0)
                .horizontal_alignment(HorizontalAlignment::Right)
                .minimum(1.0)
                .maximum(f64::from(MAX_LIMIT))
                .small_change(10.0)
                .spin_button_placement_mode(NumberBoxSpinButtonPlacementMode::Inline)
                .value(f64::from(limit))
                .on_value_changed(move |n| changed.call(Message::Smart(SmartEdit::Limit(n))))
                .into(),
        );
    }
    rows
}

pub fn smart(app: &VeloSonic, emit: &Emit) -> View {
    let Some(editor) = &app.smart else {
        return StackPanel::new().into();
    };
    let new = editor.id.is_none();
    let mut save = Action::labeled(
        "\u{E74E}",
        t(if new {
            "common.action.create"
        } else {
            "common.action.save"
        }),
        Message::Smart(SmartEdit::Save),
    );
    save.accent = true;
    save.enabled = !editor.saving
        && editor
            .criteria
            .as_ref()
            .is_some_and(|c| !c.rules.is_empty());
    let (named, published, moved) = (emit.clone(), emit.clone(), emit.clone());
    let mut rows = vec![
        card(
            t("common.label.name"),
            "",
            row(
                12.0,
                vec![
                    warning(editor.incomplete && editor.name.trim().is_empty()),
                    TextBox::new()
                        .width(320.0)
                        .placeholder_text(t("common.label.name"))
                        .text(editor.name.clone())
                        .on_text_changed(move |v: Rc<str>| {
                            named.call(Message::Smart(SmartEdit::Name(v.to_string())))
                        })
                        .into(),
                ],
            ),
        ),
        card(
            t("common.status.public"),
            "",
            toggle(editor.public, move |on| {
                published.call(Message::Smart(SmartEdit::Public(on)))
            }),
        ),
    ];
    if new && app.target_servers().len() > 1 {
        rows.push(card(
            t("common.label.server"),
            "",
            target_server(app, editor.server, move |i| {
                moved.call(Message::Smart(SmartEdit::Server(i)))
            }),
        ));
    }
    match &editor.criteria {
        Some(criteria) => rows.extend(criteria_rows(emit, criteria, editor.incomplete)),
        None if editor.failed => {
            rows.push(
                line(t("playlists.smart.rules_load_failed"))
                    .text_wrapping(TextWrapping::Wrap)
                    .margin(Thickness::new(0.0, 16.0, 0.0, 8.0))
                    .into(),
            );
            rows.push(
                Action::labeled(
                    "\u{E72C}",
                    t("common.action.retry"),
                    Message::Smart(SmartEdit::Reload),
                )
                .view(emit),
            );
        }
        None => rows.push(waiting(t("playlists.smart.loading_rules"))),
    }
    let name = t(if new {
        "playlists.smart.type_toggle"
    } else {
        "playlists.edit_playlist"
    });
    page(
        header(name, vec![save.view(emit)]),
        scroll(Border::new().max_width(WIDTH).content(column(4.0, rows))),
    )
}

fn waiting(text: &str) -> View {
    row(
        12.0,
        vec![
            ProgressRing::new()
                .is_active(true)
                .width(20.0)
                .height(20.0)
                .into(),
            line(text)
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
        ],
    )
}

// ---- import -------------------------------------------------------------

pub fn import(app: &VeloSonic, emit: &Emit) -> View {
    let form = &app.import;
    let idle = form.busy.is_none();
    let typed = emit.clone();
    let mut load = Action::labeled(
        "\u{E896}",
        t("import.load_button"),
        Message::Import(ImportStep::LoadUrl),
    );
    load.enabled = idle && !form.url.trim().is_empty();
    let mut file = Action::labeled(
        "\u{E8E5}",
        t("import.csv_import"),
        Message::Import(ImportStep::PickFile),
    );
    file.enabled = idle;
    let mut rows = vec![
        card(
            t("import.url_section"),
            "",
            row(
                8.0,
                vec![
                    TextBox::new()
                        .width(300.0)
                        .placeholder_text(t("import.url_placeholder"))
                        .text(form.url.clone())
                        .on_text_changed(move |v: Rc<str>| {
                            typed.call(Message::Import(ImportStep::Url(v.to_string())))
                        })
                        .into(),
                    load.view(emit),
                ],
            ),
        ),
        card(t("import.csv_source"), "", file.view(emit)),
    ];
    if app.target_servers().len() > 1 {
        let chosen = emit.clone();
        rows.push(card(
            t("import.target_server"),
            "",
            target_server(app, form.server, move |i| {
                chosen.call(Message::Import(ImportStep::Server(i)))
            }),
        ));
    }
    if let Some(busy) = form.busy {
        rows.push(waiting(t(busy)));
    }
    if let Some(error) = &form.error {
        rows.push(
            InfoBar::new()
                .is_open(true)
                .is_closable(false)
                .severity(InfoBarSeverity::Error)
                .message(error)
                .into(),
        );
    }
    let mut list: View = StackPanel::new().into();
    // In the header, where a low window does not cut it off.
    let mut actions = Vec::new();
    if let Some(source) = &form.source {
        let total = source.tracks.len();
        let mut facts = format!("{total} {}", t("import.tracks"));
        if let Some(matches) = &form.matches {
            let found = matches.songs.iter().flatten().count();
            facts = format!(
                "{facts} · {found} {} · {} {}",
                t("import.matched"),
                total - found,
                t(if form.done.is_some() {
                    "import.skipped"
                } else {
                    "import.not_found"
                })
            );
            if let Some(existing) = &matches.existing {
                rows.push(card(
                    t("import.existing_section"),
                    &format!(
                        "{} · {} {} · {}",
                        existing.name,
                        existing.song_count,
                        t("import.tracks"),
                        t("import.existing_will_update")
                    ),
                    StackPanel::new(),
                ));
            }
            let mut start = match &form.done {
                Some(id) => Action::labeled(
                    "\u{E8FD}",
                    &source.name,
                    Message::Navigate(Page::Playlist(form.server, id.clone())),
                ),
                None => Action::labeled(
                    "\u{E8B5}",
                    t("import.start_button"),
                    Message::Import(ImportStep::Start),
                ),
            };
            start.accent = true;
            start.enabled = idle && found > 0;
            let state = if form.done.is_some() {
                t("import.done")
            } else {
                &source.name
            };
            actions.push(start.view(emit));
            rows.push(card(state, &facts, StackPanel::new()));
        } else {
            rows.push(card(&source.name, &facts, StackPanel::new()));
        }
        let (source, matches) = (Arc::clone(source), form.matches.clone());
        list = virtual_list(app, u64::from(matches.is_some()), total, move |i| {
            let song = &source.tracks[i];
            let found = matches.as_ref().map(|m| m.songs[i].as_ref());
            // What was found, so that a wrong one is noticed before it is imported.
            let (mark, text) = match found {
                None => ("", String::new()),
                Some(None) => ("\u{E711}", t("import.not_found").to_string()),
                Some(Some(m)) => ("\u{E73E}", format!("{} · {}", m.title, m.artist)),
            };
            let cell = |place: i32, views: Vec<View>| {
                Border::new()
                    .grid_column(place)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(column(2.0, views))
            };
            let content = Grid::new()
                .columns([GridLength::STAR, GridLength::Pixel(28.0), GridLength::STAR])
                .children((
                    cell(
                        0,
                        vec![
                            line(&song.title).into(),
                            dim(song.artists.join(", ")).into(),
                        ],
                    ),
                    cell(1, vec![glyph(mark, 14.0).into()]),
                    cell(2, vec![dim(text).into()]),
                ));
            card_row(
                Border::new()
                    .padding(Thickness::new(16.0, 8.0, 16.0, 8.0))
                    .content(content),
            )
            .into()
        });
    }
    let top = column(
        12.0,
        vec![header(t("import.title"), actions), column(4.0, rows)],
    );
    page(top, list)
}

// ---- access to Spotify --------------------------------------------------

pub fn api_settings(app: &VeloSonic, emit: &Emit) -> View {
    let form = &app.spotify;
    let (id, secret) = (emit.clone(), emit.clone());
    let mut rows = vec![
        section(t("api.spotify")),
        card(
            t("api.spotify.client_id"),
            "",
            TextBox::new()
                .width(340.0)
                .text(form.id.clone())
                .on_text_changed(move |v: Rc<str>| {
                    id.call(Message::Spotify(SpotifyEdit::Id(v.to_string())))
                }),
        ),
        card(
            t("api.spotify.client_secret"),
            "",
            PasswordBox::new()
                .width(340.0)
                .placeholder_text(if form.has_secret {
                    "••••••••"
                } else {
                    ""
                })
                .password(&form.secret)
                .on_password_changed(move |v: Rc<str>| {
                    secret.call(Message::Spotify(SpotifyEdit::Secret(v.to_string())))
                }),
        ),
        row(
            12.0,
            vec![
                Button::new()
                    .on_click(send(emit, Message::Spotify(SpotifyEdit::Save)))
                    .content(t("common.action.save").to_string())
                    .into(),
                line(if form.saved {
                    t("common.status.saved")
                } else {
                    ""
                })
                .vertical_alignment(VerticalAlignment::Center)
                .into(),
            ],
        ),
    ];
    rows.push(
        dim(t("api.spotify.footer"))
            .text_wrapping(TextWrapping::Wrap)
            .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
            .into(),
    );
    settings_page(t("settings.api"), rows)
}
