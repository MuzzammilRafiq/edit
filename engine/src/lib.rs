//! Local film primitives. Portions adapted from Bloodshot, Copyright (c) 2026
//! Anomaly, MIT. See LICENSE-BLOODSHOT and README.md for source mappings.

mod clock;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffmpeg;
pub mod motion;
pub mod sequence;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use clock::{FrameRate, Window};
