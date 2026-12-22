//! Talking to the Windows audio engine: output devices, each app's sound
//! session, and the two undocumented-but-stable policy interfaces for the
//! default device and per-app output (the ones EarTrumpet and SoundSwitch
//! rely on).

mod devices;
mod routing;
mod sessions;

pub use devices::{
    default_output_id, device_by_id, enumerator, master, outputs, outputs_with_usb,
    set_default_output, MasterVolume,
};
pub use routing::PerAppRouting;
pub use sessions::{foreground_exe, read_sessions, sessions, LiveSession, NameCache, Sessions};
