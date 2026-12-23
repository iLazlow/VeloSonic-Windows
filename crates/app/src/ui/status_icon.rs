//! The storage symbols of the iOS app, drawn as paths on a 16×16 field.
use windows_reactor::*;

use super::widgets::keyed_list;

/// `circle.dashed`: eight arcs.
const CACHED: &str = concat!(
    "M6.56,0.64 A7.5,7.5 0 0 1 9.44,0.64 L9.17,2.01 A6.1,6.1 0 0 0 6.83,2.01 Z ",
    "M12.19,1.78 A7.5,7.5 0 0 1 14.22,3.81 L13.06,4.59 A6.1,6.1 0 0 0 11.41,2.94 Z ",
    "M15.36,6.56 A7.5,7.5 0 0 1 15.36,9.44 L13.99,9.17 A6.1,6.1 0 0 0 13.99,6.83 Z ",
    "M14.22,12.19 A7.5,7.5 0 0 1 12.19,14.22 L11.41,13.06 A6.1,6.1 0 0 0 13.06,11.41 Z ",
    "M9.44,15.36 A7.5,7.5 0 0 1 6.56,15.36 L6.83,13.99 A6.1,6.1 0 0 0 9.17,13.99 Z ",
    "M3.81,14.22 A7.5,7.5 0 0 1 1.78,12.19 L2.94,11.41 A6.1,6.1 0 0 0 4.59,13.06 Z ",
    "M0.64,9.44 A7.5,7.5 0 0 1 0.64,6.56 L2.01,6.83 A6.1,6.1 0 0 0 2.01,9.17 Z ",
    "M1.78,3.81 A7.5,7.5 0 0 1 3.81,1.78 L4.59,2.94 A6.1,6.1 0 0 0 2.94,4.59 Z",
);

#[derive(Clone, Copy)]
pub enum Status {
    Cached,
    Downloading,
    Downloaded,
}

fn stroke(from: (f64, f64), to: (f64, f64), brush: ThemeBrush) -> View {
    Line::new()
        .x1(from.0)
        .y1(from.1)
        .x2(to.0)
        .y2(to.1)
        .stroke(brush)
        .stroke_thickness(1.5)
        .into()
}

/// `arrow.down.circle`, filled or as a ring. Shapes, because a path cannot be tinted.
fn arrow_circle(filled: bool) -> View {
    let mut circle = Ellipse::new().width(15.0).height(15.0);
    let arrow = if filled {
        circle = circle.fill(ThemeBrush::AccentText);
        ThemeBrush::SolidBackground
    } else {
        circle = circle.stroke(ThemeBrush::PrimaryText).stroke_thickness(1.3);
        ThemeBrush::PrimaryText
    };
    Grid::new()
        .width(16.0)
        .height(16.0)
        .keyed_children(keyed_list([
            circle.into(),
            stroke((8.0, 4.0), (8.0, 11.4), arrow),
            stroke((4.7, 7.9), (8.4, 11.6), arrow),
            stroke((11.3, 7.9), (7.6, 11.6), arrow),
        ]))
        .into()
}

pub fn status_icon(status: Status, tip: &str) -> View {
    // Faded text color stands for the secondary color of iOS.
    let icon: View = match status {
        Status::Cached => PathIcon::new()
            .data(CACHED)
            .width(16.0)
            .height(16.0)
            .opacity(0.55)
            .into(),
        Status::Downloading => Border::new()
            .opacity(0.55)
            .content(arrow_circle(false))
            .into(),
        Status::Downloaded => arrow_circle(true),
    };
    Border::new().content(icon).tooltip(tip)
}
