//! Fader: per-app volume, hotkeys and dual output for Windows, with no driver.
pub mod core;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(not(windows))]
pub mod skia;
#[cfg(windows)]
pub mod win;
