//! A small D-Bus client for the session bus, for the tray icon and the
//! desktop's global shortcuts. It speaks the plain wire protocol over the
//! bus's socket, so Fader needs no D-Bus library.
//!
//! After setup, one thread reads every message that arrives and hands it
//! to a handler; anyone can send through a `Sender`.

pub mod wire;

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub use wire::{Kind, Message, Value};

/// How long setup waits for the bus to answer a call.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// A connection to the session bus, before it's handed to its thread.
pub struct Bus {
    stream: BufReader<UnixStream>,
    sender: Sender,
    /// Messages that came while a call waited for its answer.
    early: VecDeque<Message>,
    /// The name the bus gave this connection, like ":1.42".
    pub name: String,
}

/// Sends messages on a bus connection, from any thread.
#[derive(Clone)]
pub struct Sender(Arc<Mutex<(UnixStream, u32)>>);

impl Sender {
    #[cfg(test)]
    pub fn for_tests(stream: UnixStream) -> Sender {
        Sender(Arc::new(Mutex::new((stream, 0))))
    }

    /// Sends `m` and returns its serial number.
    pub fn send(&self, m: &Message) -> io::Result<u32> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (stream, serial) = &mut *guard;
        *serial = serial.wrapping_add(1).max(1);
        stream.write_all(&m.encode(*serial))?;
        Ok(*serial)
    }
}

/// The session bus's address: `unix:path=...` or `unix:abstract=...`.
fn connect_address(address: &str) -> io::Result<UnixStream> {
    for part in address.split(';') {
        let Some(rest) = part.strip_prefix("unix:") else {
            continue;
        };
        for kv in rest.split(',') {
            if let Some(path) = kv.strip_prefix("path=") {
                return UnixStream::connect(unescape(path));
            }
            if let Some(name) = kv.strip_prefix("abstract=") {
                use std::os::linux::net::SocketAddrExt;
                let addr = std::os::unix::net::SocketAddr::from_abstract_name(unescape(name))?;
                return UnixStream::connect_addr(&addr);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no unix socket in the bus address",
    ))
}

/// Undoes the address format's %XX escapes.
fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

extern "C" {
    fn getuid() -> u32;
}

impl Bus {
    /// Connects to the session bus and signs in as this user.
    pub fn session() -> io::Result<Bus> {
        let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_else(|_| {
            let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
            format!("unix:path={dir}/bus")
        });
        let stream = connect_address(&address)?;
        stream.set_read_timeout(Some(ANSWER_WAIT))?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        // SAFETY: getuid only reads this process's user id.
        let uid = unsafe { getuid() };
        let hex: String = uid
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        writer.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if !line.starts_with("OK ") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the bus turned the sign-in down",
            ));
        }
        writer.write_all(b"BEGIN\r\n")?;
        let mut bus = Bus {
            stream: reader,
            sender: Sender(Arc::new(Mutex::new((writer, 0)))),
            early: VecDeque::new(),
            name: String::new(),
        };
        let hello = bus.call(&Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            vec![],
        ))?;
        bus.name = hello
            .body
            .first()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(bus)
    }

    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// Sends a call and waits for its answer. An error answer comes back as
    /// an error, with the bus's words.
    pub fn call(&mut self, m: &Message) -> io::Result<Message> {
        let serial = self.sender.send(m)?;
        loop {
            let answer = read_message(&mut self.stream)?;
            if answer.reply_serial == Some(serial) {
                if answer.kind == Kind::Error {
                    let name = answer.error_name.clone().unwrap_or_default();
                    let text = answer
                        .body
                        .first()
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    return Err(io::Error::other(format!("{name}: {text}")));
                }
                return Ok(answer);
            }
            self.early.push_back(answer);
        }
    }

    /// Asks the bus to pass on signals that match `rule`.
    pub fn add_match(&mut self, rule: &str) -> io::Result<()> {
        self.call(&Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "AddMatch",
            vec![Value::str(rule)],
        ))
        .map(|_| ())
    }

    /// Hands every message from now on to `handle`, on a thread of its own,
    /// until the bus goes away.
    pub fn serve(mut self, mut handle: impl FnMut(Message, &Sender) + Send + 'static) {
        let _ = self.stream.get_ref().set_read_timeout(None);
        let sender = self.sender.clone();
        let started = std::thread::Builder::new()
            .name("fader-dbus".into())
            .spawn(move || {
                for m in self.early.drain(..) {
                    handle(m, &sender);
                }
                let gone = loop {
                    match read_message(&mut self.stream) {
                        Ok(m) => handle(m, &sender),
                        Err(e) => break e,
                    }
                };
                crate::linux::util::log(format!(
                    "D-Bus: the session bus went away ({gone}), so the tray icon and desktop shortcuts stopped"
                ));
            });
        if let Err(e) = started {
            crate::linux::util::log(format!("D-Bus: couldn't start its thread: {e}"));
        }
    }
}

/// Reads one whole message. Messages Fader can't read are skipped.
fn read_message(r: &mut impl Read) -> io::Result<Message> {
    loop {
        let mut head = [0u8; 16];
        r.read_exact(&mut head)?;
        let len =
            Message::length(&head).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.0))?;
        let mut bytes = head.to_vec();
        bytes.resize(len, 0);
        r.read_exact(&mut bytes[16..])?;
        match Message::decode(&bytes) {
            Ok(m) => return Ok(m),
            Err(e) => crate::linux::util::log(format!("D-Bus: skipped a message ({e})")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_unescape() {
        assert_eq!(unescape("/run/user/1000/bus"), "/run/user/1000/bus");
        assert_eq!(unescape("/tmp/a%20b"), "/tmp/a b");
        assert_eq!(unescape("50%"), "50%");
        assert!(connect_address("tcp:host=x").is_err());
    }

    /// Against the real session bus, where there is one (not on CI).
    #[test]
    fn signs_in_to_the_session_bus_when_there_is_one() {
        let Ok(mut bus) = Bus::session() else {
            return;
        };
        assert!(bus.name.starts_with(':'), "{}", bus.name);
        let id = bus.call(&Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetId",
            vec![],
        ));
        assert!(id.is_ok_and(|m| m
            .body
            .first()
            .and_then(Value::as_str)
            .is_some_and(|s| s.len() == 32)));
        let missing = bus.call(&Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NoSuchThing",
            vec![],
        ));
        assert!(missing.is_err_and(|e| e.to_string().contains("UnknownMethod")));
    }
}
