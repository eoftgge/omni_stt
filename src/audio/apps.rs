//! Captures what a single application plays, whatever device it plays through.
//!
//! Windows only. An application is known by the name of its executable: the
//! process id is new after every start.

#[cfg(windows)]
mod processes;
#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use unsupported as system;
#[cfg(windows)]
use windows as system;

pub use system::{AppCapture, is_supported, playing};

/// What the capture delivers. Windows converts to it from anything.
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;

/// The name as people know it.
pub fn title(name: &str) -> &str {
    match name.len().checked_sub(4) {
        Some(at) if name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".exe") => {
            &name[..at]
        }
        _ => name,
    }
}
