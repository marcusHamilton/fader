//! The Fader window on Linux: a small winit window painted with tiny-skia.
//! What clicks and keys do lives in the shared controller, so this file only
//! turns window events into controller calls and paints the layout.

use crate::core::controller::{Controller, Cursor, DoubleClicks, Out};
use crate::core::hotkey::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use crate::core::install::APP_ID;
use crate::core::view::{Screen, Slot, Theme};
use crate::skia::{render, Fonts};
use softbuffer::{Context, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Instant;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::platform::x11::WindowAttributesExtX11;
use winit::window::{CursorIcon, Window, WindowId};

pub struct UiWindow {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    _context: Context<Rc<Window>>,
    pub ctl: Controller,
    clicks: DoubleClicks,
    mods: ModifiersState,
    size: (f32, f32),
}

/// Light or dark, from the desktop's own setting where it can be read.
pub fn desktop_theme() -> Theme {
    let gsettings = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    match gsettings.as_deref().map(str::trim) {
        Some("'prefer-light'") => Theme::LIGHT,
        _ => Theme::DARK,
    }
}

impl UiWindow {
    pub fn open(el: &ActiveEventLoop, theme: Theme) -> Result<UiWindow, String> {
        // The app id names the window for the desktop, so it shows Fader's
        // icon from its menu entry: WM_CLASS on X11, app_id on Wayland.
        let attrs = Window::default_attributes();
        let attrs = WindowAttributesExtX11::with_name(attrs, APP_ID, APP_ID);
        let attrs = WindowAttributesExtWayland::with_name(attrs, APP_ID, APP_ID)
            .with_title("Fader")
            .with_resizable(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(360.0, 400.0));
        let window = Rc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let context = Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        Ok(UiWindow {
            window,
            surface,
            _context: context,
            ctl: Controller::new(theme),
            clicks: DoubleClicks::default(),
            mods: ModifiersState::empty(),
            size: (0.0, 0.0),
        })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn show(&self) {
        self.window.set_visible(true);
        self.window.focus_window();
    }

    /// Shows a new screen and fits the window to it.
    pub fn set_screen(&mut self, screen: Screen, fonts: &Fonts) {
        if !self.ctl.set_screen(screen, fonts) {
            return;
        }
        self.fit();
        self.window.request_redraw();
    }

    pub fn patch_level(&mut self, slot: Slot, v: f32, fonts: &Fonts) {
        self.ctl.patch_level(slot, v, fonts);
        self.window.request_redraw();
    }

    fn fit(&mut self) {
        if let Some(size) = self.ctl.size() {
            if size != self.size {
                self.size = size;
                let _ = self
                    .window
                    .request_inner_size(LogicalSize::new(size.0 as f64, size.1 as f64));
            }
        }
    }

    fn paint(&mut self, fonts: &Fonts) {
        let Some(layout) = &self.ctl.layout else {
            return;
        };
        let scale = self.window.scale_factor() as f32;
        let Some(pm) = render(layout, fonts, scale) else {
            return;
        };
        let phys = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(phys.width), NonZeroU32::new(phys.height)) else {
            return;
        };
        if self.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = self.surface.buffer_mut() else {
            return;
        };
        let bg = self.ctl.theme.bg;
        let bg = (u32::from(bg.r) << 16) | (u32::from(bg.g) << 8) | u32::from(bg.b);
        let (pw, ph) = (pm.width() as usize, pm.height() as usize);
        let data = pm.data();
        for y in 0..h.get() as usize {
            for x in 0..w.get() as usize {
                buf[y * w.get() as usize + x] = if x < pw && y < ph {
                    let i = (y * pw + x) * 4;
                    (u32::from(data[i]) << 16)
                        | (u32::from(data[i + 1]) << 8)
                        | u32::from(data[i + 2])
                } else {
                    bg
                };
            }
        }
        let _ = buf.present();
    }

    fn mods(&self) -> u32 {
        let mut m = 0;
        if self.mods.shift_key() {
            m |= MOD_SHIFT;
        }
        if self.mods.control_key() {
            m |= MOD_CONTROL;
        }
        if self.mods.alt_key() {
            m |= MOD_ALT;
        }
        if self.mods.super_key() {
            m |= MOD_WIN;
        }
        m
    }

    /// Turns one window event into controller results. `None` means the
    /// event wasn't one the controller cares about.
    pub fn handle(&mut self, ev: &WindowEvent, fonts: &Fonts) -> Option<Out> {
        let out = match ev {
            WindowEvent::RedrawRequested => {
                self.paint(fonts);
                return None;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.size = (0.0, 0.0);
                self.fit();
                self.window.request_redraw();
                return None;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                return None;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(self.window.scale_factor());
                self.ctl.mouse_move(p.x, p.y, fonts)
            }
            WindowEvent::CursorLeft { .. } => self.ctl.mouse_leave(fonts),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    let (x, y) = self.pointer()?;
                    let mut out = self.ctl.mouse_down(x, y);
                    if self.clicks.is_double(Instant::now(), x, y) {
                        out.cmds.extend(self.ctl.double_click(x, y).cmds);
                    }
                    out
                }
                ElementState::Released => self.ctl.mouse_up(),
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = self.pointer()?;
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => (dy * 120.0) as i32,
                    MouseScrollDelta::PixelDelta(p) => (p.y * 3.0) as i32,
                };
                self.ctl.wheel(x, y, notches)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return None;
                };
                let mut out = Out::default();
                if let Some(vk) = vk_of(code) {
                    out = self.ctl.key(vk, self.mods());
                }
                // Typed text goes to a text field (Ctrl/Alt combos don't type).
                let typing = self.ctl.typing();
                if typing && !self.mods.control_key() && !self.mods.alt_key() {
                    if let Some(text) = &event.text {
                        for c in text.chars() {
                            let o = self.ctl.char(c);
                            out.cmds.extend(o.cmds);
                            out.handled |= o.handled;
                        }
                    }
                }
                out
            }
            _ => return None,
        };
        if out.redraw {
            self.window.request_redraw();
        }
        self.window.set_cursor(match self.ctl.cursor() {
            Cursor::Arrow => CursorIcon::Default,
            Cursor::Hand => CursorIcon::Pointer,
            Cursor::Text => CursorIcon::Text,
        });
        Some(out)
    }

    /// Where the pointer is, from the last hover. winit has no "where is the
    /// mouse now" call, so the controller keeps it.
    fn pointer(&self) -> Option<(f32, f32)> {
        self.ctl.pointer
    }
}

/// The Windows virtual-key code for a key, which is what hotkeys and the
/// shared controller use on every platform.
pub fn vk_of(code: KeyCode) -> Option<u32> {
    use KeyCode::*;
    let letters = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    if let Some(i) = letters.iter().position(|k| *k == code) {
        return Some(0x41 + i as u32);
    }
    let digits = [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ];
    if let Some(i) = digits.iter().position(|k| *k == code) {
        return Some(0x30 + i as u32);
    }
    let pad = [
        Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
    ];
    if let Some(i) = pad.iter().position(|k| *k == code) {
        return Some(0x60 + i as u32);
    }
    let f = [
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20,
        F21, F22, F23, F24,
    ];
    if let Some(i) = f.iter().position(|k| *k == code) {
        return Some(0x70 + i as u32);
    }
    Some(match code {
        Backspace => 0x08,
        Tab => 0x09,
        Enter | NumpadEnter => 0x0D,
        Pause => 0x13,
        CapsLock => 0x14,
        Escape => 0x1B,
        Space => 0x20,
        PageUp => 0x21,
        PageDown => 0x22,
        End => 0x23,
        Home => 0x24,
        ArrowLeft => 0x25,
        ArrowUp => 0x26,
        ArrowRight => 0x27,
        ArrowDown => 0x28,
        PrintScreen => 0x2C,
        Insert => 0x2D,
        Delete => 0x2E,
        NumpadMultiply => 0x6A,
        NumpadAdd => 0x6B,
        NumpadSubtract => 0x6D,
        NumpadDecimal => 0x6E,
        NumpadDivide => 0x6F,
        NumLock => 0x90,
        ScrollLock => 0x91,
        ShiftLeft => 0xA0,
        ShiftRight => 0xA1,
        ControlLeft => 0xA2,
        ControlRight => 0xA3,
        AltLeft => 0xA4,
        AltRight => 0xA5,
        SuperLeft => 0x5B,
        SuperRight => 0x5C,
        AudioVolumeMute => 0xAD,
        AudioVolumeDown => 0xAE,
        AudioVolumeUp => 0xAF,
        MediaTrackNext => 0xB0,
        MediaTrackPrevious => 0xB1,
        MediaStop => 0xB2,
        MediaPlayPause => 0xB3,
        Semicolon => 0xBA,
        Equal => 0xBB,
        Comma => 0xBC,
        Minus => 0xBD,
        Period => 0xBE,
        Slash => 0xBF,
        Backquote => 0xC0,
        BracketLeft => 0xDB,
        Backslash => 0xDC,
        BracketRight => 0xDD,
        Quote => 0xDE,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hotkey::Hotkey;

    #[test]
    fn keys_map_to_the_codes_hotkeys_use() {
        let k = |c, mods| {
            Hotkey::from_parts(mods, vk_of(c).unwrap())
                .unwrap()
                .to_string()
        };
        assert_eq!(k(KeyCode::F7, 0), "F7");
        assert_eq!(k(KeyCode::F8, MOD_SHIFT), "Shift+F8");
        assert_eq!(
            k(KeyCode::ArrowLeft, MOD_CONTROL | MOD_ALT),
            "Ctrl+Alt+Left"
        );
        assert_eq!(k(KeyCode::KeyD, MOD_CONTROL | MOD_ALT), "Ctrl+Alt+D");
        assert_eq!(
            vk_of(KeyCode::Escape),
            Some(crate::core::controller::VK_ESCAPE)
        );
    }
}
