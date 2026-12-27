//! Own playback pipeline: fetch → decode (Symphonia) → ReplayGain + EQ → WASAPI (cpal).
mod dsp;
mod engine;
mod formats;
mod source;

pub use engine::{Command, Engine, Event, Excerpt, State, check, excerpt};
pub use formats::{PLAYABLE, playable};
pub use source::Source;
