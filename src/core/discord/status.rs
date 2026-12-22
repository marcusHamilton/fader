//! Where the link to Discord stands, and why it stopped.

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
