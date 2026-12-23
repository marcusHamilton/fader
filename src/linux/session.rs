//! Fader on the desktop's session bus: the tray icon and, on Wayland, the
//! global shortcuts portal. Both are optional: without a bus, a tray or the
//! portal, Fader works as before and says so in the log.

use crate::linux::dbus::{Bus, Message, Sender, Value};
use crate::linux::install;
use crate::linux::shortcuts::{Portal, PortalEvent, Shortcut, PORTAL, PORTAL_PATH, SHORTCUTS};
use crate::linux::tray::{self, Tray, TrayEvent};
use crate::linux::util::log;
use std::sync::Arc;

/// Something from the desktop for the app.
#[derive(Debug, Clone, PartialEq)]
pub enum DesktopEvent {
    Tray(TrayEvent),
    Shortcut(PortalEvent),
}

/// The running link to the session bus.
pub struct Session {
    sender: Sender,
    /// Set when the desktop has a shortcuts portal and this is Wayland.
    portal: Option<Arc<Portal>>,
}

/// Whether this desktop session runs on Wayland, where X11 key grabs only
/// see keys pressed in other X11 apps.
pub fn on_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

impl Session {
    /// Connects, puts up the tray icon and, when `shortcuts` is set, looks
    /// for the shortcuts portal. `None` without a session bus.
    pub fn start(shortcuts: bool, tell: impl Fn(DesktopEvent) + Send + 'static) -> Option<Session> {
        let mut bus = match Bus::session() {
            Ok(b) => b,
            Err(e) => {
                log(format!(
                    "No session bus ({e}), so no tray icon or desktop shortcuts"
                ));
                return None;
            }
        };
        let tray = tray_looks();
        let item = tray::bus_name();
        let named = bus.call(&Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            vec![Value::str(item.clone()), Value::U32(4)],
        ));
        if let Err(e) = named {
            log(format!("Tray: couldn't take its bus name: {e}"));
        }
        let _ = bus.add_match(&format!(
            "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{}'",
            tray::WATCHER
        ));
        match bus.call(&tray::register(&item)) {
            Ok(_) => log("Tray: icon is up"),
            Err(_) => log("Tray: this desktop shows no tray icons (on GNOME, the AppIndicator extension adds them)"),
        }
        let portal = if shortcuts {
            find_portal(&mut bus)
        } else {
            None
        };
        let session = Session {
            sender: bus.sender(),
            portal: portal.clone(),
        };
        bus.serve(move |m, sender| {
            if let Some((answer, event)) = tray.answer(&m) {
                let _ = sender.send(&answer);
                if let Some(e) = event {
                    tell(DesktopEvent::Tray(e));
                }
                return;
            }
            // The tray came back (Plasma restarted, say): show the icon again.
            if m.is_signal("org.freedesktop.DBus", "NameOwnerChanged")
                && m.body.first().and_then(Value::as_str) == Some(tray::WATCHER)
                && m.body
                    .get(2)
                    .and_then(Value::as_str)
                    .is_some_and(|new| !new.is_empty())
            {
                let _ = sender.send(&tray::register(&item));
                return;
            }
            if let Some(p) = &portal {
                if let Some(e) = p.handle(&m, sender) {
                    tell(DesktopEvent::Shortcut(e));
                }
            }
        });
        Some(session)
    }

    /// Whether hotkeys go through the desktop's shortcuts portal.
    pub fn has_portal(&self) -> bool {
        self.portal.is_some()
    }

    /// Asks the desktop for these shortcuts.
    pub fn bind(&self, shortcuts: Vec<Shortcut>) {
        if let Some(p) = &self.portal {
            p.bind(&self.sender, shortcuts);
        }
    }
}

/// The installed icon when there is one, else a volume icon every theme has.
fn tray_looks() -> Tray {
    let places = install::places();
    if places.icon.is_file() {
        Tray {
            icon: crate::core::install::APP_ID.into(),
            icon_folder: places.icons.display().to_string(),
        }
    } else {
        Tray {
            icon: "audio-volume-high".into(),
            icon_folder: String::new(),
        }
    }
}

/// The shortcuts portal, when the desktop has one. Fader first tells the
/// portal which app it is, so the desktop files its shortcuts under Fader's
/// menu entry.
fn find_portal(bus: &mut Bus) -> Option<Arc<Portal>> {
    let _ = bus.call(&Message::call(
        PORTAL,
        PORTAL_PATH,
        "org.freedesktop.host.portal.Registry",
        "Register",
        vec![
            Value::str(crate::core::install::APP_ID),
            Value::dict(vec![]),
        ],
    ));
    let version = bus.call(&Message::call(
        PORTAL,
        PORTAL_PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        vec![Value::str(SHORTCUTS), Value::str("version")],
    ));
    if let Err(e) = version {
        log(format!(
            "Shortcuts: this desktop has no shortcuts portal ({e})"
        ));
        return None;
    }
    for rule in [
        "type='signal',interface='org.freedesktop.portal.Request',member='Response'",
        "type='signal',interface='org.freedesktop.portal.GlobalShortcuts',member='Activated'",
    ] {
        if let Err(e) = bus.add_match(rule) {
            log(format!("Shortcuts: couldn't listen for the portal: {e}"));
            return None;
        }
    }
    log("Shortcuts: using the desktop's shortcuts portal");
    Some(Arc::new(Portal::new(&bus.name)))
}
