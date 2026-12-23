//! Cover art with a disk cache.
use std::path::PathBuf;

use velosonic_core::net::download;
use windows_reactor::*;

#[derive(Clone, PartialEq)]
pub struct CoverInput {
    pub source: Option<(String, PathBuf)>,
    pub size: f64,
    pub radius: f64,
    /// Shown on an accent disc while there is no picture (artist avatars).
    pub initial: Option<String>,
}

pub struct Cover {
    ready: Option<PathBuf>,
}

impl Cover {
    fn load(&mut self, input: &CoverInput, context: &ComponentContext<Self>) {
        self.ready = None;
        let Some((url, path)) = input.source.clone() else {
            return;
        };
        if path.exists() {
            self.ready = Some(path);
        } else if !url.is_empty() {
            _ = context.spawn_background(move |_| {
                let _ = download(&url, &path);
                path
            });
        }
    }
}

impl Component for Cover {
    type Input = CoverInput;
    type Message = PathBuf;

    fn create(input: &CoverInput, context: &ComponentContext<Self>) -> Self {
        let mut cover = Self { ready: None };
        cover.load(input, context);
        cover
    }

    fn input_changed(&mut self, input: &CoverInput, context: &ComponentContext<Self>) {
        self.load(input, context);
    }

    fn update(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        // Recycled rows may receive the result of a previous item.
        let wanted = context.input().source.as_ref().map(|s| &s.1);
        if wanted == Some(&path) && path.exists() {
            self.ready = Some(path);
        }
    }

    fn view(&self, input: &CoverInput, _: &mut ViewContext<Self>) -> View {
        let image: View = match self.ready.as_ref().map(|p| Image::new().source_file(p)) {
            Some(Ok(image)) => image.stretch(Stretch::UniformToFill).into(),
            _ => match &input.initial {
                Some(initial) => TextBlock::new()
                    .text(initial)
                    .font_size(input.size * 0.36)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .foreground(ThemeBrush::SolidBackground)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center)
                    .into(),
                None => FontIcon::new()
                    .glyph("\u{E8D6}")
                    .font_size(input.size * 0.3)
                    .opacity(0.4)
                    .into(),
            },
        };
        Border::new()
            .width(input.size)
            .height(input.size)
            .corner_radius(input.radius)
            .background(if input.initial.is_some() {
                ThemeBrush::Accent
            } else {
                ThemeBrush::CardBackground
            })
            .content(image)
            .into()
    }
}

fn component(source: Option<(String, PathBuf)>, size: f64, radius: f64) -> View {
    View::component::<Cover>(CoverInput {
        source,
        size,
        radius,
        initial: None,
    })
}

/// A square cover with the corner radius that suits its size.
pub fn cover(source: Option<(String, PathBuf)>, size: f64) -> View {
    let radius = match size {
        s if s >= 300.0 => 16.0,
        s if s >= 100.0 => 12.0,
        _ => 6.0,
    };
    component(source, size, radius)
}

/// A round picture that falls back to the name's first letter.
pub fn avatar(source: Option<(String, PathBuf)>, name: &str, size: f64) -> View {
    let initial = name.chars().next().map(|c| c.to_uppercase().to_string());
    View::component::<Cover>(CoverInput {
        source,
        size,
        radius: size / 2.0,
        initial,
    })
}
