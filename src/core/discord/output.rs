//! Keeping Discord's voice on Fader's main output. Discord can be set to
//! play calls on one device of its own choosing rather than on "Default",
//! and it then stays there when you switch to headphones, or on a
//! Voicemeeter input left over from before Fader. While Fader is connected
//! it moves Discord along, as choosing the device in Discord's Voice &
//! Video settings would. A device chosen in Discord that has never been
//! the main output (a headset kept for calls) is left alone.

use crate::core::devices::{is_virtual_mixer, DeviceInfo};
use serde_json::Value;

/// Discord's id for "Default": the system's default output.
pub const DEFAULT: &str = "default";

/// Discord's voice output: the device it plays on and the ones it offers.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceOutput {
    pub device_id: String,
    pub devices: Vec<DeviceInfo>,
}

impl VoiceOutput {
    /// From Discord's answer to GET_VOICE_SETTINGS.
    pub fn from_settings(settings: &Value) -> Option<VoiceOutput> {
        let output = settings.get("output")?;
        let device_id = output.get("device_id")?.as_str()?.to_string();
        let devices = output
            .get("available_devices")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(device_of).collect())
            .unwrap_or_default();
        Some(VoiceOutput { device_id, devices })
    }

    /// The name Discord shows for the device it plays on.
    pub fn current_name(&self) -> String {
        if self.device_id == DEFAULT {
            return "Default".into();
        }
        self.current()
            .map_or_else(|| self.device_id.clone(), |d| d.name.clone())
    }

    /// The names Discord offers, for the log.
    pub fn offered(&self) -> String {
        let names: Vec<&str> = self.devices.iter().map(|d| d.name.as_str()).collect();
        names.join(", ")
    }

    fn current(&self) -> Option<&DeviceInfo> {
        self.devices.iter().find(|d| d.id == self.device_id)
    }

    /// Discord's entry for `device`, an output as the system names it: the
    /// same id, then the same name, then the one name that contains the
    /// other.
    pub fn entry_for(&self, device: &DeviceInfo) -> Option<&DeviceInfo> {
        let mut real = self.devices.iter().filter(|d| d.id != DEFAULT);
        let same_id = |d: &&DeviceInfo| {
            !device.id.is_empty()
                && (d.id.eq_ignore_ascii_case(&device.id) || d.id.contains(&device.id))
        };
        if let Some(d) = real.clone().find(same_id) {
            return Some(d);
        }
        let wanted = device.name.trim().to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        if let Some(d) = real
            .clone()
            .find(|d| d.name.trim().to_lowercase() == wanted)
        {
            return Some(d);
        }
        let close = |d: &&DeviceInfo| {
            let name = d.name.trim().to_lowercase();
            name.len() >= 3 && (name.contains(&wanted) || wanted.contains(&name))
        };
        let first = real.find(close)?;
        // Two close names could be either: better to leave Discord be.
        let second = self
            .devices
            .iter()
            .filter(|d| d.id != DEFAULT && d.id != first.id)
            .find(close);
        second.is_none().then_some(first)
    }

    /// Discord's "Default" entry, as it lists it.
    fn default_entry(&self) -> DeviceInfo {
        self.devices
            .iter()
            .find(|d| d.id == DEFAULT)
            .cloned()
            .unwrap_or_else(|| DeviceInfo {
                id: DEFAULT.into(),
                name: "Default".into(),
            })
    }
}

fn device_of(entry: &Value) -> Option<DeviceInfo> {
    Some(DeviceInfo {
        id: entry.get("id")?.as_str()?.to_string(),
        name: entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

/// What to do with Discord's voice output, given the main output.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputMove {
    /// It's on Default, which follows the system's main output.
    OnDefault,
    /// It already plays on the main output.
    AlreadyThere,
    /// It's on a device chosen in Discord that has never been the main
    /// output, such as a headset kept for calls.
    ChosenInDiscord,
    /// Move it to this device of Discord's list.
    To(DeviceInfo),
}

/// Where Discord's voice should go now that `main` is the main output.
/// `before` are the main outputs from earlier in this run: Discord on one
/// of them was following the main output and got left behind, as it is on
/// a virtual mixer like Voicemeeter or a device that's gone.
pub fn next_output(voice: &VoiceOutput, main: &DeviceInfo, before: &[DeviceInfo]) -> OutputMove {
    if voice.device_id == DEFAULT {
        return OutputMove::OnDefault;
    }
    let target = voice.entry_for(main);
    if target.is_some_and(|t| t.id == voice.device_id) {
        return OutputMove::AlreadyThere;
    }
    let left_behind = match voice.current() {
        None => true,
        Some(current) => {
            is_virtual_mixer(&current.name)
                || before
                    .iter()
                    .any(|b| voice.entry_for(b).is_some_and(|e| e.id == current.id))
        }
    };
    if !left_behind {
        return OutputMove::ChosenInDiscord;
    }
    OutputMove::To(target.cloned().unwrap_or_else(|| voice.default_entry()))
}

/// What to do with Discord's voice output now: the device to move it to,
/// if any, and the log line that says where it plays (once moved).
pub(super) fn plan(voice: &VoiceOutput, mains: &MainOutputs) -> (Option<DeviceInfo>, String) {
    let current = voice.current_name();
    let Some(main) = &mains.now else {
        return (None, format!("Discord: its voice output is {current}"));
    };
    match next_output(voice, main, &mains.before) {
        OutputMove::OnDefault => (
            None,
            format!(
                "Discord: its voice output is Default, which plays on the main output ({})",
                main.name
            ),
        ),
        OutputMove::AlreadyThere => (None, format!("Discord: its voice output is {current}")),
        OutputMove::ChosenInDiscord => (
            None,
            format!(
                "Discord: its voice output stays on {current}, chosen in Discord; the main output is {}. Discord offers: {}",
                main.name,
                voice.offered()
            ),
        ),
        OutputMove::To(to) => {
            let line = format!(
                "Discord: its voice output moved from {current} to {}, following the main output",
                to.name
            );
            (Some(to), line)
        }
    }
}

/// The main output as Fader last heard it, and the ones before it.
#[derive(Debug, Default)]
pub(super) struct MainOutputs {
    pub(super) now: Option<DeviceInfo>,
    pub(super) before: Vec<DeviceInfo>,
    /// Set when the main output changed and Discord hasn't been looked at
    /// since.
    pub(super) unseen: bool,
}

/// How many earlier main outputs are kept.
const KEPT: usize = 8;

impl MainOutputs {
    /// The main output is now `main`; the one before it is remembered.
    pub(super) fn became(&mut self, main: DeviceInfo) {
        if self.now.as_ref().is_some_and(|now| now.id == main.id) {
            return;
        }
        if let Some(old) = self.now.take() {
            self.before.retain(|b| b.id != old.id && b.id != main.id);
            self.before.push(old);
            if self.before.len() > KEPT {
                self.before.remove(0);
            }
        }
        self.now = Some(main);
        self.unseen = true;
    }
}
