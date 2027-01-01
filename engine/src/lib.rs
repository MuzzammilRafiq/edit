//! Local film primitives. Portions adapted from Bloodshot, Copyright (c) 2026
//! Anomaly, MIT. See LICENSE-BLOODSHOT and ../library/guides/engine.md for source mappings.
//!
//! Films use the clock and motion curves. `sequence` and `ffmpeg` are experimental
//! and not connected to the film CLI, which has its own types in cli/src/plan.rs.

mod clock;
pub mod ffmpeg;
pub mod motion;
pub mod sequence;

pub use clock::{FrameRate, Window};
