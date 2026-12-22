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

mod curve;
mod groups;
mod members;
mod output;
mod signin;
mod status;
#[cfg(test)]
mod tests;
mod wire;
mod worker;

pub use curve::*;
pub use groups::CatchUp;
pub use members::*;
pub use output::{next_output, OutputMove, VoiceOutput};
pub use status::*;
use worker::Worker;

pub use signin::{read_secret, SECRET_FILE, TOKEN_FILE};

use crate::core::config::{DiscordConfig, BUILT_IN_DISCORD_APP};
use crate::core::devices::DeviceInfo;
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

/// A volume to set for someone.
struct Change {
    id: String,
    level: f32,
    muted: bool,
}

enum Order {
    Set(Change),
    /// The main output is now this device: Discord's voice follows it.
    Main(DeviceInfo),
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

impl Link {
    /// Tells the link which device is the main output now.
    fn main_output(&self, main: DeviceInfo) {
        let _ = self.orders.send(Order::Main(main));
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
    /// The main output, as last told: a new link is told it too.
    main: Option<DeviceInfo>,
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
            if let (Some(link), Some(main)) = (&self.link, &self.main) {
                link.main_output(main.clone());
            }
        }
    }

    /// Keeps Discord's voice on the main output: call it with the main
    /// output whenever it may have changed. Only a change is passed on.
    pub fn follow_output(&mut self, main: Option<DeviceInfo>) {
        if main == self.main {
            return;
        }
        if let (Some(link), Some(m)) = (&self.link, &main) {
            link.main_output(m.clone());
        }
        self.main = main;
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
    fn take_changed(&self) -> Vec<Member> {
        self.link
            .as_ref()
            .map(|l| std::mem::take(&mut lock(&l.shared).changed))
            .unwrap_or_default()
    }

    /// People who joined since the last call: they take their group's
    /// level, as an app that starts does.
    fn take_joined(&self) -> Vec<Member> {
        self.link
            .as_ref()
            .map(|l| std::mem::take(&mut lock(&l.shared).joined))
            .unwrap_or_default()
    }

    /// Popup lines and log lines since the last call.
    fn take_news(&self) -> (Vec<String>, Vec<String>) {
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
