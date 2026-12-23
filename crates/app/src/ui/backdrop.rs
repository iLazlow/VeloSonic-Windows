//! Blurred cover art behind headers and the now-playing page. The reactor has no blur effect,
//! so a small blurred copy of the cover is computed once and stretched by XAML.
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use velosonic_core::net::download;
use windows_reactor::*;

/// Where to get the small picture from and where to keep it.
#[derive(Clone, PartialEq)]
pub struct Source {
    /// Empty: only use what is on disk.
    pub url: String,
    pub small: PathBuf,
    /// The full-size cover, usable when the small one cannot be downloaded.
    pub full: PathBuf,
}

fn blurred_path(source: &Source) -> PathBuf {
    source.small.with_extension("blur.png")
}

fn render(source: &Source) -> Option<()> {
    if !source.small.exists() && !source.url.is_empty() {
        download(&source.url, &source.small).ok()?;
    }
    let bytes = std::fs::read(&source.small)
        .or_else(|_| std::fs::read(&source.full))
        .ok()?;
    let mut picture = image::load_from_memory(&bytes).ok()?.to_rgba8();
    // Station logos are often transparent; blurring those directly leaves bright fringes.
    for pixel in picture.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u32::from(pixel[channel]) * alpha + 28 * (255 - alpha)) / 255) as u8;
        }
        pixel[3] = 255;
    }
    let small = image::DynamicImage::ImageRgba8(picture)
        .resize_exact(48, 48, FilterType::Triangle)
        .blur(4.0);
    let large = small.resize_exact(384, 384, FilterType::Gaussian).to_rgb8();
    // Written under another name first: an existing file counts as finished.
    let target = blurred_path(source);
    let temp = target.with_extension(format!("tmp{:?}", std::thread::current().id()));
    large
        .save_with_format(&temp, image::ImageFormat::Png)
        .ok()?;
    std::fs::rename(&temp, &target).ok()
}

struct Backdrop {
    ready: Option<PathBuf>,
}

impl Backdrop {
    fn load(&mut self, input: &Option<Source>, context: &ComponentContext<Self>) {
        self.ready = None;
        let Some(source) = input.clone() else { return };
        let target = blurred_path(&source);
        if target.exists() {
            self.ready = Some(target);
        } else {
            _ = context.spawn_background(move |_| {
                render(&source);
                target
            });
        }
    }
}

impl Component for Backdrop {
    type Input = Option<Source>;
    type Message = PathBuf;

    fn create(input: &Option<Source>, context: &ComponentContext<Self>) -> Self {
        let mut backdrop = Self { ready: None };
        backdrop.load(input, context);
        backdrop
    }

    fn input_changed(&mut self, input: &Option<Source>, context: &ComponentContext<Self>) {
        self.load(input, context);
    }

    fn update(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        let wanted = context.input().as_ref().map(blurred_path);
        if wanted.as_deref() == Some(Path::new(&path)) && path.exists() {
            self.ready = Some(path);
        }
    }

    fn view(&self, _: &Option<Source>, _: &mut ViewContext<Self>) -> View {
        match self.ready.as_ref().map(|p| Image::new().source_file(p)) {
            Some(Ok(image)) => image.stretch(Stretch::UniformToFill).into(),
            _ => Border::new().into(),
        }
    }
}

pub fn backdrop(source: Option<Source>) -> View {
    View::component::<Backdrop>(source)
}
