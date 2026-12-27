//! Draws the lyrics with Direct2D, with the values of the iOS app: the lines around the one
//! being sung fade, shrink and blur with distance, the words fill up with sparks at the edge,
//! and the badges above are pills, the Radiant Lyrics one with a glint running over it.
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::time::{Duration, Instant};

use velosonic_core::l10n::t;
use velosonic_core::log;
use velosonic_core::lyrics::{Line, Lyrics};
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::lyrics::LyricsInput;
use crate::composition::Layer;
use crate::state::LyricsOrigin;

/// Height of the strip the badges sit in.
pub const BADGES_HEIGHT: f64 = 52.0;
const SIZE: f32 = 26.0;
const LINE_GAP: f32 = 22.0;
/// Text size and line spacing of lyrics without timing.
const PLAIN_SIZE: f32 = 17.0;
const PLAIN_GAP: f32 = 6.0;
const PLAIN_PADDING: (f32, f32) = (24.0, 40.0);
/// Room above the first and below the last line.
const HEAD: f32 = 80.0;
const TAIL: f32 = 200.0;
/// Keeps the glyphs and the 1.05 bloom inside the panel.
const MARGIN: f32 = 18.0;
/// The player reports its position four times a second; never run further ahead than this.
const AHEAD: f64 = 0.5;
const MIN_FRAME: Duration = Duration::from_millis(12);
/// How often the glint moves; it needs no frame clock for that.
const GLINT_STEP: Duration = Duration::from_millis(28);
/// How long the lyrics stay where the user scrolled them.
const MANUAL: Duration = Duration::from_secs(3);
/// Sparks fly this far above and below their line.
const SPARK_ROOM: f32 = 48.0;
/// The glint crosses the Radiant pill in `SWEEP` seconds, once every `CYCLE`.
const CYCLE: f64 = 6.3;
const SWEEP: f64 = 1.3;

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn white(a: f32) -> D2D1_COLOR_F {
    color(1.0, 1.0, 1.0, a)
}

/// Text and surfaces: white on the dark theme, black on the light one.
fn ink(dark: bool, a: f32) -> D2D1_COLOR_F {
    let v = if dark { 1.0 } else { 0.0 };
    color(v, v, v, a)
}

/// The small signs in the pills, drawn so that they stay readable at this size.
#[derive(Clone, Copy)]
enum Icon {
    Sparkle,
    Server,
    Note,
    Waveform,
    Lines,
    Page,
}

/// Width and height of an icon, and the gap to its text.
const ICON: f32 = 12.0;
const ICON_GAP: f32 = 5.0;

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

const EVERYWHERE: D2D_RECT_F = D2D_RECT_F {
    left: -1.0e6,
    top: -1.0e6,
    right: 1.0e6,
    bottom: 1.0e6,
};

fn translation(x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: x,
        M32: y,
    }
}

/// Scales around `(x, y)` in the text's own space, then moves it to `(left, top)`.
fn placed(scale: f32, x: f32, y: f32, left: f32, top: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: left + x * (1.0 - scale),
        M32: top + y * (1.0 - scale),
    }
}

/// Opacity, size and blur of a line that is `distance` lines from the one being sung.
fn style(distance: usize) -> (f32, f32, f32) {
    match distance {
        0 => (1.0, 1.0, 0.0),
        1 => (0.55, 0.97, 0.0),
        2 => (0.35, 0.93, 0.5),
        _ => (0.22, 0.90, 1.5),
    }
}

/// A damped spring as SwiftUI describes one: how long it takes and how much it overshoots.
#[derive(Clone, Copy, Default)]
struct Spring {
    value: f32,
    speed: f32,
}

impl Spring {
    fn at(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    /// `false` once it rests on `target`.
    fn step(&mut self, target: f32, response: f32, damping: f32, dt: f32) -> bool {
        // Positions are in pixels, everything else is a factor.
        let near = if target.abs() > 2.0 { 0.1 } else { 0.0005 };
        if (self.value - target).abs() < near && self.speed.abs() < near * 10.0 {
            (self.value, self.speed) = (target, 0.0);
            return false;
        }
        let stiffness = (std::f32::consts::TAU / response).powi(2);
        let friction = 2.0 * damping * stiffness.sqrt();
        // Small steps keep it stable when a frame is late.
        let steps = (dt / 0.004).ceil().max(1.0);
        for _ in 0..steps as u32 {
            let h = dt / steps;
            self.speed += (stiffness * (target - self.value) - friction * self.speed) * h;
            self.value += self.speed * h;
        }
        true
    }
}

/// One word or syllable of a line.
struct Piece {
    /// UTF-16 positions in the line's text.
    text: Range<u32>,
    word: usize,
}

struct Row {
    layout: IDWriteTextLayout,
    pieces: Vec<Piece>,
    top: f32,
    height: f32,
    right_to_left: bool,
    opacity: Spring,
    scale: Spring,
    blur: Spring,
    /// The unsharp copy is recorded once.
    recorded: Option<ID2D1CommandList>,
}

struct Badge {
    caption: Option<IDWriteTextLayout>,
    label: IDWriteTextLayout,
    label_width: f32,
    icon: Icon,
    x: f32,
    width: f32,
    radiant: bool,
}

pub fn right_to_left(text: &[u16]) -> bool {
    text.iter()
        .any(|&c| matches!(c, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

fn pixels((width, height, scale): (f32, f32, f32)) -> (u32, u32) {
    let pixels = |v: f32| (v * scale).round().max(1.0) as u32;
    (pixels(width), pixels(height))
}

/// One visual of the pane and the picture it shows.
struct Sheet {
    /// What XAML shows.
    layer: Layer,
    /// Keeps the last picture, so that only changed parts have to be drawn again.
    frame: ID2D1Bitmap1,
    pixels: (u32, u32),
}

/// Everything tied to the graphics device.
struct Canvas {
    lines: Sheet,
    badges: Sheet,
    scale: f32,
    context: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    blur: ID2D1Effect,
    fade: ID2D1LinearGradientBrush,
    plain_fade: ID2D1LinearGradientBrush,
    purple: ID2D1LinearGradientBrush,
    glint: ID2D1LinearGradientBrush,
    glow: ID2D1RadialGradientBrush,
    factory: ID2D1Factory1,
}

/// Sizes in XAML units of the two sheets.
fn sheets((width, height, _): (f32, f32, f32)) -> [(f32, f32); 2] {
    [(width, height.max(1.0)), (width, BADGES_HEIGHT as f32)]
}

impl Canvas {
    fn new(compositor: &windows_core::IUnknown, size: (f32, f32, f32)) -> Result<Self> {
        let scale = size.2;
        unsafe {
            let device = |driver| {
                let mut device = None;
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .map(|()| device)
            };
            let device = device(D3D_DRIVER_TYPE_HARDWARE)
                .or_else(|_| device(D3D_DRIVER_TYPE_WARP))?
                .ok_or_else(windows::core::Error::empty)?;
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let context = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let gradient = |stops: &[(f32, D2D1_COLOR_F)]| {
                let stops: Vec<D2D1_GRADIENT_STOP> = stops
                    .iter()
                    .map(|&(position, color)| D2D1_GRADIENT_STOP { position, color })
                    .collect();
                context.CreateGradientStopCollection(
                    &stops,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_BUFFER_PRECISION_8BPC_UNORM,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                )
            };
            let linear = |stops: &[(f32, D2D1_COLOR_F)]| {
                context.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default(),
                    None,
                    &gradient(stops)?,
                )
            };
            // The lines fade out towards the top and the bottom.
            let fading = |top, bottom| {
                linear(&[
                    (0.0, white(0.0)),
                    (top, white(1.0)),
                    (bottom, white(1.0)),
                    (1.0, white(0.0)),
                ])
            };
            let fade = fading(0.12, 0.85)?;
            let plain_fade = fading(0.10, 0.88)?;
            let purple = linear(&[
                (0.0, color(0.69, 0.32, 0.87, 0.55)),
                (1.0, color(0.35, 0.34, 0.84, 0.35)),
            ])?;
            let glint = linear(&[(0.0, white(0.0)), (0.5, white(0.8)), (1.0, white(0.0))])?;
            let glow = context.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    radiusX: 1.0,
                    radiusY: 1.0,
                    ..Default::default()
                },
                None,
                &gradient(&[
                    (0.0, color(1.0, 0.93, 0.6, 0.95)),
                    (0.45, color(1.0, 0.93, 0.6, 0.45)),
                    (1.0, color(1.0, 0.93, 0.6, 0.0)),
                ])?,
            )?;
            let [lines, badges] = sheets(size);
            Ok(Self {
                lines: Self::sheet(compositor, &d2d, &context, lines, scale)?,
                badges: Self::sheet(compositor, &d2d, &context, badges, scale)?,
                scale,
                brush: context.CreateSolidColorBrush(&white(1.0), None)?,
                blur: context.CreateEffect(&CLSID_D2D1GaussianBlur)?,
                context,
                fade,
                plain_fade,
                purple,
                glint,
                glow,
                factory,
            })
        }
    }

    fn sheet(
        compositor: &windows_core::IUnknown,
        device: &ID2D1Device,
        context: &ID2D1DeviceContext,
        (width, height): (f32, f32),
        scale: f32,
    ) -> Result<Sheet> {
        let pixels = pixels((width, height, scale));
        let layer = Layer::new(compositor, device.as_raw(), pixels)
            .map_err(|_| windows::core::Error::empty())?;
        layer.resize(f64::from(width), f64::from(height));
        Ok(Sheet {
            layer,
            frame: Self::bitmap(context, pixels, scale)?,
            pixels,
        })
    }

    fn bitmap(
        context: &ID2D1DeviceContext,
        (width, height): (u32, u32),
        scale: f32,
    ) -> Result<ID2D1Bitmap1> {
        unsafe {
            context.CreateBitmap(
                D2D_SIZE_U { width, height },
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0 * scale,
                    dpiY: 96.0 * scale,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    colorContext: ManuallyDrop::new(None),
                },
            )
        }
    }

    fn resize(&mut self, size: (f32, f32, f32)) -> Result<()> {
        let scale = size.2;
        let context = self.context.clone();
        unsafe {
            context.SetTarget(None);
            context.SetDpi(96.0 * scale, 96.0 * scale);
        }
        for (sheet, (width, height)) in [&mut self.lines, &mut self.badges]
            .into_iter()
            .zip(sheets(size))
        {
            sheet.pixels = pixels((width, height, scale));
            sheet
                .layer
                .resize_surface(sheet.pixels)
                .map_err(|_| windows::core::Error::empty())?;
            sheet.layer.resize(f64::from(width), f64::from(height));
            sheet.frame = Self::bitmap(&context, sheet.pixels, scale)?;
        }
        self.scale = scale;
        Ok(())
    }

    /// The whole pixels `area` touches.
    fn part(&self, sheet: &Sheet, area: D2D_RECT_F) -> [i32; 4] {
        let low = |v: f32, max: u32| ((v * self.scale).floor().max(0.0) as i32).min(max as i32);
        let high = |v: f32, max: u32| ((v * self.scale).ceil().max(0.0) as i32).min(max as i32);
        [
            low(area.left, sheet.pixels.0),
            low(area.top, sheet.pixels.1),
            high(area.right, sheet.pixels.0),
            high(area.bottom, sheet.pixels.1),
        ]
    }

    /// Draws `area` of the sheet anew and hands it to the layer.
    fn paint(&self, sheet: &Sheet, area: D2D_RECT_F, inside: impl FnOnce()) -> Result<()> {
        let part = self.part(sheet, area);
        if part[2] <= part[0] || part[3] <= part[1] {
            return Ok(());
        }
        let area = rect(
            part[0] as f32 / self.scale,
            part[1] as f32 / self.scale,
            part[2] as f32 / self.scale,
            part[3] as f32 / self.scale,
        );
        let context = &self.context;
        unsafe {
            context.SetTarget(&sheet.frame);
            context.BeginDraw();
            context.SetTransform(&translation(0.0, 0.0));
            context.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            context.Clear(Some(&white(0.0)));
            inside();
            context.SetTransform(&translation(0.0, 0.0));
            context.PopAxisAlignedClip();
            context.EndDraw(None, None)?;
        }
        let failed = |_| windows::core::Error::empty();
        let interface =
            windows_core::GUID::from_u128(<ID2D1DeviceContext as Interface>::IID.to_u128());
        let (target, offset) = sheet.layer.begin(&interface, part).map_err(failed)?;
        unsafe {
            // SAFETY: the surface hands out an owned context of the asked for interface.
            let target = ID2D1DeviceContext::from_raw(target);
            target.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            target.DrawImage(
                &sheet.frame,
                Some(&point(
                    offset[0] as f32 / self.scale,
                    offset[1] as f32 / self.scale,
                )),
                Some(&area),
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_COMPOSITE_MODE_SOURCE_COPY,
            );
        }
        sheet.layer.end().map_err(failed)
    }

    fn solid(&self, color: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color) };
        &self.brush
    }

    /// Draws `inside` at the given opacity, cut to `mask` or faded by `fade`.
    fn layer(
        &self,
        bounds: D2D_RECT_F,
        mask: Option<&ID2D1Geometry>,
        fade: Option<&ID2D1Brush>,
        opacity: f32,
        inside: impl FnOnce(),
    ) {
        let parameters = D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds,
            geometricMask: ManuallyDrop::new(mask.cloned()),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: translation(0.0, 0.0),
            opacity,
            opacityBrush: ManuallyDrop::new(fade.cloned()),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.context.PushLayer(&parameters, None);
            inside();
            self.context.PopLayer();
        }
        drop(ManuallyDrop::into_inner(parameters.geometricMask));
        drop(ManuallyDrop::into_inner(parameters.opacityBrush));
    }
}

struct Text {
    factory: IDWriteFactory,
    line: IDWriteTextFormat,
    plain: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    label: IDWriteTextFormat,
}

impl Text {
    fn new() -> Result<Self> {
        // The text size from the Windows accessibility settings.
        let size = UISettings::new()
            .and_then(|s| s.TextScaleFactor())
            .unwrap_or(1.0) as f32;
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |weight, size: f32| {
                factory.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )
            };
            Ok(Self {
                line: format(DWRITE_FONT_WEIGHT_BOLD, SIZE * size)?,
                plain: format(DWRITE_FONT_WEIGHT_NORMAL, PLAIN_SIZE * size)?,
                caption: format(DWRITE_FONT_WEIGHT_SEMI_BOLD, 9.0 * size)?,
                label: format(DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0 * size)?,
                factory,
            })
        }
    }

    fn layout(
        &self,
        text: &[u16],
        format: &IDWriteTextFormat,
        width: f32,
    ) -> Option<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
        unsafe {
            let layout = self
                .factory
                .CreateTextLayout(text, format, width, 10_000.0)
                .ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics).ok()?;
            Some((layout, metrics))
        }
    }

    /// The same text and wrapping whether the line is being sung or not.
    fn row(&self, line: &Line, width: f32) -> Option<Row> {
        let mut text: Vec<u16> = Vec::new();
        let mut pieces = Vec::new();
        for (i, word) in line.words.iter().enumerate() {
            let start = text.len() as u32;
            text.extend(word.text.encode_utf16());
            pieces.push(Piece {
                text: start..text.len() as u32,
                word: i,
            });
            if word.space_after {
                text.push(u16::from(b' '));
            }
        }
        if line.words.is_empty() {
            text = line.text.encode_utf16().collect();
        }
        let right_to_left = right_to_left(&text);
        let (layout, mut metrics) = self.layout(&text, &self.line, width)?;
        if right_to_left {
            unsafe {
                layout
                    .SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)
                    .ok()?;
                layout.GetMetrics(&mut metrics).ok()?;
            }
        }
        Some(Row {
            layout,
            pieces,
            top: 0.0,
            // An empty line is a short pause between verses.
            height: if text.is_empty() { 6.0 } else { metrics.height },
            right_to_left,
            opacity: Spring::default(),
            scale: Spring::default(),
            blur: Spring::default(),
            recorded: None,
        })
    }

    /// Lyrics without timing as one text, and how high it is.
    fn page(&self, lyrics: &Lyrics, width: f32) -> Option<(IDWriteTextLayout, f32)> {
        let text = lyrics
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text: Vec<u16> = text.encode_utf16().collect();
        let (layout, mut metrics) = self.layout(
            &text,
            &self.plain,
            (width - 2.0 * PLAIN_PADDING.0).max(50.0),
        )?;
        unsafe {
            if right_to_left(&text) {
                layout
                    .SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)
                    .ok()?;
            }
            // Segoe UI is a third higher than its size.
            let height = self.plain.GetFontSize() * 1.33;
            layout
                .SetLineSpacing(
                    DWRITE_LINE_SPACING_METHOD_UNIFORM,
                    height + PLAIN_GAP,
                    height * 0.81,
                )
                .ok()?;
            layout.GetMetrics(&mut metrics).ok()?;
        }
        Some((layout, metrics.height))
    }

    /// The pills: where the lyrics come from, how they are timed, and whether by AI.
    fn badges(&self, input: &LyricsInput, width: f32) -> Vec<Badge> {
        let lyrics = &input.lyrics;
        let source = match input.origin {
            Some(LyricsOrigin::Radiant) => (Icon::Sparkle, t("player.lyrics.badge.radiant")),
            Some(LyricsOrigin::Server) => (Icon::Server, t("player.lyrics.badge.source_server")),
            Some(LyricsOrigin::Lrclib) => (Icon::Note, t("player.lyrics.badge.source_lrclib")),
            Some(LyricsOrigin::Local) => (Icon::Page, t("player.lyrics.badge.source_local")),
            None => return Vec::new(),
        };
        let mode = if lyrics.lines.iter().any(|l| !l.words.is_empty()) {
            (Icon::Waveform, t("player.lyrics.badge.word_by_word"))
        } else if lyrics.synced {
            (Icon::Lines, t("player.lyrics.badge.line_by_line"))
        } else {
            (Icon::Page, t("player.lyrics.badge.plain"))
        };
        let source_caption = t("player.lyrics.badge.source_caption");
        let mode_caption = t("player.lyrics.badge.mode_caption");
        let mut wanted = vec![(Some(source_caption), source), (Some(mode_caption), mode)];
        if lyrics.synthesized {
            wanted.push((None, (Icon::Sparkle, t("settings.lyrics.ai_synthesize"))));
        }
        let make = |text: &str, format| {
            let text: Vec<u16> = text.encode_utf16().collect();
            self.layout(&text, format, 1000.0)
        };
        let mut badges: Vec<Badge> = wanted
            .into_iter()
            .filter_map(|(caption, (icon, label))| {
                let (label, metrics) = make(label, &self.label)?;
                let label_width = metrics.width;
                let mut inner = ICON + ICON_GAP + label_width;
                let caption = caption.and_then(|c| make(c, &self.caption));
                if let Some((_, metrics)) = &caption {
                    inner = inner.max(metrics.width);
                }
                let width = inner + 24.0;
                // Each text is centered in the pill.
                if let Some((layout, _)) = &caption {
                    unsafe {
                        _ = layout.SetMaxWidth(width);
                        _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                }
                Some(Badge {
                    caption: caption.map(|c| c.0),
                    label,
                    label_width,
                    icon,
                    x: 0.0,
                    width,
                    radiant: false,
                })
            })
            .collect();
        if let Some(first) = badges.first_mut() {
            first.radiant = input.origin == Some(LyricsOrigin::Radiant);
        }
        let total: f32 = badges.iter().map(|b| b.width + 6.0).sum::<f32>() - 6.0;
        let mut x = ((width - total) / 2.0).max(0.0);
        for badge in &mut badges {
            badge.x = x;
            x += badge.width + 6.0;
        }
        badges
    }
}

/// When the next picture is due.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Next {
    /// With the display: something is moving.
    Frame,
    After(Duration),
    /// Only when something is changed from outside.
    Idle,
}

pub struct Scene {
    input: LyricsInput,
    /// Seconds into the song when `since` was taken.
    anchor: f64,
    since: Instant,
    started: Instant,
    last_frame: Instant,
    text: Option<Text>,
    canvas: Option<Canvas>,
    compositor: Option<windows_core::IUnknown>,
    new_visuals: bool,
    /// Size of the lines' sheet in XAML units and the display scale.
    size: (f32, f32, f32),
    rows: Vec<Row>,
    /// Lyrics without timing, and the height of that text.
    page: Option<(IDWriteTextLayout, f32)>,
    badges: Vec<Badge>,
    scroll: Spring,
    /// Where `scroll` is heading.
    target: f32,
    /// The offset of the `ScrollView` that lies over the lines.
    view: f32,
    /// The offset it was last told to go to, and when.
    asked: Option<(f32, Instant)>,
    request: Option<f32>,
    /// Until then the user's scrolling counts, not the song.
    manual: Option<Instant>,
    scrolled_at: Instant,
    /// The view reports odd offsets while its content changes.
    settled_at: Instant,
    pressed: Option<(f64, f64)>,
    bloom: Spring,
    active: Option<usize>,
    /// Lines must be laid out again.
    stale: bool,
    /// Everything has to be drawn again.
    dirty: bool,
    badges_dirty: bool,
    /// The next layout jumps to its place instead of moving there.
    jump: bool,
    glinting: bool,
    /// Whether the last tick moved something.
    moved: bool,
    /// How far the line being sung was filled when last drawn.
    fill: u32,
    /// Line and word last written to the log.
    logged: Option<(usize, usize)>,
    /// What the last tick asked for.
    next: Next,
    /// The content height the component knows.
    shown: f32,
}

impl Scene {
    pub fn new(input: LyricsInput) -> Self {
        let now = Instant::now();
        Self {
            anchor: input.position,
            input,
            since: now,
            started: now,
            last_frame: now - MIN_FRAME,
            text: Text::new().ok(),
            canvas: None,
            compositor: None,
            new_visuals: false,
            size: (0.0, 0.0, 1.0),
            rows: Vec::new(),
            page: None,
            badges: Vec::new(),
            scroll: Spring::default(),
            target: 0.0,
            view: 0.0,
            asked: None,
            request: None,
            manual: None,
            scrolled_at: now,
            settled_at: now,
            pressed: None,
            bloom: Spring::at(1.0),
            active: None,
            stale: true,
            dirty: true,
            badges_dirty: true,
            jump: true,
            glinting: false,
            moved: false,
            fill: 0,
            logged: None,
            next: Next::Idle,
            shown: 0.0,
        }
    }

    fn position(&self) -> f64 {
        if self.input.playing {
            self.anchor + self.since.elapsed().as_secs_f64().min(AHEAD)
        } else {
            self.anchor
        }
    }

    fn position_ms(&self) -> u64 {
        (self.position() * 1000.0).max(0.0) as u64
    }

    pub fn update(&mut self, input: LyricsInput) {
        if input.position != self.input.position || input.playing != self.input.playing {
            let predicted = self.position();
            // Reports jitter a little; only a real seek may move the words backwards.
            let behind = predicted - input.position;
            self.anchor = if input.playing && behind > 0.0 && behind < 0.3 {
                (predicted + input.position) / 2.0
            } else {
                input.position
            };
            self.since = Instant::now();
        }
        let old = &self.input;
        let new_lyrics = !std::sync::Arc::ptr_eq(&input.lyrics, &old.lyrics);
        if new_lyrics {
            self.jump = true;
            self.manual = None;
        }
        self.stale |= new_lyrics || input.width != old.width || input.origin != old.origin;
        if input.dark != old.dark || input.sparkles != old.sparkles || input.playing != old.playing
        {
            self.dirty = true;
            self.badges_dirty = true;
        }
        self.input = input;
    }

    pub fn resize(&mut self, width: f64, height: f64, scale: f32) {
        let size = (width as f32, height as f32, scale.max(0.5));
        if size == self.size || width < 1.0 || height < 1.0 {
            return;
        }
        self.stale |= size.0 != self.size.0;
        self.size = size;
        self.dirty = true;
        self.badges_dirty = true;
        self.settled_at = Instant::now();
        if let Some(canvas) = &mut self.canvas {
            // Recorded text belongs to the old target's resolution.
            self.rows.iter_mut().for_each(|r| r.recorded = None);
            if canvas.resize(size).is_err() {
                self.canvas = None;
            }
        }
    }

    pub fn attach(&mut self, compositor: windows_core::IUnknown) {
        self.compositor = Some(compositor);
    }

    /// The visuals for the lines and the badges, after they were made.
    #[allow(clippy::type_complexity)]
    pub fn take_new_visuals(
        &mut self,
    ) -> Option<(
        Option<windows_core::IUnknown>,
        Option<windows_core::IUnknown>,
    )> {
        if !std::mem::take(&mut self.new_visuals) {
            return None;
        }
        let canvas = self.canvas.as_ref()?;
        Some((canvas.lines.layer.visual(), canvas.badges.layer.visual()))
    }

    /// How high the text is that the `ScrollView` scrolls through.
    pub fn content_height(&self) -> f32 {
        let height = match (&self.page, self.rows.last()) {
            (Some((_, height)), _) => height + 2.0 * PLAIN_PADDING.1,
            (None, Some(last)) => HEAD + last.top + last.height + TAIL,
            (None, None) => 0.0,
        };
        height.ceil()
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height() - self.size.1).max(0.0)
    }

    /// Where the `ScrollView` should go, so that the wheel continues from what is shown.
    pub fn take_scroll_request(&mut self) -> Option<f32> {
        self.request.take()
    }

    /// The `ScrollView` reports its offset.
    pub fn scrolled(&mut self, offset: f64) {
        let offset = offset as f32;
        let delta = offset - std::mem::replace(&mut self.view, offset);
        let ours = self
            .asked
            .is_some_and(|(asked, _)| (offset - asked).abs() < 1.5);
        let now = Instant::now();
        if ours || delta.abs() < 1.0 || now - self.settled_at < Duration::from_millis(300) {
            return;
        }
        self.asked = None;
        self.manual = Some(now + MANUAL);
        self.scrolled_at = now;
        self.scroll = Spring::at((self.scroll.value + delta).clamp(0.0, self.max_scroll()));
        self.target = self.scroll.value;
        self.dirty = true;
    }

    pub fn press(&mut self, x: f64, y: f64) {
        self.pressed = Some((x, y));
    }

    /// The end of a click; returns where to jump in the song, in seconds.
    pub fn release(&mut self, x: f64, y: f64) -> Option<f64> {
        let (from_x, from_y) = self.pressed.take()?;
        if (x - from_x).abs() + (y - from_y).abs() > 8.0 {
            return None;
        }
        let start = self.time_at(x as f32, y as f32)?;
        self.manual = None;
        // The song is there at once; the player reports it a moment later.
        self.anchor = start as f64 / 1000.0;
        self.since = Instant::now();
        // Even a click on the line being sung brings the view back to it.
        self.active = None;
        self.dirty = true;
        Some(start as f64 / 1000.0)
    }

    /// The start of the word or else the line at this place of the pane.
    fn time_at(&self, x: f32, y: f32) -> Option<u64> {
        let y = y + self.scroll.value - HEAD;
        let (i, row) =
            self.rows.iter().enumerate().find(|(_, r)| {
                y >= r.top - LINE_GAP / 2.0 && y < r.top + r.height + LINE_GAP / 2.0
            })?;
        let line = &self.input.lyrics.lines[i];
        if line.text.trim().is_empty() && line.words.is_empty() {
            return None;
        }
        let scale = row.scale.value.max(0.5);
        let pivot = if row.right_to_left {
            unsafe { row.layout.GetMaxWidth() }
        } else {
            0.0
        };
        let local_x = (x - MARGIN - pivot * (1.0 - scale)) / scale;
        let local_y = (y - row.top - row.height / 2.0 * (1.0 - scale)) / scale;
        let mut inside = windows::core::BOOL::default();
        let mut trailing = windows::core::BOOL::default();
        let mut found = DWRITE_HIT_TEST_METRICS::default();
        let hit = unsafe {
            row.layout
                .HitTestPoint(local_x, local_y, &mut trailing, &mut inside, &mut found)
        };
        let word = (hit.is_ok() && inside.as_bool())
            .then(|| {
                row.pieces
                    .iter()
                    .rfind(|p| p.text.start <= found.textPosition)
            })
            .flatten()
            .map(|piece| {
                // Syllables of one word belong together.
                let mut first = piece.word;
                while first > 0 && !line.words[first - 1].space_after {
                    first -= 1;
                }
                line.words[first].start_ms
            });
        word.or(line.start_ms)
    }

    /// The content height, noted as seen by the component.
    pub fn shown_height(&mut self) -> f32 {
        self.shown = self.content_height();
        self.shown
    }

    /// Whether a tick on the frame clock left something for the component to do.
    pub fn needs_component(&self, next: Option<Next>) -> bool {
        next.is_some_and(|n| n != Next::Frame)
            || self.request.is_some()
            || self.shown != self.content_height()
    }

    /// Whether the last tick wanted the frame clock.
    pub fn wants_frames(&self) -> bool {
        self.next == Next::Frame
    }

    /// Draws what is due; `None` if it is too soon for another picture, else when to call
    /// again.
    pub fn tick(&mut self) -> Option<Next> {
        let now = Instant::now();
        // Fast displays would otherwise redraw everything far more often than it shows.
        if now - self.last_frame < MIN_FRAME {
            return None;
        }
        self.next = self.draw_due(now);
        Some(self.next)
    }

    fn draw_due(&mut self, now: Instant) -> Next {
        if self.size.0 < 1.0 {
            return Next::Idle;
        }
        if self.canvas.is_none() {
            let Some(compositor) = &self.compositor else {
                return Next::Idle;
            };
            let Ok(canvas) = Canvas::new(compositor, self.size) else {
                return Next::After(Duration::from_secs(1));
            };
            self.new_visuals = true;
            self.canvas = Some(canvas);
            self.rows.iter_mut().for_each(|r| r.recorded = None);
            self.dirty = true;
            self.badges_dirty = true;
        }
        let dt = (now - self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        if self.stale {
            self.lay_out();
        }
        let moving = self.animate(dt);
        self.follow_with_view(now, moving);

        let radiant = self.badges.iter().any(|b| b.radiant);
        let phase = self.started.elapsed().as_secs_f64() % CYCLE;
        let glinting = radiant && phase < SWEEP;
        // One more picture after the glint takes it away again.
        let glint_changed = glinting || self.glinting;
        self.glinting = glinting;

        // The line being sung, if it is timed word by word.
        let position = self.position_ms();
        let singing = self
            .active
            .filter(|&i| i < self.rows.len() && !self.input.lyrics.lines[i].words.is_empty());
        if self.input.origin == Some(LyricsOrigin::Radiant) && log::radiant_timing() {
            let word = singing.and_then(|i| {
                let words = &self.input.lyrics.lines[i].words;
                Some((i, words.iter().rposition(|w| w.start_ms <= position)?))
            });
            if word != self.logged
                && let Some((i, k)) = word
            {
                let word = &self.input.lyrics.lines[i].words[k];
                log::write(|| {
                    let (at, text) = (word.start_ms, &word.text);
                    format!("[Radiant] {position} ms: line {i}, word {k} {text:?} (from {at} ms)")
                });
            }
            self.logged = word;
        }
        let fill = singing.map_or(0, |i| {
            let words = &self.input.lyrics.lines[i].words;
            (words.iter().map(|w| w.sung(position)).sum::<f64>() * 2000.0) as u32
        });
        let sparkling = self.input.sparkles
            && singing.is_some_and(|i| {
                self.input.lyrics.lines[i]
                    .words
                    .iter()
                    .any(|w| (0.02..0.98).contains(&w.sung(position)))
            });
        // A spring jumps onto its goal in the step that reports rest, so draw that too.
        let full = moving || std::mem::replace(&mut self.moved, moving) || self.dirty;
        let part =
            !full && singing.is_some() && (fill != self.fill || (sparkling && self.input.playing));
        self.fill = fill;
        let badges = self.badges_dirty || glint_changed;
        self.dirty = false;
        self.badges_dirty = false;

        let drawn = self.draw(full, part, badges);
        if drawn.is_err() {
            // The device is gone, for instance after a driver update: start over.
            self.canvas = None;
            return Next::After(Duration::from_millis(100));
        }

        if moving || (singing.is_some() && self.input.playing) {
            return Next::Frame;
        }
        // Sleep until the next thing that changes on its own.
        let mut wait: Option<Duration> = None;
        let mut within = |d: Duration| wait = Some(wait.map_or(d, |w| w.min(d)));
        if radiant {
            within(if phase < SWEEP {
                GLINT_STEP
            } else {
                Duration::from_secs_f64(CYCLE - phase)
            });
        }
        if self.input.playing && self.input.lyrics.synced {
            let next = self.input.lyrics.lines.iter().filter_map(|l| l.start_ms);
            if let Some(next) = next.filter(|&s| s > position).min() {
                within(Duration::from_millis(next - position));
            }
        }
        // The view still has to be brought to what is shown.
        if (self.view - self.scroll.value.clamp(0.0, self.max_scroll())).abs() > 1.5 {
            within(Duration::from_millis(600));
        }
        wait.map_or(Next::Idle, |d| {
            Next::After(d.max(Duration::from_millis(10)))
        })
    }

    fn follow_with_view(&mut self, now: Instant, moving: bool) {
        // Never pull the view while the user is at it.
        if now - self.scrolled_at < Duration::from_millis(500) {
            return;
        }
        let max = self.max_scroll();
        // While following, the view goes straight to where the spring is heading.
        let wanted = if moving {
            self.target
        } else {
            self.scroll.value
        }
        .clamp(0.0, max);
        let asked_lately = self.asked.is_some_and(|(asked, at)| {
            (asked - wanted).abs() < 1.5 && now - at < Duration::from_millis(500)
        });
        if (self.view - wanted).abs() > 1.5 && !asked_lately {
            self.asked = Some((wanted, now));
            self.request = Some(wanted);
        }
    }

    fn lay_out(&mut self) {
        self.stale = false;
        self.rows.clear();
        self.page = None;
        self.badges.clear();
        self.active = None;
        self.dirty = true;
        self.badges_dirty = true;
        self.settled_at = Instant::now();
        let Some(text) = &self.text else { return };
        let (width, ..) = self.size;
        self.badges = text.badges(&self.input, width);
        if !self.input.lyrics.synced {
            self.page = text.page(&self.input.lyrics, width);
            return;
        }
        let mut top = 0.0;
        for line in &self.input.lyrics.lines {
            let Some(mut row) = text.row(line, (width - 2.0 * MARGIN).max(50.0) / 1.02) else {
                // Keeps the rows in step with the lines.
                if let Some(mut row) = text.row(&Line::default(), 50.0) {
                    row.top = top;
                    self.rows.push(row);
                }
                continue;
            };
            row.top = top;
            top += row.height + LINE_GAP;
            self.rows.push(row);
        }
    }

    /// Moves everything towards where it belongs; `true` while something still moves.
    fn animate(&mut self, dt: f32) -> bool {
        // Before the first line is sung, that line is the one to look at.
        let active = self
            .input
            .lyrics
            .active_line(self.position_ms())
            .or_else(|| self.input.lyrics.synced.then_some(0))
            .filter(|&i| i < self.rows.len());
        let changed = active != self.active;
        if changed {
            self.active = active;
            if active.is_some() && !self.jump {
                self.bloom.value = 1.05;
            }
        }
        // As on iOS: after scrolling by hand, the next new line brings the view back.
        let manual = self.manual.is_some_and(|until| Instant::now() < until);
        if (changed && !manual) || self.jump {
            let area = self.size.1;
            self.target = active.and_then(|i| self.rows.get(i)).map_or(0.0, |row| {
                let center = HEAD + row.top + row.height / 2.0;
                (center - area / 2.0).clamp(0.0, self.max_scroll())
            });
        }
        let mut moving = changed;
        if self.jump {
            self.scroll = Spring::at(self.target);
        }
        moving |= self.scroll.step(self.target, 0.6, 0.85, dt);
        moving |= self.bloom.step(1.0, 0.45, 0.7, dt);
        for (i, row) in self.rows.iter_mut().enumerate() {
            let distance = active.map_or(i + 1, |a| a.abs_diff(i));
            let (opacity, scale, blur) = style(distance);
            if self.jump {
                row.opacity = Spring::at(opacity);
                row.scale = Spring::at(scale);
                row.blur = Spring::at(blur);
            }
            moving |= row.opacity.step(opacity, 0.55, 0.9, dt);
            moving |= row.scale.step(scale, 0.55, 0.82, dt);
            moving |= row.blur.step(blur, 0.55, 1.0, dt);
        }
        if !self.rows.is_empty() || self.page.is_some() {
            self.jump = false;
        }
        moving
    }

    /// What to draw anew while only the line `active` changes: that line and the room for
    /// its sparks. It must not end inside another line, or a seam shows where old and new
    /// pixels of its letters meet.
    fn part_area(&self, active: usize) -> (f32, f32) {
        let top = |row: &Row| HEAD + row.top - self.scroll.value;
        let row = &self.rows[active];
        let (from, to) = (top(row) - SPARK_ROOM, top(row) + row.height + SPARK_ROOM);
        // Glyphs and the bloom reach a little beyond their row, less than half the gap.
        let edge = LINE_GAP / 3.0;
        self.rows
            .iter()
            .map(|r| (top(r) - edge, top(r) + r.height + edge))
            .filter(|&(start, end)| end > from && start < to)
            .fold((from, to), |(a, b), (start, end)| {
                (a.min(start), b.max(end))
            })
    }

    /// Draws the lines completely (`full`) or only around the sung one (`part`), and the badges.
    fn draw(&mut self, full: bool, part: bool, badges: bool) -> Result<()> {
        let position = self.position_ms();
        let time = self.started.elapsed().as_secs_f64();
        let (width, height, _) = self.size;
        let Some(canvas) = &self.canvas else {
            return Ok(());
        };
        let context = &canvas.context;
        if full || part {
            // Recording needs the context to itself, so it happens before drawing.
            for row in &mut self.rows {
                if row.blur.value > 0.05 && row.recorded.is_none() {
                    unsafe {
                        let list = context.CreateCommandList()?;
                        context.SetTarget(&list);
                        context.BeginDraw();
                        context.SetTransform(&translation(0.0, 0.0));
                        context.DrawTextLayout(
                            point(0.0, 0.0),
                            &row.layout,
                            canvas.solid(ink(self.input.dark, 1.0)),
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                        context.EndDraw(None, None)?;
                        list.Close()?;
                        row.recorded = Some(list);
                    }
                }
            }
            let row_top = |row: &Row| HEAD + row.top - self.scroll.value;
            let area = match self.active.filter(|&i| !full && i < self.rows.len()) {
                Some(active) => {
                    let (from, to) = self.part_area(active);
                    rect(0.0, from, width, to)
                }
                None => rect(0.0, 0.0, width, height),
            };
            let fade = if self.page.is_some() {
                &canvas.plain_fade
            } else {
                &canvas.fade
            };
            unsafe {
                fade.SetStartPoint(point(0.0, 0.0));
                fade.SetEndPoint(point(0.0, height));
            }
            let fade: ID2D1Brush = fade.cast()?;
            canvas.paint(&canvas.lines, area, || {
                let mut sparks = None;
                canvas.layer(area, None, Some(&fade), 1.0, || unsafe {
                    if let Some((layout, _)) = &self.page {
                        context.DrawTextLayout(
                            point(PLAIN_PADDING.0, PLAIN_PADDING.1 - self.scroll.value),
                            layout,
                            canvas.solid(ink(self.input.dark, 0.85)),
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                    for (i, row) in self.rows.iter().enumerate() {
                        let y = row_top(row);
                        if y + row.height < area.top - 20.0 || y > area.bottom + 20.0 {
                            continue;
                        }
                        let is_active = Some(i) == self.active;
                        let scale =
                            row.scale.value * if is_active { self.bloom.value } else { 1.0 };
                        // Lines grow and shrink from the side they start on.
                        let pivot = if row.right_to_left {
                            row.layout.GetMaxWidth()
                        } else {
                            0.0
                        };
                        let transform = placed(scale, pivot, row.height / 2.0, MARGIN, y);
                        context.SetTransform(&transform);
                        let line = &self.input.lyrics.lines[i];
                        if is_active && !line.words.is_empty() {
                            let spark = sing(canvas, row, line, position, self.input.dark);
                            sparks = spark.map(|(x, y, h)| {
                                let x = transform.M11 * x + transform.M31;
                                let y = transform.M22 * y + transform.M32;
                                (x, y, h)
                            });
                        } else if let Some(list) =
                            row.recorded.as_ref().filter(|_| row.blur.value > 0.05)
                        {
                            canvas.blur.SetInput(0, list, true);
                            _ = canvas.blur.SetValue(
                                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                                D2D1_PROPERTY_TYPE_FLOAT,
                                &row.blur.value.to_le_bytes(),
                            );
                            if let Ok(image) = canvas.blur.GetOutput() {
                                let opacity = row.opacity.value.clamp(0.0, 1.0);
                                canvas.layer(EVERYWHERE, None, None, opacity, || {
                                    context.DrawImage(
                                        &image,
                                        None,
                                        None,
                                        D2D1_INTERPOLATION_MODE_LINEAR,
                                        D2D1_COMPOSITE_MODE_SOURCE_OVER,
                                    );
                                });
                            }
                        } else {
                            let opacity = row.opacity.value.clamp(0.0, 1.0);
                            context.DrawTextLayout(
                                point(0.0, 0.0),
                                &row.layout,
                                canvas.solid(ink(self.input.dark, opacity)),
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                    context.SetTransform(&translation(0.0, 0.0));
                });
                if let Some((x, y, h)) = sparks
                    && self.input.sparkles
                    && y > 0.0
                    && y < height
                {
                    // SAFETY: inside `BeginDraw` and `EndDraw`.
                    unsafe { sparkle(canvas, x, y, h, time, self.input.dark) };
                }
            })?;
        }
        if badges {
            let area = rect(0.0, 0.0, width, BADGES_HEIGHT as f32);
            let mut drawn = Ok(());
            canvas.paint(&canvas.badges, area, || {
                for badge in &self.badges {
                    // SAFETY: inside `BeginDraw` and `EndDraw`.
                    drawn = unsafe { pill(canvas, badge, time, self.input.dark) };
                }
            })?;
            drawn?;
        }
        Ok(())
    }
}

/// Draws the line being sung, dim with the sung part bright. Returns where the sparks belong,
/// in the text's space: the edge of the fill, its middle and the height of the row.
///
/// # Safety
/// Only between `BeginDraw` and `EndDraw`.
unsafe fn sing(
    canvas: &Canvas,
    row: &Row,
    line: &Line,
    position: u64,
    dark: bool,
) -> Option<(f32, f32, f32)> {
    let context = &canvas.context;
    let draw = |alpha| unsafe {
        context.DrawTextLayout(
            point(0.0, 0.0),
            &row.layout,
            canvas.solid(ink(dark, alpha)),
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
    };
    draw(0.4);
    let mut spark = None;
    for piece in &row.pieces {
        let sung = line.words[piece.word].sung(position) as f32;
        if sung <= 0.0 {
            continue;
        }
        // A word that wraps or mixes directions covers several boxes.
        let mut boxes = [DWRITE_HIT_TEST_METRICS::default(); 8];
        let mut count = 0;
        let found = unsafe {
            row.layout.HitTestTextRange(
                piece.text.start,
                piece.text.end - piece.text.start,
                0.0,
                0.0,
                Some(&mut boxes),
                &mut count,
            )
        };
        if found.is_err() {
            continue;
        }
        let boxes = &boxes[..(count as usize).min(boxes.len())];
        let mut left_to_fill = boxes.iter().map(|b| b.width).sum::<f32>() * sung;
        for b in boxes {
            let filled = left_to_fill.min(b.width);
            if filled <= 0.0 {
                break;
            }
            left_to_fill -= filled;
            let backwards = b.bidiLevel % 2 == 1;
            let (from, to) = if backwards {
                (b.left + b.width - filled, b.left + b.width)
            } else {
                (b.left, b.left + filled)
            };
            unsafe {
                context.PushAxisAlignedClip(
                    &rect(from, b.top, to, b.top + b.height),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                draw(1.0);
                context.PopAxisAlignedClip();
            }
            if sung > 0.02 && sung < 0.98 && left_to_fill <= 0.0 {
                let edge = if backwards { from } else { to };
                spark = Some((edge, b.top + b.height / 2.0, b.height));
            }
        }
    }
    spark
}

/// A pulsing glow with a white core and eight particles drifting up and away.
///
/// # Safety
/// Only between `BeginDraw` and `EndDraw`.
unsafe fn sparkle(canvas: &Canvas, x: f32, y: f32, row_height: f32, time: f64, dark: bool) {
    // A pale gold vanishes on a light page.
    let (r, g, b) = if dark {
        (1.0, 0.93, 0.6)
    } else {
        (0.85, 0.58, 0.05)
    };
    let context = &canvas.context;
    let dot = |x: f32, y: f32, radius: f32| D2D1_ELLIPSE {
        point: point(x, y),
        radiusX: radius,
        radiusY: radius,
    };
    let pulse = 0.7 + 0.3 * (time * 6.0).sin() as f32;
    let radius = 8.0 * pulse + 6.0;
    unsafe {
        canvas.glow.SetCenter(point(x, y));
        canvas.glow.SetRadiusX(radius);
        canvas.glow.SetRadiusY(radius);
        context.FillEllipse(&dot(x, y, radius), &canvas.glow);
        context.FillEllipse(&dot(x, y, 2.25), canvas.solid(ink(dark, 1.0)));
        for i in 0..8 {
            let seed = f64::from(i) * 2.3;
            let life = (time * 1.4 + seed).fract() as f32;
            let angle = (seed * 2.1) as f32;
            let distance = 4.0 + life * 18.0;
            // The particles start a little below the middle, as on iOS.
            let px = x + angle.cos() * distance;
            let py = y + angle.sin() * distance * 0.6 - life * 18.0 + row_height * 0.05;
            let size = 4.5 * (1.0 - life * 0.55);
            let brush = canvas.solid(color(r, g, b, 1.0 - life));
            context.FillEllipse(&dot(px, py, size / 2.0), brush);
        }
    }
}

/// # Safety
/// Only between `BeginDraw` and `EndDraw`.
unsafe fn pill(canvas: &Canvas, badge: &Badge, time: f64, dark: bool) -> Result<()> {
    let context = &canvas.context;
    let (top, bottom) = (6.0, 42.0);
    let radius = (bottom - top) / 2.0;
    let shape = D2D1_ROUNDED_RECT {
        rect: rect(badge.x, top, badge.x + badge.width, bottom),
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        if badge.radiant {
            canvas.purple.SetStartPoint(point(badge.x, 0.0));
            canvas.purple.SetEndPoint(point(badge.x + badge.width, 0.0));
            context.FillRoundedRectangle(&shape, &canvas.purple);
        }
        context.FillRoundedRectangle(
            &shape,
            canvas.solid(ink(dark, if dark { 0.12 } else { 0.07 })),
        );
        if badge.radiant {
            let edge = canvas.solid(color(0.69, 0.32, 0.87, 0.6));
            context.DrawRoundedRectangle(&shape, edge, 1.0, None);
        }
        let brush = canvas.solid(ink(dark, 0.55));
        let label_top = match &badge.caption {
            Some(caption) => {
                context.DrawTextLayout(
                    point(badge.x, top + 3.0),
                    caption,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                top + 15.0
            }
            None => top + 9.0,
        };
        let left = badge.x + (badge.width - ICON - ICON_GAP - badge.label_width) / 2.0;
        let brush = canvas.solid(ink(dark, 0.92));
        context.DrawTextLayout(
            point(left + ICON + ICON_GAP, label_top),
            &badge.label,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
        draw_icon(canvas, badge.icon, brush, left, label_top + 2.5)?;
        let phase = time % CYCLE;
        if badge.radiant && phase < SWEEP {
            let band = badge.width * 0.6;
            let left = badge.x - band + (phase / SWEEP) as f32 * (badge.width + band);
            canvas.glint.SetStartPoint(point(left, 0.0));
            canvas.glint.SetEndPoint(point(left + band, 0.0));
            let mask: ID2D1Geometry = canvas
                .factory
                .CreateRoundedRectangleGeometry(&shape)?
                .cast()?;
            canvas.layer(EVERYWHERE, Some(&mask), None, 1.0, || {
                context.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
                context.FillRectangle(&rect(left, top, left + band, bottom), &canvas.glint);
                context.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            });
        }
    }
    Ok(())
}

/// An icon in the square of side `ICON` at `(x, y)`.
///
/// # Safety
/// Only between `BeginDraw` and `EndDraw`.
unsafe fn draw_icon(
    canvas: &Canvas,
    icon: Icon,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
) -> Result<()> {
    let context = &canvas.context;
    let bar = |left: f32, top: f32, width: f32, height: f32| D2D1_ROUNDED_RECT {
        rect: rect(x + left, y + top, x + left + width, y + top + height),
        radiusX: width.min(height) / 2.0,
        radiusY: width.min(height) / 2.0,
    };
    unsafe {
        match icon {
            Icon::Sparkle => {
                // A four pointed star with hollow sides.
                let star = canvas.factory.CreatePathGeometry()?;
                let sink = star.Open()?;
                let at = |px: f32, py: f32| point(x + px, y + py);
                sink.BeginFigure(at(6.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
                for (control, end) in [
                    ((7.0, 5.0), (12.0, 6.0)),
                    ((7.0, 7.0), (6.0, 12.0)),
                    ((5.0, 7.0), (0.0, 6.0)),
                    ((5.0, 5.0), (6.0, 0.0)),
                ] {
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: at(control.0, control.1),
                        point2: at(end.0, end.1),
                    });
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                context.FillGeometry(&star, brush, None);
            }
            Icon::Server => {
                for top in [1.0, 6.75] {
                    let shape = D2D1_ROUNDED_RECT {
                        rect: rect(x + 0.5, y + top, x + 11.5, y + top + 4.25),
                        radiusX: 1.2,
                        radiusY: 1.2,
                    };
                    context.DrawRoundedRectangle(&shape, brush, 1.1, None);
                    context.FillRoundedRectangle(&bar(2.5, top + 1.4, 1.6, 1.6), brush);
                }
            }
            Icon::Note => {
                let head = D2D1_ELLIPSE {
                    point: point(x + 3.8, y + 9.6),
                    radiusX: 2.6,
                    radiusY: 2.1,
                };
                context.FillEllipse(&head, brush);
                context.FillRoundedRectangle(&bar(5.2, 0.8, 1.3, 9.0), brush);
                context.FillRoundedRectangle(&bar(5.2, 0.8, 5.0, 2.4), brush);
            }
            Icon::Waveform => {
                for (i, height) in [4.0, 8.0, 12.0, 6.0, 9.0].into_iter().enumerate() {
                    let left = i as f32 * 2.6;
                    context.FillRoundedRectangle(
                        &bar(left, (ICON - height) / 2.0, 1.5, height),
                        brush,
                    );
                }
            }
            Icon::Lines => {
                for (i, width) in [12.0, 8.0, 10.5].into_iter().enumerate() {
                    context
                        .FillRoundedRectangle(&bar(0.0, 1.5 + i as f32 * 3.8, width, 1.6), brush);
                }
            }
            Icon::Page => {
                let shape = D2D1_ROUNDED_RECT {
                    rect: rect(x + 1.5, y + 0.5, x + 10.5, y + 11.5),
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                context.DrawRoundedRectangle(&shape, brush, 1.1, None);
                for top in [3.2, 5.7, 8.2] {
                    context.FillRoundedRectangle(&bar(3.5, top, 5.0, 1.1), brush);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use velosonic_core::lyrics::Word;

    use super::*;

    fn scene(lyrics: Lyrics) -> Scene {
        let mut scene = Scene::new(LyricsInput {
            lyrics: Arc::new(lyrics),
            origin: None,
            position: 0.0,
            playing: false,
            sparkles: false,
            dark: true,
            width: 600.0,
            height: 700.0,
            seek: windows_reactor::Callback::new(|_| {}),
        });
        scene.resize(600.0, 650.0, 1.0);
        scene.lay_out();
        scene.animate(0.016);
        scene
    }

    fn line(start: u64, words: &[(&str, u64, bool)]) -> Line {
        Line {
            start_ms: Some(start),
            text: words.iter().map(|w| w.0).collect(),
            words: words
                .iter()
                .map(|&(text, start_ms, space_after)| Word {
                    start_ms,
                    duration_ms: 100,
                    text: text.into(),
                    space_after,
                })
                .collect(),
        }
    }

    fn click(scene: &mut Scene, x: f32, y: f32) -> Option<f64> {
        scene.press(x.into(), y.into());
        scene.release(x.into(), y.into())
    }

    #[test]
    fn a_click_jumps_to_the_word_or_the_line() {
        let mut scene = scene(Lyrics {
            synced: true,
            synthesized: false,
            lines: vec![
                line(1000, &[("Hello ", 1000, true)]),
                line(
                    5000,
                    &[
                        ("Sing", 5000, false),
                        ("ing", 5500, true),
                        ("now", 6000, false),
                    ],
                ),
                Line {
                    start_ms: Some(9000),
                    text: "A line without word timing".into(),
                    words: Vec::new(),
                },
            ],
        });
        let middle: Vec<f32> = scene
            .rows
            .iter()
            .map(|r| HEAD + r.top + r.height / 2.0 - scene.scroll.value)
            .collect();
        // The second syllable leads to the start of its word.
        assert_eq!(click(&mut scene, MARGIN + 80.0, middle[1]), Some(5.0));
        // The view heads there before the player has reported the jump.
        assert_eq!(scene.position_ms() / 100, 50);
        // Far to the right of the words is the line itself.
        assert_eq!(click(&mut scene, 590.0, middle[1]), Some(5.0));
        assert_eq!(click(&mut scene, MARGIN + 10.0, middle[2]), Some(9.0));
        assert_eq!(click(&mut scene, MARGIN + 10.0, 2.0), None);
        // A drag is not a click.
        scene.press(100.0, f64::from(middle[2]));
        assert_eq!(scene.release(100.0, f64::from(middle[2]) - 40.0), None);
    }

    #[test]
    fn scrolling_by_hand_holds_the_view_until_the_next_line() {
        let lines = (0..40)
            .map(|i| Line {
                start_ms: Some(i * 1000),
                text: format!("Line {i}"),
                words: Vec::new(),
            })
            .collect();
        let mut scene = scene(Lyrics {
            synced: true,
            synthesized: false,
            lines,
        });
        scene.settled_at = Instant::now() - Duration::from_secs(1);
        scene.scrolled(300.0);
        assert_eq!(scene.scroll.value, 300.0);
        assert!(scene.manual.is_some());
        // What the view reports after being told where to go is not the user.
        scene.manual = None;
        scene.asked = Some((500.0, Instant::now()));
        scene.scrolled(500.0);
        assert!(scene.manual.is_none());
        assert_eq!(scene.scroll.value, 300.0);
    }

    #[test]
    fn partial_redraws_end_between_lines() {
        let lines = (0..30)
            .map(|i| Line {
                start_ms: Some(i * 1000),
                text: "A line long enough to wrap onto a second row in this pane, at least"
                    [..10 + (i as usize * 13) % 57]
                    .into(),
                words: Vec::new(),
            })
            .collect();
        let mut scene = scene(Lyrics {
            synced: true,
            synthesized: false,
            lines,
        });
        for active in 0..30 {
            scene.scroll = Spring::at(scene.rows[active].top);
            let (from, to) = scene.part_area(active);
            for row in &scene.rows {
                let top = HEAD + row.top - scene.scroll.value;
                for edge in [from, to] {
                    assert!(
                        edge <= top || edge >= top + row.height,
                        "{edge} cuts a line"
                    );
                }
            }
        }
    }

    #[test]
    fn plain_text_scrolls_and_ignores_clicks() {
        let lines = (0..80)
            .map(|i| Line {
                text: format!("Line {i}"),
                ..Default::default()
            })
            .collect();
        let mut scene = scene(Lyrics {
            synced: false,
            synthesized: false,
            lines,
        });
        assert!(scene.content_height() > 80.0 * 20.0);
        assert_eq!(click(&mut scene, 100.0, 100.0), None);
    }
}
