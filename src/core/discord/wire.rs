//! The wire to the Discord app on this computer: its framing, commands
//! and answers, and finding its named pipe (Windows) or socket (Linux).

use super::{Problem, Refusal};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::path::PathBuf;
use std::time::Duration;

/// How long Discord gets to answer anything but the approval prompt.
pub(super) const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// The biggest message Discord is expected to send.
const MAX_FRAME: usize = 1 << 20;

// The kinds of message on the connection.
pub(super) const OP_HANDSHAKE: u32 = 0;
pub(super) const OP_FRAME: u32 = 1;
pub(super) const OP_CLOSE: u32 = 2;
pub(super) const OP_PING: u32 = 3;
pub(super) const OP_PONG: u32 = 4;

/// One message on the connection: its kind, its length and its JSON.
pub fn encode(op: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Reads one message from the connection.
pub fn read_frame(r: &mut impl Read) -> io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    r.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Discord sent a message too big to be one",
        ));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let value =
        serde_json::from_slice(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((op, value))
}

/// Discord's answer to a command that failed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DiscordError {
    pub(super) code: i64,
    pub(super) message: String,
}

impl DiscordError {
    fn from(frame: &Value) -> DiscordError {
        let data = frame.get("data");
        DiscordError {
            code: data
                .and_then(|d| d.get("code"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
            message: data
                .and_then(|d| d.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
                .to_string(),
        }
    }
}

pub(super) enum CallError {
    Discord(DiscordError),
    Io(io::Error),
}

impl CallError {
    /// A failed call as a reason the connection ends.
    pub(super) fn lost(self, what: &str) -> Problem {
        match self {
            CallError::Discord(e) => Problem::Lost(format!("{what}: {} ({})", e.message, e.code)),
            CallError::Io(e) => Problem::Lost(format!("{what}: {e}")),
        }
    }
}

impl From<io::Error> for CallError {
    fn from(e: io::Error) -> Self {
        CallError::Io(e)
    }
}

/// The connection to the Discord app on this computer.
pub trait Pipe: Read + Write + Send {
    /// How long a read may wait; `None` waits for ever.
    fn set_timeout(&mut self, wait: Option<Duration>);
}

/// Commands and their answers over a pipe that has said hello.
pub(super) struct Rpc {
    pub(super) pipe: Box<dyn Pipe>,
    nonce: u64,
}

impl Rpc {
    /// Says hello with your app's id, and waits for Discord to be ready.
    pub(super) fn handshake(mut pipe: Box<dyn Pipe>, client_id: &str) -> Result<Rpc, Problem> {
        let lost = |e: io::Error| Problem::Lost(format!("Discord stopped answering: {e}"));
        pipe.set_timeout(Some(ANSWER_WAIT));
        pipe.write_all(&encode(
            OP_HANDSHAKE,
            &json!({ "v": 1, "client_id": client_id }),
        ))
        .map_err(lost)?;
        let (op, frame) = read_frame(&mut pipe).map_err(lost)?;
        if op == OP_CLOSE {
            let why = frame
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no reason given");
            return Err(Problem::Refused(Refusal::NotAllowed(why.to_string())));
        }
        if frame.get("evt").and_then(Value::as_str) != Some("READY") {
            return Err(Problem::Lost("Discord didn't say it was ready".into()));
        }
        Ok(Rpc { pipe, nonce: 0 })
    }

    /// Sends one command and waits for its answer, replying to pings on the
    /// way. Events Fader didn't ask for are skipped.
    pub(super) fn call(&mut self, cmd: &str, args: Value) -> Result<Value, CallError> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        self.pipe.write_all(&encode(
            OP_FRAME,
            &json!({ "cmd": cmd, "args": args, "nonce": nonce }),
        ))?;
        loop {
            let (op, frame) = read_frame(&mut self.pipe)?;
            match op {
                OP_PING => self.pipe.write_all(&encode(OP_PONG, &frame))?,
                OP_CLOSE => {
                    return Err(CallError::Io(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Discord closed the connection",
                    )))
                }
                OP_FRAME if frame.get("nonce").and_then(Value::as_str) == Some(&nonce) => {
                    if frame.get("evt").and_then(Value::as_str) == Some("ERROR") {
                        return Err(CallError::Discord(DiscordError::from(&frame)));
                    }
                    return Ok(frame.get("data").cloned().unwrap_or(Value::Null));
                }
                _ => {}
            }
        }
    }
}

/// Signs in on the connection. Returns your own user id.
pub(super) fn authenticate(rpc: &mut Rpc, access: &str) -> Result<String, CallError> {
    let data = rpc.call("AUTHENTICATE", json!({ "access_token": access }))?;
    Ok(data
        .pointer("/user/id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string())
}

/// The connection to the Discord app: its named pipe on Windows.
#[cfg(windows)]
pub fn connect() -> io::Result<Box<dyn Pipe>> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::PeekNamedPipe;

    /// A pipe file has no read timeout of its own, so a read waits for bytes
    /// to arrive by looking every so often, up to the time allowed.
    struct Named {
        file: std::fs::File,
        wait: Option<Duration>,
    }
    impl Read for Named {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let until = self.wait.map(|w| std::time::Instant::now() + w);
            loop {
                let mut waiting = 0u32;
                // SAFETY: a live pipe handle owned by `file`; only the count
                // of waiting bytes is written.
                let peeked = unsafe {
                    PeekNamedPipe(
                        HANDLE(self.file.as_raw_handle()),
                        None,
                        0,
                        None,
                        Some(&mut waiting),
                        None,
                    )
                };
                // A broken pipe is read so the error comes back as usual.
                if peeked.is_err() || waiting > 0 {
                    return self.file.read(buf);
                }
                if until.is_some_and(|u| std::time::Instant::now() >= u) {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    impl Write for Named {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.file.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }
    impl Pipe for Named {
        fn set_timeout(&mut self, wait: Option<Duration>) {
            self.wait = wait;
        }
    }
    for n in 0..10 {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\?\pipe\discord-ipc-{n}"));
        if let Ok(file) = opened {
            return Ok(Box::new(Named { file, wait: None }));
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// The connection to the Discord app: its socket on Linux, including the
/// Flatpak and Snap versions.
#[cfg(unix)]
pub fn connect() -> io::Result<Box<dyn Pipe>> {
    use std::os::unix::net::UnixStream;
    for path in socket_paths() {
        if let Ok(stream) = UnixStream::connect(&path) {
            return Ok(Box::new(stream));
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(unix)]
impl Pipe for std::os::unix::net::UnixStream {
    fn set_timeout(&mut self, wait: Option<Duration>) {
        let _ = self.set_read_timeout(wait);
    }
}

/// Where Discord's socket can be, most likely first.
#[cfg(unix)]
fn socket_paths() -> Vec<PathBuf> {
    let bases: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain([PathBuf::from("/tmp")])
        .collect();
    let mut paths = Vec::new();
    for base in &bases {
        for sub in [
            "",
            "app/com.discordapp.Discord",
            "snap.discord",
            ".flatpak/com.discordapp.Discord/xdg-run",
        ] {
            for n in 0..10 {
                paths.push(base.join(sub).join(format!("discord-ipc-{n}")));
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn frames_round_trip() {
        let bytes = encode(OP_FRAME, &json!({"cmd": "X", "nonce": "1"}));
        assert_eq!(&bytes[..4], &1u32.to_le_bytes());
        let (op, v) = read_frame(&mut bytes.as_slice()).unwrap_or((9, Value::Null));
        assert_eq!(op, OP_FRAME);
        assert_eq!(v["cmd"], "X");
    }

    #[test]
    fn a_huge_frame_is_refused() {
        let mut bytes = 1u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&(u32::MAX).to_le_bytes());
        assert!(read_frame(&mut bytes.as_slice()).is_err());
    }

    /// A pretend Discord: answers a script of frames, and records what
    /// Fader sent.
    struct Script {
        answers: io::Cursor<Vec<u8>>,
        sent: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.answers.read(buf)
        }
    }

    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.lock().map(|mut s| s.extend_from_slice(buf)).ok();
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Pipe for Script {
        fn set_timeout(&mut self, _: Option<Duration>) {}
    }

    fn script(frames: &[(u32, Value)]) -> (Box<dyn Pipe>, Arc<Mutex<Vec<u8>>>) {
        let bytes: Vec<u8> = frames.iter().flat_map(|(op, v)| encode(*op, v)).collect();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pipe = Script {
            answers: io::Cursor::new(bytes),
            sent: sent.clone(),
        };
        (Box::new(pipe), sent)
    }

    fn sent_frames(sent: &Arc<Mutex<Vec<u8>>>) -> Vec<(u32, Value)> {
        let bytes = sent.lock().map(|s| s.clone()).unwrap_or_default();
        let mut r = bytes.as_slice();
        let mut out = Vec::new();
        while let Ok(f) = read_frame(&mut r) {
            out.push(f);
        }
        out
    }

    #[test]
    fn a_call_answers_pings_and_skips_other_events() {
        let (pipe, sent) = script(&[
            (OP_FRAME, json!({"evt": "READY", "cmd": "DISPATCH"})),
            (OP_PING, json!({"x": 1})),
            (
                OP_FRAME,
                json!({"evt": "VOICE_STATE_UPDATE", "nonce": null}),
            ),
            (
                OP_FRAME,
                json!({"cmd": "GET_SELECTED_VOICE_CHANNEL", "nonce": "1", "data": {"id": "9"}}),
            ),
        ]);
        let Ok(mut rpc) = Rpc::handshake(pipe, "123") else {
            panic!("handshake failed")
        };
        let got = rpc.call("GET_SELECTED_VOICE_CHANNEL", json!({}));
        assert!(matches!(got, Ok(v) if v["id"] == "9"));
        let frames = sent_frames(&sent);
        assert_eq!(
            frames[0],
            (OP_HANDSHAKE, json!({"v": 1, "client_id": "123"}))
        );
        assert_eq!(frames[1].1["cmd"], "GET_SELECTED_VOICE_CHANNEL");
        assert_eq!(frames[2], (OP_PONG, json!({"x": 1})));
    }

    #[test]
    fn a_wrong_app_id_is_refused_not_retried() {
        let (pipe, _) = script(&[(
            OP_CLOSE,
            json!({"code": 4000, "message": "Invalid Client ID"}),
        )]);
        assert!(matches!(
            Rpc::handshake(pipe, "1"),
            Err(Problem::Refused(Refusal::NotAllowed(m))) if m.contains("Invalid Client ID")
        ));
    }

    #[test]
    fn errors_come_back_with_discords_words() {
        let (pipe, _) = script(&[
            (OP_FRAME, json!({"evt": "READY"})),
            (
                OP_FRAME,
                json!({"evt": "ERROR", "nonce": "1", "data": {"code": 4006, "message": "Not authenticated"}}),
            ),
        ]);
        let Ok(mut rpc) = Rpc::handshake(pipe, "1") else {
            panic!("handshake failed")
        };
        match rpc.call("SET_USER_VOICE_SETTINGS", json!({})) {
            Err(CallError::Discord(e)) => {
                assert_eq!((e.code, e.message.as_str()), (4006, "Not authenticated"))
            }
            _ => panic!("expected Discord's error"),
        }
    }
}
