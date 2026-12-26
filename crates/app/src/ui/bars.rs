//! The bars marking the playing song in a list, moving as in the iOS app.
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_reactor::*;

/// Lowest and highest point of each bar.
const BARS: [(f64, f64); 5] = [
    (4.0, 13.0),
    (7.0, 11.0),
    (5.0, 14.0),
    (9.0, 6.0),
    (3.0, 12.0),
];
/// Without music.
const REST: f64 = 3.0;
const FRAME: Duration = Duration::from_millis(50);
/// How soon the bars notice that the music goes on.
const IDLE: Duration = Duration::from_millis(300);

/// The height of a bar after so many seconds: up and down, slower from bar to bar.
fn height(bar: usize, seconds: f64) -> f64 {
    let (low, high) = BARS[bar];
    let way = 0.4 + bar as f64 * 0.07;
    let eased = (1.0 - (seconds / way * std::f64::consts::PI).cos()) / 2.0;
    low + (high - low) * eased
}

/// Whether music is sounding. Shared, so that a pause does not rebuild the lists.
#[derive(Clone)]
pub struct BarsInput(pub Rc<Cell<bool>>);

impl PartialEq for BarsInput {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub struct Bars {
    started: Instant,
    moving: bool,
    /// Dropping the timer would cancel it.
    _timer: ComponentTimer,
}

impl Component for Bars {
    type Input = BarsInput;
    type Message = ();

    fn create(input: &BarsInput, context: &ComponentContext<Self>) -> Self {
        Self {
            started: Instant::now(),
            moving: input.0.get(),
            _timer: context.set_timeout(FRAME, ()),
        }
    }

    fn update(&mut self, _: (), context: &ComponentContext<Self>) {
        let moving = context.input().0.get();
        if moving && !self.moving {
            self.started = Instant::now();
        }
        self.moving = moving;
        self._timer = context.set_timeout(if moving { FRAME } else { IDLE }, ());
    }

    fn view(&self, _: &BarsInput, _: &mut ViewContext<Self>) -> View {
        let seconds = self.started.elapsed().as_secs_f64();
        let bars = (0..BARS.len()).map(|bar| {
            let tall = if self.moving {
                // Finer steps would not be seen, but cost a layout.
                (height(bar, seconds) * 2.0).round() / 2.0
            } else {
                REST
            };
            KeyedView::new(
                bar as u64,
                Border::new()
                    .width(3.0)
                    .height(tall)
                    .corner_radius(1.5)
                    .background(ThemeBrush::AccentText)
                    .vertical_alignment(VerticalAlignment::Bottom),
            )
        });
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(2.0)
            .width(23.0)
            .height(15.0)
            .keyed_children(bars)
            .into()
    }
}

pub fn bars(sounding: &Rc<Cell<bool>>) -> View {
    View::component::<Bars>(BarsInput(sounding.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_swing_between_their_ends() {
        for (bar, (low, high)) in BARS.into_iter().enumerate() {
            let way = 0.4 + bar as f64 * 0.07;
            assert!((height(bar, 0.0) - low).abs() < 1e-9);
            assert!((height(bar, way) - high).abs() < 1e-9);
            assert!((height(bar, way * 2.0) - low).abs() < 1e-9);
        }
    }
}
