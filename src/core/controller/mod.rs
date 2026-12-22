//! What clicks, drags, the wheel and keys do in the window, without any
//! platform code. Windows and Linux both feed events in here and carry out
//! the commands that come back, so the window behaves the same everywhere
//! and the behaviour is tested once.

use crate::core::config::{Action, Target};
use crate::core::edit::{Edit, KeyKind};
use crate::core::hotkey::Hotkey;
use crate::core::view::{self, Hit, Interaction, Layout, Measure, Screen, Slot, Theme};
use std::time::{Duration, Instant};

mod text;
pub use text::TextField;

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

/// Shift, Ctrl, Alt and Win, which only ever go with another key.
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
    /// The text box being typed in: a group's name, or the Discord
    /// Application ID in Settings.
    pub text: Option<TextField>,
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
            text: None,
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

    /// Saves what was typed, as Enter does.
    fn finish_text(&mut self, cmds: &mut Vec<UiCmd>) {
        if let Some(field) = self.text.take() {
            cmds.push(UiCmd::Edit(field.edit()));
        }
    }

    /// Saves what was typed when it differs from what the box showed, as
    /// leaving the box does; clicking into it and away changes nothing.
    fn leave_text(&mut self, cmds: &mut Vec<UiCmd>) {
        if self.text.as_ref().is_some_and(|f| !f.changed()) {
            self.text = None;
        }
        self.finish_text(cmds);
    }

    /// The group name being typed, if any.
    pub fn editing_name(&self) -> Option<&str> {
        self.text
            .as_ref()
            .filter(|f| f.is_name())
            .map(|f| f.text.as_str())
    }

    /// The Application ID being typed, if any.
    pub fn editing_app_id(&self) -> Option<&str> {
        self.text
            .as_ref()
            .filter(|f| !f.is_name())
            .map(|f| f.text.as_str())
    }

    /// Whether typed keys go to a text field, so the app sends them here.
    pub fn typing(&self) -> bool {
        self.recording.is_none() && self.text.is_some()
    }

    fn parent(&self) -> Page {
        match self.page {
            Page::Group(_) => Page::Groups,
            Page::Picker(_) => self.picker_from,
            _ => Page::Mixer,
        }
    }

    fn go(&mut self, page: Page, cmds: &mut Vec<UiCmd>) {
        self.leave_text(cmds);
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
        // What was typed is kept, as leaving the box would.
        self.leave_text(&mut cmds);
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
        if !matches!(hit, Some(Hit::NameField | Hit::AppIdField)) {
            self.leave_text(cmds);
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
            (Hit::NameField | Hit::AppIdField, _) => self.start_typing(hit, cmds),
            (Hit::RemoveApp(j), Page::Group(g)) => cmds.push(UiCmd::Edit(Edit::RemoveApp(g, j))),
            (Hit::AddApp, Page::Group(g)) => cmds.push(UiCmd::AddAppMenu(g)),
            (Hit::KeyChip(kind), _) => self.toggle_recording(kind, cmds),
            (Hit::DeleteGroup, Page::Group(g)) => self.delete_clicked(g, cmds),
            (Hit::Card(_), _) => cmds.push(UiCmd::Refresh),
            _ => {}
        }
    }

    /// Starts typing in the box that was clicked, from what it shows.
    fn start_typing(&mut self, hit: Hit, cmds: &mut Vec<UiCmd>) {
        let field = match (hit, &self.screen, self.page) {
            (Hit::NameField, Some(Screen::Group(g)), Page::Group(c)) => {
                Some(TextField::group_name(c, &g.name))
            }
            (Hit::AppIdField, Some(Screen::Settings(v)), _) => {
                let shown = v.discord.field.as_ref().map(|f| f.text.as_str());
                Some(TextField::app_id(shown.unwrap_or_default()))
            }
            _ => None,
        };
        if self.text.as_ref().map(TextField::is_name) != field.as_ref().map(TextField::is_name) {
            // Another box than the one being typed in: that one is left.
            self.leave_text(cmds);
            self.text = field;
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
        } else if self.text.is_some() {
            self.text_key(vk, mods, &mut out.cmds);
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

    /// While typing: Enter saves, Esc cancels, Backspace deletes, and
    /// Ctrl+V pastes where the box takes it.
    fn text_key(&mut self, vk: u32, mods: u32, cmds: &mut Vec<UiCmd>) {
        let pastes = self.text.as_ref().is_some_and(TextField::takes_paste);
        match vk {
            VK_RETURN => self.finish_text(cmds),
            VK_ESCAPE => {
                self.text = None;
                self.error = None;
            }
            VK_BACK => {
                if let Some(field) = &mut self.text {
                    field.text.pop();
                }
            }
            VK_V if pastes && mods & crate::core::hotkey::MOD_CONTROL != 0 => {
                cmds.push(UiCmd::Paste);
                return;
            }
            _ => return,
        }
        cmds.push(UiCmd::Refresh);
    }

    /// Text from the clipboard, for the box being typed in.
    pub fn paste(&mut self, text: &str) -> Out {
        let mut out = Out::default();
        if self.text.as_mut().is_some_and(|f| f.paste(text)) {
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

    /// A typed character, for the box being typed in.
    pub fn char(&mut self, c: char) -> Out {
        let mut out = Out::default();
        if let Some(field) = &mut self.text {
            out.handled = true;
            if field.type_char(c) {
                out.cmds.push(UiCmd::Refresh);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
