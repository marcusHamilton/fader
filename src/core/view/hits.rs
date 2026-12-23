//! What can be clicked, and what the pointer is over or holding.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Group(usize),
    Mirror,
    /// The start level slider in the group editor.
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Slider(Slot),
    Mute(Slot),
    /// Anywhere on a card: the mouse wheel changes that level.
    Card(Slot),
    MirrorSwitch,
    /// Dual output's second device, which opens the list of devices.
    MirrorDevice,
    Output,
    Settings,
    EditGroups,
    Back,
    AddGroup,
    OpenGroup(usize),
    NameField,
    RemoveApp(usize),
    AddApp,
    StartSwitch,
    KeyChip(KeyKind),
    DeleteGroup,
    StartupSwitch,
    PopupSwitch,
    FollowHeadphonesSwitch,
    DiscordSwitch,
    AppIdField,
    OpenFile,
    Export,
    Import,
    Pick(usize),
    UpdateAction,
    AutoUpdateSwitch,
    /// The button on the main screen's banner.
    BannerAction,
}

#[derive(Debug, Clone, Default)]
pub struct Interaction {
    pub hover: Option<Hit>,
    pub dragging: Option<Slot>,
}
