//! D-Bus messages on the wire: the values, their signatures, and turning
//! whole messages into bytes and back. Only little-endian messages and the
//! types Fader uses are handled; anything else is refused rather than
//! guessed at.

use std::fmt;

/// A D-Bus value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Byte(u8),
    Bool(bool),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    Str(String),
    Path(String),
    Sig(String),
    Variant(Box<Value>),
    /// The element signature, then the elements, so an empty array still
    /// has a type.
    Array(String, Vec<Value>),
    Struct(Vec<Value>),
    /// A dictionary entry: only ever an element of an array.
    Entry(Box<Value>, Box<Value>),
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(s.into())
    }

    pub fn variant(v: Value) -> Value {
        Value::Variant(Box::new(v))
    }

    /// A string-keyed dictionary of variants, `a{sv}`.
    pub fn dict(entries: Vec<(&str, Value)>) -> Value {
        Value::Array(
            "{sv}".into(),
            entries
                .into_iter()
                .map(|(k, v)| Value::Entry(Box::new(Value::str(k)), Box::new(Value::variant(v))))
                .collect(),
        )
    }

    pub fn signature(&self) -> String {
        match self {
            Value::Byte(_) => "y".into(),
            Value::Bool(_) => "b".into(),
            Value::I32(_) => "i".into(),
            Value::U32(_) => "u".into(),
            Value::I64(_) => "x".into(),
            Value::U64(_) => "t".into(),
            Value::Str(_) => "s".into(),
            Value::Path(_) => "o".into(),
            Value::Sig(_) => "g".into(),
            Value::Variant(_) => "v".into(),
            Value::Array(elem, _) => format!("a{elem}"),
            Value::Struct(fields) => {
                let inner: String = fields.iter().map(Value::signature).collect();
                format!("({inner})")
            }
            Value::Entry(k, v) => format!("{{{}{}}}", k.signature(), v.signature()),
        }
    }

    /// The text inside a string, object path or signature, or a variant
    /// holding one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::Path(s) | Value::Sig(s) => Some(s),
            Value::Variant(v) => v.as_str(),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::U32(n) => Some(*n),
            Value::Variant(v) => v.as_u32(),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Value::I32(n) => Some(*n),
            Value::Variant(v) => v.as_i32(),
            _ => None,
        }
    }

    /// The value under `key` in an `a{sv}` (or `a{s*}`), unwrapped.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let Value::Array(_, entries) = self else {
            return None;
        };
        entries.iter().find_map(|e| match e {
            Value::Entry(k, v) if k.as_str() == Some(key) => Some(match v.as_ref() {
                Value::Variant(inner) => inner.as_ref(),
                other => other,
            }),
            _ => None,
        })
    }

    /// The elements of an array, or the fields of a struct.
    pub fn items(&self) -> &[Value] {
        match self {
            Value::Array(_, items) | Value::Struct(items) => items,
            Value::Variant(v) => v.items(),
            _ => &[],
        }
    }
}

/// Why bytes couldn't be read as a message.
#[derive(Debug, Clone, PartialEq)]
pub struct WireError(pub String);

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn bad(why: &str) -> WireError {
    WireError(why.into())
}

fn alignment(code: u8) -> usize {
    match code {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

#[derive(Default)]
struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn pad(&mut self, to: usize) {
        while !self.buf.len().is_multiple_of(to) {
            self.buf.push(0);
        }
    }

    fn u32(&mut self, n: u32) {
        self.pad(4);
        self.buf.extend_from_slice(&n.to_le_bytes());
    }

    fn text(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    fn sig(&mut self, s: &str) {
        self.buf.push(s.len() as u8);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    fn put(&mut self, v: &Value) {
        match v {
            Value::Byte(b) => self.buf.push(*b),
            Value::Bool(b) => self.u32(u32::from(*b)),
            Value::I32(n) => self.u32(*n as u32),
            Value::U32(n) => self.u32(*n),
            Value::I64(n) => {
                self.pad(8);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::U64(n) => {
                self.pad(8);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::Str(s) | Value::Path(s) => self.text(s),
            Value::Sig(s) => self.sig(s),
            Value::Variant(inner) => {
                self.sig(&inner.signature());
                self.put(inner);
            }
            Value::Array(elem, items) => {
                self.u32(0);
                let len_at = self.buf.len() - 4;
                self.pad(alignment(elem.as_bytes().first().copied().unwrap_or(b'y')));
                let start = self.buf.len();
                for item in items {
                    self.put(item);
                }
                let len = (self.buf.len() - start) as u32;
                self.buf[len_at..len_at + 4].copy_from_slice(&len.to_le_bytes());
            }
            Value::Struct(fields) => {
                self.pad(8);
                for f in fields {
                    self.put(f);
                }
            }
            Value::Entry(k, val) => {
                self.pad(8);
                self.put(k);
                self.put(val);
            }
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn align(&mut self, to: usize) -> Result<(), WireError> {
        let next = self.pos.div_ceil(to) * to;
        if next > self.buf.len() {
            return Err(bad("message ends early"));
        }
        self.pos = next;
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<&[u8], WireError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.buf.len());
        let end = end.ok_or_else(|| bad("message ends early"))?;
        let bytes = &self.buf[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        self.align(4)?;
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, WireError> {
        self.align(8)?;
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }

    fn text(&mut self) -> Result<String, WireError> {
        let len = self.u32()? as usize;
        let s = self.take(len)?.to_vec();
        self.take(1)?;
        String::from_utf8(s).map_err(|_| bad("text isn't UTF-8"))
    }

    fn sig(&mut self) -> Result<String, WireError> {
        let len = usize::from(self.take(1)?[0]);
        let s = self.take(len)?.to_vec();
        self.take(1)?;
        String::from_utf8(s).map_err(|_| bad("signature isn't ASCII"))
    }

    /// Reads every value of `sig`, one after another.
    fn values(&mut self, sig: &str) -> Result<Vec<Value>, WireError> {
        let sig = sig.as_bytes();
        let mut at = 0;
        let mut out = Vec::new();
        while at < sig.len() {
            let end = type_end(sig, at)?;
            out.push(self.value(&sig[at..end], 0)?);
            at = end;
        }
        Ok(out)
    }

    /// Reads one value of the complete type `sig`.
    fn value(&mut self, sig: &[u8], depth: usize) -> Result<Value, WireError> {
        if depth > 32 {
            return Err(bad("values nest too deep"));
        }
        Ok(match sig[0] {
            b'y' => Value::Byte(self.take(1)?[0]),
            b'b' => Value::Bool(self.u32()? != 0),
            b'i' => Value::I32(self.u32()? as i32),
            b'u' => Value::U32(self.u32()?),
            b'x' => Value::I64(self.u64()? as i64),
            b't' => Value::U64(self.u64()?),
            b's' => Value::Str(self.text()?),
            b'o' => Value::Path(self.text()?),
            b'g' => Value::Sig(self.sig()?),
            b'v' => {
                let inner = self.sig()?;
                let bytes = inner.as_bytes();
                if bytes.is_empty() || type_end(bytes, 0)? != bytes.len() {
                    return Err(bad("a variant holds more than one value"));
                }
                Value::variant(self.value(bytes, depth + 1)?)
            }
            b'a' => {
                let elem = &sig[1..];
                let len = self.u32()? as usize;
                self.align(alignment(elem[0]))?;
                let end = self.pos.checked_add(len).filter(|&e| e <= self.buf.len());
                let end = end.ok_or_else(|| bad("an array runs past the message"))?;
                let mut items = Vec::new();
                while self.pos < end {
                    items.push(self.value(elem, depth + 1)?);
                }
                let elem = String::from_utf8(elem.to_vec()).map_err(|_| bad("bad signature"))?;
                Value::Array(elem, items)
            }
            b'(' => {
                self.align(8)?;
                let inner = &sig[1..sig.len() - 1];
                let mut fields = Vec::new();
                let mut at = 0;
                while at < inner.len() {
                    let end = type_end(inner, at)?;
                    fields.push(self.value(&inner[at..end], depth + 1)?);
                    at = end;
                }
                Value::Struct(fields)
            }
            b'{' => {
                self.align(8)?;
                let inner = &sig[1..sig.len() - 1];
                let key_end = type_end(inner, 0)?;
                let k = self.value(&inner[..key_end], depth + 1)?;
                let v = self.value(&inner[key_end..], depth + 1)?;
                Value::Entry(Box::new(k), Box::new(v))
            }
            other => return Err(WireError(format!("type '{}' isn't handled", other as char))),
        })
    }
}

/// Where the complete type starting at `at` in `sig` ends. Refuses types
/// that can't be read: an empty struct, and a dictionary entry that isn't a
/// plain key and one value.
fn type_end(sig: &[u8], at: usize) -> Result<usize, WireError> {
    let ends_early = || bad("signature ends early");
    match sig.get(at) {
        None => Err(ends_early()),
        Some(b'a') => type_end(sig, at + 1),
        Some(&open @ (b'(' | b'{')) => {
            let close = if open == b'(' { b')' } else { b'}' };
            let mut i = at + 1;
            let mut fields = 0;
            while sig.get(i) != Some(&close) {
                let field = *sig.get(i).ok_or_else(ends_early)?;
                if open == b'{' && fields == 0 && !b"ybnqiuxtdhsog".contains(&field) {
                    return Err(bad("a dictionary key isn't a plain value"));
                }
                i = type_end(sig, i)?;
                fields += 1;
            }
            match (open, fields) {
                (b'(', 0) => Err(bad("an empty struct")),
                (b'{', n) if n != 2 => Err(bad("a dictionary entry isn't a key and a value")),
                _ => Ok(i + 1),
            }
        }
        Some(_) => Ok(at + 1),
    }
}

/// The kinds of message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Call = 1,
    Return = 2,
    Error = 3,
    Signal = 4,
}

/// One whole message.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub kind: Kind,
    /// Set on calls that want no answer.
    pub no_reply: bool,
    pub serial: u32,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error_name: Option<String>,
    pub reply_serial: Option<u32>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub body: Vec<Value>,
}

impl Message {
    fn new(kind: Kind) -> Message {
        Message {
            kind,
            no_reply: false,
            serial: 0,
            path: None,
            interface: None,
            member: None,
            error_name: None,
            reply_serial: None,
            destination: None,
            sender: None,
            body: Vec::new(),
        }
    }

    pub fn call(
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) -> Message {
        Message {
            path: Some(path.into()),
            interface: Some(interface.into()),
            member: Some(member.into()),
            destination: Some(destination.into()),
            body,
            ..Message::new(Kind::Call)
        }
    }

    pub fn signal(path: &str, interface: &str, member: &str, body: Vec<Value>) -> Message {
        Message {
            path: Some(path.into()),
            interface: Some(interface.into()),
            member: Some(member.into()),
            body,
            ..Message::new(Kind::Signal)
        }
    }

    /// The answer to the call `to`.
    pub fn reply(to: &Message, body: Vec<Value>) -> Message {
        Message {
            reply_serial: Some(to.serial),
            destination: to.sender.clone(),
            body,
            ..Message::new(Kind::Return)
        }
    }

    /// An error answer to the call `to`.
    pub fn error(to: &Message, name: &str, text: &str) -> Message {
        Message {
            error_name: Some(name.into()),
            reply_serial: Some(to.serial),
            destination: to.sender.clone(),
            body: vec![Value::str(text)],
            ..Message::new(Kind::Error)
        }
    }

    /// Whether this is a call of `member` on `interface`.
    pub fn is_call(&self, interface: &str, member: &str) -> bool {
        self.kind == Kind::Call
            && self.interface.as_deref() == Some(interface)
            && self.member.as_deref() == Some(member)
    }

    /// Whether this is the signal `member` of `interface`.
    pub fn is_signal(&self, interface: &str, member: &str) -> bool {
        self.kind == Kind::Signal
            && self.interface.as_deref() == Some(interface)
            && self.member.as_deref() == Some(member)
    }

    /// The bytes to send, numbered `serial`.
    pub fn encode(&self, serial: u32) -> Vec<u8> {
        let mut body = Writer::default();
        for v in &self.body {
            body.put(v);
        }
        let sig: String = self.body.iter().map(Value::signature).collect();
        let mut fields = Vec::new();
        let mut field = |code: u8, v: Value| {
            fields.push(Value::Struct(vec![Value::Byte(code), Value::variant(v)]))
        };
        let text = |s: &Option<String>| s.clone();
        if let Some(p) = text(&self.path) {
            field(1, Value::Path(p));
        }
        if let Some(s) = text(&self.interface) {
            field(2, Value::Str(s));
        }
        if let Some(s) = text(&self.member) {
            field(3, Value::Str(s));
        }
        if let Some(s) = text(&self.error_name) {
            field(4, Value::Str(s));
        }
        if let Some(n) = self.reply_serial {
            field(5, Value::U32(n));
        }
        if let Some(s) = text(&self.destination) {
            field(6, Value::Str(s));
        }
        if !sig.is_empty() {
            field(8, Value::Sig(sig));
        }
        let mut out = Writer::default();
        out.buf
            .extend_from_slice(&[b'l', self.kind as u8, u8::from(self.no_reply), 1]);
        out.u32(body.buf.len() as u32);
        out.u32(serial);
        out.put(&Value::Array("(yv)".into(), fields));
        out.pad(8);
        out.buf.extend_from_slice(&body.buf);
        out.buf
    }

    /// How long the message whose first 16 bytes are `head` is in all, or
    /// why it can't be read.
    pub fn length(head: &[u8; 16]) -> Result<usize, WireError> {
        if head[0] != b'l' {
            return Err(bad("only little-endian messages are read"));
        }
        let word = |at: usize| {
            u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize
        };
        let fields = word(12).div_ceil(8) * 8;
        let total = 16 + fields + word(4);
        if total > 64 << 20 {
            return Err(bad("message too big"));
        }
        Ok(total)
    }

    /// A whole message from its bytes.
    pub fn decode(bytes: &[u8]) -> Result<Message, WireError> {
        let head: &[u8; 16] = bytes
            .get(..16)
            .and_then(|h| h.try_into().ok())
            .ok_or_else(|| bad("message ends early"))?;
        if Message::length(head)? != bytes.len() {
            return Err(bad("message length doesn't match"));
        }
        let kind = match bytes[1] {
            1 => Kind::Call,
            2 => Kind::Return,
            3 => Kind::Error,
            4 => Kind::Signal,
            _ => return Err(bad("unknown message kind")),
        };
        let mut r = Reader { buf: bytes, pos: 4 };
        let body_len = r.u32()? as usize;
        let mut m = Message::new(kind);
        m.no_reply = bytes[2] & 1 != 0;
        m.serial = r.u32()?;
        let fields = r.value(b"a(yv)", 0)?;
        let mut sig = String::new();
        for f in fields.items() {
            let (Some(Value::Byte(code)), Some(v)) = (f.items().first(), f.items().get(1)) else {
                continue;
            };
            let text = v.as_str().map(str::to_string);
            match code {
                1 => m.path = text,
                2 => m.interface = text,
                3 => m.member = text,
                4 => m.error_name = text,
                5 => m.reply_serial = v.as_u32(),
                6 => m.destination = text,
                7 => m.sender = text,
                8 => sig = text.unwrap_or_default(),
                _ => {}
            }
        }
        r.align(8)?;
        let start = r.pos;
        if start + body_len != bytes.len() {
            return Err(bad("body length doesn't match"));
        }
        let mut body = Reader {
            buf: &bytes[start..],
            pos: 0,
        };
        m.body = body.values(&sig)?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back_as_they_went() {
        let mut m = Message::call(
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
            "RegisterStatusNotifierItem",
            vec![
                Value::str("org.kde.StatusNotifierItem-1-1"),
                Value::dict(vec![
                    ("handle_token", Value::str("fader1")),
                    ("n", Value::U32(7)),
                ]),
                Value::Array(
                    "(sa{sv})".into(),
                    vec![Value::Struct(vec![
                        Value::str("binding-1"),
                        Value::dict(vec![("description", Value::str("Up"))]),
                    ])],
                ),
                Value::Array(
                    "y".into(),
                    vec![Value::Byte(1), Value::Byte(2), Value::Byte(3)],
                ),
                Value::Array("s".into(), vec![]),
                Value::U64(1 << 40),
                Value::Bool(true),
                Value::I32(-5),
                Value::Path("/a/b".into()),
            ],
        );
        let bytes = m.encode(9);
        let head: [u8; 16] = bytes[..16].try_into().unwrap_or([0; 16]);
        assert_eq!(Message::length(&head), Ok(bytes.len()));
        m.serial = 9;
        assert_eq!(Message::decode(&bytes), Ok(m));
    }

    #[test]
    fn a_known_message_has_the_spec_s_bytes() {
        // org.freedesktop.DBus.Hello as every client sends it first.
        let m = Message::call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            vec![],
        );
        let bytes = m.encode(1);
        assert_eq!(&bytes[..12], &[b'l', 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(bytes.len() % 8, 0);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/org/freedesktop/DBus") && text.contains("Hello"));
    }

    #[test]
    fn dictionaries_answer_by_key() {
        let d = Value::dict(vec![
            ("session_handle", Value::Path("/s/1".into())),
            ("n", Value::U32(2)),
        ]);
        assert_eq!(
            d.get("session_handle").and_then(Value::as_str),
            Some("/s/1")
        );
        assert_eq!(d.get("n").and_then(Value::as_u32), Some(2));
        assert_eq!(d.get("missing"), None);
        assert_eq!(d.signature(), "a{sv}");
    }

    #[test]
    fn broken_bytes_are_refused() {
        let good = Message::signal("/p", "a.b", "C", vec![Value::str("x")]).encode(3);
        for cut in [0, 10, 16, good.len() - 1] {
            assert!(Message::decode(&good[..cut]).is_err(), "cut at {cut}");
        }
        let mut big_endian = good.clone();
        big_endian[0] = b'B';
        assert!(Message::decode(&big_endian).is_err());
        assert!(type_end(b"a(su", 0).is_err());
        assert_eq!(type_end(b"a{sv}i", 0), Ok(5));
    }

    #[test]
    fn signatures_that_can_t_be_read_are_refused() {
        // An empty struct would read no bytes, so an array of them never ends.
        assert!(type_end(b"a()", 0).is_err());
        // A dictionary entry is a plain key and one value.
        assert!(type_end(b"a{s}", 0).is_err());
        assert!(type_end(b"a{sss}", 0).is_err());
        assert!(type_end(b"a{vs}", 0).is_err());
        assert!(type_end(b"a{(s)s}", 0).is_err());
        assert_eq!(type_end(b"a{oa{sv}}", 0), Ok(9));
        // A message whose body claims an array of empty structs.
        let mut m = Message::signal("/p", "a.b", "C", vec![]);
        m.body = vec![Value::Array("y".into(), vec![Value::Byte(0); 8])];
        let mut bytes = m.encode(3);
        let at = bytes
            .windows(3)
            .position(|w| w == b"\x02ay")
            .expect("signature");
        bytes[at + 1..at + 3].copy_from_slice(b"()");
        assert!(Message::decode(&bytes).is_err());
    }
}
