//! The tray icon next to the clock, and its right-click menu.

use crate::win::util::{pcwstr, wide};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFY_ICON_MESSAGE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, PostMessageW, SetForegroundWindow,
    SetMenuDefaultItem, TrackPopupMenu, HICON, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
};

/// The message the tray icon sends to Fader's window on clicks.
pub const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1

/// Fader's icon in the tray. Lives as long as Fader's main window.
pub struct Tray {
    data: NOTIFYICONDATAW,
}

impl Tray {
    pub fn new(hwnd: HWND, icon: HICON) -> Tray {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        copy_into(&mut data.szTip, "Fader");
        let tray = Tray { data };
        tray.add();
        tray
    }

    /// Puts the icon in the tray. Also used after Explorer restarts, when
    /// every tray icon is lost.
    pub fn add(&self) {
        send(NIM_ADD, &self.data);
    }

    /// The text shown when the pointer rests on the icon.
    pub fn set_tip(&mut self, tip: &str) {
        copy_into(&mut self.data.szTip, tip);
        self.data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        send(NIM_MODIFY, &self.data);
    }

    /// A Windows notification from the tray icon, for things you need to read.
    pub fn notify(&mut self, title: &str, body: &str, warning: bool) {
        let mut note = self.data;
        note.uFlags = NIF_INFO;
        copy_into(&mut note.szInfoTitle, title);
        copy_into(&mut note.szInfo, body);
        note.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        send(NIM_MODIFY, &note);
    }

    pub fn remove(&self) {
        send(NIM_DELETE, &self.data);
    }
}

fn send(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) {
    // SAFETY: `data` is a fully initialised NOTIFYICONDATAW with its size
    // set, borrowed for the call. Failures (no tray yet) are harmless.
    unsafe {
        let _ = Shell_NotifyIconW(message, data);
    }
}

/// Copies `s` into a fixed UTF-16 field, cut to fit, always NUL-terminated.
fn copy_into<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut len = 0;
    for (slot, unit) in dst.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *slot = unit;
        len += 1;
    }
    dst[len] = 0;
}

/// One line of the tray menu.
pub enum MenuItem {
    Item {
        id: u32,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Sub {
        text: String,
        items: Vec<MenuItem>,
    },
    Separator,
}

impl MenuItem {
    /// A line that does something when picked.
    pub fn action(id: u32, text: impl Into<String>) -> MenuItem {
        MenuItem::check(id, text, false)
    }

    /// A line with a tick when `on`.
    pub fn check(id: u32, text: impl Into<String>, on: bool) -> MenuItem {
        MenuItem::Item {
            id,
            text: text.into(),
            checked: on,
            enabled: true,
        }
    }

    /// A greyed-out line that only informs.
    pub fn note(text: impl Into<String>) -> MenuItem {
        MenuItem::Item {
            id: 0,
            text: text.into(),
            checked: false,
            enabled: false,
        }
    }
}

/// Shows the menu at the mouse and returns the chosen id, or 0. `default`
/// is the item shown in bold, the one a double-click would do.
pub fn show_menu(hwnd: HWND, items: &[MenuItem], default: Option<u32>) -> u32 {
    // SAFETY: plain call that returns a new menu handle, destroyed below.
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return 0;
    };
    append_items(menu, items);
    if let Some(id) = default {
        // SAFETY: `menu` is the live menu made above; `id` is one of its items.
        unsafe {
            let _ = SetMenuDefaultItem(menu, id, 0);
        }
    }
    let mut pt = POINT::default();
    // SAFETY: `pt` is writable; `hwnd` is Fader's own window; `menu` is the
    // menu made above. TrackPopupMenu blocks until the menu closes. The
    // foreground and WM_NULL dance is what Windows documents for tray menus
    // so the menu closes when you click elsewhere. DestroyMenu also destroys
    // the submenus appended to it.
    let chosen = unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        chosen
    };
    chosen.0 as u32
}

fn append_items(menu: HMENU, items: &[MenuItem]) {
    for item in items {
        match item {
            MenuItem::Item {
                id,
                text,
                checked,
                enabled,
            } => {
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !*enabled {
                    flags |= MF_GRAYED;
                }
                append(menu, flags, *id as usize, text);
            }
            MenuItem::Sub { text, items } => {
                // SAFETY: plain call; the new submenu is owned by `menu`
                // once appended, and destroyed with it.
                if let Ok(sub) = unsafe { CreatePopupMenu() } {
                    append_items(sub, items);
                    append(menu, MF_POPUP, sub.0 as usize, text);
                }
            }
            MenuItem::Separator => append(menu, MF_SEPARATOR, 0, ""),
        }
    }
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    let text = wide(text);
    let text = if flags == MF_SEPARATOR {
        PCWSTR::null()
    } else {
        pcwstr(&text)
    };
    // SAFETY: `menu` is a live menu and the text, if any, is a
    // NUL-terminated wide string that outlives the call (Windows copies it).
    unsafe {
        let _ = AppendMenuW(menu, flags, id, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_tips_are_cut_and_still_end_in_nul() {
        let mut field = [7u16; 8];
        copy_into(&mut field, "a long tooltip");
        assert_eq!(String::from_utf16_lossy(&field[..7]), "a long ");
        assert_eq!(field[7], 0);
        copy_into(&mut field, "hi");
        assert_eq!(&field[..3], &[u16::from(b'h'), u16::from(b'i'), 0]);
    }
}
