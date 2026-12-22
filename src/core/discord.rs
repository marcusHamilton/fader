//! People in your Discord voice channel, such as a music bot, as members of
//! a group. Their volume is set inside Discord, the same as right-clicking
//! them and moving "User Volume", so Fader's hotkeys can turn the bot down
//! without touching your friends.
//!
//! Fader talks to the Discord app on this computer over its local RPC
//! connection: a named pipe on Windows, a socket on Linux. Discord only lets
//! apps that you've registered yourself do this, so Fader signs in through
//! your own app (its Application ID goes under `[discord]` in the settings).
//! The first time, Discord asks you to approve it; the token it gives back
//! is kept in a private file next to the settings, never in them, so an
//! export never carries it.
//!
//! Everything runs on one background thread, which keeps the connection
//! open, reads who is in your voice channel every couple of seconds, and
//! carries out volume changes in order.

use crate::core::config::DiscordConfig;
use crate::core::mixer::{SessionInfo, DISCORD_PREFIX};
use crate::core::screens::Playing;
use crate::core::update::Request;
use crate::core::view::Notice;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The scopes Fader asks for: reading your voice channel and setting
/// someone's volume in it.
pub const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
/// The file the sign-in is kept in, beside the settings.
pub const TOKEN_FILE: &str = "discord-token";
/// An optional file holding your app's client secret, for an app that isn't
/// set up as a public client. Read only by Fader, never written.
pub const SECRET_FILE: &str = "discord-secret";

/// How often the voice channel is read again.
const POLL: Duration = Duration::from_secs(2);
/// How long Discord gets to answer anything but the approval prompt.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long you get to answer Discord's approval prompt.
const APPROVAL_WAIT: Duration = Duration::from_secs(300);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(60);
/// The biggest message Discord is expected to send.
const MAX_FRAME: usize = 1 << 20;

// The kinds of message on the connection.
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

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

/// Someone in your voice channel, with their volume as Discord has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub id: String,
    /// Their Discord username, which a group names them by.
    pub username: String,
    /// The name Discord shows: their nickname here, or display name.
    pub shown: String,
    /// 0.0–1.0, where 1.0 is Discord's normal 100%.
    pub level: f32,
    pub muted: bool,
}

impl Member {
    /// How this member appears in the playing list: `discord:rythm`.
    pub fn exe(&self) -> String {
        format!("{DISCORD_PREFIX}{}", self.username)
    }

    /// This member as an entry of the playing list, after the apps.
    pub fn playing(&self) -> Playing {
        Playing {
            info: SessionInfo {
                pid: 0,
                exe: self.exe(),
                system: false,
            },
            level: self.level,
            muted: self.muted,
        }
    }
}

/// Discord's volume for someone (0–200, 100 normal) as a Fader level. Above
/// 100% shows as full, since a group's slider stops at Discord's normal.
pub fn level_from_volume(volume: f64) -> f32 {
    (volume.clamp(0.0, 100.0) / 100.0) as f32
}

/// A Fader level as Discord's volume for someone.
pub fn volume_from_level(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// Who is in your voice channel, from Discord's answer to
/// GET_SELECTED_VOICE_CHANNEL. You are left out; so is everyone when you
/// aren't in a voice channel.
pub fn members_of(channel: &Value, me: &str) -> Vec<Member> {
    let Some(states) = channel.get("voice_states").and_then(Value::as_array) else {
        return Vec::new();
    };
    states
        .iter()
        .filter_map(|state| {
            let user = state.get("user")?;
            let id = user.get("id")?.as_str()?.to_string();
            let username = user.get("username")?.as_str()?.trim().to_string();
            if id == me || username.is_empty() {
                return None;
            }
            let text = |v: Option<&Value>| {
                v.and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            let shown = text(state.get("nick"))
                .or_else(|| text(user.get("global_name")))
                .unwrap_or_else(|| username.clone());
            Some(Member {
                id,
                username,
                shown,
                level: level_from_volume(
                    state.get("volume").and_then(Value::as_f64).unwrap_or(100.0),
                ),
                muted: state.get("mute").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// Why the connection to Discord ended or didn't start.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Discord isn't running, or the connection broke. Tried again later.
    Lost(String),
    /// Discord refused: a wrong Application ID, the approval turned down, or
    /// the sign-in not accepted. Not tried again until the settings change,
    /// so the approval prompt doesn't keep popping up.
    Refused(String),
}

/// Discord's answer to a command that failed.
#[derive(Debug, Clone, PartialEq)]
struct DiscordError {
    code: i64,
    message: String,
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

enum CallError {
    Discord(DiscordError),
    Io(io::Error),
}

impl CallError {
    /// A failed call as a reason the connection ends.
    fn lost(self, what: &str) -> Problem {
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
struct Rpc {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

impl Rpc {
    /// Says hello with your app's id, and waits for Discord to be ready.
    fn handshake(mut pipe: Box<dyn Pipe>, client_id: &str) -> Result<Rpc, Problem> {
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
            return Err(Problem::Refused(format!(
                "Discord refused the connection ({why}). Check the Application ID under [discord]."
            )));
        }
        if frame.get("evt").and_then(Value::as_str) != Some("READY") {
            return Err(Problem::Lost("Discord didn't say it was ready".into()));
        }
        Ok(Rpc { pipe, nonce: 0 })
    }

    /// Sends one command and waits for its answer, replying to pings on the
    /// way. Events Fader didn't ask for are skipped.
    fn call(&mut self, cmd: &str, args: Value) -> Result<Value, CallError> {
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

/// The sign-in Discord gave Fader, as kept in the token file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// Seconds since 1970 when `access` stops working.
    pub expires_at: u64,
}

impl Tokens {
    /// Discord's answer from its token address.
    pub fn from_answer(body: &[u8], now: u64) -> Result<Tokens, String> {
        let v: Value = serde_json::from_slice(body)
            .map_err(|_| "Discord's sign-in answer wasn't readable".to_string())?;
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Ok(Tokens {
            access: text("access_token").ok_or("Discord's answer had no token")?,
            refresh: text("refresh_token").unwrap_or_default(),
            expires_at: now + v.get("expires_in").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    /// Worn out within the next minute.
    pub fn expired(&self, now: u64) -> bool {
        now + 60 >= self.expires_at
    }
}

/// What the background thread needs to know, from the settings.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSettings {
    pub client_id: String,
    pub redirect: String,
    /// The folder the settings live in, where the sign-in is kept.
    pub dir: PathBuf,
}

/// One HTTPS request done by the platform: status code and body.
pub type Http = fn(&Request) -> Result<(u32, Vec<u8>), String>;

/// A code verifier and its challenge for signing in without a client secret
/// (PKCE, RFC 7636): Discord gets the challenge, and only whoever holds the
/// verifier can turn the approval into a token.
pub fn pkce() -> (String, String) {
    let verifier = base64url(&random_bytes());
    let challenge = base64url(&sha2_256(verifier.as_bytes()));
    (verifier, challenge)
}

fn sha2_256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

/// 32 bytes no one can guess: std's hash keys come from the system's
/// random source, and every RandomState gets new ones.
fn random_bytes() -> [u8; 32] {
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut out = [0u8; 32];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_usize(i);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    out
}

/// Base64 for addresses (RFC 4648 §5), without `=` padding.
pub fn base64url(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// A form body (`a=1&b=two%20words`).
pub fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", url_escape(k), url_escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The request that trades an approval or an old sign-in for a token.
/// `grant` holds the grant's own fields.
pub fn token_request(
    settings: &LinkSettings,
    secret: Option<&str>,
    grant: &[(&str, &str)],
) -> Request {
    let mut fields = vec![("client_id", settings.client_id.as_str())];
    fields.extend_from_slice(grant);
    if let Some(secret) = secret {
        fields.push(("client_secret", secret));
    }
    Request {
        url: TOKEN_URL.into(),
        headers: vec![
            ("Accept".into(), "application/json".into()),
            ("User-Agent".into(), "Fader".into()),
        ],
        form: Some(form(&fields)),
    }
}

/// Turns a token answer into a sign-in, or says in plain words why not.
fn tokens_from(answer: Result<(u32, Vec<u8>), String>) -> Result<Tokens, String> {
    let (status, body) = answer?;
    if status == 200 {
        return Tokens::from_answer(&body, now_secs());
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let error = v.get("error").and_then(Value::as_str).unwrap_or("");
    let detail = v
        .get("error_description")
        .and_then(Value::as_str)
        .unwrap_or(error);
    Err(match error {
        "invalid_client" => "Discord wants a client secret. Turn on Public Client in your app's OAuth2 page in the Developer Portal.".into(),
        _ if detail.contains("redirect") => "Discord didn't accept the redirect. Add http://localhost under Redirects in your app's OAuth2 page.".into(),
        _ => format!("Discord didn't accept the sign-in ({status}: {detail})."),
    })
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// Reads your app's client secret, if you put one in `discord-secret`.
pub fn read_secret(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(SECRET_FILE)).ok()?;
    let s = text.trim_start_matches('\u{feff}').trim();
    let ok = !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_graphic());
    ok.then(|| s.to_string())
}

fn load_tokens(dir: &Path) -> Option<Tokens> {
    serde_json::from_slice(&std::fs::read(dir.join(TOKEN_FILE)).ok()?).ok()
}

/// Keeps the sign-in where only you can read it.
fn save_tokens(dir: &Path, tokens: &Tokens) -> io::Result<()> {
    let text = serde_json::to_vec(tokens).map_err(io::Error::other)?;
    write_private(&dir.join(TOKEN_FILE), &text)
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, path)
}

/// Where the link to Discord stands, for the Settings page and the log.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Connecting,
    /// Waiting for you to approve Fader in Discord.
    Approving,
    /// Connected, showing the people in your voice channel.
    Connected,
    /// Trying again later; the reason is in the log.
    Waiting(String),
    /// Stopped until the settings change.
    Stopped(String),
}

impl Status {
    /// The line the Settings page shows.
    pub fn text(&self) -> String {
        match self {
            Status::Connecting => "Connecting to Discord".into(),
            Status::Approving => "Approve Fader in Discord".into(),
            Status::Connected => "Connected".into(),
            Status::Waiting(_) => "Waiting for Discord to open".into(),
            Status::Stopped(why) => why.clone(),
        }
    }
}

#[derive(Debug)]
struct Shared {
    status: Status,
    members: Vec<Member>,
    /// Lines to show you once, as a popup.
    news: Vec<String>,
    /// Lines for Fader's log.
    log: Vec<String>,
}

/// A volume to set for someone.
struct Change {
    id: String,
    level: f32,
    muted: bool,
}

enum Order {
    Set(Change),
    Quit,
}

/// The running link to Discord. Dropping it ends the connection; Discord
/// then leaves everyone's volume where Fader last put it.
pub struct Link {
    settings: LinkSettings,
    shared: Arc<Mutex<Shared>>,
    orders: mpsc::Sender<Order>,
}

impl Link {
    pub fn start(
        settings: LinkSettings,
        http: Http,
        connect: fn() -> io::Result<Box<dyn Pipe>>,
    ) -> Link {
        let shared = Arc::new(Mutex::new(Shared {
            status: Status::Connecting,
            members: Vec::new(),
            news: Vec::new(),
            log: Vec::new(),
        }));
        let (orders, inbox) = mpsc::channel();
        let worker = Worker {
            settings: settings.clone(),
            http,
            connect,
            shared: shared.clone(),
            inbox,
        };
        let started = std::thread::Builder::new()
            .name("fader-discord".into())
            .spawn(move || worker.run());
        if let Err(e) = started {
            lock(&shared).status = Status::Stopped(format!("Couldn't start: {e}"));
        }
        Link {
            settings,
            shared,
            orders,
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared).status.clone()
    }

    /// The people in your voice channel now.
    pub fn members(&self) -> Vec<Member> {
        lock(&self.shared).members.clone()
    }

    /// Lines worth a popup since the last call.
    pub fn take_news(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.shared).news)
    }

    /// Lines for Fader's log since the last call.
    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.shared).log)
    }

    /// Sets someone's volume and mute in Discord. The member list shows the
    /// new level at once, before Discord has done it.
    pub fn set(&self, id: &str, level: f32, muted: bool) {
        if let Some(m) = lock(&self.shared).members.iter_mut().find(|m| m.id == id) {
            m.level = level;
            m.muted = muted;
        }
        let _ = self.orders.send(Order::Set(Change {
            id: id.to_string(),
            level,
            muted,
        }));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // The thread may be mid-call; it sees this as soon as it's free.
        let _ = self.orders.send(Order::Quit);
    }
}

/// Fader's link to Discord, started, restarted and stopped as the settings
/// ask. Empty while `[discord]` has no Application ID.
#[derive(Default)]
pub struct Discord {
    link: Option<Link>,
}

impl Discord {
    /// Matches the link to the settings. `again` restarts a link that
    /// stopped (you turned Fader down in Discord, say), as a reload does.
    pub fn sync(&mut self, config: &DiscordConfig, settings_file: &Path, http: Http, again: bool) {
        let wanted = config.enabled().then(|| LinkSettings {
            client_id: config.client_id.clone(),
            redirect: config.redirect.clone(),
            dir: settings_file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        });
        let current = self.link.as_ref().map(|l| &l.settings);
        let stopped = matches!(self.status(), Some(Status::Stopped(_)));
        if current != wanted.as_ref() || (again && stopped) {
            self.link = wanted.map(|s| Link::start(s, http, connect));
        }
    }

    pub fn status(&self) -> Option<Status> {
        self.link.as_ref().map(Link::status)
    }

    /// The Settings page's line about Discord, while it's set up.
    pub fn notice(&self) -> Option<Notice> {
        let status = self.status()?;
        let text = match (&status, self.members().len()) {
            (Status::Connected, 0) => "Connected. Join a voice channel to see who's in it.".into(),
            (Status::Connected, 1) => "Connected, with 1 other person in your voice channel".into(),
            (Status::Connected, n) => format!("Connected, with {n} others in your voice channel"),
            _ => status.text(),
        };
        Some(Notice {
            text,
            error: matches!(status, Status::Stopped(_)),
        })
    }

    /// The people in your voice channel now.
    pub fn members(&self) -> Vec<Member> {
        self.link.as_ref().map(Link::members).unwrap_or_default()
    }

    pub fn set(&self, member: &Member, level: f32, muted: bool) {
        if let Some(link) = &self.link {
            link.set(&member.id, level, muted);
        }
    }

    /// Popup lines and log lines since the last call.
    pub fn take_news(&self) -> (Vec<String>, Vec<String>) {
        match &self.link {
            Some(link) => (link.take_news(), link.take_log()),
            None => (Vec::new(), Vec::new()),
        }
    }
}

/// A poisoned lock only means a panic elsewhere; the data is still usable.
fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

struct Worker {
    settings: LinkSettings,
    http: Http,
    connect: fn() -> io::Result<Box<dyn Pipe>>,
    shared: Arc<Mutex<Shared>>,
    inbox: mpsc::Receiver<Order>,
}

/// How one connection ended.
enum Ended {
    Quit,
    Problem(Problem),
}

impl Worker {
    fn run(self) {
        let mut retry = FIRST_RETRY;
        let mut said_waiting = false;
        loop {
            match self.session(&mut retry) {
                Ended::Quit => return,
                Ended::Problem(Problem::Refused(why)) => {
                    self.log(format!("Discord: {why}"));
                    self.news(why.clone());
                    self.set_status(Status::Stopped(why));
                    self.wait_for_quit();
                    return;
                }
                Ended::Problem(Problem::Lost(why)) => {
                    if !said_waiting {
                        self.log(format!("Discord: {why}"));
                        said_waiting = true;
                    }
                    lock(&self.shared).members.clear();
                    self.set_status(Status::Waiting(why));
                }
            }
            match self.inbox.recv_timeout(retry) {
                Ok(Order::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
            retry = (retry * 2).min(LAST_RETRY);
        }
    }

    fn wait_for_quit(&self) {
        while let Ok(order) = self.inbox.recv() {
            if matches!(order, Order::Quit) {
                return;
            }
        }
    }

    fn set_status(&self, status: Status) {
        lock(&self.shared).status = status;
    }

    fn news(&self, line: String) {
        lock(&self.shared).news.push(line);
    }

    fn log(&self, line: String) {
        lock(&self.shared).log.push(line);
    }

    fn session(&self, retry: &mut Duration) -> Ended {
        let pipe = match (self.connect)() {
            Ok(p) => p,
            Err(_) => return Ended::Problem(Problem::Lost("Discord isn't running".into())),
        };
        let mut rpc = match Rpc::handshake(pipe, &self.settings.client_id) {
            Ok(r) => r,
            Err(p) => return Ended::Problem(p),
        };
        let me = match self.sign_in(&mut rpc) {
            Ok(me) => me,
            Err(p) => return Ended::Problem(p),
        };
        *retry = FIRST_RETRY;
        self.set_status(Status::Connected);
        self.log("Discord: connected".into());
        let mut next_read = Instant::now();
        loop {
            if Instant::now() >= next_read {
                match rpc.call("GET_SELECTED_VOICE_CHANNEL", json!({})) {
                    Ok(channel) => lock(&self.shared).members = members_of(&channel, &me),
                    Err(e) => return Ended::Problem(e.lost("Reading your voice channel")),
                }
                next_read = Instant::now() + POLL;
            }
            let wait = next_read.saturating_duration_since(Instant::now());
            let first = match self.inbox.recv_timeout(wait) {
                Ok(Order::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ended::Quit,
                Ok(Order::Set(change)) => change,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            };
            let Some(changes) = self.latest_changes(first) else {
                return Ended::Quit;
            };
            for c in changes {
                let args = json!({
                    "user_id": c.id,
                    "volume": volume_from_level(c.level),
                    "mute": c.muted,
                });
                if let Err(e) = rpc.call("SET_USER_VOICE_SETTINGS", args) {
                    return Ended::Problem(e.lost("Setting a volume"));
                }
            }
        }
    }

    /// `first` and every change waiting behind it, keeping only the last
    /// one for each person, so a slider drag sends one volume, not fifty.
    /// `None` if Fader is quitting.
    fn latest_changes(&self, first: Change) -> Option<Vec<Change>> {
        let mut changes = vec![first];
        while let Ok(order) = self.inbox.try_recv() {
            match order {
                Order::Quit => return None,
                Order::Set(c) => match changes.iter_mut().find(|old| old.id == c.id) {
                    Some(old) => *old = c,
                    None => changes.push(c),
                },
            }
        }
        Some(changes)
    }

    /// Signs in with the kept token, a refreshed one, or a new approval.
    /// Returns your own user id.
    fn sign_in(&self, rpc: &mut Rpc) -> Result<String, Problem> {
        let dir = &self.settings.dir;
        let secret = read_secret(dir);
        if let Some(mut tokens) = load_tokens(dir) {
            if tokens.expired(now_secs()) {
                match self.refresh(&tokens, secret.as_deref()) {
                    Ok(t) => tokens = t,
                    Err(_) => return self.approve(rpc, secret.as_deref()),
                }
            }
            match authenticate(rpc, &tokens.access) {
                Ok(me) => return Ok(me),
                Err(CallError::Io(e)) => {
                    return Err(Problem::Lost(format!("Discord stopped answering: {e}")))
                }
                Err(CallError::Discord(_)) => {}
            }
        }
        self.approve(rpc, secret.as_deref())
    }

    fn refresh(&self, old: &Tokens, secret: Option<&str>) -> Result<Tokens, String> {
        let request = token_request(
            &self.settings,
            secret,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &old.refresh),
            ],
        );
        let tokens = tokens_from((self.http)(&request))?;
        let _ = save_tokens(&self.settings.dir, &tokens);
        Ok(tokens)
    }

    /// Asks you, in Discord, to let Fader in, then trades your yes for a
    /// token. A no stops the link until the settings change.
    fn approve(&self, rpc: &mut Rpc, secret: Option<&str>) -> Result<String, Problem> {
        self.set_status(Status::Approving);
        self.news("Discord is asking you to let Fader set voice volumes. Approve it there.".into());
        let (verifier, challenge) = pkce();
        rpc.pipe.set_timeout(Some(APPROVAL_WAIT));
        let answer = rpc.call(
            "AUTHORIZE",
            json!({
                "client_id": self.settings.client_id,
                "scopes": SCOPES,
                "code_challenge": challenge,
                "code_challenge_method": "S256",
            }),
        );
        rpc.pipe.set_timeout(Some(ANSWER_WAIT));
        let code = match answer {
            Ok(data) => data
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            Err(CallError::Discord(e)) => {
                return Err(Problem::Refused(format!(
                    "Discord didn't let Fader in ({}). Reload the settings to ask again.",
                    e.message
                )))
            }
            Err(CallError::Io(e)) => {
                return Err(Problem::Refused(format!(
                    "Discord's approval didn't finish ({e}). Reload the settings to ask again."
                )))
            }
        };
        let request = token_request(
            &self.settings,
            secret,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &self.settings.redirect),
                ("code_verifier", &verifier),
            ],
        );
        let tokens = tokens_from((self.http)(&request)).map_err(Problem::Refused)?;
        if let Err(e) = save_tokens(&self.settings.dir, &tokens) {
            self.log(format!("Discord: couldn't keep the sign-in: {e}"));
        }
        let me = authenticate(rpc, &tokens.access).map_err(|e| match e {
            CallError::Discord(e) => Problem::Refused(format!(
                "Discord didn't accept Fader's sign-in ({}).",
                e.message
            )),
            CallError::Io(e) => Problem::Lost(format!("Discord stopped answering: {e}")),
        })?;
        self.news("Fader is connected to Discord.".into());
        Ok(me)
    }
}

/// Signs in on the connection. Returns your own user id.
fn authenticate(rpc: &mut Rpc, access: &str) -> Result<String, CallError> {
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
    struct Named(std::fs::File);
    impl Read for Named {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl Write for Named {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
    // A pipe file has no read timeout; Discord answers or closes it.
    impl Pipe for Named {
        fn set_timeout(&mut self, _: Option<Duration>) {}
    }
    for n in 0..10 {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\?\pipe\discord-ipc-{n}"));
        if let Ok(file) = opened {
            return Ok(Box::new(Named(file)));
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

    #[test]
    fn base64url_matches_the_rfc() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn pkce_challenge_is_the_rfc_example() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64url(&sha2_256(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (v1, c1) = pkce();
        let (v2, _) = pkce();
        assert_eq!(v1.len(), 43);
        assert_ne!(v1, v2);
        assert_eq!(c1, base64url(&sha2_256(v1.as_bytes())));
    }

    #[test]
    fn forms_are_escaped() {
        assert_eq!(
            form(&[("a", "1 2"), ("redirect_uri", "http://localhost")]),
            "a=1%202&redirect_uri=http%3A%2F%2Flocalhost"
        );
    }

    fn settings() -> LinkSettings {
        LinkSettings {
            client_id: "123".into(),
            redirect: "http://localhost".into(),
            dir: PathBuf::new(),
        }
    }

    #[test]
    fn the_token_request_carries_the_secret_only_when_there_is_one() {
        let r = token_request(&settings(), None, &[("grant_type", "refresh_token")]);
        assert_eq!(r.url, TOKEN_URL);
        assert_eq!(
            r.form.as_deref(),
            Some("client_id=123&grant_type=refresh_token")
        );
        let r = token_request(&settings(), Some("s"), &[]);
        assert_eq!(r.form.as_deref(), Some("client_id=123&client_secret=s"));
    }

    #[test]
    fn token_answers_read_and_explain() {
        let t = Tokens::from_answer(
            br#"{"access_token":"a","refresh_token":"r","expires_in":604800}"#,
            1000,
        );
        assert_eq!(
            t,
            Ok(Tokens {
                access: "a".into(),
                refresh: "r".into(),
                expires_at: 605_800
            })
        );
        let tokens = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 1000,
        };
        assert!(tokens.expired(950));
        assert!(!tokens.expired(900));
        let refused = tokens_from(Ok((401, br#"{"error":"invalid_client"}"#.to_vec())));
        assert!(refused.is_err_and(|e| e.contains("Public Client")));
        let bad = tokens_from(Ok((
            400,
            br#"{"error":"invalid_request","error_description":"Invalid \"redirect_uri\" in request."}"#.to_vec(),
        )));
        assert!(bad.is_err_and(|e| e.contains("http://localhost")));
    }

    #[test]
    fn voice_channel_members_leave_you_out() {
        let channel = json!({
            "voice_states": [
                {"nick": "", "mute": false, "volume": 100,
                 "user": {"id": "1", "username": "marcus", "global_name": "Marcus"}},
                {"nick": "DJ", "mute": true, "volume": 50,
                 "user": {"id": "2", "username": "Jockie Music", "bot": true}},
                {"mute": false, "volume": 180,
                 "user": {"id": "3", "username": "sam", "global_name": "Sam"}},
                {"user": {"id": "4"}}
            ]
        });
        let m = members_of(&channel, "1");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].shown, "DJ");
        assert_eq!(m[0].exe(), "discord:Jockie Music");
        assert_eq!((m[0].level, m[0].muted), (0.5, true));
        assert_eq!((m[1].shown.as_str(), m[1].level), ("Sam", 1.0));
        assert!(members_of(&Value::Null, "1").is_empty());
    }

    #[test]
    fn levels_map_to_discord_volumes() {
        assert_eq!(volume_from_level(0.45), 45);
        assert_eq!(volume_from_level(2.0), 100);
        assert_eq!(level_from_volume(200.0), 1.0);
        assert_eq!(level_from_volume(25.0), 0.25);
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
            Err(Problem::Refused(m)) if m.contains("Invalid Client ID")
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

    /// The whole link against a pretend Discord on a real socket: the
    /// approval, the token trade, reading the channel and setting a volume.
    #[cfg(unix)]
    #[test]
    fn the_link_signs_in_reads_the_channel_and_sets_a_volume() {
        use std::os::unix::net::{UnixListener, UnixStream};
        fn place() -> PathBuf {
            std::env::temp_dir().join(format!("fader-link-test-{}", std::process::id()))
        }
        fn connect_here() -> io::Result<Box<dyn Pipe>> {
            Ok(Box::new(UnixStream::connect(place().join("ipc"))?))
        }
        static FORMS: Mutex<Vec<String>> = Mutex::new(Vec::new());
        fn http(r: &Request) -> Result<(u32, Vec<u8>), String> {
            FORMS
                .lock()
                .map(|mut f| f.push(r.form.clone().unwrap_or_default()))
                .ok();
            Ok((
                200,
                br#"{"access_token":"tok","refresh_token":"ref","expires_in":3600}"#.to_vec(),
            ))
        }
        let dir = place();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::remove_file(dir.join("ipc"));
        let Ok(listener) = UnixListener::bind(dir.join("ipc")) else {
            panic!("couldn't listen")
        };
        let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            while let Ok((op, frame)) = read_frame(&mut s) {
                if op == OP_HANDSHAKE {
                    let _ = s.write_all(&encode(
                        OP_FRAME,
                        &json!({"cmd": "DISPATCH", "evt": "READY"}),
                    ));
                    continue;
                }
                let cmd = frame["cmd"].as_str().unwrap_or_default().to_string();
                let data = match cmd.as_str() {
                    "AUTHORIZE" => json!({"code": "abc"}),
                    "AUTHENTICATE" => json!({"user": {"id": "1"}}),
                    "GET_SELECTED_VOICE_CHANNEL" => json!({"voice_states": [
                        {"volume": 100, "mute": false, "user": {"id": "1", "username": "me"}},
                        {"volume": 100, "mute": false, "nick": "DJ", "user": {"id": "2", "username": "rythm"}}
                    ]}),
                    _ => Value::Null,
                };
                log.lock().map(|mut l| l.push(frame.clone())).ok();
                let answer = json!({"cmd": cmd, "nonce": frame["nonce"], "data": data});
                let _ = s.write_all(&encode(OP_FRAME, &answer));
            }
        });
        let link = Link::start(
            LinkSettings {
                client_id: "123".into(),
                redirect: "http://localhost".into(),
                dir: dir.clone(),
            },
            http,
            connect_here,
        );
        let wait_for = |what: &dyn Fn() -> bool| {
            for _ in 0..100 {
                if what() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            false
        };
        assert!(
            wait_for(&|| !link.members().is_empty()),
            "{:?}",
            link.status()
        );
        assert_eq!(link.status(), Status::Connected);
        let members = link.members();
        assert_eq!((members.len(), members[0].shown.as_str()), (1, "DJ"));
        link.set("2", 0.3, false);
        let set_sent = || {
            seen.lock()
                .map(|l| l.iter().any(|f| f["cmd"] == "SET_USER_VOICE_SETTINGS"))
                .unwrap_or(false)
        };
        assert!(wait_for(&set_sent));
        let frames = seen.lock().map(|l| l.clone()).unwrap_or_default();
        let set = frames
            .iter()
            .find(|f| f["cmd"] == "SET_USER_VOICE_SETTINGS");
        assert_eq!(
            set.map(|f| f["args"].clone()),
            Some(json!({"user_id": "2", "volume": 30, "mute": false}))
        );
        let authorize = frames.iter().find(|f| f["cmd"] == "AUTHORIZE");
        assert_eq!(
            authorize.map(|f| f["args"]["code_challenge_method"].clone()),
            Some(json!("S256"))
        );
        let forms = FORMS.lock().map(|f| f.clone()).unwrap_or_default();
        assert!(forms[0]
            .starts_with("client_id=123&grant_type=authorization_code&code=abc&redirect_uri="));
        assert!(forms[0].contains("&code_verifier="));
        assert_eq!(load_tokens(&dir).map(|t| t.access), Some("tok".into()));
        let (news, _) = (link.take_news(), link.take_log());
        assert!(news.iter().any(|n| n.contains("connected")));
        drop(link);
        let _ = std::fs::remove_file(dir.join(TOKEN_FILE));
        let _ = std::fs::remove_file(dir.join("ipc"));
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn the_secret_file_is_read_and_checked() {
        let dir = std::env::temp_dir().join(format!("fader-discord-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(read_secret(&dir), None);
        let _ = std::fs::write(dir.join(SECRET_FILE), "\u{feff} abc123 \n");
        assert_eq!(read_secret(&dir).as_deref(), Some("abc123"));
        let tokens = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 5,
        };
        assert!(save_tokens(&dir, &tokens).is_ok());
        assert_eq!(load_tokens(&dir), Some(tokens));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(TOKEN_FILE)).map(|m| m.permissions().mode());
            assert_eq!(mode.map(|m| m & 0o777).ok(), Some(0o600));
        }
        let _ = std::fs::remove_file(dir.join(SECRET_FILE));
        let _ = std::fs::remove_file(dir.join(TOKEN_FILE));
        let _ = std::fs::remove_dir(&dir);
    }
}
