//! What each screen shows, as plain data the app fills in.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct MixerGroup {
    pub name: String,
    /// Who's in it right now, e.g. "Chrome, Spotify +2" or "Nothing playing".
    pub detail: String,
    pub level: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorView {
    /// The second device's short name, or None when settings don't name one.
    pub device: Option<String>,
    pub on: bool,
    pub level: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixerView {
    pub output: String,
    pub groups: Vec<MixerGroup>,
    pub mirror: MirrorView,
    /// A card above the groups: something to set up, or a problem.
    pub banner: Option<Banner>,
}

/// A card across the top of the main screen, with an optional button.
#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    pub title: String,
    pub detail: String,
    /// The button's label.
    pub action: Option<String>,
    pub error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupSummary {
    pub name: String,
    /// "Everything else, Windows sounds"
    pub apps: String,
    /// "F7  F8  Ctrl+F7"
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupEditView {
    pub index: usize,
    pub name: String,
    pub editing_name: bool,
    pub apps: Vec<String>,
    pub start: Option<f32>,
    /// Louder, Quieter, Mute.
    pub keys: [Option<String>; 3],
    pub recording: Option<KeyKind>,
    pub error: Option<String>,
    /// The delete button was pressed once and now asks to be pressed again.
    pub confirm_delete: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsView {
    /// The main output's short name.
    pub output: String,
    /// Dual output's second device, if one is chosen.
    pub mirror_device: Option<String>,
    pub follow_headphones: bool,
    pub start_at_login: bool,
    /// "Start with Windows", or "Start when you log in" on Linux.
    pub startup_title: String,
    pub popup: bool,
    pub version: String,
    /// The result of the last export or import.
    pub message: Option<Notice>,
    pub updates: UpdatesView,
    /// The Discord music bot switch and where its link stands.
    pub discord: DiscordView,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiscordView {
    pub on: bool,
    /// "Discord music bot", or "Connect Discord" while it needs an app.
    pub title: String,
    pub text: String,
    /// What to do next, under the card.
    pub hint: Option<String>,
    pub connected: bool,
    pub error: bool,
    /// The Application ID box, when you use your own app or need one.
    pub field: Option<AppIdField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppIdField {
    pub text: String,
    pub editing: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatesView {
    pub auto: bool,
    /// Where the last check stands, in words.
    pub status: String,
    /// The button's label ("Check now", "Update now"), if there's one.
    pub action: Option<String>,
    pub error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// One choice in a list page.
#[derive(Debug, Clone, PartialEq)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub selected: bool,
}

/// A page with a list to pick one thing from, for places that have no
/// native popup menu (Linux).
#[derive(Debug, Clone, PartialEq)]
pub struct PickerView {
    pub title: String,
    pub items: Vec<PickItem>,
    /// Shown when the list is empty.
    pub empty: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Mixer(MixerView),
    Groups(Vec<GroupSummary>),
    Group(GroupEditView),
    Settings(SettingsView),
    Picker(PickerView),
}
