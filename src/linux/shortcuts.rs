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
    /// The list the request under way asks for.
    asking: Vec<Shortcut>,
    /// A list you turned down: not asked about again until it changes.
    declined: Option<Vec<Shortcut>>,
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
                asking: Vec::new(),
                declined: None,
                again: false,
                token: 0,
            }),
        }
    }

    /// Asks for these shortcuts, in place of any asked for before. The same
    /// list again changes nothing once it is set or you turned it down.
    pub fn bind(&self, sender: &Sender, shortcuts: Vec<Shortcut>) {
        let mut s = self.lock();
        let settled =
            matches!(s.step, Step::Bound { .. }) || s.declined.as_ref() == Some(&shortcuts);
        if s.wanted == shortcuts && settled {
            return;
        }
        s.wanted = shortcuts;
        Self::ask(self, &mut s, sender);
    }

    /// Reads a message from the bus. Returns what it means for Fader.
    pub fn handle(&self, m: &Message, sender: &Sender) -> Option<PortalEvent> {
        let mut s = self.lock();
        if m.is_signal(SHORTCUTS, "Activated") {
            return Self::pressed(&s, m);
        }
        if matches!(m.kind, Kind::Return | Kind::Error) {
            return self.call_answered(&mut s, m, sender);
        }
        if m.is_signal(REQUEST, "Response") {
            return self.responded(&mut s, m, sender);
        }
        None
    }

    /// Starts asking for the wanted list, or waits for the step under way.
    fn ask(&self, s: &mut State, sender: &Sender) {
        match std::mem::replace(&mut s.step, Step::Idle) {
            Step::Bound { session } => {
                let _ = sender.send(&close(&session));
                self.create(s, sender);
            }
            Step::Idle => self.create(s, sender),
            busy => {
                s.step = busy;
                s.again = true;
            }
        }
    }

    /// A shortcut press, when it's in Fader's session.
    fn pressed(s: &State, m: &Message) -> Option<PortalEvent> {
        let session = m.body.first().and_then(Value::as_str)?;
        let Step::Bound { session: ours } = &s.step else {
            return None;
        };
        if ours != session {
            return None;
        }
        let id = m.body.get(1).and_then(Value::as_str)?;
        Some(PortalEvent::Pressed(id.into()))
    }

    /// The answer to a call tells where its result will come, which an older
    /// portal may choose itself, or that the portal refused it.
    fn call_answered(&self, s: &mut State, m: &Message, sender: &Sender) -> Option<PortalEvent> {
        let (Step::Creating { call, request } | Step::Binding { call, request, .. }) = &mut s.step
        else {
            return None;
        };
        if m.reply_serial != Some(*call) {
            return None;
        }
        if m.kind == Kind::Error {
            let why = m.body.first().and_then(Value::as_str).unwrap_or_default();
            return self.failed(s, sender, format!("the portal said no ({why})"), false);
        }
        if let Some(path) = m.body.first().and_then(Value::as_str) {
            *request = path.to_string();
        }
        None
    }

    /// The desktop's answer to the request under way.
    fn responded(&self, s: &mut State, m: &Message, sender: &Sender) -> Option<PortalEvent> {
        let (Step::Creating { request, .. } | Step::Binding { request, .. }) = &s.step else {
            return None;
        };
        if m.path.as_deref() != Some(request.as_str()) {
            return None;
        }
        let results = m.body.get(1).cloned().unwrap_or(Value::dict(vec![]));
        match m.body.first().and_then(Value::as_u32).unwrap_or(2) {
            0 => {}
            1 => return self.failed(s, sender, "you turned Fader's shortcuts down".into(), true),
            _ => return self.failed(s, sender, "the desktop couldn't set them".into(), false),
        }
        match s.step.clone() {
            Step::Creating { .. } => self.session_made(s, sender, &results),
            Step::Binding { session, .. } => self.bound(s, sender, session, &results),
            _ => None,
        }
    }

    fn session_made(&self, s: &mut State, sender: &Sender, results: &Value) -> Option<PortalEvent> {
        let Some(session) = results.get("session_handle").and_then(Value::as_str) else {
            return self.failed(s, sender, "the portal gave no session".into(), false);
        };
        // Keys asked for while the session was made go in this first bind.
        s.again = false;
        self.bind_in(s, sender, session.to_string());
        None
    }

    fn bound(
        &self,
        s: &mut State,
        sender: &Sender,
        session: String,
        results: &Value,
    ) -> Option<PortalEvent> {
        let keys = results.get("shortcuts").map(bound_keys).unwrap_or_default();
        s.step = Step::Bound { session };
        s.declined = None;
        if std::mem::take(&mut s.again) && s.wanted != s.asking {
            self.ask(s, sender);
        }
        Some(PortalEvent::Bound(keys))
    }

    /// Ends the request under way. A newer list asked for meanwhile is asked
    /// for now; the one you turned down isn't asked about again.
    fn failed(
        &self,
        s: &mut State,
        sender: &Sender,
        why: String,
        declined: bool,
    ) -> Option<PortalEvent> {
        if let Step::Binding { session, .. } = std::mem::replace(&mut s.step, Step::Idle) {
            // The session made for the shortcuts is no use without them.
            let _ = sender.send(&close(&session));
        }
        if declined {
            s.declined = Some(s.asking.clone());
        }
        if std::mem::take(&mut s.again) && s.wanted != s.asking {
            self.create(s, sender);
        }
        Some(PortalEvent::Failed(why))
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
        s.asking = s.wanted.clone();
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
        s.asking = s.wanted.clone();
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

/// Each shortcut id the desktop set, with the keys it describes.
fn bound_keys(list: &Value) -> Vec<(String, String)> {
    list.items()
        .iter()
        .filter_map(|item| {
            let id = item.items().first()?.as_str()?.to_string();
            let keys = item
                .items()
                .get(1)
                .and_then(|d| d.get("trigger_description"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((id, keys.to_string()))
        })
        .collect()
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
        // A message that never comes fails the test instead of hanging it.
        b.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .expect("timeout");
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

    fn nothing_sent(from: &mut UnixStream) -> bool {
        use std::io::Read;
        let mut byte = [0u8; 1];
        from.read(&mut byte).is_err()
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
    fn newer_shortcuts_asked_for_during_a_no_are_still_sent() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        // New keys come in while the desktop still asks about the old ones.
        let mut newer = f7();
        newer[0].trigger = Some("SHIFT+F7".into());
        portal.bind(&tx, newer);
        let no = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            2,
            Value::dict(vec![]),
        );
        assert!(matches!(
            portal.handle(&no, &tx),
            Some(PortalEvent::Failed(_))
        ));
        assert!(
            sent(&mut rx).is_call(SHORTCUTS, "CreateSession"),
            "the newer keys are asked for"
        );
    }

    #[test]
    fn a_no_isn_t_asked_again_for_the_same_keys() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        let no = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            1,
            Value::dict(vec![]),
        );
        let _ = portal.handle(&no, &tx);
        // Recording a key takes the hotkeys up again with the same list:
        // nothing is asked.
        portal.bind(&tx, f7());
        rx.set_read_timeout(Some(std::time::Duration::from_millis(200)))
            .expect("timeout");
        assert!(
            nothing_sent(&mut rx),
            "the same keys were asked about again"
        );
        // Changed keys are asked about.
        let mut changed = f7();
        changed[0].trigger = Some("F9".into());
        portal.bind(&tx, changed);
        assert!(sent(&mut rx).is_call(SHORTCUTS, "CreateSession"));
    }

    #[test]
    fn keys_the_desktop_couldn_t_set_are_tried_again() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        let broke = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            2,
            Value::dict(vec![]),
        );
        let _ = portal.handle(&broke, &tx);
        portal.bind(&tx, f7());
        assert!(sent(&mut rx).is_call(SHORTCUTS, "CreateSession"));
    }

    #[test]
    fn a_no_while_binding_closes_that_session() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        let made = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            0,
            Value::dict(vec![("session_handle", Value::str("/s/1"))]),
        );
        let _ = portal.handle(&made, &tx);
        let _ = sent(&mut rx);
        let no = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader2",
            1,
            Value::dict(vec![]),
        );
        let _ = portal.handle(&no, &tx);
        let close = sent(&mut rx);
        assert_eq!(close.member.as_deref(), Some("Close"));
        assert_eq!(close.path.as_deref(), Some("/s/1"));
    }

    #[test]
    fn keys_changed_while_binding_are_bound_next() {
        let (tx, mut rx) = sender();
        let portal = Portal::new(":1.7");
        portal.bind(&tx, f7());
        let _ = sent(&mut rx);
        let made = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader1",
            0,
            Value::dict(vec![("session_handle", Value::str("/s/1"))]),
        );
        let _ = portal.handle(&made, &tx);
        let _ = sent(&mut rx);
        let mut newer = f7();
        newer[0].trigger = Some("F9".into());
        portal.bind(&tx, newer);
        let ok = response(
            "/org/freedesktop/portal/desktop/request/1_7/fader2",
            0,
            Value::dict(vec![]),
        );
        assert_eq!(portal.handle(&ok, &tx), Some(PortalEvent::Bound(vec![])));
        assert_eq!(sent(&mut rx).member.as_deref(), Some("Close"));
        assert!(sent(&mut rx).is_call(SHORTCUTS, "CreateSession"));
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
