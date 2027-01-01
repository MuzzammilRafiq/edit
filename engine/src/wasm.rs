//! Scalar ABI for the optional Node renderer. No files, allocation or callbacks.
//! BigInt is used on the JS side of every i64 boundary.
use crate::{FrameRate, Window, motion};

#[unsafe(no_mangle)]
pub extern "C" fn frame_ns(num: u32, den: u32, frame: u64) -> u64 {
    FrameRate::new(num, den)
        .and_then(|r| r.frame_ns(frame))
        .expect("invalid frame clock")
}

#[unsafe(no_mangle)]
pub extern "C" fn valid_range(start: u64, end: u64, total: u64) -> bool {
    Window::new(start..end, total).is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn ease_window(time: u64, start: u64, duration: u64) -> f64 {
    motion::ease_window(time, start, duration)
}

#[unsafe(no_mangle)]
pub extern "C" fn bezier(progress: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    motion::Bezier(x1, y1, x2, y2).at(progress)
}
