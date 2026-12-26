//! A long scrolling list that remembers where it was, so going back returns to the same row.
use std::cell::Cell;
use std::rc::Rc;

use windows_reactor::*;

#[derive(Clone)]
pub struct Input {
    list: View,
    /// Outlives the list; the app keeps one for each page in its history.
    offset: Rc<Cell<f64>>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list && Rc::ptr_eq(&self.offset, &other.offset)
    }
}

pub struct Scroller {
    view: ElementRef<ScrollView>,
    _observation: ElementObservation,
}

/// Where to go back to, as long as that has not happened. A new list starts at the top and
/// only knows its height after the first layout; going there earlier would end at the top.
struct Return(Cell<Option<f64>>);

impl Return {
    fn new(offset: f64) -> Self {
        Self(Cell::new((offset > 0.0).then_some(offset)))
    }

    /// The offset to scroll to now, or the one to remember.
    fn step(&self, seen: ScrollViewMetrics) -> Result<f64, Option<f64>> {
        match self.0.get() {
            Some(_) if seen.vertical_offset > 0.0 => {
                // Someone was quicker than the list.
                self.0.set(None);
                Err(Some(seen.vertical_offset))
            }
            Some(target) if seen.viewport_height > 0.0 && seen.extent_height >= target => {
                self.0.set(None);
                Ok(target)
            }
            Some(_) => Err(None),
            None => Err(Some(seen.vertical_offset)),
        }
    }
}

impl Component for Scroller {
    type Input = Input;
    type Message = ();

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        let view = ElementRef::<ScrollView>::new();
        let back = Return::new(input.offset.get());
        let offset = input.offset.clone();
        let list = view.clone();
        let _observation = view.observe_view(move |seen| match back.step(seen) {
            Ok(target) => _ = list.request_scroll_to(0.0, target, false, |_| ()),
            Err(Some(now)) => offset.set(now),
            Err(None) => {}
        });
        Self { view, _observation }
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        ScrollView::new()
            .element_ref(&self.view)
            .content(input.list.clone())
            .into()
    }
}

pub fn scroller(list: impl Into<View>, offset: Rc<Cell<f64>>) -> View {
    View::component::<Scroller>(Input {
        list: list.into(),
        offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(offset: f64, extent: f64) -> ScrollViewMetrics {
        ScrollViewMetrics {
            vertical_offset: offset,
            extent_height: extent,
            viewport_height: 500.0,
            ..Default::default()
        }
    }

    #[test]
    fn a_list_returns_once_it_is_tall_enough() {
        let back = Return::new(900.0);
        assert_eq!(back.step(ScrollViewMetrics::default()), Err(None));
        assert_eq!(back.step(seen(0.0, 600.0)), Err(None));
        assert_eq!(back.step(seen(0.0, 5000.0)), Ok(900.0));
        assert_eq!(back.step(seen(900.0, 5000.0)), Err(Some(900.0)));
        // From here on also the top counts.
        assert_eq!(back.step(seen(0.0, 5000.0)), Err(Some(0.0)));
    }

    #[test]
    fn a_new_list_or_one_already_moved_is_left_alone() {
        assert_eq!(Return::new(0.0).step(seen(0.0, 5000.0)), Err(Some(0.0)));
        let back = Return::new(900.0);
        assert_eq!(back.step(seen(40.0, 600.0)), Err(Some(40.0)));
        assert_eq!(back.step(seen(50.0, 5000.0)), Err(Some(50.0)));
    }
}
