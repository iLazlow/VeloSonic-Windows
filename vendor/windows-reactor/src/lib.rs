#![doc = include_str!("../readme.md")]

mod application;
mod component;
mod declaration;
mod generated;
mod ir;
mod native;
mod reconcile;
mod reference;
mod sealed {
    pub trait PayloadCallback<T> {}
    pub trait Sealed {}
    pub trait UnitCallback {}
}
mod window;

static RIGHT_TO_LEFT: AtomicBool = AtomicBool::new(false);

/// VeloSonic: mirrors windows and dialogs created from now on, for languages written from right
/// to left. Elements showing a composition visual stay as they are, since XAML would mirror it.
pub fn set_right_to_left(on: bool) {
    RIGHT_TO_LEFT.store(on, Ordering::Relaxed);
}

pub(crate) fn right_to_left() -> bool {
    RIGHT_TO_LEFT.load(Ordering::Relaxed)
}

use std::any::*;
use std::cell::*;
use std::collections::*;
use std::fmt;
use std::marker::PhantomData;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::rc::{Weak, *};
use std::sync::atomic::*;
use std::sync::{Weak as SyncWeak, *};
use std::time::*;

pub use application::*;
pub(crate) use sealed::Sealed;

pub use component::*;
pub use declaration::*;
use generated::*;
use ir::*;
use native::*;
pub use native::{App, ScreenPoint, WindowTitleBarHeight};
use reconcile::*;
pub use reference::*;
pub use window::*;
pub use windows_time::{DateTime, TimeSpan};

#[cfg(test)]
mod tests;
