//! Talking to the Windows audio engine: output devices, each app's sound
//! session, and the two undocumented-but-stable policy interfaces for the
//! default device and per-app output (the ones EarTrumpet and SoundSwitch
//! rely on).

mod devices;
mod routing;
mod sessions;

pub use devices::{
    default_ids, default_output_id, defaults, device_by_id, device_name, enumerator, master,
    outputs, outputs_with_usb, set_calls_output, set_default_output, Defaults, MasterVolume,
};
pub use routing::PerAppRouting;
pub use sessions::{foreground_exe, read_sessions, sessions, LiveSession, NameCache, Sessions};
