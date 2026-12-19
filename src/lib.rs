//! Fader: per-app volume, hotkeys and dual output for Windows, with no driver.
pub mod core;
#[cfg(windows)]
pub mod win;
