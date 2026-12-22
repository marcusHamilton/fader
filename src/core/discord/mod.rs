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

mod signin;
mod wire;

pub use signin::{read_secret, SECRET_FILE, TOKEN_FILE};

use crate::core::config::DiscordConfig;
use crate::core::mixer::{SessionInfo, DISCORD_PREFIX};
use crate::core::screens::Playing;
use crate::core::update::Request;
use crate::core::view::DiscordView;
use serde_json::{json, Value};
use signin::{
    load_tokens, now_secs, pkce, save_tokens, token_request, tokens_from, Tokens, SCOPES,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use wire::{authenticate, connect, CallError, Pipe, Rpc, ANSWER_WAIT};

/// How often the voice channel is read again.
const POLL: Duration = Duration::from_secs(2);
/// How long you get to answer Discord's approval prompt.
const APPROVAL_WAIT: Duration = Duration::from_secs(300);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(60);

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
    pub fn notice(&self) -> Option<DiscordView> {
        let status = self.status()?;
        let text = match (&status, self.members().len()) {
            (Status::Connected, 0) => "Connected. Join a voice channel to see who's in it.".into(),
            (Status::Connected, 1) => "Connected, with 1 other person in your voice channel".into(),
            (Status::Connected, n) => format!("Connected, with {n} others in your voice channel"),
            _ => status.text(),
        };
        Some(DiscordView {
            text,
            connected: status == Status::Connected,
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

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::wire::{encode, read_frame, OP_FRAME, OP_HANDSHAKE};
    use super::*;
    #[cfg(unix)]
    use std::io::Write;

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
}
