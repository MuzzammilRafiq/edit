//! Local film primitives. Portions adapted from Bloodshot, Copyright (c) 2026
//! Anomaly, MIT. See LICENSE-BLOODSHOT and ../library/guides/engine.md for source mappings.

mod clock;
pub mod ffmpeg;
pub mod motion;
pub mod sequence;

pub use clock::{FrameRate, Window};
