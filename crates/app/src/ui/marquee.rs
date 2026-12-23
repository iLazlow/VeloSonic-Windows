//! A title that scrolls when it does not fit, with the timing of the C# version.
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_reactor::*;

/// Wait before the text starts moving, in seconds.
const PAUSE: f64 = 2.0;
/// Wait at the end before jumping back, in seconds.
const HOLD: f64 = 1.5;
/// Pixels per second.
const SPEED: f64 = 50.0;
const FRAME: Duration = Duration::from_millis(30);

#[derive(Clone, PartialEq)]
pub struct MarqueeInput {
    pub text: String,
    pub size: f64,
    pub weight: FontWeight,
    pub width: f64,
    /// Short texts sit in the middle instead of at the left.
    pub centered: bool,
}

#[derive(Clone)]
pub struct Tick;

pub struct Marquee {
    view: ElementRef<ScrollView>,
    metrics: Rc<Cell<ScrollViewMetrics>>,
    _observation: ElementObservation,
    started: Instant,
    offset: f64,
    /// Dropping the timer would cancel it.
    timer: Option<ComponentTimer>,
}

impl Marquee {
    fn wait(&mut self, delay: Duration, context: &ComponentContext<Self>) {
        self.timer = Some(context.set_timeout(delay, Tick));
    }

    fn scroll_to(&mut self, offset: f64) {
        if (offset - self.offset).abs() > 0.4 || (offset == 0.0 && self.offset != 0.0) {
            self.offset = offset;
            _ = self.view.request_scroll_to(offset, 0.0, false, |_| {});
        }
    }

    fn restart(&mut self, context: &ComponentContext<Self>) {
        self.scroll_to(0.0);
        self.started = Instant::now();
        self.wait(Duration::from_millis(300), context);
    }
}

impl Component for Marquee {
    type Input = MarqueeInput;
    type Message = Tick;

    fn create(_: &MarqueeInput, context: &ComponentContext<Self>) -> Self {
        let view = ElementRef::<ScrollView>::new();
        let metrics = Rc::new(Cell::new(ScrollViewMetrics::default()));
        let seen = metrics.clone();
        let _observation = view.observe_view(move |m| seen.set(m));
        let mut marquee = Self {
            view,
            metrics,
            _observation,
            started: Instant::now(),
            offset: 0.0,
            timer: None,
        };
        marquee.restart(context);
        marquee
    }

    fn input_changed(&mut self, _: &MarqueeInput, context: &ComponentContext<Self>) {
        self.restart(context);
    }

    fn update(&mut self, _: Tick, context: &ComponentContext<Self>) {
        let metrics = self.metrics.get();
        let overflow = metrics.extent_width - metrics.viewport_width;
        if overflow <= 2.0 {
            // It may stop fitting, for instance when the window shrinks.
            self.scroll_to(0.0);
            self.started = Instant::now();
            self.wait(Duration::from_secs(1), context);
            return;
        }
        let moving = overflow / SPEED;
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed < PAUSE {
            self.scroll_to(0.0);
            self.wait(Duration::from_secs_f64(PAUSE - elapsed), context);
        } else if elapsed < PAUSE + moving {
            self.scroll_to((elapsed - PAUSE) * SPEED);
            self.wait(FRAME, context);
        } else if elapsed < PAUSE + moving + HOLD {
            self.scroll_to(overflow);
            self.wait(
                Duration::from_secs_f64(PAUSE + moving + HOLD - elapsed),
                context,
            );
        } else {
            self.scroll_to(0.0);
            self.started = Instant::now();
            self.wait(FRAME, context);
        }
    }

    fn view(&self, input: &MarqueeInput, _: &mut ViewContext<Self>) -> View {
        let text = TextBlock::new()
            .text(&input.text)
            .font_size(input.size)
            .font_weight(input.weight);
        let scroller = ScrollView::new()
            .content_orientation(ScrollingContentOrientation::Horizontal)
            .horizontal_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            .vertical_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
            // Clicks and the mouse wheel belong to whatever is around the title.
            .is_hit_test_visible(false)
            .element_ref(&self.view)
            .content(text);
        Border::new()
            .max_width(input.width)
            .horizontal_alignment(if input.centered {
                HorizontalAlignment::Center
            } else {
                HorizontalAlignment::Left
            })
            .content(scroller)
            .into()
    }
}

pub fn marquee(input: MarqueeInput) -> View {
    View::component::<Marquee>(input)
}
