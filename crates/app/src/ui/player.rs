//! Transport bar and queue.
use std::sync::Arc;

use velosonic_core::audio::State;
use velosonic_core::history::Origin;
use velosonic_core::l10n::{right_to_left, t, tf};
use velosonic_core::models::*;
use velosonic_core::queue::Repeat;
use velosonic_core::romaji;
use windows_reactor::*;

use super::bars::bars;
use super::cover::cover;
use super::marquee::{MarqueeInput, marquee};
use super::widgets::*;
use super::{Emit, send};
use crate::app::{Message, VeloSonic};
use crate::state::*;

fn transport_button(
    code: &str,
    size: f64,
    tip: &str,
    active: bool,
    on_click: impl Fn() + 'static,
) -> View {
    let mut icon = glyph(code, size);
    if !active {
        icon = icon.opacity(0.4);
    }
    Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .automation_name(tip)
        .on_click(on_click)
        .content(icon)
        .tooltip(tip)
}

/// The round play/pause button in the theme's text color.
fn play_button(app: &VeloSonic, emit: &Emit, size: f64) -> View {
    let playing = matches!(app.state, State::Playing | State::Buffering);
    let content: View = if app.state == State::Buffering {
        ProgressRing::new()
            .is_active(true)
            .width(size * 0.45)
            .height(size * 0.45)
            .into()
    } else {
        glyph(if playing { "\u{E769}" } else { "\u{E768}" }, size * 0.4)
            .foreground(ThemeBrush::SolidBackground)
            .into()
    };
    // Mid gray stays readable on the dark and the light theme.
    let gray = Color::argb(255, 150, 150, 150);
    let button = Button::new()
        .width(size)
        .height(size)
        .padding(0.0)
        .background(ThemeBrush::PrimaryText)
        .resource_overrides(
            ResourceOverrides::new()
                .set("ButtonBackgroundPointerOver", gray)
                .set("ButtonBackgroundPressed", gray),
        )
        .automation_name(t("windows.play_pause"))
        .on_click(send(emit, Message::TogglePlay))
        .content(content)
        .tooltip(t("windows.play_pause"));
    // A rounded border clips the square button into a disc.
    Border::new()
        .width(size)
        .height(size)
        .corner_radius(size / 2.0)
        .content(button)
        .into()
}

/// Shuffle, previous, play, next, repeat.
pub fn transport(app: &VeloSonic, emit: &Emit, play: f64, spacing: f64) -> View {
    let icon = if play > 40.0 { 20.0 } else { 16.0 };
    let mut buttons = vec![
        transport_button(
            "\u{E8B1}",
            icon - 2.0,
            t("windows.shuffle"),
            app.queue.shuffle,
            send(emit, Message::ToggleShuffle),
        ),
        play_button(app, emit, play),
        transport_button(
            if app.queue.repeat == Repeat::One {
                "\u{E8ED}"
            } else {
                "\u{E8EE}"
            },
            icon - 2.0,
            t("windows.repeat"),
            app.queue.repeat != Repeat::Off,
            send(emit, Message::CycleRepeat),
        ),
    ];
    // A live stream has nothing to skip to.
    if app.radio.is_none() {
        let previous = transport_button(
            "\u{E892}",
            icon,
            t("windows.previous"),
            true,
            send(emit, Message::Previous),
        );
        let next = transport_button(
            "\u{E893}",
            icon,
            t("windows.next"),
            true,
            send(emit, Message::Next),
        );
        buttons.insert(1, previous);
        buttons.insert(3, next);
    }
    // The symbols keep their direction in mirrored layouts, so the order has to stay as well.
    if right_to_left() {
        buttons.reverse();
    }
    row(spacing, buttons)
}

pub fn progress(app: &VeloSonic, emit: &Emit) -> View {
    let live = app.radio.is_some();
    let duration = app.current().map_or(0, |t| t.duration);
    let seek = emit.clone();
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(10.0)
        .children((
            dim(if live {
                "LIVE".to_string()
            } else {
                format_duration(app.position as u32)
            })
            .font_size(11.0)
            .vertical_alignment(VerticalAlignment::Center),
            Slider::new()
                .grid_column(1)
                .minimum(0.0)
                .maximum(f64::from(duration.max(1)))
                .step_frequency(0.5)
                .value(app.position.min(f64::from(duration)))
                .is_enabled(duration > 0)
                .vertical_alignment(VerticalAlignment::Center)
                .on_value_changed(move |v| seek.call(Message::Seek(v))),
            dim(if live {
                String::new()
            } else {
                format_duration(duration)
            })
            .font_size(11.0)
            .grid_column(2)
            .vertical_alignment(VerticalAlignment::Center),
        ))
        .into()
}

fn volume(app: &VeloSonic, emit: &Emit) -> View {
    let changed = emit.clone();
    let code = match app.settings.volume {
        v if v <= 0.0 => "\u{E74F}",
        v if v < 0.34 => "\u{E993}",
        v if v < 0.67 => "\u{E994}",
        _ => "\u{E995}",
    };
    Button::new()
        .style(ButtonStyle::Subtle)
        .padding(8.0)
        .content(glyph(code, 14.0))
        .flyout_with(Flyout::rich(
            Slider::new()
                .width(140.0)
                .minimum(0.0)
                .maximum(100.0)
                .value(f64::from(app.settings.volume * 100.0))
                .on_value_changed(move |v| changed.call(Message::Volume(v))),
        ))
}

fn small_button() -> Button {
    Button::new().style(ButtonStyle::Subtle).padding(8.0)
}

pub fn bar(app: &VeloSonic, emit: &Emit) -> View {
    let (art, name, detail) = match (&app.radio, app.current()) {
        (Some(station), _) => {
            let (name, detail) = match &app.radio_title {
                Some(title) => (title.clone(), station.name.clone()),
                None => (
                    station.name.clone(),
                    t("library.radio.live_stream").to_string(),
                ),
            };
            (app.station_art(station), name, detail)
        }
        (None, Some(track)) => (
            app.cover(track.server, track.cover_art.as_deref()),
            romaji::title(track),
            romaji::track_artist(track),
        ),
        (None, None) => (None, String::new(), String::new()),
    };
    let open = || send(emit, Message::Navigate(Page::NowPlaying));
    let info: View = if name.is_empty() {
        StackPanel::new().into()
    } else {
        // Cover and title open the player; each artist leads to its own page.
        let second: View = match app.current() {
            Some(track) => artist_links(
                emit,
                track.server,
                &romaji::track_artists(track),
                13.0,
                0.6,
                34,
            ),
            None => line(detail).font_size(13.0).opacity(0.6).into(),
        };
        row(
            10.0,
            vec![
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .padding(0.0)
                    .automation_name(t("windows.now_playing"))
                    .on_click(open())
                    .content(cover(art, 52.0))
                    .tooltip(t("windows.now_playing")),
                StackPanel::new()
                    .width(280.0)
                    .vertical_alignment(VerticalAlignment::Center)
                    .spacing(2.0)
                    .children((
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .padding(Thickness::new(2.0, 0.0, 2.0, 0.0))
                            .margin(Thickness::new(-2.0, 0.0, 0.0, 0.0))
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .on_click(open())
                            .content(row(6.0, {
                                let explicit =
                                    app.current().is_some_and(|track| track.is_explicit());
                                let mut parts = vec![marquee(MarqueeInput {
                                    text: name,
                                    size: 15.0,
                                    weight: FontWeight::SEMI_BOLD,
                                    width: if explicit { 256.0 } else { 276.0 },
                                    centered: false,
                                })];
                                if explicit {
                                    parts.push(explicit_badge());
                                }
                                parts
                            })),
                        second,
                    ))
                    .into(),
            ],
        )
    };
    let more: View = match app.current() {
        Some(track) => small_button()
            .automation_name(t("windows.more"))
            .content(glyph("\u{E712}", 14.0))
            .menu(track_menu(&row_context(app, emit), track, 0, false)),
        None => small_button()
            .is_enabled(false)
            .automation_name(t("windows.more"))
            .content(glyph("\u{E712}", 14.0))
            .into(),
    };
    let right = row(
        6.0,
        vec![
            volume(app, emit),
            icon_button(
                "\u{E90A}",
                t("settings.lyrics"),
                send(emit, Message::OpenLyrics),
            ),
            icon_button(
                "\u{E740}",
                t("windows.now_playing"),
                send(emit, Message::Navigate(Page::NowPlaying)),
            ),
            icon_button(
                "\u{E8FD}",
                t("home.up_next"),
                send(emit, Message::Navigate(Page::Queue)),
            ),
            more,
        ],
    );
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(Thickness::new(0.0, 1.0, 0.0, 0.0))
        .padding(Thickness::new(16.0, 8.0, 16.0, 8.0))
        .content(
            StackPanel::new().spacing(4.0).children((
                progress(app, emit),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::STAR])
                    .height(68.0)
                    .children((
                        info,
                        Border::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(transport(app, emit, 40.0, 14.0)),
                        Border::new()
                            .grid_column(2)
                            .horizontal_alignment(HorizontalAlignment::Right)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(right),
                    )),
            )),
        )
        .into()
}

pub fn queue(app: &VeloSonic, emit: &Emit) -> View {
    let mut clear = Action::labeled("\u{E74D}", t("up_next.delete_queue"), Message::ClearQueue);
    clear.enabled = app.queue.len() > app.queue.index() + 1;
    let history = Action::icon(
        "\u{E81C}",
        t("queue_history.title"),
        Message::Navigate(Page::QueueHistory),
    );
    let head = header(
        t("home.up_next"),
        vec![history.view(emit), clear.view(emit)],
    );
    if app.queue.is_empty() {
        return page(head, empty(t("up_next.empty")));
    }
    let tracks = Arc::clone(&app.memo.get(app.revision, "queue", || {
        Arc::new(app.queue.tracks().cloned().collect::<Vec<Track>>())
    }));
    let current = app.queue.index();
    let cx = row_context(app, emit);
    let emit = emit.clone();
    let len = tracks.len();
    page(
        head,
        virtual_list(app, 0, len, move |i| {
            let track = &tracks[i];
            let mut name = line(romaji::title(track));
            if i == current {
                name = name
                    .foreground(ThemeBrush::AccentText)
                    .font_weight(FontWeight::SEMI_BOLD);
            }
            let remove: View = if i == current {
                Border::new()
                    .width(36.0)
                    .content(
                        Border::new()
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .content(bars(&cx.sounding)),
                    )
                    .into()
            } else {
                icon_button(
                    "\u{E711}",
                    t("common.action.remove"),
                    send(&emit, Message::RemoveQueued(i)),
                )
            };
            let row = card_row(
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(10.0)
                    .children((
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .padding(Thickness::new(12.0, 8.0, 12.0, 8.0))
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .on_click(send(&emit, Message::JumpTo(i)))
                            .content(StackPanel::new().children((
                                name,
                                artist_links(
                                    &emit,
                                    track.server,
                                    &track.artist_refs(),
                                    12.0,
                                    0.6,
                                    60,
                                ),
                            ))),
                        Border::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(storage_mark(&cx, track)),
                        Border::new()
                            .grid_column(2)
                            .vertical_alignment(VerticalAlignment::Center)
                            .padding(Thickness::new(0.0, 0.0, 8.0, 0.0))
                            .content(remove),
                    )),
            );
            Border::new()
                .content(row)
                .menu(track_menu(&cx, track, i, false))
        }),
    )
}

/// The queues that were replaced lately; a click brings one back.
pub fn history(app: &VeloSonic, emit: &Emit) -> View {
    let mut clear = Action::labeled(
        "\u{E74D}",
        t("common.action.clear"),
        Message::ForgetQueue(None),
    );
    clear.enabled = !app.queue_history.is_empty();
    let head = header(t("queue_history.title"), vec![clear.view(emit)]);
    if app.queue_history.is_empty() {
        return page(head, empty(t("queue_history.empty")));
    }
    let rows: Vec<_> = app
        .queue_history
        .iter()
        .map(|saved| {
            let art = saved.cover.as_ref();
            let count = tf(
                "queue_history.songs_count %lld",
                &[&saved.songs.len().to_string()],
            );
            let (name, detail) = match &saved.origin {
                Some(Origin::Album(name)) => {
                    (name, format!("{} · {count}", t("common.label.album")))
                }
                Some(Origin::Playlist(name)) => {
                    (name, format!("{} · {count}", t("common.label.playlist")))
                }
                None => (&saved.title, count),
            };
            (
                art.and_then(|(server, id)| app.cover(*server, Some(id))),
                name.clone(),
                detail,
                saved.saved_at,
            )
        })
        .collect();
    let emit = emit.clone();
    page(
        head,
        virtual_list(app, 0, rows.len(), move |i| {
            let (art, name, detail, saved_at) = &rows[i];
            let content = Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(12.0)
                .children((
                    cover(art.clone(), 44.0),
                    StackPanel::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((line(name).font_weight(FontWeight::SEMI_BOLD), dim(detail))),
                    dim(crate::dates::moment_text(1000 * *saved_at))
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center),
                    Border::new()
                        .grid_column(3)
                        .vertical_alignment(VerticalAlignment::Center)
                        .content(icon_button(
                            "\u{E711}",
                            t("common.action.remove"),
                            send(&emit, Message::ForgetQueue(Some(i))),
                        )),
                ));
            clickable_row(content, send(&emit, Message::RestoreQueue(i)))
        }),
    )
}
