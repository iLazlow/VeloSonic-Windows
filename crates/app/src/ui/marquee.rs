//! A title that scrolls when it does not fit, with the timing of the C# version.
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use velosonic_core::l10n;
use windows_reactor::*;

use super::lyrics_paint::right_to_left;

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

/// Where to scroll for `offset` pixels into the text. A mirrored view counts from its right
/// edge, which is the end of a text written from left to right.
fn position(offset: f64, overflow: f64, mirrored: bool, text: &str) -> f64 {
    let text: Vec<u16> = text.encode_utf16().collect();
    if mirrored && !right_to_left(&text) {
        (overflow - offset).max(0.0)
    } else {
        offset
    }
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

    fn scroll_to(&mut self, offset: f64, context: &ComponentContext<Self>) {
        let metrics = self.metrics.get();
        let overflow = metrics.extent_width - metrics.viewport_width;
        let mirrored = l10n::right_to_left();
        let offset = position(offset, overflow, mirrored, &context.input().text);
        if (offset - self.offset).abs() > 0.4 || (offset == 0.0 && self.offset != 0.0) {
            self.offset = offset;
            _ = self.view.request_scroll_to(offset, 0.0, false, |_| {});
        }
    }

    fn restart(&mut self, context: &ComponentContext<Self>) {
        self.scroll_to(0.0, context);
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
            self.scroll_to(0.0, context);
            self.started = Instant::now();
            self.wait(Duration::from_secs(1), context);
            return;
        }
        let moving = overflow / SPEED;
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed < PAUSE {
            self.scroll_to(0.0, context);
            self.wait(Duration::from_secs_f64(PAUSE - elapsed), context);
        } else if elapsed < PAUSE + moving {
            self.scroll_to((elapsed - PAUSE) * SPEED, context);
            self.wait(FRAME, context);
        } else if elapsed < PAUSE + moving + HOLD {
            self.scroll_to(overflow, context);
            self.wait(
                Duration::from_secs_f64(PAUSE + moving + HOLD - elapsed),
                context,
            );
        } else {
            self.scroll_to(0.0, context);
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

#[cfg(test)]
mod tests {
    use super::position;

    #[test]
    fn mirrored_views_start_at_the_beginning_of_the_text() {
        assert_eq!(position(10.0, 80.0, false, "Title"), 10.0);
        assert_eq!(position(10.0, 80.0, true, "Title"), 70.0);
        assert_eq!(
            position(10.0, 80.0, true, "\u{623}\u{63A}\u{646}\u{64A}\u{629}"),
            10.0
        );
        // Everything fits.
        assert_eq!(position(0.0, -5.0, true, "Title"), 0.0);
    }
}
