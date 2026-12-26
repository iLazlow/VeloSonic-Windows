//! The lyrics pane, styled like on iOS.
//!
//! XAML has no gradient brushes or blur and cannot color parts of a text, so `lyrics_paint`
//! draws the pane into surfaces of the compositor, shown on top of empty grids. An invisible
//! `ScrollView` over the lines takes the mouse wheel, touchpad and touch.
//!
//! Frames follow the display only while something moves; otherwise a timer wakes the pane, and
//! a paused song costs nothing.
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use velosonic_core::lyrics::Lyrics;
use windows_reactor::*;

use super::lyrics_paint::{BADGES_HEIGHT, Next, Scene};
use super::widgets::keyed_list;
use crate::state::LyricsOrigin;

#[derive(Clone)]
pub struct LyricsInput {
    pub lyrics: Arc<Lyrics>,
    pub origin: Option<LyricsOrigin>,
    /// Seconds into the song.
    pub position: f64,
    pub playing: bool,
    pub sparkles: bool,
    pub dark: bool,
    pub width: f64,
    pub height: f64,
    /// A click on a line or word asks to play from there.
    pub seek: Callback<f64>,
}

impl PartialEq for LyricsInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.lyrics, &other.lyrics)
            && self.origin == other.origin
            && self.position == other.position
            && self.playing == other.playing
            && self.sparkles == other.sparkles
            && self.dark == other.dark
            && self.width == other.width
            && self.height == other.height
    }
}

pub enum Message {
    /// Something is due: draw, and plan the next picture.
    Wake,
    Scrolled(f64),
    Pressed(f64, f64),
    Released(f64, f64),
}

pub struct LyricsPane {
    scene: Rc<RefCell<Scene>>,
    visuals: Visuals,
    /// Never shown; it only reports the compositor's frames.
    clock: ElementRef<SwapChainPanel>,
    scroller: ElementRef<ScrollView>,
    seek: Callback<f64>,
    /// Set while pictures follow the display.
    frames: Option<ElementObservation>,
    timer: Option<ComponentTimer>,
    /// All end their callbacks when the pane goes away.
    _observations: [ElementObservation; 3],
}

#[derive(Clone)]
struct Visuals {
    lines: ElementRef<Grid>,
    badges: ElementRef<Grid>,
}

impl Visuals {
    fn show(&self, scene: &mut Scene) {
        if let Some((lines, badges)) = scene.take_new_visuals() {
            _ = self.lines.request_set_child_visual(lines, |_| {});
            _ = self.badges.request_set_child_visual(badges, |_| {});
        }
    }
}

/// Reports the compositor of a grid, and of the lines' grid also its size.
fn host(
    grid: &ElementRef<Grid>,
    scene: &Rc<RefCell<Scene>>,
    sizes: bool,
    wake: LocalSender<Message>,
) -> ElementObservation {
    let scene = scene.clone();
    grid.observe_composition_host(move |event| {
        match event {
            CompositionHostEvent::Ready {
                compositor,
                width,
                height,
                scale,
            } => {
                let mut scene = scene.borrow_mut();
                scene.attach(compositor);
                if sizes {
                    scene.resize(width, height, scale as f32);
                }
            }
            CompositionHostEvent::Metrics {
                width,
                height,
                scale,
            } => {
                if sizes {
                    scene.borrow_mut().resize(width, height, scale as f32);
                }
            }
        }
        _ = wake.send(Message::Wake);
    })
}

impl LyricsPane {
    fn drive(&mut self, context: &ComponentContext<Self>) {
        let (next, request) = {
            let mut scene = self.scene.borrow_mut();
            let next = scene.tick();
            self.visuals.show(&mut scene);
            (next, scene.take_scroll_request())
        };
        if let Some(offset) = request {
            _ = self
                .scroller
                .request_scroll_to(0.0, f64::from(offset), false, |_| {});
        }
        let wake = |delay| context.set_timeout(delay, Message::Wake);
        match next {
            Some(Next::Frame) => {
                self.timer = None;
                if self.frames.is_none() {
                    self.frames = Some(self.follow_display(context.sender()));
                }
            }
            Some(Next::After(delay)) => {
                self.frames = None;
                self.timer = Some(wake(delay));
            }
            Some(Next::Idle) => {
                self.frames = None;
                self.timer = None;
            }
            // Too soon after the last picture. The clock only stays if that one asked for it;
            // else it would run on until a tick happens to come late enough.
            None if self.frames.is_some() && self.scene.borrow().wants_frames() => {}
            None => {
                self.frames = None;
                self.timer = Some(wake(Duration::from_millis(15)));
            }
        }
    }

    fn follow_display(&self, wake: LocalSender<Message>) -> ElementObservation {
        let (scene, visuals) = (self.scene.clone(), self.visuals.clone());
        self.clock.observe_surface(move |event| {
            if !matches!(event, SwapChainPanelEvent::Rendering) {
                return;
            }
            let mut scene = scene.borrow_mut();
            let next = scene.tick();
            visuals.show(&mut scene);
            // The component does what cannot be done from here.
            if scene.needs_component(next) {
                _ = wake.send(Message::Wake);
            }
        })
    }
}

/// XAML counts from the right edge where the app is mirrored; the drawn lines are not.
fn from_left(x: f64, width: f64) -> f64 {
    if velosonic_core::l10n::right_to_left() {
        width - x
    } else {
        x
    }
}

impl Component for LyricsPane {
    type Input = LyricsInput;
    type Message = Message;

    fn create(input: &LyricsInput, context: &ComponentContext<Self>) -> Self {
        let scene = Rc::new(RefCell::new(Scene::new(input.clone())));
        let visuals = Visuals {
            lines: ElementRef::new(),
            badges: ElementRef::new(),
        };
        let scroller = ElementRef::<ScrollView>::new();
        let wake = context.sender();
        let scrolled = wake.clone();
        let observations = [
            host(&visuals.lines, &scene, true, wake.clone()),
            host(&visuals.badges, &scene, false, wake),
            scroller.observe_view(move |view| {
                _ = scrolled.send(Message::Scrolled(view.vertical_offset));
            }),
        ];
        Self {
            scene,
            visuals,
            clock: ElementRef::new(),
            scroller,
            seek: input.seek.clone(),
            frames: None,
            timer: None,
            _observations: observations,
        }
    }

    fn input_changed(&mut self, input: &LyricsInput, context: &ComponentContext<Self>) {
        self.seek = input.seek.clone();
        self.scene.borrow_mut().update(input.clone());
        self.drive(context);
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::Wake => {}
            Message::Scrolled(offset) => self.scene.borrow_mut().scrolled(offset),
            Message::Pressed(x, y) => {
                let x = from_left(x, context.input().width);
                self.scene.borrow_mut().press(x, y);
            }
            Message::Released(x, y) => {
                let x = from_left(x, context.input().width);
                let start = self.scene.borrow_mut().release(x, y);
                if let Some(seconds) = start {
                    self.seek.call(seconds);
                }
            }
        }
        self.drive(context);
    }

    fn view(&self, input: &LyricsInput, context: &mut ViewContext<Self>) -> View {
        let height = (input.height - BADGES_HEIGHT).max(200.0);
        let content = self.scene.borrow_mut().shown_height();
        let clock: View = SwapChainPanel::new()
            .width(1.0)
            .height(1.0)
            .element_ref(&self.clock)
            .into();
        let badges: View = Grid::new()
            .width(input.width)
            .height(BADGES_HEIGHT)
            .element_ref(&self.visuals.badges)
            .keyed_children(keyed_list([clock]))
            .into();
        let drawn: View = Grid::new()
            .element_ref(&self.visuals.lines)
            .keyed_children(keyed_list([]))
            .into();
        // Screen readers get the text here, since the drawn one is only pixels.
        let text = input
            .lyrics
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let scroller = ScrollView::new()
            .vertical_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .element_ref(&self.scroller)
            .content(
                Border::new()
                    .height(f64::from(content))
                    .background(Color::transparent())
                    .automation_name(text),
            );
        let pointer: View = Border::new()
            .on_pointer_pressed(context.callback(|p: PointerEventInfo| {
                if p.is_left_button_pressed {
                    Message::Pressed(p.x, p.y)
                } else {
                    Message::Wake
                }
            }))
            .on_pointer_released(
                context.callback(|p: PointerEventInfo| Message::Released(p.x, p.y)),
            )
            .content(scroller)
            .into();
        let lines: View = Grid::new()
            .width(input.width)
            .height(height)
            .keyed_children(keyed_list([drawn, pointer]))
            .into();
        StackPanel::new()
            .width(input.width)
            .keyed_children(keyed_list([badges, lines]))
            .into()
    }
}

pub fn lyrics_pane(input: LyricsInput) -> View {
    View::component::<LyricsPane>(input)
}
