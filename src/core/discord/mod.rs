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

use crate::core::config::{DiscordConfig, BUILT_IN_DISCORD_APP};
use crate::core::mixer::{SessionInfo, DISCORD_PREFIX};
use crate::core::screens::Playing;
use crate::core::update::Request;
use crate::core::view::{AppIdField, DiscordView};
use serde_json::{json, Value};
use signin::{
    load_tokens, now_secs, pkce, save_tokens, token_request, tokens_from, Tokens, SCOPES,
};
use std::collections::HashMap;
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
    /// Discord's own number for their volume, as RPC gives it.
    pub volume: f64,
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

// Discord's User Volume slider isn't the volume itself. Over RPC a
// person's volume is a level from 0 to 200 (100 is normal), while the
// slider shows a number that rises fast at first: slider% = 100 ×
// (volume/100)^SLIDER_POWER. Fader shows and sets the slider's number, so
// its percent and Discord's agree.
//
// The power is fitted to readings from Discord's slider: volumes 67, 50 and
// 25 showed as 87%, 78% and 61%, which every power from 0.351 to 0.362 gives
// once rounded, and no decibel or log curve does. Below 25% the curve is
// carried on, not measured.

/// The curve between Discord's volume and its slider's percent.
const SLIDER_POWER: f64 = 0.356;

/// Where Discord's User Volume slider sits (1.0 = 100%) for a volume as RPC
/// gives it (100 = normal). Above 100 it only matters that it's past 100%.
pub fn slider_from_volume(volume: f64) -> f64 {
    if volume <= 0.0 {
        0.0
    } else if volume >= 100.0 {
        volume / 100.0
    } else {
        (volume / 100.0).powf(SLIDER_POWER)
    }
}

/// The volume to send over RPC for a slider position up to 100% (1.0).
pub fn volume_from_slider(slider: f64) -> f64 {
    if slider <= 0.0 {
        0.0
    } else {
        100.0 * slider.min(1.0).powf(1.0 / SLIDER_POWER)
    }
}

/// Someone's Discord volume as a Fader level: the slider's own percent,
/// whole, so a hotkey step lands on the number Discord shows. Above 100%
/// shows as full, since a group's slider stops at Discord's normal.
pub fn level_from_volume(volume: f64) -> f32 {
    let percent = (slider_from_volume(volume) * 100.0).round();
    (percent.clamp(0.0, 100.0) / 100.0) as f32
}

/// The volume to send Discord for a Fader level, exact enough that
/// reading it back gives the same percent. Quiet levels need tiny volumes
/// (10% is about 0.15, 1% about 0.0002), and nothing but 0 is silence.
pub fn volume_from_level(level: f32) -> f64 {
    let want = (level.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0;
    if want == 0.0 {
        return 0.0;
    }
    let v = volume_from_slider(want);
    // Six significant figures keeps the number short on the wire.
    let scale = 10f64.powi(5 - v.log10().floor() as i32);
    (v * scale).round() / scale
}

/// The same as a whole number, for a Discord that only takes whole volumes
/// (its documentation says so; the app may be kinder). Whole volumes are
/// coarse at the quiet end, so this is the one Discord shows nearest the
/// level, and never silence for a level above 0.
pub fn whole_volume_from_level(level: f32) -> u32 {
    let want = (level.clamp(0.0, 1.0) as f64 * 100.0).round();
    if want == 0.0 {
        return 0;
    }
    let exact = volume_from_slider(want / 100.0);
    let shown = |v: u32| (slider_from_volume(v as f64) * 100.0).round();
    // Nearest in what Discord shows, then nearest to the exact volume.
    let miss = |v: u32| ((shown(v) - want).abs(), (v as f64 - exact).abs());
    (1..=100)
        .min_by(|a, b| {
            let (x, y) = (miss(*a), miss(*b));
            x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1))
        })
        .unwrap_or(1)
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
            let volume = state.get("volume").and_then(Value::as_f64).unwrap_or(100.0);
            Some(Member {
                id,
                username,
                shown,
                level: level_from_volume(volume),
                muted: state.get("mute").and_then(Value::as_bool).unwrap_or(false),
                volume,
            })
        })
        .collect()
}

/// Why the connection to Discord ended or didn't start.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Discord isn't open. Tried again later, quietly.
    NotRunning,
    /// The connection broke. Tried again later, quietly.
    Lost(String),
    /// Discord said no. Not tried again until you turn the switch off and
    /// on (or reload the settings), so its prompt never keeps popping up.
    Refused(Refusal),
}

/// The ways Discord can say no.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// This Discord account may not use the app: it isn't one of the app's
    /// testers, or the app's id is wrong. Discord's own words are kept.
    NotAllowed(String),
    /// You turned Fader down in Discord's prompt.
    Declined,
    /// Discord's prompt closed without an answer.
    Unanswered,
    /// Discord approved, but the sign-in didn't go through.
    SignIn(String),
}

impl Refusal {
    /// What Discord said when it turned the approval down.
    pub fn from_approval(message: &str) -> Refusal {
        let m = message.to_lowercase();
        let said_no = ["denied", "cancel", "closed", "reject"]
            .iter()
            .any(|w| m.contains(w));
        if said_no {
            Refusal::Declined
        } else {
            Refusal::NotAllowed(message.to_string())
        }
    }
}

/// What the background thread needs to know, from the settings.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSettings {
    pub client_id: String,
    /// The app Fader came with, rather than your own: a no from Discord
    /// then just means connecting your own, so it gets no popup.
    pub built_in: bool,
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
    /// Discord isn't open; Fader connects when it is.
    NotRunning,
    /// The connection broke; Fader is trying again.
    Reconnecting,
    /// Discord said no; stopped until you turn it off and on.
    Stopped(Refusal),
}

impl Status {
    /// The line the Settings page shows.
    pub fn text(&self) -> String {
        match self {
            Status::Connecting => "Connecting to Discord".into(),
            Status::Approving => "Approve Fader in the Discord window".into(),
            Status::Connected => "Connected".into(),
            Status::NotRunning => "Open Discord and Fader connects".into(),
            Status::Reconnecting => "Lost Discord for a moment, reconnecting".into(),
            Status::Stopped(Refusal::NotAllowed(_)) => {
                "Discord didn't let this account use the app".into()
            }
            Status::Stopped(Refusal::Declined) => "You said no in Discord".into(),
            Status::Stopped(Refusal::Unanswered) => "Discord's prompt went unanswered".into(),
            Status::Stopped(Refusal::SignIn(_)) => "Discord didn't finish signing in".into(),
        }
    }

    /// What to do next, under the card, when your own app was turned down.
    /// (With the app built in, a no just asks for your own app instead.)
    pub fn hint(&self) -> Option<String> {
        let again = "Turn the switch off and on to try again.";
        let Status::Stopped(refusal) = self else {
            return None;
        };
        Some(match refusal {
            Refusal::NotAllowed(_) => format!("Check the Application ID, and in the Developer Portal add your account under App Testers. {again}"),
            Refusal::Declined | Refusal::Unanswered => "Turn the switch off and on to be asked again.".into(),
            Refusal::SignIn(why) => format!("{why} {again}"),
        })
    }

    /// Whether this is a no from Discord, which waits for you.
    pub fn stopped(&self) -> bool {
        matches!(self, Status::Stopped(_))
    }
}

#[derive(Debug)]
struct Shared {
    status: Status,
    members: Vec<Member>,
    /// What Fader last asked for each person, while Discord catches up.
    asked: HashMap<String, Asked>,
    /// People whose volume or mute was changed in Discord itself (or who
    /// just joined), since the app last asked.
    changed: Vec<Member>,
    /// People who joined the voice channel, or were there when Fader
    /// connected, since the platform last took them.
    joined: Vec<Member>,
    /// Lines to show you once, as a popup.
    news: Vec<String>,
    /// Lines for Fader's log.
    log: Vec<String>,
}

/// What Fader asked Discord to set for someone.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub level: f32,
    pub muted: bool,
    /// The volume sent, once it has gone; Discord reports it back.
    pub volume: Option<f64>,
    /// When it was asked for or sent.
    pub at: Instant,
}

/// How long a reading from Discord may still be from before Fader's last
/// change, so it doesn't count as a change made in Discord.
const CATCH_UP: Duration = Duration::from_millis(2500);

/// A fresh reading of the voice channel, put together with what Fader has
/// asked for.
#[derive(Debug, Default)]
pub struct Merged {
    pub members: Vec<Member>,
    /// People whose volume or mute was changed in Discord itself.
    pub changed: Vec<Member>,
    /// People who weren't there at the last reading.
    pub joined: Vec<Member>,
}

/// Someone Fader just changed keeps the level Fader set while Discord
/// catches up, and when Discord reports back the volume Fader sent
/// (rounded, perhaps); from then on that reported volume is the one to
/// compare with. A different volume or mute after that was changed in
/// Discord itself. Someone who wasn't there before has joined.
pub fn merge_reading(
    before: &[Member],
    fresh: Vec<Member>,
    asked: &mut HashMap<String, Asked>,
    now: Instant,
) -> Merged {
    asked.retain(|id, _| fresh.iter().any(|m| &m.id == id));
    let mut out = Merged::default();
    for mut m in fresh {
        if let Some(a) = asked.get(&m.id) {
            let echo = m.muted == a.muted
                && a.volume
                    .is_some_and(|v| is_echo(m.volume, v, m.level, a.level));
            // An ask not sent yet waits longer, but not for ever: the
            // connection may have dropped it.
            let wait = if a.volume.is_none() {
                CATCH_UP * 4
            } else {
                CATCH_UP
            };
            let catching_up = now.duration_since(a.at) < wait;
            if echo || catching_up {
                m.level = a.level;
                m.muted = a.muted;
                if echo {
                    // Discord has it: later readings compare with this one.
                    asked.remove(&m.id);
                }
            } else {
                asked.remove(&m.id);
                out.changed.push(m.clone());
            }
            out.members.push(m);
            continue;
        }
        match before.iter().find(|b| b.id == m.id) {
            // The same volume as before keeps the level shown before, which
            // may be the exact one Fader set.
            Some(b) if (b.volume - m.volume).abs() < 1e-6 && b.muted == m.muted => {
                m.level = b.level
            }
            Some(_) => out.changed.push(m.clone()),
            None => out.joined.push(m.clone()),
        }
        out.members.push(m);
    }
    out
}

/// Whether a volume Discord reports is the one Fader sent: the same, a
/// hair off in slider percent, or the whole number Discord may round an
/// exact volume to.
fn is_echo(reported: f64, sent: f64, reported_level: f32, asked_level: f32) -> bool {
    let rounded = reported.fract() == 0.0 && sent.fract() != 0.0 && (reported - sent).abs() <= 0.5;
    (reported - sent).abs() < 0.01 || (reported_level - asked_level).abs() < 0.015 || rounded
}

/// Why a kept sign-in couldn't be renewed.
enum Renew {
    /// Discord's server couldn't be reached, or had trouble of its own.
    Offline(String),
    /// Discord said no: the sign-in has to be approved again.
    Refused,
}

/// Why an answer from Discord's server isn't one at all: no network, or
/// the server's own trouble (a 5xx or a rate limit), rather than a no.
fn offline(answer: &Result<(u32, Vec<u8>), String>) -> Option<String> {
    match answer {
        Err(e) => Some(e.clone()),
        Ok((status, _)) if *status >= 500 || *status == 429 => {
            Some(format!("Discord's server answered {status}"))
        }
        Ok(_) => None,
    }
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
            asked: HashMap::new(),
            changed: Vec::new(),
            joined: Vec::new(),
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
            lock(&shared).status =
                Status::Stopped(Refusal::SignIn(format!("Couldn't start: {e}.")));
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
        let mut shared = lock(&self.shared);
        if let Some(m) = shared.members.iter_mut().find(|m| m.id == id) {
            m.level = level;
            m.muted = muted;
        }
        shared.asked.insert(
            id.to_string(),
            Asked {
                level,
                muted,
                volume: None,
                at: Instant::now(),
            },
        );
        drop(shared);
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
            client_id: config.app_id().to_string(),
            built_in: config.uses_built_in_app(),
            redirect: config.redirect.clone(),
            dir: settings_file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        });
        let current = self.link.as_ref().map(|l| &l.settings);
        let stopped = self.status().is_some_and(|s| s.stopped());
        if current != wanted.as_ref() || (again && stopped) {
            self.link = wanted.map(|s| Link::start(s, http, connect));
        }
    }

    pub fn status(&self) -> Option<Status> {
        self.link.as_ref().map(Link::status)
    }

    /// The Settings page's Discord row: the switch, where it stands and,
    /// when an app of your own is used or needed, its Application ID.
    /// `draft` is the ID while it's being typed.
    pub fn view(&self, config: &DiscordConfig, draft: Option<&str>) -> DiscordView {
        let status = self.status();
        let needs_app = config.uses_built_in_app()
            && (BUILT_IN_DISCORD_APP.is_empty()
                || matches!(status, Some(Status::Stopped(Refusal::NotAllowed(_)))));
        let field = (config.on && (needs_app || !config.uses_built_in_app())).then(|| AppIdField {
            text: draft.unwrap_or(&config.client_id).to_string(),
            editing: draft.is_some(),
        });
        let mut view = DiscordView {
            on: config.on,
            title: "Discord music bot".into(),
            text: "Turn people in your voice channel up and down".into(),
            hint: None,
            connected: false,
            error: false,
            field,
        };
        if !config.on {
            return view;
        }
        // Without an app that lets you in, connecting your own is simply the
        // next step, not an error.
        if needs_app {
            view.title = "Connect Discord".into();
            view.text = "Paste your Discord app's Application ID".into();
            view.hint = Some(
                "SETUP.md (A Discord music bot) shows how to make an app in a few minutes. Everything else in Fader works without it.".into(),
            );
            return view;
        }
        let Some(status) = status else {
            return view;
        };
        view.text = match (&status, self.members().len()) {
            (Status::Connected, 0) => "Connected. Join a voice channel to see who's in it.".into(),
            (Status::Connected, 1) => "Connected, with 1 other person in your voice channel".into(),
            (Status::Connected, n) => format!("Connected, with {n} others in your voice channel"),
            _ => status.text(),
        };
        view.hint = status.hint();
        view.connected = status == Status::Connected;
        view.error = status.stopped();
        view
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

    /// People whose volume or mute changed in Discord itself since the
    /// last call: their groups take that level.
    pub fn take_changed(&self) -> Vec<Member> {
        self.link
            .as_ref()
            .map(|l| std::mem::take(&mut lock(&l.shared).changed))
            .unwrap_or_default()
    }

    /// People who joined since the last call: they take their group's
    /// level, as an app that starts does.
    pub fn take_joined(&self) -> Vec<Member> {
        self.link
            .as_ref()
            .map(|l| std::mem::take(&mut lock(&l.shared).joined))
            .unwrap_or_default()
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
        loop {
            match self.session(&mut retry) {
                Ended::Quit => return,
                Ended::Problem(Problem::Refused(refusal)) => {
                    self.log(format!("Discord said no: {refusal:?}"));
                    lock(&self.shared).members.clear();
                    let status = Status::Stopped(refusal);
                    // One popup for a no you didn't give yourself.
                    let quiet = matches!(
                        status,
                        Status::Stopped(Refusal::Declined | Refusal::Unanswered)
                    ) || (self.settings.built_in
                        && matches!(status, Status::Stopped(Refusal::NotAllowed(_))));
                    if !quiet {
                        self.news(format!(
                            "{}. Fader's Settings say what to do.",
                            status.text()
                        ));
                    }
                    self.set_status(status);
                    self.wait_for_quit();
                    return;
                }
                Ended::Problem(Problem::NotRunning) => {
                    lock(&self.shared).members.clear();
                    self.set_status(Status::NotRunning);
                    // Looking for Discord costs next to nothing, and the card
                    // says opening it connects, so it's looked for often.
                    retry = FIRST_RETRY;
                }
                Ended::Problem(Problem::Lost(why)) => {
                    // Logged once per run of failures: the session resets the
                    // wait once it connects.
                    if retry == FIRST_RETRY {
                        self.log(format!("Discord: {why}"));
                    }
                    lock(&self.shared).members.clear();
                    self.set_status(Status::Reconnecting);
                    retry = (retry * 2).min(LAST_RETRY);
                }
            }
            match self.inbox.recv_timeout(retry) {
                Ok(Order::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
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
            Err(_) => return Ended::Problem(Problem::NotRunning),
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
        // Whether this Discord turned down an exact volume, so only whole
        // ones are sent from then on.
        let mut whole_only = false;
        loop {
            if Instant::now() >= next_read {
                match rpc.call("GET_SELECTED_VOICE_CHANNEL", json!({})) {
                    Ok(channel) => {
                        let fresh = members_of(&channel, &me);
                        let mut shared = lock(&self.shared);
                        let shared = &mut *shared;
                        let merged = merge_reading(
                            &shared.members,
                            fresh,
                            &mut shared.asked,
                            Instant::now(),
                        );
                        shared.members = merged.members;
                        shared.changed.extend(merged.changed);
                        shared.joined.extend(merged.joined);
                    }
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
                if let Err(e) = self.set_volume(&mut rpc, &c, &mut whole_only) {
                    return Ended::Problem(e.lost("Setting a volume"));
                }
            }
        }
    }

    /// Sets one person's volume and mute. An exact volume goes first; if
    /// Discord turns it down, whole volumes are used from then on.
    fn set_volume(
        &self,
        rpc: &mut Rpc,
        c: &Change,
        whole_only: &mut bool,
    ) -> Result<Value, CallError> {
        let whole = whole_volume_from_level(c.level);
        let exact = volume_from_level(c.level);
        let send = |rpc: &mut Rpc, volume: Value| {
            rpc.call(
                "SET_USER_VOICE_SETTINGS",
                json!({ "user_id": c.id, "volume": volume, "mute": c.muted }),
            )
        };
        let (answer, sent) = if *whole_only {
            (send(rpc, json!(whole)), whole as f64)
        } else {
            match send(rpc, json!(exact)) {
                Err(CallError::Discord(e)) => {
                    self.log(format!(
                        "Discord: exact volumes refused ({}), using whole ones",
                        e.message
                    ));
                    *whole_only = true;
                    (send(rpc, json!(whole)), whole as f64)
                }
                answer => (answer, exact),
            }
        };
        // What Discord will report back for this ask, so its echo (rounded
        // to a whole volume, say) isn't taken for a change made in Discord.
        if let Some(asked) = lock(&self.shared).asked.get_mut(&c.id) {
            if asked.level == c.level && asked.muted == c.muted {
                asked.volume = Some(sent);
                asked.at = Instant::now();
            }
        }
        answer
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
                    // No network yet (just after waking, say): try again later
                    // rather than asking you to approve Fader again.
                    Err(Renew::Offline(why)) => {
                        return Err(Problem::Lost(format!(
                            "couldn't reach Discord to renew the sign-in: {why}"
                        )))
                    }
                    Err(Renew::Refused) => return self.approve(rpc, secret.as_deref()),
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

    fn refresh(&self, old: &Tokens, secret: Option<&str>) -> Result<Tokens, Renew> {
        let request = token_request(
            &self.settings,
            secret,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &old.refresh),
            ],
        );
        let answer = (self.http)(&request);
        if let Some(why) = offline(&answer) {
            return Err(Renew::Offline(why));
        }
        let tokens = tokens_from(answer).map_err(|_| Renew::Refused)?;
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
                return Err(Problem::Refused(Refusal::from_approval(&e.message)))
            }
            Err(CallError::Io(_)) => return Err(Problem::Refused(Refusal::Unanswered)),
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
        let answer = (self.http)(&request);
        if let Some(why) = offline(&answer) {
            // Not a no: tried again once Discord's server can be reached.
            return Err(Problem::Lost(format!(
                "couldn't reach Discord to finish signing in: {why}"
            )));
        }
        let tokens = tokens_from(answer).map_err(|why| Problem::Refused(Refusal::SignIn(why)))?;
        if let Err(e) = save_tokens(&self.settings.dir, &tokens) {
            self.log(format!("Discord: couldn't keep the sign-in: {e}"));
        }
        let me = authenticate(rpc, &tokens.access).map_err(|e| match e {
            CallError::Discord(e) => Problem::Refused(Refusal::SignIn(format!(
                "Discord didn't accept Fader's sign-in ({}).",
                e.message
            ))),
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
        assert_eq!((m[0].level, m[0].muted), (level_from_volume(50.0), true));
        assert_eq!((m[1].shown.as_str(), m[1].level), ("Sam", 1.0));
        assert!(members_of(&Value::Null, "1").is_empty());
    }

    #[test]
    fn the_settings_row_asks_for_an_app_only_when_one_is_needed() {
        let off = DiscordConfig::default();
        let v = Discord::default().view(&off, None);
        assert!(!v.on && v.field.is_none() && v.hint.is_none());

        let own = DiscordConfig {
            on: true,
            client_id: "42".into(),
            ..DiscordConfig::default()
        };
        let v = Discord::default().view(&own, Some("4"));
        assert_eq!(
            v.field.as_ref().map(|f| (f.text.as_str(), f.editing)),
            Some(("4", true))
        );

        let built_in = DiscordConfig {
            on: true,
            ..DiscordConfig::default()
        };
        let v = Discord::default().view(&built_in, None);
        if BUILT_IN_DISCORD_APP.is_empty() {
            assert_eq!(v.title, "Connect Discord");
            assert!(v.field.is_some() && !v.error);
            let hint = v.hint.unwrap_or_default();
            assert!(!hint.contains("tester"), "nothing about a tester list");
        }
    }

    #[test]
    fn a_no_from_discord_says_what_to_do() {
        assert_eq!(
            Refusal::from_approval("OAuth2 Error: access_denied"),
            Refusal::Declined
        );
        assert!(matches!(
            Refusal::from_approval("Not authorized"),
            Refusal::NotAllowed(_)
        ));
        let declined = Status::Stopped(Refusal::Declined);
        assert!(declined.stopped());
        assert!(declined.hint().is_some_and(|h| h.contains("off and on")));
        assert!(Status::Stopped(Refusal::NotAllowed("x".into()))
            .hint()
            .is_some_and(|h| h.contains("App Testers")));
        assert_eq!(Status::NotRunning.hint(), None);
        assert!(!Status::Reconnecting.stopped());
    }

    /// A Discord that only takes whole volumes still gets one, and keeps
    /// getting them without asking twice.
    #[cfg(unix)]
    #[test]
    fn a_discord_that_wants_whole_volumes_gets_them() {
        use std::os::unix::net::UnixStream;
        let Ok((ours, mut theirs)) = UnixStream::pair() else {
            panic!("no socket pair")
        };
        let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
        let log = sent.clone();
        std::thread::spawn(move || {
            while let Ok((op, frame)) = read_frame(&mut theirs) {
                if op == OP_HANDSHAKE {
                    let _ = theirs.write_all(&encode(OP_FRAME, &json!({"evt": "READY"})));
                    continue;
                }
                let volume = &frame["args"]["volume"];
                let answer = if volume.is_u64() {
                    json!({"nonce": frame["nonce"], "data": {}})
                } else {
                    json!({"nonce": frame["nonce"], "evt": "ERROR",
                           "data": {"code": 4000, "message": "volume must be an integer"}})
                };
                log.lock().map(|mut l| l.push(frame.clone())).ok();
                let _ = theirs.write_all(&encode(OP_FRAME, &answer));
            }
        });
        let Ok(mut rpc) = Rpc::handshake(Box::new(ours), "1") else {
            panic!("handshake failed")
        };
        let (_orders, inbox) = mpsc::channel();
        let worker = Worker {
            settings: LinkSettings {
                client_id: "1".into(),
                built_in: false,
                redirect: String::new(),
                dir: PathBuf::new(),
            },
            http: |_| Err("no network in tests".into()),
            connect: || Err(io::ErrorKind::NotFound.into()),
            shared: Arc::new(Mutex::new(Shared {
                status: Status::Connected,
                members: Vec::new(),
                asked: HashMap::new(),
                changed: Vec::new(),
                joined: Vec::new(),
                news: Vec::new(),
                log: Vec::new(),
            })),
            inbox,
        };
        let change = |level| Change {
            id: "2".into(),
            level,
            muted: false,
        };
        let mut whole_only = false;
        assert!(worker
            .set_volume(&mut rpc, &change(0.5), &mut whole_only)
            .is_ok());
        assert!(whole_only);
        assert!(worker
            .set_volume(&mut rpc, &change(0.6), &mut whole_only)
            .is_ok());
        let volumes: Vec<Value> = sent
            .lock()
            .map(|l| l.iter().map(|f| f["args"]["volume"].clone()).collect())
            .unwrap_or_default();
        assert_eq!(
            volumes,
            vec![
                json!(volume_from_level(0.5)),
                json!(whole_volume_from_level(0.5)),
                json!(whole_volume_from_level(0.6)),
            ],
            "one exact try, then whole volumes only"
        );
    }

    fn person(level: f32, muted: bool, volume: f64) -> Member {
        Member {
            id: "2".into(),
            username: "rythm".into(),
            shown: "Rythm".into(),
            level,
            muted,
            volume,
        }
    }

    fn asked(level: f32, volume: Option<f64>, at: Instant) -> HashMap<String, Asked> {
        HashMap::from([(
            "2".to_string(),
            Asked {
                level,
                muted: false,
                volume,
                at,
            },
        )])
    }

    #[test]
    fn a_change_in_discord_is_told_from_fader_s_own() {
        let t0 = Instant::now();
        let later = t0 + CATCH_UP * 2;
        let before = vec![person(0.5, false, 14.0)];
        let read = |before: &[Member], now: Member, a: &mut HashMap<String, Asked>, at| {
            merge_reading(before, vec![now], a, at)
        };

        // Fader asked for 40% and it hasn't gone yet: a stale reading keeps 40%.
        let mut a = asked(0.4, None, t0);
        let r = read(&before, person(0.5, false, 14.0), &mut a, t0);
        assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));

        // Sent as a whole volume that reads back as 38%: an echo, not a change.
        let mut a = asked(0.4, Some(4.0), t0);
        let r = read(
            &before,
            person(level_from_volume(4.0), false, 4.0),
            &mut a,
            later,
        );
        assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));
        assert!(
            a.is_empty(),
            "once echoed, the reported volume is the baseline"
        );
        // The next reading of that volume still shows the 40% Fader set.
        let r2 = read(
            &r.members,
            person(level_from_volume(4.0), false, 4.0),
            &mut a,
            later,
        );
        assert_eq!((r2.members[0].level, r2.changed.len()), (0.4, 0));

        // Sent exactly but kept as a whole volume: still an echo.
        let exact = volume_from_level(0.4);
        let mut a = asked(0.4, Some(exact), t0);
        let r = read(
            &before,
            person(level_from_volume(exact.round()), false, exact.round()),
            &mut a,
            later,
        );
        assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));

        // Something else, once Discord has had time: changed in Discord.
        let mut a = asked(0.4, Some(4.0), t0);
        let r = read(&before, person(0.7, false, 28.0), &mut a, later);
        assert_eq!((r.members[0].level, r.changed.len()), (0.7, 1));
        assert!(a.is_empty());

        // At a quiet 10%, a drag in Discord after the echo still counts.
        let quiet = volume_from_level(0.1);
        let mut a = asked(0.1, Some(quiet), t0);
        let r = read(&before, person(0.1, false, quiet), &mut a, later);
        assert!(r.changed.is_empty());
        let r = read(&r.members, person(0.0, false, 0.0), &mut a, later);
        assert_eq!(r.changed.len(), 1, "dragged to 0 in Discord");

        // Nothing asked: an unchanged reading is quiet, a new level is a change.
        let mut none = HashMap::new();
        let r = read(&before, person(0.5, false, 14.0), &mut none, later);
        assert!(r.changed.is_empty() && r.joined.is_empty());
        let r = read(&before, person(0.5, true, 14.0), &mut none, later);
        assert_eq!(r.changed.len(), 1, "a mute in Discord counts");
        // Someone who just joined is a join, not a change.
        let r = read(&[], person(0.5, false, 14.0), &mut none, later);
        assert_eq!((r.changed.len(), r.joined.len()), (0, 1));

        // An ask that never went out stops holding the level after a while.
        let mut lost = asked(0.4, None, t0);
        let r = read(
            &before,
            person(0.5, false, 14.0),
            &mut lost,
            t0 + CATCH_UP * 5,
        );
        assert_eq!((r.members[0].level, r.changed.len()), (0.5, 1));

        // Someone who left takes their ask with them.
        let mut gone = asked(0.4, Some(4.0), t0);
        let _ = merge_reading(&before, Vec::new(), &mut gone, later);
        assert!(gone.is_empty());
    }

    #[test]
    fn no_network_is_not_a_refused_sign_in() {
        assert!(offline(&Err("couldn't connect".into())).is_some());
        assert!(offline(&Ok((503, Vec::new()))).is_some());
        assert!(offline(&Ok((429, Vec::new()))).is_some());
        assert!(offline(&Ok((400, b"{\"error\":\"invalid_grant\"}".to_vec()))).is_none());
        assert!(offline(&Ok((200, Vec::new()))).is_none());
    }

    #[test]
    fn levels_map_to_discord_volumes() {
        // Marcus's readings of Discord's slider for volumes Fader sent.
        for (sent, shown) in [(67.0, 87.0), (50.0, 78.0), (25.0, 61.0)] {
            assert_eq!((slider_from_volume(sent) * 100.0).round(), shown, "{sent}");
        }
        assert_eq!(volume_from_level(0.0), 0.0, "0 is silent");
        assert_eq!(whole_volume_from_level(0.0), 0);
        assert_eq!(level_from_volume(0.0), 0.0);
        assert_eq!(volume_from_level(1.0), 100.0);
        assert_eq!(whole_volume_from_level(1.0), 100);
        assert_eq!(level_from_volume(100.0), 1.0);
        // Above 100% in Discord shows as full in Fader.
        assert_eq!(level_from_volume(200.0), 1.0);
        assert_eq!(level_from_volume(150.0), 1.0);
        // Quiet levels need small volumes, but only 0 is silence.
        assert!(volume_from_level(0.01) > 0.0);
        assert!((volume_from_level(0.1) - 0.155).abs() < 0.01);
        // Every whole percent survives a trip to Discord and back, so
        // hotkey steps never drift or stick.
        for pct in 0..=100 {
            let level = pct as f32 / 100.0;
            assert_eq!(level_from_volume(volume_from_level(level)), level, "{pct}%");
            // Whole volumes come as near as they can, and never go silent.
            let whole = whole_volume_from_level(level);
            assert!(pct == 0 || whole > 0);
            let back = level_from_volume(whole as f64);
            let best = (1..=100u32)
                .map(|v| (level_from_volume(v as f64) - level).abs())
                .fold(f32::MAX, f32::min);
            assert!(pct == 0 || (back - level).abs() <= best + 1e-6, "{pct}%");
        }
        // Steps of 5 move the slider by 5 every time.
        let mut level = 1.0;
        for want in (0..=95).rev().step_by(5) {
            let next = crate::core::mixer::step_level(level, 5, false);
            level = level_from_volume(volume_from_level(next));
            assert_eq!((level * 100.0).round() as i32, want);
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
                built_in: false,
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
            Some(json!({"user_id": "2", "volume": volume_from_level(0.3), "mute": false}))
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
