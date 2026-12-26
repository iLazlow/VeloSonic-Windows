//! Animated covers: the video lies over the still picture once it runs, so whatever goes wrong
//! only leaves that one.
use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::UI::WindowsAndMessaging::IsIconic;
use windows::core::Interface;
use windows_numerics::Matrix3x2;
use windows_reactor::*;

use super::cover::cover;
use super::widgets::keyed_list;
use crate::composition::Layer;
use crate::motion::{self, Frame};

/// How often to look whether the still cover has arrived or the window is back.
const LOOK: Duration = Duration::from_millis(500);
/// Give up on the still cover after this many looks.
const LOOKS: u32 = 60;
/// Later than this, the video goes on from here instead of catching up.
const LATE: Duration = Duration::from_millis(250);

/// Where a cover is shown.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Player,
    /// The head of a page, which stays below the player while that is open.
    Page,
    Grid,
}

#[derive(Clone, PartialEq)]
pub struct Source {
    /// The still cover, which may be an animated picture itself.
    pub cover: PathBuf,
    /// Where a video from the web service would be.
    pub video: Option<PathBuf>,
    pub window: usize,
    /// Something else lies on top.
    pub covered: bool,
    /// Changes when a new video has arrived.
    pub arrived: u64,
}

#[derive(Clone, PartialEq)]
pub struct Input {
    source: Source,
    size: f64,
    radius: f64,
}

pub enum Message {
    Look,
    /// The video made from this cover.
    Converted(PathBuf, Option<PathBuf>),
    Tick,
}

/// The place on screen, once known.
#[derive(Default)]
struct Host {
    compositor: Option<windows_core::IUnknown>,
    size: (f64, f64),
    scale: f64,
}

/// Shared by all covers: a device each would cost memory and time.
struct Device {
    d2d: ID2D1Device,
    context: ID2D1DeviceContext,
}

thread_local! {
    static DEVICE: RefCell<Option<Rc<Device>>> = const { RefCell::new(None) };
}

fn device() -> windows::core::Result<Rc<Device>> {
    if let Some(device) = DEVICE.with_borrow(Clone::clone) {
        return Ok(device);
    }
    let create = |driver| unsafe {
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
    let d3d = create(D3D_DRIVER_TYPE_HARDWARE)
        .or_else(|_| create(D3D_DRIVER_TYPE_WARP))?
        .ok_or_else(windows::core::Error::empty)?;
    let dxgi: IDXGIDevice = d3d.cast()?;
    let device = unsafe {
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d = factory.CreateDevice(&dxgi)?;
        let context = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        Rc::new(Device { d2d, context })
    };
    DEVICE.set(Some(device.clone()));
    Ok(device)
}

struct Canvas {
    device: Rc<Device>,
    layer: Layer,
    size: (f64, f64),
    pixels: (u32, u32),
    bitmap: Option<(ID2D1Bitmap1, D2D_SIZE_U)>,
}

fn failed(_: windows_core::Error) -> windows::core::Error {
    windows::core::Error::empty()
}

impl Canvas {
    fn new(
        compositor: &windows_core::IUnknown,
        size: (f64, f64),
        pixels: (u32, u32),
    ) -> windows::core::Result<Self> {
        let device = device()?;
        let layer = Layer::new(compositor, device.d2d.as_raw(), pixels).map_err(failed)?;
        layer.resize(size.0, size.1);
        Ok(Self {
            device,
            layer,
            size,
            pixels,
            bitmap: None,
        })
    }

    fn resize(&mut self, size: (f64, f64), pixels: (u32, u32)) -> windows::core::Result<()> {
        if self.pixels != pixels {
            self.layer.resize_surface(pixels).map_err(failed)?;
            self.pixels = pixels;
        }
        if self.size != size {
            self.layer.resize(size.0, size.1);
            self.size = size;
        }
        Ok(())
    }

    /// Fills the rounded square with the picture, cutting off what sticks out.
    fn draw(&mut self, frame: &Frame, radius: f32) -> windows::core::Result<()> {
        let size = D2D_SIZE_U {
            width: frame.width,
            height: frame.height,
        };
        let stride = frame.width * 4;
        // SAFETY: a frame holds `height` rows of `stride` bytes.
        let bitmap = unsafe {
            match &self.bitmap {
                Some((bitmap, of)) if *of == size => {
                    bitmap.CopyFromMemory(None, frame.pixels.as_ptr().cast(), stride)?;
                    bitmap.clone()
                }
                _ => {
                    let bitmap = self.device.context.CreateBitmap(
                        size,
                        Some(frame.pixels.as_ptr().cast()),
                        stride,
                        &D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_IGNORE,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                            colorContext: ManuallyDrop::new(None),
                        },
                    )?;
                    self.bitmap = Some((bitmap.clone(), size));
                    bitmap
                }
            }
        };
        let (width, height) = (self.pixels.0 as f32, self.pixels.1 as f32);
        let scale = (width / frame.width as f32).max(height / frame.height as f32);
        let moved = |scale: f32, x: f32, y: f32| Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: x,
            M32: y,
        };
        let part = [0, 0, self.pixels.0 as i32, self.pixels.1 as i32];
        let interface =
            windows_core::GUID::from_u128(<ID2D1DeviceContext as Interface>::IID.to_u128());
        let (target, offset) = self.layer.begin(&interface, part).map_err(failed)?;
        let drawn = unsafe {
            // SAFETY: the surface hands out an owned context of the asked for interface.
            let target = ID2D1DeviceContext::from_raw(target);
            target.SetDpi(96.0, 96.0);
            target.SetTransform(&moved(1.0, offset[0] as f32, offset[1] as f32));
            target.Clear(Some(&D2D1_COLOR_F::default()));
            let brush = target.CreateBitmapBrush(
                &bitmap,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                }),
                None,
            );
            brush.map(|brush| {
                brush.SetTransform(&moved(
                    scale,
                    (width - frame.width as f32 * scale) / 2.0,
                    (height - frame.height as f32 * scale) / 2.0,
                ));
                target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: width,
                            bottom: height,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                );
            })
        };
        // Must follow every beginning, also a failed drawing.
        self.layer.end().map_err(failed)?;
        drawn
    }
}

struct Playing {
    path: PathBuf,
    frames: Receiver<Frame>,
    next: Option<Frame>,
    /// When the video would have begun, had it run without a break.
    began: Option<Instant>,
}

/// What to show now and how long until the next picture. `None` once the video has ended.
fn step(playing: &mut Playing, now: Instant) -> Option<(Option<Frame>, Duration)> {
    let mut show = None;
    loop {
        let frame = match playing.next.take() {
            Some(frame) => frame,
            None => match playing.frames.try_recv() {
                Ok(frame) => frame,
                Err(TryRecvError::Empty) => return Some((show, Duration::from_millis(10))),
                Err(TryRecvError::Disconnected) => return None,
            },
        };
        let begin = now.checked_sub(frame.at).unwrap_or(now);
        let began = playing.began.get_or_insert(begin);
        let due = *began + frame.at;
        if due > now {
            let wait = due - now;
            playing.next = Some(frame);
            return Some((show, wait));
        }
        if now - due > LATE {
            *began = begin;
        }
        show = Some(frame);
    }
}

pub struct Moving {
    grid: ElementRef<Grid>,
    host: Rc<RefCell<Host>>,
    canvas: Option<Canvas>,
    playing: Option<Playing>,
    looks: u32,
    /// Drawing failed this often in a row.
    failures: u32,
    timer: Option<ComponentTimer>,
    _observation: ElementObservation,
}

impl Moving {
    fn stop(&mut self) {
        self.playing = None;
        self.timer = None;
        if self.canvas.take().is_some() {
            _ = self.grid.request_set_child_visual(None, |_| {});
        }
    }

    fn start(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        self.playing = Some(Playing {
            frames: motion::play(path.clone()),
            path,
            next: None,
            began: None,
        });
        self.failures = 0;
        self.timer = Some(context.set_timeout(Duration::from_millis(30), Message::Tick));
    }

    /// Finds something to play; a better one may replace what is running.
    fn look(&mut self, context: &ComponentContext<Self>) {
        let source = &context.input().source;
        let video = source
            .video
            .clone()
            .filter(|v| v.exists())
            .or_else(|| motion::ready(&source.cover));
        if let Some(path) = video {
            if self.playing.as_ref().is_none_or(|p| p.path != path) {
                self.start(path, context);
            }
            return;
        }
        if self.playing.is_some() {
            return;
        }
        if !source.cover.exists() {
            self.looks += 1;
            if self.looks < LOOKS {
                self.timer = Some(context.set_timeout(LOOK, Message::Look));
            }
        } else if motion::is_animated(&source.cover) {
            let completion = context.completion();
            let cover = source.cover.clone();
            std::thread::spawn(move || {
                let video = motion::convert(&cover);
                _ = completion.complete(Message::Converted(cover, video));
            });
        }
    }

    fn tick(&mut self, context: &ComponentContext<Self>) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        let input = context.input();
        // SAFETY: only asks about a window, which may even be gone.
        let hidden = unsafe { IsIconic(HWND(input.source.window as *mut _)) }.as_bool();
        let wait = if hidden || input.source.covered {
            // The decoder waits as well, as nobody takes its pictures.
            playing.began = None;
            LOOK
        } else {
            let Some((frame, wait)) = step(playing, Instant::now()) else {
                self.stop();
                return;
            };
            if let Some(frame) = frame
                && self.show(&frame, input.radius).is_err()
            {
                // The graphics device may be gone, for example after a driver update.
                DEVICE.set(None);
                self.canvas = None;
                self.failures += 1;
                if self.failures > 3 {
                    _ = self.grid.request_set_child_visual(None, |_| {});
                    self.stop();
                    return;
                }
            }
            wait
        };
        self.timer = Some(context.set_timeout(wait, Message::Tick));
    }

    fn show(&mut self, frame: &Frame, radius: f64) -> windows::core::Result<()> {
        let host = self.host.borrow();
        let Some(compositor) = &host.compositor else {
            return Ok(());
        };
        let side = |length: f64| (length * host.scale).round() as u32;
        let pixels = (side(host.size.0), side(host.size.1));
        if pixels.0 == 0 || pixels.1 == 0 {
            return Ok(());
        }
        let radius = (radius * host.scale) as f32;
        if let Some(canvas) = &mut self.canvas {
            canvas.resize(host.size, pixels)?;
            canvas.draw(frame, radius)?;
        } else {
            let mut canvas = Canvas::new(compositor, host.size, pixels)?;
            canvas.draw(frame, radius)?;
            // Only shown with a picture in it.
            _ = self
                .grid
                .request_set_child_visual(canvas.layer.visual(), |_| {});
            self.canvas = Some(canvas);
        }
        self.failures = 0;
        Ok(())
    }
}

impl Component for Moving {
    type Input = Input;
    type Message = Message;

    fn create(_: &Input, context: &ComponentContext<Self>) -> Self {
        let grid = ElementRef::<Grid>::new();
        let host = Rc::new(RefCell::new(Host::default()));
        let place = host.clone();
        let _observation = grid.observe_composition_host(move |event| {
            let mut host = place.borrow_mut();
            let (CompositionHostEvent::Ready {
                width,
                height,
                scale,
                ..
            }
            | CompositionHostEvent::Metrics {
                width,
                height,
                scale,
            }) = &event;
            host.size = (*width, *height);
            host.scale = f64::from(*scale as f32);
            if let CompositionHostEvent::Ready { compositor, .. } = event {
                host.compositor = Some(compositor);
            }
        });
        let mut moving = Self {
            grid,
            host,
            canvas: None,
            playing: None,
            looks: 0,
            failures: 0,
            timer: None,
            _observation,
        };
        moving.look(context);
        moving
    }

    fn input_changed(&mut self, input: &Input, context: &ComponentContext<Self>) {
        let same = self.playing.as_ref().is_some_and(|p| {
            input.source.video.as_ref() == Some(&p.path)
                || motion::converted(&input.source.cover) == p.path
        });
        if !same {
            self.stop();
        }
        self.looks = 0;
        self.look(context);
        if self.playing.is_some() {
            // It may have been uncovered.
            self.timer = Some(context.set_timeout(Duration::from_millis(10), Message::Tick));
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::Look => self.look(context),
            Message::Converted(cover, Some(video))
                if context.input().source.cover == cover && self.playing.is_none() =>
            {
                self.start(video, context);
            }
            Message::Converted(..) => {}
            Message::Tick => self.tick(context),
        }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        Grid::new()
            .width(input.size)
            .height(input.size)
            .element_ref(&self.grid)
            .keyed_children(keyed_list([]))
            .into()
    }
}

/// A cover that moves if `source` has something to play.
pub fn moving_cover(still: Option<(String, PathBuf)>, source: Option<Source>, size: f64) -> View {
    let picture = cover(still, size);
    let Some(source) = source else {
        return picture;
    };
    let input = Input {
        source,
        size,
        radius: super::cover::radius(size),
    };
    Grid::new()
        .width(size)
        .height(size)
        .keyed_children(keyed_list([picture, View::component::<Moving>(input)]))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_pictures_are_skipped_and_breaks_not_caught_up() {
        let (send, frames) = std::sync::mpsc::channel();
        let frame = |ms: u64| Frame {
            pixels: Vec::new(),
            width: 0,
            height: 0,
            at: Duration::from_millis(ms),
        };
        let mut playing = Playing {
            path: PathBuf::new(),
            frames,
            next: None,
            began: None,
        };
        let start = Instant::now();
        let ms = Duration::from_millis;
        let at = |playing: &mut Playing, time: u64| {
            step(playing, start + ms(time)).map(|(f, wait)| (f.map(|f| f.at), wait))
        };
        assert_eq!(at(&mut playing, 0), Some((None, ms(10))));
        for time in [0, 33, 66, 100, 133] {
            send.send(frame(time)).unwrap();
        }
        assert_eq!(at(&mut playing, 1000), Some((Some(ms(0)), ms(33))));
        assert_eq!(at(&mut playing, 1070), Some((Some(ms(66)), ms(30))));
        // A second later the next one is shown, and the one after it is due as usual.
        assert_eq!(at(&mut playing, 2100), Some((Some(ms(100)), ms(33))));
        drop(send);
        assert_eq!(at(&mut playing, 2133), None);
    }
}
