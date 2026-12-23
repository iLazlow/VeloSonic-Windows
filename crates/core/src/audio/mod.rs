//! Own playback pipeline: fetch → decode (Symphonia) → ReplayGain + EQ → WASAPI (cpal).
mod dsp;
mod engine;
mod formats;
mod source;

pub use engine::{Command, Engine, Event, State};
pub use formats::playable;
pub use source::Source;
