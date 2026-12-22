//! The background thread: keeps the connection, reads the voice channel,
//! carries out volume changes in order, and signs in.

use super::output::MainOutputs;
use super::*;

/// Why a kept sign-in couldn't be renewed.
enum Renew {
    /// Discord's server couldn't be reached, or had trouble of its own.
    Offline(String),
    /// Discord said no: the sign-in has to be approved again.
    Refused,
}

/// Why an answer from Discord's server isn't one at all: no network, or
/// the server's own trouble (a 5xx or a rate limit), rather than a no.
pub(super) fn offline(answer: &Result<(u32, Vec<u8>), String>) -> Option<String> {
    match answer {
        Err(e) => Some(e.clone()),
        Ok((status, _)) if *status >= 500 || *status == 429 => {
            Some(format!("Discord's server answered {status}"))
        }
        Ok(_) => None,
    }
}

pub(super) struct Worker {
    pub(super) settings: LinkSettings,
    pub(super) http: Http,
    pub(super) connect: fn() -> io::Result<Box<dyn Pipe>>,
    pub(super) shared: Arc<Mutex<Shared>>,
    pub(super) inbox: mpsc::Receiver<Order>,
}

/// How one connection ended.
enum Ended {
    Quit,
    Problem(Problem),
}

impl Worker {
    pub(super) fn run(self) {
        let mut retry = FIRST_RETRY;
        let mut mains = MainOutputs::default();
        loop {
            match self.session(&mut retry, &mut mains) {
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
            let until = Instant::now() + retry;
            loop {
                let wait = until.saturating_duration_since(Instant::now());
                match self.inbox.recv_timeout(wait) {
                    Ok(Order::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Ok(Order::Main(main)) => mains.is(main),
                    Ok(Order::Set(_)) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                }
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

    fn session(&self, retry: &mut Duration, mains: &mut MainOutputs) -> Ended {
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
        // Whether this Discord lets Fader read and set its voice output.
        let mut voice_output = true;
        mains.unseen = true;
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
            if mains.unseen && voice_output {
                match self.follow_main_output(&mut rpc, mains) {
                    Ok(works) => voice_output = works,
                    Err(e) => return Ended::Problem(e.lost("Moving Discord's voice output")),
                }
            }
            let wait = next_read.saturating_duration_since(Instant::now());
            let first = match self.inbox.recv_timeout(wait) {
                Ok(Order::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ended::Quit,
                Ok(Order::Set(change)) => Some(change),
                Ok(Order::Main(main)) => {
                    mains.is(main);
                    None
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            };
            let Some(changes) = self.latest_changes(first, mains) else {
                return Ended::Quit;
            };
            for c in changes {
                if let Err(e) = self.set_volume(&mut rpc, &c, &mut whole_only) {
                    return Ended::Problem(e.lost("Setting a volume"));
                }
            }
        }
    }

    /// Moves Discord's voice to the main output when it was left behind on
    /// an earlier one or on a virtual mixer, and logs where it plays.
    /// Returns whether Discord lets Fader do this; a no isn't asked again
    /// until the next connection.
    fn follow_main_output(
        &self,
        rpc: &mut Rpc,
        mains: &mut MainOutputs,
    ) -> Result<bool, CallError> {
        mains.unseen = false;
        let settings = match rpc.call("GET_VOICE_SETTINGS", json!({})) {
            Ok(s) => s,
            Err(CallError::Discord(e)) => {
                self.log(format!(
                    "Discord: couldn't read its voice output ({}), so it isn't moved with the main output",
                    e.message
                ));
                return Ok(false);
            }
            Err(e) => return Err(e),
        };
        let Some(voice) = VoiceOutput::from_settings(&settings) else {
            self.log("Discord: its voice settings have no output device".into());
            return Ok(false);
        };
        let Some(main) = &mains.now else {
            self.log(format!(
                "Discord: its voice output is {}",
                voice.current_name()
            ));
            return Ok(true);
        };
        let to = match next_output(&voice, main, &mains.before) {
            OutputMove::OnDefault => {
                self.log(format!(
                    "Discord: its voice output is Default, which plays on the main output ({})",
                    main.name
                ));
                return Ok(true);
            }
            OutputMove::AlreadyThere => {
                self.log(format!(
                    "Discord: its voice output is {}",
                    voice.current_name()
                ));
                return Ok(true);
            }
            OutputMove::ChosenInDiscord => {
                self.log(format!(
                    "Discord: its voice output stays on {}, chosen in Discord; the main output is {}. Discord offers: {}",
                    voice.current_name(),
                    main.name,
                    voice.offered()
                ));
                return Ok(true);
            }
            OutputMove::To(to) => to,
        };
        let set = json!({ "output": { "device_id": to.id } });
        match rpc.call("SET_VOICE_SETTINGS", set) {
            Ok(_) => {
                self.log(format!(
                    "Discord: its voice output moved from {} to {}, following the main output",
                    voice.current_name(),
                    to.name
                ));
                Ok(true)
            }
            Err(CallError::Discord(e)) => {
                self.log(format!(
                    "Discord: couldn't move its voice output from {} to {} ({})",
                    voice.current_name(),
                    to.name,
                    e.message
                ));
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Sets one person's volume and mute. An exact volume goes first; if
    /// Discord turns it down, whole volumes are used from then on.
    pub(super) fn set_volume(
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
    /// A new main output waiting among them is noted. `None` if Fader is
    /// quitting.
    fn latest_changes(
        &self,
        first: Option<Change>,
        mains: &mut MainOutputs,
    ) -> Option<Vec<Change>> {
        let mut changes: Vec<Change> = first.into_iter().collect();
        while let Ok(order) = self.inbox.try_recv() {
            match order {
                Order::Quit => return None,
                Order::Main(main) => mains.is(main),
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
