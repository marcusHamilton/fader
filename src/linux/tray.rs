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

/// The menu's items: id, label (empty for a line between items), and what
/// a click on it asks for.
const ITEMS: [(i32, &str, Option<TrayEvent>); 3] = [
    (1, "Open Fader", Some(TrayEvent::Open)),
    (2, "", None),
    (3, "Quit Fader", Some(TrayEvent::Quit)),
];

/// What a click on the menu item with this id asks for.
fn clicked(id: Option<i32>) -> Option<TrayEvent> {
    ITEMS.iter().find(|item| Some(item.0) == id)?.2
}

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
        let answer = match (path, interface) {
            (_, PROPERTIES) => self.property(m, path, member).map(|body| (body, None)),
            (_, "org.freedesktop.DBus.Introspectable") if member == "Introspect" => {
                Some((vec![Value::str(introspection(path))], None))
            }
            (ITEM_PATH, ITEM) => item_call(member),
            (MENU_PATH, MENU) => menu_call(m, member),
            _ => None,
        };
        match answer {
            Some((body, event)) => Some((Message::reply(m, body), event)),
            None if m.kind == crate::linux::dbus::Kind::Call => Some((unknown(m), None)),
            None => None,
        }
    }

    /// Get or GetAll on the icon's or the menu's properties.
    fn property(&self, m: &Message, path: &str, member: &str) -> Option<Vec<Value>> {
        let props = if path == ITEM_PATH {
            self.item_properties()
        } else {
            menu_properties()
        };
        match member {
            "GetAll" => Some(vec![Value::Array("{sv}".into(), entries(props))]),
            "Get" => {
                let wanted = m.body.get(1).and_then(Value::as_str)?;
                let (_, v) = props.into_iter().find(|(k, _)| *k == wanted)?;
                Some(vec![Value::variant(v)])
            }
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

/// What a call on the icon answers, and asks for: a click opens the window.
fn item_call(member: &str) -> Option<(Vec<Value>, Option<TrayEvent>)> {
    match member {
        "Activate" | "SecondaryActivate" => Some((vec![], Some(TrayEvent::Open))),
        "ContextMenu" | "Scroll" => Some((vec![], None)),
        _ => None,
    }
}

/// What a call on the menu answers: reading it, or a click on an item.
fn menu_call(m: &Message, member: &str) -> Option<(Vec<Value>, Option<TrayEvent>)> {
    let arg = |i: usize| m.body.get(i);
    let event = match member {
        "Event" => menu_click(arg(0), arg(1)),
        // The last click in a group is the one that counts.
        "EventGroup" => arg(0)
            .map(Value::items)
            .unwrap_or_default()
            .iter()
            .rev()
            .find_map(|e| menu_click(e.items().first(), e.items().get(1))),
        _ => None,
    };
    let body = match member {
        "GetLayout" => vec![Value::U32(1), layout()],
        "GetGroupProperties" => {
            let ids: Vec<i32> = arg(0)
                .map(|a| a.items().iter().filter_map(Value::as_i32).collect())
                .unwrap_or_default();
            let items = ITEMS
                .iter()
                .filter(|(id, ..)| ids.is_empty() || ids.contains(id))
                .map(|&(id, label, _)| Value::Struct(vec![Value::I32(id), item_props(label)]))
                .collect();
            vec![Value::Array("(ia{sv})".into(), items)]
        }
        "Event" => vec![],
        // No ids went unfound.
        "EventGroup" => vec![Value::Array("i".into(), vec![])],
        "AboutToShow" => vec![Value::Bool(false)],
        "AboutToShowGroup" => vec![
            Value::Array("i".into(), vec![]),
            Value::Array("i".into(), vec![]),
        ],
        _ => return None,
    };
    Some((body, event))
}

/// What a menu event asks for: only clicks do anything.
fn menu_click(id: Option<&Value>, kind: Option<&Value>) -> Option<TrayEvent> {
    if kind.and_then(Value::as_str) != Some("clicked") {
        return None;
    }
    clicked(id.and_then(Value::as_i32))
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
        .map(|&(id, label, _)| {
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
