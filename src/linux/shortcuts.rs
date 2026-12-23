//! Hotkeys on Wayland, through the desktop's GlobalShortcuts portal (KDE
//! Plasma 5.27 and newer, GNOME 48 and newer, Hyprland). Fader names its
//! hotkeys and the keys it would like; the desktop asks you once, keeps
//! them in its own shortcut settings, and tells Fader when one is pressed.

use crate::linux::dbus::{Kind, Message, Sender, Value};
use std::sync::Mutex;

pub const PORTAL: &str = "org.freedesktop.portal.Desktop";
pub const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
pub const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST: &str = "org.freedesktop.portal.Request";

/// One hotkey, as the portal is told it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    /// "binding-0" for the first hotkey in the settings.
    pub id: String,
    pub description: String,
    /// The keys Fader would like, like "CTRL+F7"; the desktop may pick others.
    pub trigger: Option<String>,
}

/// What the portal had to say.
#[derive(Debug, Clone, PartialEq)]
pub enum PortalEvent {
    /// The shortcut with this id was pressed.
    Pressed(String),
    /// The desktop took the shortcuts: each id and the keys it set.
    Bound(Vec<(String, String)>),
    /// The desktop turned them down, or something broke.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Idle,
    /// A session is being made; the portal answers on `request`.
    Creating {
        request: String,
        call: u32,
    },
    Binding {
        session: String,
        request: String,
        call: u32,
    },
    Bound {
        session: String,
    },
}

#[derive(Debug)]
struct State {
    step: Step,
    wanted: Vec<Shortcut>,
    /// Asked for while a step was under way: done once it ends.
    again: bool,
    token: u32,
}

/// Fader's shortcuts with the portal.
#[derive(Debug)]
pub struct Portal {
    /// This connection's bus name as request paths spell it: ":1.42" is "1_42".
    me: String,
    state: Mutex<State>,
}

impl Portal {
    pub fn new(bus_name: &str) -> Portal {
        Portal {
            me: bus_name.trim_start_matches(':').replace('.', "_"),
            state: Mutex::new(State {
                step: Step::Idle,
                wanted: Vec::new(),
                again: false,
                token: 0,
            }),
        }
    }

    /// Asks for these shortcuts, in place of any asked for before.
    pub fn bind(&self, sender: &Sender, shortcuts: Vec<Shortcut>) {
        let mut s = self.lock();
        if s.wanted == shortcuts && matches!(s.step, Step::Bound { .. }) {
            return;
        }
        s.wanted = shortcuts;
        match std::mem::replace(&mut s.step, Step::Idle) {
            Step::Bound { session } => {
                let _ = sender.send(&close(&session));
                self.create(&mut s, sender);
            }
            Step::Idle => self.create(&mut s, sender),
            busy => {
                s.step = busy;
                s.again = true;
            }
        }
    }

    /// Reads a message from the bus. Returns what it means for Fader.
    pub fn handle(&self, m: &Message, sender: &Sender) -> Option<PortalEvent> {
        let mut s = self.lock();
        if m.is_signal(SHORTCUTS, "Activated") {
            let session = m.body.first().and_then(Value::as_str);
            let ours = matches!(&s.step, Step::Bound { session: b } if Some(b.as_str()) == session);
            return ours
                .then(|| {
                    m.body
                        .get(1)
                        .and_then(Value::as_str)
                        .map(|id| PortalEvent::Pressed(id.into()))
                })
                .flatten();
        }
        // The answer to a call tells where its result will come, which an
        // older portal may choose itself.
        if matches!(m.kind, Kind::Return | Kind::Error) {
            let (call, request) = match &mut s.step {
                Step::Creating { call, request } | Step::Binding { call, request, .. } => {
                    (*call, request)
                }
                _ => return None,
            };
            if m.reply_serial != Some(call) {
                return None;
            }
            if m.kind == Kind::Error {
                s.step = Step::Idle;
                let why = m.body.first().and_then(Value::as_str).unwrap_or_default();
                return Some(PortalEvent::Failed(format!("the portal said no ({why})")));
            }
            if let Some(path) = m.body.first().and_then(Value::as_str) {
                *request = path.to_string();
            }
            return None;
        }
        if !m.is_signal(REQUEST, "Response") {
            return None;
        }
        let request = match &s.step {
            Step::Creating { request, .. } | Step::Binding { request, .. } => request.clone(),
            _ => return None,
        };
        if m.path.as_deref() != Some(request.as_str()) {
            return None;
        }
        let code = m.body.first().and_then(Value::as_u32).unwrap_or(2);
        let results = m
            .body
            .get(1)
            .cloned()
            .unwrap_or(Value::Array("{sv}".into(), vec![]));
        if code != 0 {
            s.step = Step::Idle;
            let why = if code == 1 {
                "you turned Fader's shortcuts down"
            } else {
                "the desktop couldn't set them"
            };
            return Some(PortalEvent::Failed(why.into()));
        }
        match s.step.clone() {
            Step::Creating { .. } => {
                let Some(session) = results.get("session_handle").and_then(Value::as_str) else {
                    s.step = Step::Idle;
                    return Some(PortalEvent::Failed("the portal gave no session".into()));
                };
                let session = session.to_string();
                self.bind_in(&mut s, sender, session);
                None
            }
            Step::Binding { session, .. } => {
                let bound = results
                    .get("shortcuts")
                    .map(|list| {
                        list.items()
                            .iter()
                            .filter_map(|item| {
                                let id = item.items().first()?.as_str()?.to_string();
                                let keys = item
                                    .items()
                                    .get(1)
                                    .and_then(|d| d.get("trigger_description"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string();
                                Some((id, keys))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                s.step = Step::Bound { session };
                if std::mem::take(&mut s.again) {
                    let wanted = s.wanted.clone();
                    drop(s);
                    self.bind(sender, wanted);
                }
                Some(PortalEvent::Bound(bound))
            }
            _ => None,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next_token(s: &mut State) -> String {
        s.token += 1;
        format!("fader{}", s.token)
    }

    fn request_path(&self, token: &str) -> String {
        format!("{PORTAL_PATH}/request/{}/{token}", self.me)
    }

    fn create(&self, s: &mut State, sender: &Sender) {
        let token = Portal::next_token(s);
        let options = Value::dict(vec![
            ("handle_token", Value::str(token.clone())),
            ("session_handle_token", Value::str(format!("{token}s"))),
        ]);
        let m = Message::call(
            PORTAL,
            PORTAL_PATH,
            SHORTCUTS,
            "CreateSession",
            vec![options],
        );
        match sender.send(&m) {
            Ok(call) => {
                s.step = Step::Creating {
                    request: self.request_path(&token),
                    call,
                }
            }
            Err(_) => s.step = Step::Idle,
        }
    }

    fn bind_in(&self, s: &mut State, sender: &Sender, session: String) {
        let token = Portal::next_token(s);
        let shortcuts = s
            .wanted
            .iter()
            .map(|sc| {
                let mut info = vec![("description", Value::str(sc.description.clone()))];
                if let Some(t) = &sc.trigger {
                    info.push(("preferred_trigger", Value::str(t.clone())));
                }
                Value::Struct(vec![Value::str(sc.id.clone()), Value::dict(info)])
            })
            .collect();
        let m = Message::call(
            PORTAL,
            PORTAL_PATH,
            SHORTCUTS,
            "BindShortcuts",
            vec![
                Value::Path(session.clone()),
                Value::Array("(sa{sv})".into(), shortcuts),
                Value::str(""),
                Value::dict(vec![("handle_token", Value::str(token.clone()))]),
            ],
        );
        match sender.send(&m) {
            Ok(call) => {
                s.step = Step::Binding {
                    session,
                    request: self.request_path(&token),
                    call,
                }
            }
            Err(_) => s.step = Step::Idle,
        }
    }
}

fn close(session: &str) -> Message {
    let mut m = Message::call(
        PORTAL,
        session,
        "org.freedesktop.portal.Session",
        "Close",
        vec![],
    );
    m.no_reply = true;
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    /// A sender whose messages go into a socket the test reads.
    fn sender() -> (Sender, UnixStream) {
        let (a, b) = UnixStream::pair().expect("socket pair");
        (Sender::for_tests(a), b)
    }

    fn sent(from: &mut UnixStream) -> Message {
        use std::io::Read;
        let mut head = [0u8; 16];
        from.read_exact(&mut head).expect("head");
        let len = Message::length(&head).expect("length");
        let mut bytes = head.to_vec();
        bytes.resize(len, 0);
        from.read_exact(&mut bytes[16..]).expect("body");
        Message::decode(&bytes).expect("message")
    }

    fn response(path: &str, code: u32, results: Value) -> Message {
        Message::signal(path, REQUEST, "Response", vec![Value::U32(code), results])
    }

    fn f7() -> Vec<Shortcut> {
        vec![Shortcut {
            id: "binding-0".into(),
            description: "Down Everything".into(),
            trigger: Some("F7".into()),
        }]
    }

    #[test]
    fn shortcuts_are_bound_in_a_session_and_reach_fader() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.42");
        portal.bind(&tx, f7());
        let create = sent(&mut rx);
        assert!(create.is_call(SHORTCUTS, "CreateSession"));
        let request = "/org/freedesktop/portal/desktop/request/1_42/fader1";
        let session = "/org/freedesktop/portal/desktop/session/1_42/fader1s";
        let made = response(
            request,
            0,
            Value::dict(vec![("session_handle", Value::str(session))]),
        );
        assert_eq!(portal.handle(&made, &tx), None);
        let bind = sent(&mut rx);
        assert!(bind.is_call(SHORTCUTS, "BindShortcuts"));
        assert_eq!(bind.body[0], Value::Path(session.into()));
        let wanted = &bind.body[1].items()[0];
        assert_eq!(
            wanted.items()[1]
                .get("preferred_trigger")
                .and_then(Value::as_str),
            Some("F7")
        );
        let bound = Value::dict(vec![(
            "shortcuts",
            Value::Array(
                "(sa{sv})".into(),
                vec![Value::Struct(vec![
                    Value::str("binding-0"),
                    Value::dict(vec![("trigger_description", Value::str("F7"))]),
                ])],
            ),
        )]);
        let answer = response(
            "/org/freedesktop/portal/desktop/request/1_42/fader2",
            0,
            bound,
        );
        assert_eq!(
            portal.handle(&answer, &tx),
            Some(PortalEvent::Bound(vec![("binding-0".into(), "F7".into())]))
        );
        let press = Message::signal(
            PORTAL_PATH,
            SHORTCUTS,
            "Activated",
            vec![
                Value::Path(session.into()),
                Value::str("binding-0"),
                Value::U64(1),
                Value::dict(vec![]),
            ],
        );
        assert_eq!(
            portal.handle(&press, &tx),
            Some(PortalEvent::Pressed("binding-0".into()))
        );
        // Another session's presses aren't Fader's.
        let other = Message::signal(
            PORTAL_PATH,
            SHORTCUTS,
            "Activated",
            vec![
                Value::Path("/elsewhere".into()),
                Value::str("binding-0"),
                Value::U64(1),
                Value::dict(vec![]),
            ],
        );
        assert_eq!(portal.handle(&other, &tx), None);
        // New hotkeys: the old session closes and a new one is made.
        let mut changed = f7();
        changed[0].trigger = Some("SHIFT+F7".into());
        portal.bind(&tx, changed);
        assert_eq!(sent(&mut rx).member.as_deref(), Some("Close"));
        assert_eq!(sent(&mut rx).member.as_deref(), Some("CreateSession"));
    }

    #[test]
    fn a_no_from_the_desktop_is_said() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        let no = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            1,
            Value::dict(vec![]),
        );
        assert!(
            matches!(portal.handle(&no, &tx), Some(PortalEvent::Failed(why)) if why.contains("turned"))
        );
    }

    #[test]
    fn an_older_portal_s_own_request_path_is_followed() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let create = sent(&mut rx);
        let mut reply = Message::reply(&create, vec![Value::Path("/old/request/9".into())]);
        reply.reply_serial = Some(1);
        assert_eq!(portal.handle(&reply, &tx), None);
        let made = response(
            "/old/request/9",
            0,
            Value::dict(vec![("session_handle", Value::str("/s/1"))]),
        );
        assert_eq!(portal.handle(&made, &tx), None);
        assert!(sent(&mut rx).is_call(SHORTCUTS, "BindShortcuts"));
    }
}
