//! The tray icon, as a StatusNotifierItem: the way KDE Plasma, and GNOME
//! with its AppIndicator extension, show tray icons. A click opens the
//! window; its menu opens it or quits Fader.

use crate::linux::dbus::{Message, Value};

pub const ITEM_PATH: &str = "/StatusNotifierItem";
pub const MENU_PATH: &str = "/MenuBar";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// What a click on the tray asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    Quit,
}

/// The menu's items: id, label (empty for a line between items).
const ITEMS: [(i32, &str); 3] = [(1, "Open Fader"), (2, ""), (3, "Quit Fader")];

/// The tray icon's looks.
#[derive(Debug, Clone)]
pub struct Tray {
    /// An icon theme name.
    pub icon: String,
    /// A folder to look for that icon in, when it isn't in the theme.
    pub icon_folder: String,
}

/// The bus name the icon goes by.
pub fn bus_name() -> String {
    format!("{ITEM}-{}-1", std::process::id())
}

/// The call that tells the desktop's tray about the icon.
pub fn register(name: &str) -> Message {
    Message::call(
        WATCHER,
        "/StatusNotifierWatcher",
        WATCHER,
        "RegisterStatusNotifierItem",
        vec![Value::str(name)],
    )
}

impl Tray {
    /// The answer to `m` if it's for the tray icon or its menu, and what
    /// it asks Fader to do.
    pub fn answer(&self, m: &Message) -> Option<(Message, Option<TrayEvent>)> {
        let path = m.path.as_deref()?;
        if path != ITEM_PATH && path != MENU_PATH {
            return None;
        }
        let interface = m.interface.as_deref().unwrap_or_default();
        let member = m.member.as_deref().unwrap_or_default();
        let arg = |i: usize| m.body.get(i);
        let reply = |body| Some((Message::reply(m, body), None));
        match (path, interface, member) {
            (_, PROPERTIES, "GetAll") => {
                let props = if path == ITEM_PATH {
                    self.item_properties()
                } else {
                    menu_properties()
                };
                reply(vec![Value::Array("{sv}".into(), entries(props))])
            }
            (_, PROPERTIES, "Get") => {
                let wanted = arg(1).and_then(Value::as_str).unwrap_or_default();
                let props = if path == ITEM_PATH {
                    self.item_properties()
                } else {
                    menu_properties()
                };
                match props.into_iter().find(|(k, _)| *k == wanted) {
                    Some((_, v)) => reply(vec![Value::variant(v)]),
                    None => Some((unknown(m), None)),
                }
            }
            (ITEM_PATH, ITEM, "Activate" | "SecondaryActivate") => {
                Some((Message::reply(m, vec![]), Some(TrayEvent::Open)))
            }
            (ITEM_PATH, ITEM, "ContextMenu" | "Scroll") => reply(vec![]),
            (MENU_PATH, MENU, "GetLayout") => reply(vec![Value::U32(1), layout()]),
            (MENU_PATH, MENU, "GetGroupProperties") => {
                let ids: Vec<i32> = arg(0)
                    .map(|a| a.items().iter().filter_map(Value::as_i32).collect())
                    .unwrap_or_default();
                let items = ITEMS
                    .iter()
                    .filter(|(id, _)| ids.is_empty() || ids.contains(id))
                    .map(|&(id, label)| Value::Struct(vec![Value::I32(id), item_props(label)]))
                    .collect();
                reply(vec![Value::Array("(ia{sv})".into(), items)])
            }
            (MENU_PATH, MENU, "Event") => {
                let id = arg(0).and_then(Value::as_i32);
                let clicked = arg(1).and_then(Value::as_str) == Some("clicked");
                let event = match (id, clicked) {
                    (Some(1), true) => Some(TrayEvent::Open),
                    (Some(3), true) => Some(TrayEvent::Quit),
                    _ => None,
                };
                Some((Message::reply(m, vec![]), event))
            }
            (MENU_PATH, MENU, "EventGroup") => {
                let mut event = None;
                for e in arg(0).map(Value::items).unwrap_or_default() {
                    let f = e.items();
                    if f.get(1).and_then(Value::as_str) == Some("clicked") {
                        event = match f.first().and_then(Value::as_i32) {
                            Some(1) => Some(TrayEvent::Open),
                            Some(3) => Some(TrayEvent::Quit),
                            _ => event,
                        };
                    }
                }
                Some((
                    Message::reply(m, vec![Value::Array("i".into(), vec![])]),
                    event,
                ))
            }
            (MENU_PATH, MENU, "AboutToShow") => reply(vec![Value::Bool(false)]),
            (MENU_PATH, MENU, "AboutToShowGroup") => reply(vec![
                Value::Array("i".into(), vec![]),
                Value::Array("i".into(), vec![]),
            ]),
            (_, "org.freedesktop.DBus.Introspectable", "Introspect") => {
                reply(vec![Value::str(introspection(path))])
            }
            _ if m.kind == crate::linux::dbus::Kind::Call => Some((unknown(m), None)),
            _ => None,
        }
    }

    fn item_properties(&self) -> Vec<(&'static str, Value)> {
        let no_pixmaps = || Value::Array("(iiay)".into(), vec![]);
        vec![
            ("Category", Value::str("ApplicationStatus")),
            ("Id", Value::str("fader")),
            ("Title", Value::str("Fader")),
            ("Status", Value::str("Active")),
            ("WindowId", Value::I32(0)),
            ("IconName", Value::str(self.icon.clone())),
            ("IconThemePath", Value::str(self.icon_folder.clone())),
            ("IconPixmap", no_pixmaps()),
            ("OverlayIconName", Value::str("")),
            ("OverlayIconPixmap", no_pixmaps()),
            ("AttentionIconName", Value::str("")),
            ("AttentionIconPixmap", no_pixmaps()),
            ("AttentionMovieName", Value::str("")),
            (
                "ToolTip",
                Value::Struct(vec![
                    Value::str(""),
                    no_pixmaps(),
                    Value::str("Fader"),
                    Value::str("Click to open the mixer"),
                ]),
            ),
            ("ItemIsMenu", Value::Bool(false)),
            ("Menu", Value::Path(MENU_PATH.into())),
        ]
    }
}

fn menu_properties() -> Vec<(&'static str, Value)> {
    vec![
        ("Version", Value::U32(3)),
        ("TextDirection", Value::str("ltr")),
        ("Status", Value::str("normal")),
        ("IconThemePath", Value::Array("s".into(), vec![])),
    ]
}

fn entries(props: Vec<(&str, Value)>) -> Vec<Value> {
    props
        .into_iter()
        .map(|(k, v)| Value::Entry(Box::new(Value::str(k)), Box::new(Value::variant(v))))
        .collect()
}

fn item_props(label: &str) -> Value {
    if label.is_empty() {
        Value::dict(vec![("type", Value::str("separator"))])
    } else {
        Value::dict(vec![
            ("label", Value::str(label)),
            ("enabled", Value::Bool(true)),
        ])
    }
}

/// The whole menu: the root and its items, as `(ia{sv}av)`.
fn layout() -> Value {
    let children = ITEMS
        .iter()
        .map(|&(id, label)| {
            Value::variant(Value::Struct(vec![
                Value::I32(id),
                item_props(label),
                Value::Array("v".into(), vec![]),
            ]))
        })
        .collect();
    Value::Struct(vec![
        Value::I32(0),
        Value::dict(vec![("children-display", Value::str("submenu"))]),
        Value::Array("v".into(), children),
    ])
}

fn unknown(m: &Message) -> Message {
    Message::error(
        m,
        "org.freedesktop.DBus.Error.UnknownMethod",
        "Fader doesn't know that call",
    )
}

fn introspection(path: &str) -> String {
    let body = if path == ITEM_PATH {
        r#"<interface name="org.kde.StatusNotifierItem"><method name="Activate"><arg type="i"/><arg type="i"/></method><method name="SecondaryActivate"><arg type="i"/><arg type="i"/></method><method name="ContextMenu"><arg type="i"/><arg type="i"/></method><method name="Scroll"><arg type="i"/><arg type="s"/></method></interface>"#
    } else {
        r#"<interface name="com.canonical.dbusmenu"><method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method><method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method></interface>"#
    };
    format!(
        r#"<node><interface name="org.freedesktop.DBus.Properties"><method name="Get"><arg type="s"/><arg type="s"/><arg type="v" direction="out"/></method><method name="GetAll"><arg type="s"/><arg type="a{{sv}}" direction="out"/></method></interface>{body}</node>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(path: &str, interface: &str, member: &str, body: Vec<Value>) -> Message {
        let mut m = Message::call(":1.5", path, interface, member, body);
        m.serial = 7;
        m.sender = Some(":1.9".into());
        m
    }

    fn tray() -> Tray {
        Tray {
            icon: "fader".into(),
            icon_folder: "/home/me/.local/share/icons".into(),
        }
    }

    #[test]
    fn the_desktop_reads_the_icon_and_its_menu() {
        let all = call(ITEM_PATH, PROPERTIES, "GetAll", vec![Value::str(ITEM)]);
        let (reply, event) = tray().answer(&all).expect("answered");
        assert_eq!(
            (reply.reply_serial, reply.destination.as_deref(), event),
            (Some(7), Some(":1.9"), None)
        );
        let props = &reply.body[0];
        assert_eq!(props.get("IconName").and_then(Value::as_str), Some("fader"));
        assert_eq!(props.get("Menu").and_then(Value::as_str), Some(MENU_PATH));
        let one = call(
            ITEM_PATH,
            PROPERTIES,
            "Get",
            vec![Value::str(ITEM), Value::str("Title")],
        );
        assert_eq!(
            tray().answer(&one).map(|(r, _)| r.body),
            Some(vec![Value::variant(Value::str("Fader"))])
        );
        let layout = call(
            MENU_PATH,
            MENU,
            "GetLayout",
            vec![
                Value::I32(0),
                Value::I32(-1),
                Value::Array("s".into(), vec![]),
            ],
        );
        let (reply, _) = tray().answer(&layout).expect("answered");
        assert_eq!(reply.body[1].items()[2].items().len(), 3);
        // Every answer encodes, so it can be sent.
        assert!(!reply.encode(1).is_empty());
    }

    #[test]
    fn clicks_open_the_window_or_quit() {
        let click = call(
            ITEM_PATH,
            ITEM,
            "Activate",
            vec![Value::I32(0), Value::I32(0)],
        );
        assert_eq!(
            tray().answer(&click).and_then(|(_, e)| e),
            Some(TrayEvent::Open)
        );
        let quit = call(
            MENU_PATH,
            MENU,
            "Event",
            vec![
                Value::I32(3),
                Value::str("clicked"),
                Value::variant(Value::I32(0)),
                Value::U32(0),
            ],
        );
        assert_eq!(
            tray().answer(&quit).and_then(|(_, e)| e),
            Some(TrayEvent::Quit)
        );
        let hover = call(
            MENU_PATH,
            MENU,
            "Event",
            vec![
                Value::I32(3),
                Value::str("hovered"),
                Value::variant(Value::I32(0)),
                Value::U32(0),
            ],
        );
        assert_eq!(tray().answer(&hover).and_then(|(_, e)| e), None);
        let group = call(
            MENU_PATH,
            MENU,
            "EventGroup",
            vec![Value::Array(
                "(isvu)".into(),
                vec![Value::Struct(vec![
                    Value::I32(1),
                    Value::str("clicked"),
                    Value::variant(Value::I32(0)),
                    Value::U32(0),
                ])],
            )],
        );
        assert_eq!(
            tray().answer(&group).and_then(|(_, e)| e),
            Some(TrayEvent::Open)
        );
    }

    #[test]
    fn other_calls_get_an_error_and_other_paths_nothing() {
        let odd = call(ITEM_PATH, ITEM, "Explode", vec![]);
        assert_eq!(
            tray().answer(&odd).and_then(|(r, _)| r.error_name),
            Some("org.freedesktop.DBus.Error.UnknownMethod".into())
        );
        let elsewhere = call("/somewhere", PROPERTIES, "GetAll", vec![]);
        assert!(tray().answer(&elsewhere).is_none());
    }
}
