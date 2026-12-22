//! Global hotkeys and "which window is in front" on X11. Wayland doesn't let
//! apps grab keys, so there Fader is driven by `fader do "..."` bound in the
//! desktop's own keyboard shortcuts instead.

use crate::core::hotkey::{x11_keysym, Hotkey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, GrabMode, ModMask, Window};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

pub struct X11 {
    conn: Arc<RustConnection>,
    root: Window,
    /// keysym lists per keycode, from the server's keyboard map.
    keymap: Vec<(u8, Vec<u32>)>,
    grabbed: Vec<(u8, u16)>,
    active_window: u32,
    wm_pid: u32,
}

/// NumLock and CapsLock change the modifier state; grab with and without them.
const LOCKS: [u16; 4] = [0, 0x02, 0x10, 0x12];

fn x_mods(mods: u32) -> u16 {
    let mut m = 0u16;
    if mods & MOD_SHIFT != 0 {
        m |= u16::from(ModMask::SHIFT);
    }
    if mods & MOD_CONTROL != 0 {
        m |= u16::from(ModMask::CONTROL);
    }
    if mods & MOD_ALT != 0 {
        m |= u16::from(ModMask::M1);
    }
    if mods & MOD_WIN != 0 {
        m |= u16::from(ModMask::M4);
    }
    m
}

impl X11 {
    /// None when not on an X11 desktop (Wayland without XWayland grabs).
    pub fn connect() -> Option<X11> {
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
            && std::env::var_os("FADER_FORCE_X11").is_none()
        {
            return None;
        }
        let (conn, screen) = RustConnection::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = conn
            .get_keyboard_mapping(min, max.saturating_sub(min).saturating_add(1))
            .ok()?
            .reply()
            .ok()?;
        let per = reply.keysyms_per_keycode as usize;
        let keymap = reply
            .keysyms
            .chunks(per.max(1))
            .enumerate()
            .map(|(i, syms)| (min + i as u8, syms.to_vec()))
            .collect();
        let atom = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom)
                .unwrap_or(0)
        };
        let active_window = atom("_NET_ACTIVE_WINDOW");
        let wm_pid = atom("_NET_WM_PID");
        Some(X11 {
            conn: Arc::new(conn),
            root,
            keymap,
            grabbed: Vec::new(),
            active_window,
            wm_pid,
        })
    }

    fn keycode(&self, keysym: u32) -> Option<u8> {
        self.keymap
            .iter()
            .find(|(_, syms)| syms.contains(&keysym))
            .map(|(k, _)| *k)
    }

    /// Grabs the given hotkeys; returns the ones another app already has.
    pub fn grab(&mut self, keys: &[Hotkey]) -> Vec<Hotkey> {
        self.ungrab_all();
        let mut taken = Vec::new();
        for h in keys {
            let Some(code) = x11_keysym(h.vk).and_then(|s| self.keycode(s)) else {
                taken.push(*h);
                continue;
            };
            let mods = x_mods(h.mods);
            let mut ok = true;
            for lock in LOCKS {
                let r = self.conn.grab_key(
                    true,
                    self.root,
                    (mods | lock).into(),
                    code,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                );
                if r.map(|c| c.check().is_err()).unwrap_or(true) {
                    ok = false;
                }
            }
            if ok {
                self.grabbed.push((code, mods));
            } else {
                // Let go of the lock-key forms that did work, or they'd
                // swallow the key everywhere until Fader quits.
                self.ungrab(code, mods);
                taken.push(*h);
            }
        }
        let _ = self.conn.flush();
        taken
    }

    pub fn ungrab_all(&mut self) {
        for (code, mods) in std::mem::take(&mut self.grabbed) {
            self.ungrab(code, mods);
        }
        let _ = self.conn.flush();
    }

    /// Releases one key in all its lock-key forms. Releasing a form that
    /// was never grabbed is harmless.
    fn ungrab(&self, code: u8, mods: u16) {
        for lock in LOCKS {
            let _ = self.conn.ungrab_key(code, self.root, (mods | lock).into());
        }
    }

    /// Which grabbed hotkey (index into `keys`) a key press is.
    pub fn match_press(&self, keys: &[Hotkey], code: u8, state: u16) -> Option<usize> {
        // Only the eight modifier bits count: held mouse buttons and the
        // keyboard layout group are in `state` too. CapsLock and NumLock don't.
        let state = state & 0xFF & !(0x02 | 0x10);
        keys.iter().position(|h| {
            x11_keysym(h.vk).and_then(|s| self.keycode(s)) == Some(code) && x_mods(h.mods) == state
        })
    }

    /// Calls `on_press(keycode, state, repeat)` for each grabbed key press, on
    /// its own thread. `repeat` is true for the presses X sends while a key is
    /// held: those come right after a release with the same time stamp.
    pub fn listen(&self, on_press: impl Fn(u8, u16, bool) + Send + 'static) {
        let conn = self.conn.clone();
        std::thread::Builder::new()
            .name("fader-keys".into())
            .spawn(move || {
                let mut released: Option<(u8, u32)> = None;
                while let Ok(ev) = conn.wait_for_event() {
                    match ev {
                        Event::KeyRelease(k) => released = Some((k.detail, k.time)),
                        Event::KeyPress(k) => {
                            let repeat = released == Some((k.detail, k.time));
                            on_press(k.detail, u16::from(k.state), repeat);
                        }
                        _ => {}
                    }
                }
            })
            .ok();
    }

    /// The process id of the window in front, if the window manager says.
    pub fn front_pid(&self) -> Option<u32> {
        if self.active_window == 0 || self.wm_pid == 0 {
            return None;
        }
        let w = self
            .conn
            .get_property(false, self.root, self.active_window, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let win = w.value32().and_then(|mut v| v.next())?;
        if win == 0 {
            return None;
        }
        let p = self
            .conn
            .get_property(false, win, self.wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let pid = p.value32()?.next();
        pid
    }
}

/// The exe name of a process, from /proc.
pub fn exe_of(pid: u32) -> Option<String> {
    let link = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(crate::core::mixer::normalize_exe(
        &link.display().to_string(),
    ))
}
