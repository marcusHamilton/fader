//! What clicks, drags, the wheel and keys do in the window, without any
//! platform code. Windows and Linux both feed events in here and carry out
//! the commands that come back, so the window behaves the same everywhere
//! and the behaviour is tested once.

use crate::core::config::{Action, Target};
use crate::core::edit::{Edit, KeyKind};
use crate::core::hotkey::Hotkey;
use crate::core::view::{self, Hit, Interaction, Layout, Measure, Screen, Slot, Theme};
use std::time::{Duration, Instant};

/// What the window asks the app to do. The app does it, then gives the
/// window a fresh screen to show.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCmd {
    SetLevel(Slot, f32),
    EndDrag(Slot, f32),
    ToggleMute(Slot),
    Wheel(Slot, bool),
    ToggleMirror,
    OutputMenu,
    /// Choose dual output's second device.
    MirrorDeviceMenu,
    OpenSettings,
    Export,
    Import,
    AddAppMenu(usize),
    /// Check for an update, or install the one found.
    UpdateAction,
    /// Something was chosen on a list page.
    Picked(Pick, usize),
    Edit(Edit),
    /// Hotkeys must be off while a new key is being recorded.
    Recording(bool),
    /// The page or something on it changed; rebuild the screen.
    Refresh,
    /// Ctrl+V in a text field: the app reads the clipboard and hands the
    /// text to `Controller::paste`.
    Paste,
}

impl UiCmd {
    /// The group the command is about, if any. The window can still hold a
    /// group's number from before a reload or delete, so the app checks it.
    pub fn group(&self) -> Option<usize> {
        match *self {
            UiCmd::SetLevel(Slot::Group(g), _)
            | UiCmd::EndDrag(Slot::Group(g), _)
            | UiCmd::ToggleMute(Slot::Group(g))
            | UiCmd::Wheel(Slot::Group(g), _)
            | UiCmd::AddAppMenu(g) => Some(g),
            _ => None,
        }
    }

    /// A mute click or wheel turn as the hotkey action that does the same.
    pub fn as_action(&self) -> Option<Action> {
        let (slot, action): (Slot, fn(Target) -> Action) = match *self {
            UiCmd::ToggleMute(slot) => (slot, Action::ToggleMute),
            UiCmd::Wheel(slot, true) => (slot, Action::Up),
            UiCmd::Wheel(slot, false) => (slot, Action::Down),
            _ => return None,
        };
        let target = match slot {
            Slot::Group(g) => Target::Group(g),
            Slot::Mirror => Target::Mirror,
            Slot::Start => return None,
        };
        Some(action(target))
    }
}

/// A slider position rounded to the nearest whole percent.
fn whole_percent(level: f32) -> f32 {
    f32::from(percent(level)) / 100.0
}

/// A slider position (0.0–1.0) as a whole percentage.
pub fn percent(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Mixer,
    Groups,
    Group(usize),
    Settings,
    Picker(Pick),
}

/// What a list page is choosing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Output,
    /// Dual output's second device.
    MirrorDevice,
    /// An app to add to group `c`.
    App(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    Hand,
    Text,
}

/// The result of one event.
#[derive(Debug, Default, PartialEq)]
pub struct Out {
    pub cmds: Vec<UiCmd>,
    /// The window needs repainting.
    pub redraw: bool,
    /// Start (true) or stop (false) capturing the mouse, for slider drags.
    pub capture: Option<bool>,
    /// The window should close (hide).
    pub close: bool,
    /// The event was used (keys only); otherwise let the system have it.
    pub handled: bool,
}

pub const VK_BACK: u32 = 0x08;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_DELETE: u32 = 0x2E;
const VK_V: u32 = 0x56;
/// Discord's ids are 17 to 20 digits; a little room past that.
const MAX_APP_ID: usize = 25;

fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Tells a double click from two single ones, for platforms whose events
/// don't say. Windows does this itself, with the user's own speed setting.
#[derive(Debug, Default)]
pub struct DoubleClicks {
    last: Option<(Instant, f32, f32)>,
}

impl DoubleClicks {
    const WITHIN: Duration = Duration::from_millis(500);
    /// How far the pointer may move between the clicks, in DIPs.
    const NEAR: f32 = 4.0;

    /// Records a press and says whether it finishes a double click.
    pub fn is_double(&mut self, at: Instant, x: f32, y: f32) -> bool {
        let double = self.last.is_some_and(|(then, px, py)| {
            at.saturating_duration_since(then) <= Self::WITHIN
                && (x - px).abs() <= Self::NEAR
                && (y - py).abs() <= Self::NEAR
        });
        // A third quick click starts a new pair rather than another double.
        self.last = if double { None } else { Some((at, x, y)) };
        double
    }
}

pub struct Controller {
    pub page: Page,
    pub ui: Interaction,
    pub screen: Option<Screen>,
    pub layout: Option<Layout>,
    pub theme: Theme,
    /// The slider being dragged and its value, shown before the app confirms it.
    pub drag: Option<(Slot, f32)>,
    pub editing_name: Option<String>,
    /// The Discord Application ID being typed or pasted in Settings.
    pub editing_app_id: Option<String>,
    pub recording: Option<KeyKind>,
    pub error: Option<String>,
    pub confirm_delete: bool,
    /// Where the pointer last was, for platforms whose clicks don't say.
    pub pointer: Option<(f32, f32)>,
    /// The page a list page goes back to.
    picker_from: Page,
    /// Mouse wheel movement not yet turned into a step.
    wheel: i32,
}

/// The command a click sends straight to the app, if that's all it does.
fn command_for(hit: Hit) -> Option<UiCmd> {
    Some(match hit {
        Hit::Mute(slot) => UiCmd::ToggleMute(slot),
        Hit::MirrorSwitch => UiCmd::ToggleMirror,
        Hit::MirrorDevice => UiCmd::MirrorDeviceMenu,
        Hit::Output => UiCmd::OutputMenu,
        Hit::OpenFile => UiCmd::OpenSettings,
        Hit::Export => UiCmd::Export,
        Hit::Import => UiCmd::Import,
        Hit::UpdateAction => UiCmd::UpdateAction,
        Hit::AddGroup => UiCmd::Edit(Edit::AddGroup),
        _ => return None,
    })
}

impl Controller {
    pub fn new(theme: Theme) -> Controller {
        Controller {
            page: Page::Mixer,
            ui: Interaction::default(),
            screen: None,
            layout: None,
            theme,
            drag: None,
            editing_name: None,
            editing_app_id: None,
            recording: None,
            error: None,
            confirm_delete: false,
            pointer: None,
            picker_from: Page::Mixer,
            wheel: 0,
        }
    }

    pub fn relayout(&mut self, m: &dyn Measure) {
        if let Some(s) = &self.screen {
            self.layout = Some(view::layout(s, &self.theme, &self.ui, m));
        }
    }

    /// Shows `screen`. Returns false when it's the one already showing, so
    /// the window has nothing to redraw.
    pub fn set_screen(&mut self, screen: Screen, m: &dyn Measure) -> bool {
        if self.layout.is_some() && self.screen.as_ref() == Some(&screen) {
            return false;
        }
        self.screen = Some(screen);
        self.relayout(m);
        true
    }

    /// Switches light or dark. The next screen is laid out again.
    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.layout = None;
        }
    }

    /// Size of the window content in DIPs.
    pub fn size(&self) -> Option<(f32, f32)> {
        self.layout.as_ref().map(|l| (l.width, l.height))
    }

    /// Moves one slider without rebuilding the whole screen, for smooth dragging.
    pub fn patch_level(&mut self, slot: Slot, v: f32, m: &dyn Measure) {
        match (&mut self.screen, slot) {
            (Some(Screen::Mixer(mx)), Slot::Group(c)) => {
                if let Some(ch) = mx.groups.get_mut(c) {
                    ch.level = v;
                }
            }
            (Some(Screen::Mixer(mx)), Slot::Mirror) => mx.mirror.level = v,
            (Some(Screen::Group(g)), Slot::Start) => g.start = Some(v),
            _ => return,
        }
        self.relayout(m);
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.layout.as_ref().and_then(|l| l.hit(x, y))
    }

    pub fn cursor(&self) -> Cursor {
        match self.ui.hover {
            Some(Hit::NameField) => Cursor::Text,
            Some(Hit::Card(_)) | None => Cursor::Arrow,
            Some(_) => Cursor::Hand,
        }
    }

    fn set_hover(&mut self, h: Option<Hit>, m: &dyn Measure, out: &mut Out) {
        if self.ui.hover != h {
            self.ui.hover = h;
            self.relayout(m);
            out.redraw = true;
        }
    }

    fn finish_editing(&mut self, cmds: &mut Vec<UiCmd>) {
        if let (Some(name), Page::Group(c)) = (self.editing_name.take(), self.page) {
            cmds.push(UiCmd::Edit(Edit::Rename(c, name)));
        }
    }

    fn finish_app_id(&mut self, cmds: &mut Vec<UiCmd>) {
        if let Some(id) = self.editing_app_id.take() {
            cmds.push(UiCmd::Edit(Edit::SetDiscordApp(id)));
        }
    }

    /// Like finish_app_id, but only saves an ID that differs from the one
    /// shown, so clicking the box and leaving changes nothing.
    fn leave_app_id(&mut self, cmds: &mut Vec<UiCmd>) {
        let shown = match &self.screen {
            Some(Screen::Settings(v)) => v.discord.field.as_ref().map(|f| f.text.clone()),
            _ => None,
        };
        if self.editing_app_id.as_ref() == shown.as_ref().or(Some(&String::new())) {
            self.editing_app_id = None;
        }
        self.finish_app_id(cmds);
    }

    /// Whether typed keys go to a text field, so the app sends them here.
    pub fn typing(&self) -> bool {
        self.recording.is_none() && (self.editing_name.is_some() || self.editing_app_id.is_some())
    }

    fn parent(&self) -> Page {
        match self.page {
            Page::Group(_) => Page::Groups,
            Page::Picker(_) => self.picker_from,
            _ => Page::Mixer,
        }
    }

    fn go(&mut self, page: Page, cmds: &mut Vec<UiCmd>) {
        self.finish_editing(cmds);
        self.leave_app_id(cmds);
        if self.recording.take().is_some() {
            cmds.push(UiCmd::Recording(false));
        }
        self.page = page;
        self.confirm_delete = false;
        self.error = None;
        self.ui = Interaction::default();
        self.layout = None;
        cmds.push(UiCmd::Refresh);
    }

    /// Shows a list page. The app gives it a `Screen::Picker` on the refresh.
    pub fn open_picker(&mut self, p: Pick) -> Vec<UiCmd> {
        let mut cmds = Vec::new();
        if !matches!(self.page, Page::Picker(_)) {
            self.picker_from = self.page;
        }
        self.go(Page::Picker(p), &mut cmds);
        cmds
    }

    /// The window is closing (clicked away or Esc on the mixer). Finishes
    /// anything half done and goes back to the mixer for next time.
    pub fn close(&mut self) -> Vec<UiCmd> {
        let mut cmds = Vec::new();
        self.finish_editing(&mut cmds);
        // A typed Application ID is kept, as Enter would.
        self.leave_app_id(&mut cmds);
        if self.recording.take().is_some() {
            cmds.push(UiCmd::Recording(false));
        }
        if let Some((slot, v)) = self.drag.take() {
            cmds.push(UiCmd::EndDrag(slot, v));
        }
        self.ui = Interaction::default();
        self.confirm_delete = false;
        self.error = None;
        self.page = Page::Mixer;
        // Laid out afresh when it opens, without this time's hover.
        self.layout = None;
        cmds
    }

    pub fn mouse_move(&mut self, x: f32, y: f32, m: &dyn Measure) -> Out {
        let mut out = Out::default();
        self.pointer = Some((x, y));
        if let Some((slot, was)) = self.drag {
            let level = self.layout.as_ref().and_then(|l| l.slider_value(slot, x));
            // Levels are whole percents, so most pixels change nothing.
            if let Some(v) = level.map(whole_percent).filter(|v| *v != was) {
                self.drag = Some((slot, v));
                out.cmds.push(UiCmd::SetLevel(slot, v));
            }
        } else {
            let h = self.hit(x, y);
            self.set_hover(h, m, &mut out);
        }
        out
    }

    pub fn mouse_leave(&mut self, m: &dyn Measure) -> Out {
        let mut out = Out::default();
        if self.drag.is_none() {
            self.pointer = None;
            self.set_hover(None, m, &mut out);
        }
        out
    }

    pub fn mouse_down(&mut self, x: f32, y: f32) -> Out {
        let mut out = Out::default();
        let hit = self.hit(x, y);
        self.leave_other_modes(hit, &mut out.cmds);
        match hit {
            Some(Hit::Slider(slot)) => self.start_drag(slot, x, &mut out),
            Some(hit) => self.click(hit, &mut out.cmds),
            None => out.cmds.push(UiCmd::Refresh),
        }
        out
    }

    /// Clicking anything else ends typing a name, confirming a delete and
    /// recording a key.
    fn leave_other_modes(&mut self, hit: Option<Hit>, cmds: &mut Vec<UiCmd>) {
        if hit != Some(Hit::NameField) {
            self.finish_editing(cmds);
        }
        if hit != Some(Hit::AppIdField) {
            self.finish_app_id(cmds);
        }
        if hit != Some(Hit::DeleteGroup) {
            self.confirm_delete = false;
        }
        if !matches!(hit, Some(Hit::KeyChip(_))) && self.recording.take().is_some() {
            cmds.push(UiCmd::Recording(false));
        }
    }

    fn start_drag(&mut self, slot: Slot, x: f32, out: &mut Out) {
        let Some(v) = self.layout.as_ref().and_then(|l| l.slider_value(slot, x)) else {
            return;
        };
        let v = whole_percent(v);
        self.drag = Some((slot, v));
        self.ui.dragging = Some(slot);
        out.capture = Some(true);
        out.cmds.push(UiCmd::SetLevel(slot, v));
    }

    fn click(&mut self, hit: Hit, cmds: &mut Vec<UiCmd>) {
        if hit == Hit::MirrorSwitch && !self.mirror_device_chosen() {
            // Dual output can't start until it knows where to play.
            cmds.push(UiCmd::MirrorDeviceMenu);
        } else if let Some(cmd) = command_for(hit) {
            cmds.push(cmd);
        } else if let Some(edit) = self.switch_flip(hit) {
            cmds.push(UiCmd::Edit(edit));
        } else if let Some(page) = self.page_for(hit) {
            self.go(page, cmds);
        } else {
            self.click_on_group_page(hit, cmds);
        }
    }

    fn mirror_device_chosen(&self) -> bool {
        match &self.screen {
            Some(Screen::Mixer(m)) => m.mirror.device.is_some(),
            _ => true,
        }
    }

    /// A second click soon after the first, at the same place. The first
    /// click has already been handled as a click.
    pub fn double_click(&mut self, x: f32, y: f32) -> Out {
        let mut out = Out::default();
        if let (Page::Mixer, Some(Hit::Card(Slot::Group(g)))) = (self.page, self.hit(x, y)) {
            self.go(Page::Group(g), &mut out.cmds);
        }
        out
    }

    /// The edit a switch makes when clicked: the opposite of what it shows.
    fn switch_flip(&self, hit: Hit) -> Option<Edit> {
        match (hit, &self.screen) {
            (Hit::StartupSwitch, Some(Screen::Settings(v))) => {
                Some(Edit::SetStartAtLogin(!v.start_at_login))
            }
            (Hit::AutoUpdateSwitch, Some(Screen::Settings(v))) => {
                Some(Edit::SetAutoUpdate(!v.updates.auto))
            }
            (Hit::PopupSwitch, Some(Screen::Settings(v))) => Some(Edit::SetPopup(!v.popup)),
            (Hit::FollowHeadphonesSwitch, Some(Screen::Settings(v))) => {
                Some(Edit::SetFollowHeadphones(!v.follow_headphones))
            }
            (Hit::DiscordSwitch, Some(Screen::Settings(v))) => {
                Some(Edit::SetDiscord(!v.discord.on))
            }
            (Hit::StartSwitch, Some(Screen::Group(g))) => {
                let Page::Group(index) = self.page else {
                    return None;
                };
                let level = if g.start.is_some() { None } else { Some(50) };
                Some(Edit::SetStartLevel(index, level))
            }
            _ => None,
        }
    }

    /// The page a navigation click leads to.
    fn page_for(&self, hit: Hit) -> Option<Page> {
        match hit {
            Hit::Settings => Some(Page::Settings),
            Hit::EditGroups => Some(Page::Groups),
            Hit::OpenGroup(i) => Some(Page::Group(i)),
            Hit::Back => Some(self.parent()),
            _ => None,
        }
    }

    fn click_on_group_page(&mut self, hit: Hit, cmds: &mut Vec<UiCmd>) {
        match (hit, self.page) {
            (Hit::Pick(i), Page::Picker(picker)) => {
                cmds.push(UiCmd::Picked(picker, i));
                self.go(self.picker_from, cmds);
            }
            (Hit::NameField, _) => self.start_editing_name(cmds),
            (Hit::AppIdField, _) => self.start_editing_app_id(cmds),
            (Hit::RemoveApp(j), Page::Group(g)) => cmds.push(UiCmd::Edit(Edit::RemoveApp(g, j))),
            (Hit::AddApp, Page::Group(g)) => cmds.push(UiCmd::AddAppMenu(g)),
            (Hit::KeyChip(kind), _) => self.toggle_recording(kind, cmds),
            (Hit::DeleteGroup, Page::Group(g)) => self.delete_clicked(g, cmds),
            (Hit::Card(_), _) => cmds.push(UiCmd::Refresh),
            _ => {}
        }
    }

    fn start_editing_app_id(&mut self, cmds: &mut Vec<UiCmd>) {
        if self.editing_app_id.is_none() {
            if let Some(Screen::Settings(v)) = &self.screen {
                let saved = v.discord.field.as_ref().map(|f| f.text.clone());
                self.editing_app_id = Some(saved.unwrap_or_default());
            }
        }
        cmds.push(UiCmd::Refresh);
    }

    fn start_editing_name(&mut self, cmds: &mut Vec<UiCmd>) {
        if self.editing_name.is_none() {
            if let Some(Screen::Group(g)) = &self.screen {
                self.editing_name = Some(g.name.clone());
            }
        }
        cmds.push(UiCmd::Refresh);
    }

    /// Clicking a key starts recording it; clicking it again stops.
    fn toggle_recording(&mut self, kind: KeyKind, cmds: &mut Vec<UiCmd>) {
        if self.recording == Some(kind) {
            self.recording = None;
            cmds.push(UiCmd::Recording(false));
        } else {
            if self.recording.is_none() {
                cmds.push(UiCmd::Recording(true));
            }
            self.recording = Some(kind);
            self.error = None;
        }
        cmds.push(UiCmd::Refresh);
    }

    /// The first click asks to confirm; the second deletes the group.
    fn delete_clicked(&mut self, group: usize, cmds: &mut Vec<UiCmd>) {
        if self.confirm_delete {
            cmds.push(UiCmd::Edit(Edit::Delete(group)));
            self.go(Page::Groups, cmds);
        } else {
            self.confirm_delete = true;
            cmds.push(UiCmd::Refresh);
        }
    }

    pub fn mouse_up(&mut self) -> Out {
        let mut out = Out::default();
        if let Some((slot, v)) = self.drag.take() {
            self.ui.dragging = None;
            out.capture = Some(false);
            out.cmds.push(UiCmd::EndDrag(slot, v));
        }
        out
    }

    /// `delta` in Windows units: 120 per wheel notch. Touchpads send many
    /// small deltas, so this steps once per full notch.
    pub fn wheel(&mut self, x: f32, y: f32, delta: i32) -> Out {
        let mut out = Out::default();
        self.wheel += delta;
        while self.wheel.abs() >= 120 {
            let up = self.wheel > 0;
            self.wheel -= if up { 120 } else { -120 };
            match self.hit(x, y) {
                Some(Hit::Slider(Slot::Start)) => self.wheel_start_level(up, &mut out.cmds),
                Some(Hit::Card(s) | Hit::Slider(s) | Hit::Mute(s)) => {
                    out.cmds.push(UiCmd::Wheel(s, up));
                }
                _ => {}
            }
        }
        out
    }

    /// The wheel over the start level slider moves it 5% a notch.
    fn wheel_start_level(&mut self, up: bool, cmds: &mut Vec<UiCmd>) {
        const NOTCH: i16 = 5;
        let (Page::Group(g), Some(Screen::Group(view))) = (self.page, &self.screen) else {
            return;
        };
        let Some(now) = view.start else {
            return;
        };
        let moved = i16::from(percent(now)) + if up { NOTCH } else { -NOTCH };
        let level = u8::try_from(moved.clamp(0, 100)).unwrap_or(100);
        cmds.push(UiCmd::Edit(Edit::SetStartLevel(g, Some(level))));
    }

    /// A key press. `vk` uses Windows virtual-key codes on every platform.
    pub fn key(&mut self, vk: u32, mods: u32) -> Out {
        let mut out = Out {
            handled: true,
            ..Default::default()
        };
        if let Some(kind) = self.recording {
            self.record_key(kind, vk, mods, &mut out.cmds);
        } else if self.editing_name.is_some() {
            self.edit_name_key(vk, &mut out.cmds);
        } else if self.editing_app_id.is_some() {
            self.app_id_key(vk, mods, &mut out.cmds);
        } else if vk == VK_ESCAPE {
            self.escape(&mut out);
        } else {
            out.handled = false;
        }
        out
    }

    /// While recording a hotkey: Esc cancels, Backspace or Delete clears it,
    /// and any other key that's safe to take becomes the hotkey.
    fn record_key(&mut self, kind: KeyKind, vk: u32, mods: u32, cmds: &mut Vec<UiCmd>) {
        let cleared = vk == VK_BACK || vk == VK_DELETE;
        if vk == VK_ESCAPE || cleared {
            self.stop_recording(cmds);
            if cleared {
                self.set_key(kind, None, cmds);
            } else {
                cmds.push(UiCmd::Refresh);
            }
            return;
        }
        if is_modifier(vk) {
            return;
        }
        match Hotkey::from_parts(mods, vk) {
            Some(h) if h.safe_to_take() => {
                self.stop_recording(cmds);
                self.set_key(kind, Some(h), cmds);
            }
            Some(h) => self.show_error(
                format!("{h} alone would stop you typing it. Add Ctrl or Alt, or use an F key."),
                cmds,
            ),
            None => self.show_error(
                "That key can't be used as a hotkey. Try another.".into(),
                cmds,
            ),
        }
    }

    fn stop_recording(&mut self, cmds: &mut Vec<UiCmd>) {
        self.recording = None;
        cmds.push(UiCmd::Recording(false));
    }

    /// Saves a group's hotkey, when a group page is showing.
    fn set_key(&self, kind: KeyKind, key: Option<Hotkey>, cmds: &mut Vec<UiCmd>) {
        if let Page::Group(c) = self.page {
            cmds.push(UiCmd::Edit(Edit::SetKey(c, kind, key)));
        }
    }

    fn show_error(&mut self, message: String, cmds: &mut Vec<UiCmd>) {
        self.error = Some(message);
        cmds.push(UiCmd::Refresh);
    }

    /// While typing a group name: Enter saves, Esc cancels, Backspace deletes.
    fn edit_name_key(&mut self, vk: u32, cmds: &mut Vec<UiCmd>) {
        match vk {
            VK_RETURN => self.finish_editing(cmds),
            VK_ESCAPE => {
                self.editing_name = None;
                self.error = None;
            }
            VK_BACK => {
                if let Some(n) = &mut self.editing_name {
                    n.pop();
                }
            }
            _ => return,
        }
        cmds.push(UiCmd::Refresh);
    }

    /// While typing an Application ID: Enter saves, Esc cancels, Backspace
    /// deletes, and Ctrl+V pastes.
    fn app_id_key(&mut self, vk: u32, mods: u32, cmds: &mut Vec<UiCmd>) {
        match vk {
            VK_RETURN => self.finish_app_id(cmds),
            VK_ESCAPE => self.editing_app_id = None,
            VK_BACK => {
                if let Some(id) = &mut self.editing_app_id {
                    id.pop();
                }
            }
            VK_V if mods & crate::core::hotkey::MOD_CONTROL != 0 => {
                cmds.push(UiCmd::Paste);
                return;
            }
            _ => return,
        }
        cmds.push(UiCmd::Refresh);
    }

    /// Text from the clipboard, for the field being typed in. An
    /// Application ID keeps only its digits, so a pasted line with spaces
    /// or a label still works.
    pub fn paste(&mut self, text: &str) -> Out {
        let mut out = Out::default();
        if let Some(id) = &mut self.editing_app_id {
            id.extend(text.chars().filter(char::is_ascii_digit));
            id.truncate(MAX_APP_ID);
            out.cmds.push(UiCmd::Refresh);
        }
        out
    }

    /// Esc closes the window from the mixer, and goes back from anywhere else.
    fn escape(&mut self, out: &mut Out) {
        if self.page == Page::Mixer {
            out.close = true;
        } else {
            let to = self.parent();
            self.go(to, &mut out.cmds);
        }
    }

    /// Typed text, for the group name or the Application ID.
    pub fn char(&mut self, c: char) -> Out {
        let mut out = Out::default();
        if let Some(id) = &mut self.editing_app_id {
            out.handled = true;
            if c.is_ascii_digit() && id.len() < MAX_APP_ID {
                id.push(c);
                out.cmds.push(UiCmd::Refresh);
            }
            return out;
        }
        if let Some(n) = &mut self.editing_name {
            out.handled = true;
            if !c.is_control() && n.chars().count() < 32 && c != ';' {
                n.push(c);
                out.cmds.push(UiCmd::Refresh);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::view::*;

    fn group_screen() -> Screen {
        Screen::Group(GroupEditView {
            index: 1,
            name: "Discord".into(),
            editing_name: false,
            apps: vec!["Discord".into()],
            start: None,
            keys: [None, None, None],
            recording: None,
            error: None,
            confirm_delete: false,
        })
    }

    fn mixer_screen() -> Screen {
        Screen::Mixer(MixerView {
            output: "Headphones".into(),
            groups: vec![MixerGroup {
                name: "Everything".into(),
                detail: String::new(),
                level: 0.5,
                muted: false,
            }],
            mirror: MirrorView {
                device: Some("Speakers".into()),
                on: false,
                level: 1.0,
                muted: false,
            },
        })
    }

    fn center_of(c: &Controller, h: Hit) -> (f32, f32) {
        let l = c.layout.as_ref().unwrap();
        for yi in 0..(l.height as i32) {
            for xi in 0..(l.width as i32) {
                if l.hit(xi as f32 + 0.5, yi as f32 + 0.5) == Some(h) {
                    return (xi as f32 + 2.5, yi as f32 + 2.5);
                }
            }
        }
        panic!("{h:?} not on screen");
    }

    fn ctl(screen: Screen, page: Page) -> Controller {
        let mut c = Controller::new(Theme::DARK);
        c.page = page;
        c.set_screen(screen, &Approx);
        c
    }

    #[test]
    fn records_a_hotkey() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::KeyChip(KeyKind::Louder));
        let out = c.mouse_down(x, y);
        assert_eq!(out.cmds, vec![UiCmd::Recording(true), UiCmd::Refresh]);
        // Holding Ctrl alone does nothing yet.
        assert!(c
            .key(0x11, crate::core::hotkey::MOD_CONTROL)
            .cmds
            .is_empty());
        // A bare letter is refused with a reason.
        let out = c.key(b'M' as u32, 0);
        assert!(c.error.as_deref().unwrap().contains("typing"), "{out:?}");
        assert!(c.recording.is_some());
        let out = c.key(0x78, 0); // F9
        assert_eq!(
            out.cmds,
            vec![
                UiCmd::Recording(false),
                UiCmd::Edit(Edit::SetKey(1, KeyKind::Louder, Hotkey::parse("F9").ok()))
            ]
        );
        assert!(c.recording.is_none());
    }

    #[test]
    fn backspace_clears_and_escape_cancels_a_key() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::KeyChip(KeyKind::Mute));
        c.mouse_down(x, y);
        assert_eq!(
            c.key(VK_BACK, 0).cmds,
            vec![
                UiCmd::Recording(false),
                UiCmd::Edit(Edit::SetKey(1, KeyKind::Mute, None))
            ]
        );
        c.mouse_down(x, y);
        assert_eq!(
            c.key(VK_ESCAPE, 0).cmds,
            vec![UiCmd::Recording(false), UiCmd::Refresh]
        );
    }

    #[test]
    fn renames_by_typing() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::NameField);
        c.mouse_down(x, y);
        assert_eq!(c.editing_name.as_deref(), Some("Discord"));
        for _ in 0..7 {
            c.key(VK_BACK, 0);
        }
        for ch in "Voice;🎧".chars() {
            c.char(ch);
        }
        assert_eq!(c.editing_name.as_deref(), Some("Voice🎧"), "; is left out");
        let out = c.key(VK_RETURN, 0);
        assert_eq!(out.cmds[0], UiCmd::Edit(Edit::Rename(1, "Voice🎧".into())));
    }

    #[test]
    fn clicking_away_saves_the_name() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::NameField);
        c.mouse_down(x, y);
        c.char('!');
        let out = c.mouse_down(1.0, 1.0);
        assert!(out
            .cmds
            .contains(&UiCmd::Edit(Edit::Rename(1, "Discord!".into()))));
    }

    #[test]
    fn delete_needs_two_clicks() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::DeleteGroup);
        assert_eq!(c.mouse_down(x, y).cmds, vec![UiCmd::Refresh]);
        assert!(c.confirm_delete);
        // The screen redraws with the confirm button; it's still under the pointer.
        if let Some(Screen::Group(g)) = &mut c.screen {
            g.confirm_delete = true;
        }
        c.relayout(&Approx);
        let (x, y) = center_of(&c, Hit::DeleteGroup);
        let out = c.mouse_down(x, y);
        assert_eq!(out.cmds[0], UiCmd::Edit(Edit::Delete(1)));
        assert_eq!(c.page, Page::Groups);
    }

    #[test]
    fn slider_drag() {
        let mut c = ctl(mixer_screen(), Page::Mixer);
        let t = c.layout.as_ref().unwrap().track(Slot::Group(0)).unwrap();
        let out = c.mouse_down(t.x + t.w * 0.25, t.center_y());
        assert_eq!(out.capture, Some(true));
        assert!(
            matches!(out.cmds[0], UiCmd::SetLevel(Slot::Group(0), v) if (v - 0.25).abs() < 0.01)
        );
        let out = c.mouse_move(t.x + t.w * 2.0, t.center_y() + 80.0, &Approx);
        assert_eq!(
            out.cmds,
            vec![UiCmd::SetLevel(Slot::Group(0), 1.0)],
            "dragging past the end and off the track still works"
        );
        let out = c.mouse_up();
        assert_eq!(out.capture, Some(false));
        assert_eq!(out.cmds, vec![UiCmd::EndDrag(Slot::Group(0), 1.0)]);
    }

    #[test]
    fn wheel_steps_per_notch() {
        let mut c = ctl(mixer_screen(), Page::Mixer);
        let t = c.layout.as_ref().unwrap().track(Slot::Group(0)).unwrap();
        let (x, y) = (t.x + 10.0, t.center_y());
        let mut steps = 0;
        for _ in 0..12 {
            steps += c.wheel(x, y, 30).cmds.len();
        }
        assert_eq!(steps, 3, "360 units of touchpad scroll = 3 notches");
        assert_eq!(
            c.wheel(x, y, -120).cmds,
            vec![UiCmd::Wheel(Slot::Group(0), false)]
        );
    }

    #[test]
    fn escape_walks_back_then_closes() {
        let mut c = ctl(group_screen(), Page::Group(1));
        c.key(VK_ESCAPE, 0);
        assert_eq!(c.page, Page::Groups);
        c.key(VK_ESCAPE, 0);
        assert_eq!(c.page, Page::Mixer);
        assert!(c.key(VK_ESCAPE, 0).close);
        assert!(!c.key(b'A' as u32, 0).handled);
    }

    #[test]
    fn hover_and_cursor() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let (x, y) = center_of(&c, Hit::NameField);
        assert!(c.mouse_move(x, y, &Approx).redraw);
        assert_eq!(c.cursor(), Cursor::Text);
        assert!(
            !c.mouse_move(x, y, &Approx).redraw,
            "no repaint when nothing changed"
        );
        let (x, y) = center_of(&c, Hit::Back);
        c.mouse_move(x, y, &Approx);
        assert_eq!(c.cursor(), Cursor::Hand);
        assert!(c.mouse_leave(&Approx).redraw);
        assert_eq!(c.cursor(), Cursor::Arrow);
    }

    #[test]
    fn list_page_picks_and_goes_back() {
        let mut c = ctl(group_screen(), Page::Group(1));
        let cmds = c.open_picker(Pick::App(1));
        assert_eq!(c.page, Page::Picker(Pick::App(1)));
        assert!(cmds.contains(&UiCmd::Refresh));
        let picker = Screen::Picker(PickerView {
            title: "Add an app".into(),
            items: vec![
                PickItem {
                    label: "Game".into(),
                    detail: "Playing now".into(),
                    selected: false,
                },
                PickItem {
                    label: "Spotify".into(),
                    detail: String::new(),
                    selected: false,
                },
            ],
            empty: String::new(),
        });
        c.set_screen(picker, &Approx);
        let (x, y) = center_of(&c, Hit::Pick(1));
        let out = c.mouse_down(x, y);
        assert_eq!(out.cmds[0], UiCmd::Picked(Pick::App(1), 1));
        assert_eq!(c.page, Page::Group(1), "back to the group after picking");

        c.open_picker(Pick::Output);
        c.key(VK_ESCAPE, 0);
        assert_eq!(
            c.page,
            Page::Group(1),
            "Esc goes back to where the list was opened"
        );
    }

    #[test]
    fn mute_clicks_and_wheel_turns_act_like_hotkeys() {
        use crate::core::config::{Action, Target};
        assert_eq!(
            UiCmd::Wheel(Slot::Group(1), true).as_action(),
            Some(Action::Up(Target::Group(1)))
        );
        assert_eq!(
            UiCmd::Wheel(Slot::Mirror, false).as_action(),
            Some(Action::Down(Target::Mirror))
        );
        assert_eq!(
            UiCmd::ToggleMute(Slot::Group(0)).as_action(),
            Some(Action::ToggleMute(Target::Group(0)))
        );
        assert_eq!(UiCmd::Wheel(Slot::Start, true).as_action(), None);
        assert_eq!(UiCmd::Refresh.as_action(), None);
    }

    #[test]
    fn commands_name_the_group_they_change() {
        assert_eq!(UiCmd::SetLevel(Slot::Group(2), 0.5).group(), Some(2));
        assert_eq!(UiCmd::AddAppMenu(4).group(), Some(4));
        assert_eq!(UiCmd::SetLevel(Slot::Mirror, 0.5).group(), None);
        assert_eq!(percent(0.456), 46);
        assert_eq!(percent(1.7), 100);
    }

    #[test]
    fn double_clicking_a_group_opens_its_settings() {
        let mut c = ctl(mixer_screen(), Page::Mixer);
        let (x, y) = center_of(&c, Hit::Card(Slot::Group(0)));
        c.mouse_down(x, y);
        assert_eq!(c.page, Page::Mixer, "one click only selects");
        let out = c.double_click(x, y);
        assert_eq!(c.page, Page::Group(0));
        assert_eq!(out.cmds, vec![UiCmd::Refresh]);
    }

    #[test]
    fn double_clicks_are_quick_and_in_one_place() {
        let mut d = DoubleClicks::default();
        let t = Instant::now();
        assert!(!d.is_double(t, 10.0, 10.0));
        assert!(d.is_double(t + Duration::from_millis(300), 12.0, 11.0));
        assert!(
            !d.is_double(t + Duration::from_millis(400), 12.0, 11.0),
            "a third click starts again"
        );
        assert!(
            !d.is_double(t + Duration::from_millis(1200), 12.0, 11.0),
            "too slow"
        );
        assert!(
            !d.is_double(t + Duration::from_millis(1300), 40.0, 11.0),
            "moved away"
        );
    }

    #[test]
    fn dual_output_with_no_device_asks_for_one_first() {
        let mut screen = mixer_screen();
        if let Screen::Mixer(m) = &mut screen {
            m.mirror.device = None;
        }
        let mut c = ctl(screen, Page::Mixer);
        let (x, y) = center_of(&c, Hit::MirrorSwitch);
        let out = c.mouse_down(x, y);
        assert_eq!(out.cmds, vec![UiCmd::MirrorDeviceMenu]);
    }

    #[test]
    fn a_list_page_goes_back_where_it_was_opened() {
        let mut c = ctl(mixer_screen(), Page::Settings);
        c.open_picker(Pick::MirrorDevice);
        c.key(VK_ESCAPE, 0);
        assert_eq!(c.page, Page::Settings);
        c.page = Page::Mixer;
        c.open_picker(Pick::Output);
        c.key(VK_ESCAPE, 0);
        assert_eq!(c.page, Page::Mixer);
    }

    #[test]
    fn an_unchanged_screen_needs_no_redraw() {
        let mut c = ctl(mixer_screen(), Page::Mixer);
        assert!(!c.set_screen(mixer_screen(), &Approx));
        c.set_theme(Theme::LIGHT);
        assert!(
            c.set_screen(mixer_screen(), &Approx),
            "a new theme draws again"
        );
    }

    #[test]
    fn dragging_sends_a_level_only_when_the_percent_changes() {
        let mut c = ctl(mixer_screen(), Page::Mixer);
        let (x, y) = center_of(&c, Hit::Slider(Slot::Group(0)));
        c.mouse_down(x, y);
        let sent: usize = (0..40)
            .map(|i| c.mouse_move(x + i as f32 * 0.1, y, &Approx).cmds.len())
            .sum();
        assert!(sent <= 2, "4 pixels moved, {sent} levels sent");
    }

    #[test]
    fn the_wheel_moves_the_start_level() {
        let mut screen = group_screen();
        if let Screen::Group(g) = &mut screen {
            g.start = Some(0.5);
        }
        let mut c = ctl(screen, Page::Group(1));
        let (x, y) = center_of(&c, Hit::Slider(Slot::Start));
        let out = c.wheel(x, y, 120);
        assert_eq!(out.cmds.len(), 1);
        assert!(matches!(
            out.cmds[0],
            UiCmd::Edit(Edit::SetStartLevel(1, Some(_)))
        ));
    }

    fn settings_with_app_id_box(saved: &str) -> Screen {
        Screen::Settings(SettingsView {
            output: "Headphones".into(),
            mirror_device: None,
            follow_headphones: false,
            start_at_login: false,
            startup_title: "Start with Windows".into(),
            popup: true,
            version: String::new(),
            message: None,
            updates: UpdatesView {
                auto: true,
                status: String::new(),
                action: None,
                error: false,
            },
            discord: DiscordView {
                on: true,
                title: "Connect Discord".into(),
                text: String::new(),
                hint: None,
                connected: false,
                error: false,
                field: Some(AppIdField {
                    text: saved.into(),
                    editing: false,
                }),
            },
        })
    }

    #[test]
    fn an_application_id_is_typed_or_pasted_and_saved() {
        let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
        let (x, y) = center_of(&c, Hit::AppIdField);
        c.mouse_down(x, y);
        assert_eq!(c.editing_app_id.as_deref(), Some("12"));
        assert!(c.typing());
        c.char('3');
        c.char('x');
        assert_eq!(c.editing_app_id.as_deref(), Some("123"), "only digits");
        let out = c.key(0x56, crate::core::hotkey::MOD_CONTROL);
        assert_eq!(out.cmds, vec![UiCmd::Paste]);
        c.paste(" Application ID: 4567\n");
        assert_eq!(c.editing_app_id.as_deref(), Some("1234567"));
        let out = c.key(VK_RETURN, 0);
        assert!(out
            .cmds
            .contains(&UiCmd::Edit(Edit::SetDiscordApp("1234567".into()))));
        assert!(!c.typing());
    }

    #[test]
    fn closing_keeps_a_typed_application_id_and_ignores_an_untouched_one() {
        let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
        let (x, y) = center_of(&c, Hit::AppIdField);
        c.mouse_down(x, y);
        assert!(!c.close().iter().any(|m| matches!(m, UiCmd::Edit(_))));
        assert!(!c.typing(), "nothing left half typed when it opens again");
        let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
        c.mouse_down(x, y);
        c.char('3');
        assert!(c
            .close()
            .contains(&UiCmd::Edit(Edit::SetDiscordApp("123".into()))));
    }

    #[test]
    fn the_discord_switch_flips() {
        let mut c = ctl(settings_with_app_id_box(""), Page::Settings);
        let (x, y) = center_of(&c, Hit::DiscordSwitch);
        let out = c.mouse_down(x, y);
        assert!(out.cmds.contains(&UiCmd::Edit(Edit::SetDiscord(false))));
    }
}
