//! Cover art with a disk cache.
//!
//! The server takes a while to scale a picture for the first time, so covers are fetched by a
//! few threads of their own. Only what is on screen is asked for.
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use velosonic_core::net::download;
use windows_reactor::*;

const WORKERS: usize = 12;

/// A request that failed after this long was not refused: the server is stuck. Asking again
/// right away would only add to its load.
const STUCK: Duration = Duration::from_secs(8);

/// One picture someone on screen waits for.
struct Waiter {
    /// Gone once the cover scrolled away or shows something else.
    alive: Weak<()>,
    done: Box<dyn FnOnce() + Send>,
}

struct Wanted {
    url: String,
    waiters: Vec<Waiter>,
}

#[derive(Default)]
struct Queue {
    /// The covers on screen, in the order they appeared.
    order: VecDeque<PathBuf>,
    wanted: HashMap<PathBuf, Wanted>,
}

impl Queue {
    fn want(&mut self, url: String, path: PathBuf, waiter: Waiter) {
        match self.wanted.get_mut(&path) {
            Some(wanted) => wanted.waiters.push(waiter),
            None => {
                self.order.push_back(path.clone());
                self.wanted.insert(
                    path,
                    Wanted {
                        url,
                        waiters: vec![waiter],
                    },
                );
            }
        }
    }

    fn next(&mut self) -> Option<(PathBuf, String, Vec<Waiter>)> {
        while let Some(path) = self.order.pop_front() {
            let Some(mut wanted) = self.wanted.remove(&path) else {
                continue;
            };
            // Rows that were scrolled past need no picture anymore.
            wanted.waiters.retain(|w| w.alive.strong_count() > 0);
            if !wanted.waiters.is_empty() {
                return Some((path, wanted.url, wanted.waiters));
            }
        }
        None
    }
}

static QUEUE: LazyLock<Arc<(Mutex<Queue>, Condvar)>> = LazyLock::new(|| {
    let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
    for _ in 0..WORKERS {
        let shared = shared.clone();
        std::thread::spawn(move || work(&shared));
    }
    shared
});

fn work((queue, more): &(Mutex<Queue>, Condvar)) {
    let lock = || queue.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let (path, url, waiters) = {
            let mut queue = lock();
            loop {
                if let Some(job) = queue.next() {
                    break job;
                }
                queue = more.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        let start = Instant::now();
        if !path.exists() && download(&url, &path).is_err() && start.elapsed() < STUCK {
            // Networks and servers hiccup; one more try.
            std::thread::sleep(Duration::from_millis(800));
            let _ = download(&url, &path);
        }
        for waiter in waiters {
            (waiter.done)();
        }
    }
}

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
    /// Replaced with each new picture, so the queue knows which are still wanted.
    wanted: Arc<()>,
}

impl Cover {
    fn load(&mut self, input: &CoverInput, context: &ComponentContext<Self>) {
        self.ready = None;
        self.wanted = Arc::new(());
        let Some((url, path)) = input.source.clone() else {
            return;
        };
        if path.exists() {
            self.ready = Some(path);
        } else if !url.is_empty() {
            let completion = context.completion();
            let shown = path.clone();
            let waiter = Waiter {
                alive: Arc::downgrade(&self.wanted),
                done: Box::new(move || _ = completion.complete(shown)),
            };
            let (queue, more) = &**QUEUE;
            queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .want(url, path, waiter);
            more.notify_one();
        }
    }
}

impl Component for Cover {
    type Input = CoverInput;
    type Message = PathBuf;

    fn create(input: &CoverInput, context: &ComponentContext<Self>) -> Self {
        let mut cover = Self {
            ready: None,
            wanted: Arc::new(()),
        };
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
    component(source, size, radius(size))
}

pub fn radius(size: f64) -> f64 {
    match size {
        s if s >= 300.0 => 16.0,
        s if s >= 100.0 => 12.0,
        _ => 6.0,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_on_screen_is_loaded_and_once() {
        let mut queue = Queue::default();
        let waiter = |alive: &Arc<()>| Waiter {
            alive: Arc::downgrade(alive),
            done: Box::new(|| {}),
        };
        let (here, gone) = (Arc::new(()), Arc::new(()));
        queue.want("a".into(), "scrolled-past".into(), waiter(&gone));
        queue.want("b".into(), "shown".into(), waiter(&here));
        queue.want("b".into(), "shown".into(), waiter(&here));
        drop(gone);
        let Some((path, _, waiters)) = queue.next() else {
            panic!("nothing shown");
        };
        assert_eq!((path, waiters.len()), (PathBuf::from("shown"), 2));
        assert!(queue.next().is_none());
    }
}
