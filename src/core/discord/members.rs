//! Who is in your voice channel, and telling a change made in Discord apart
//! from Fader's own.

use super::curve::level_from_volume;
use crate::core::mixer::{SessionInfo, DISCORD_PREFIX};
use crate::core::screens::Playing;
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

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
pub(super) const CATCH_UP: Duration = Duration::from_millis(2500);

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
