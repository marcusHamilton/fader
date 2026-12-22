//! Keys and typing: recording a hotkey, typing in a box, pasting, and Esc.

use super::*;

impl Controller {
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
    pub(super) fn record_key(&mut self, kind: KeyKind, vk: u32, mods: u32, cmds: &mut Vec<UiCmd>) {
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

    /// Stops recording a hotkey, if one is being recorded.
    pub(super) fn stop_recording(&mut self, cmds: &mut Vec<UiCmd>) {
        if self.recording.take().is_some() {
            cmds.push(UiCmd::Recording(false));
        }
    }

    /// Saves a group's hotkey, when a group page is showing.
    pub(super) fn set_key(&self, kind: KeyKind, key: Option<Hotkey>, cmds: &mut Vec<UiCmd>) {
        if let Page::Group(c) = self.page {
            cmds.push(UiCmd::Edit(Edit::SetKey(c, kind, key)));
        }
    }

    pub(super) fn show_error(&mut self, message: String, cmds: &mut Vec<UiCmd>) {
        self.error = Some(message);
        cmds.push(UiCmd::Refresh);
    }

    /// While typing: Enter saves, Esc cancels, Backspace deletes, and
    /// Ctrl+V pastes where the box takes it.
    pub(super) fn text_key(&mut self, vk: u32, mods: u32, cmds: &mut Vec<UiCmd>) {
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
    pub(super) fn escape(&mut self, out: &mut Out) {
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
