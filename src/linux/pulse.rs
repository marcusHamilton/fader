//! Talking to the Linux sound server. PipeWire (and PulseAudio) both answer
//! `pactl`, whose JSON output is parsed here. Each call is a short process,
//! run only on a hotkey or every couple of seconds, so it costs next to
//! nothing and needs no native libraries.

use crate::core::devices::DeviceInfo;
use crate::core::headset::UsbId;
use crate::core::mixer::{normalize_exe, SessionInfo};
use serde_json::Value;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 100% in the sound server's volume units.
const NORM: f64 = 65536.0;

/// One app's stream (a "sink input").
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub index: u32,
    pub info: SessionInfo,
    pub level: f32,
    pub muted: bool,
    /// The output device it plays on.
    pub sink: u32,
    /// Set for streams that Fader itself made (dual output).
    pub owner_module: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sink {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub level: f32,
    pub muted: bool,
    /// The USB device it plays on, when the system says.
    pub usb: Option<UsbId>,
}

/// A USB device's ids from a sink's properties, which give them as "0x1038".
fn usb_of(v: &Value) -> Option<UsbId> {
    let hex = |key| u16::from_str_radix(prop(v, key)?.trim_start_matches("0x"), 16).ok();
    Some(UsbId {
        vendor: hex("device.vendor.id")?,
        product: hex("device.product.id")?,
    })
}

fn level_of(v: &Value) -> f32 {
    let Some(chans) = v.get("volume").and_then(Value::as_object) else {
        return 1.0;
    };
    let vals: Vec<f64> = chans
        .values()
        .filter_map(|c| c.get("value").and_then(Value::as_f64))
        .collect();
    if vals.is_empty() {
        return 1.0;
    }
    (vals.iter().cloned().fold(0.0, f64::max) / NORM) as f32
}

fn prop<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get("properties")
        .and_then(|p| p.get(key))
        .and_then(Value::as_str)
}

/// An app with no program name goes by its display name, made to read
/// back the same after saving: settings treat a slash as a folder.
fn app_name_as_exe(name: &str) -> String {
    normalize_exe(&name.replace(['/', '\\'], " "))
}

/// Parses `pactl -f json list sink-inputs`.
pub fn parse_streams(json: &str) -> Vec<Stream> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| {
            let index = v.get("index")?.as_u64()? as u32;
            // Notification sounds come tagged as events.
            let system = prop(v, "media.role") == Some("event") || prop(v, "event.id").is_some();
            let exe = prop(v, "application.process.binary")
                .map(normalize_exe)
                .filter(|e| !e.is_empty())
                .or_else(|| prop(v, "application.name").map(app_name_as_exe))
                .filter(|e| !e.is_empty())?;
            let pid = prop(v, "application.process.id")
                .and_then(|p| p.parse().ok())
                .unwrap_or(0);
            Some(Stream {
                index,
                info: SessionInfo {
                    pid,
                    exe: if system { String::new() } else { exe },
                    system,
                },
                level: level_of(v),
                muted: v.get("mute").and_then(Value::as_bool).unwrap_or(false),
                sink: v.get("sink").and_then(Value::as_u64).unwrap_or(0) as u32,
                owner_module: v
                    .get("owner_module")
                    .and_then(Value::as_u64)
                    .map(|m| m as u32),
            })
        })
        .collect()
}

/// Parses `pactl -f json list sinks`, leaving out Fader's own combined device.
pub fn parse_sinks(json: &str) -> Vec<Sink> {
    parse_all_sinks(json)
        .into_iter()
        .filter(|s| s.name != DUAL_SINK)
        .collect()
}

fn parse_all_sinks(json: &str) -> Vec<Sink> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.to_string();
            Some(Sink {
                index: v.get("index")?.as_u64()? as u32,
                description: v
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or(&name)
                    .to_string(),
                name,
                level: level_of(v),
                muted: v.get("mute").and_then(Value::as_bool).unwrap_or(false),
                usb: usb_of(v),
            })
        })
        .collect()
}

/// The name of the combined device Fader makes for dual output.
pub const DUAL_SINK: &str = "fader_dual";

/// How long a `pactl` call may take before Fader gives up on it, so a stuck
/// sound server can't freeze the window or hotkeys.
const PACTL_TIMEOUT: Duration = Duration::from_secs(3);

fn spawn(args: &[&str]) -> Result<Child, String> {
    Command::new("pactl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!("pactl isn't available ({e}). Install pulseaudio-utils or pipewire-pulse.")
        })
}

/// Waits for a `pactl` with a deadline and returns its output. The output
/// is read while it runs: a long answer fills the pipe, and pactl would wait
/// for room forever if nobody read it.
fn finish(mut child: Child) -> Result<String, String> {
    let stdout = read_in_background(child.stdout.take());
    let stderr = read_in_background(child.stderr.take());
    let deadline = Instant::now() + PACTL_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The sound server didn't answer in time.".into());
            }
        }
    };
    let text = |reader: std::thread::JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned()
    };
    if status.success() {
        Ok(text(stdout))
    } else {
        Err(text(stderr).trim().to_string())
    }
}

/// Reads all of a child's output on its own thread.
fn read_in_background(
    pipe: Option<impl Read + Send + 'static>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

fn pactl(args: &[&str]) -> Result<String, String> {
    let out = finish(spawn(args)?);
    // Anything Fader changes is read fresh next time, without waiting for
    // the sound server's word that it changed.
    if !matches!(args, ["-f", "json", "list", ..] | ["get-default-sink"]) {
        cache::forget_all();
    }
    out
}

/// Answers to the questions asked every poll (outputs, playing apps and the
/// default output) are kept until the sound server says something changed,
/// as `pactl subscribe` tells, so an idle Fader doesn't start pactl twice a
/// second. Without that word (an old server, or subscribe ended) nothing is
/// kept, and every answer is at most a few seconds old in any case.
mod cache {
    use super::{finish, spawn};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};
    use std::process::Child;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const KEEP_FOR: Duration = Duration::from_secs(5);

    #[derive(Default)]
    struct Cache {
        listening: bool,
        /// Each kind's answer, and the count of changes when it was asked.
        answers: HashMap<&'static str, (String, u64, Instant)>,
        changes: HashMap<&'static str, u64>,
        child: Option<Child>,
    }

    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

    fn with<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        f(c.get_or_insert_with(Cache::default))
    }

    /// The kind of answer a change event makes stale: "Event 'change' on
    /// sink-input #12" is about playing apps.
    pub fn stale_kinds(event: &str) -> &'static [&'static str] {
        let on = event.split(" on ").nth(1).unwrap_or("");
        match on.split(" #").next().unwrap_or("").trim() {
            "sink-input" => &["sink-inputs"],
            "sink" | "card" => &["sinks"],
            // The default output changing is a server event.
            "server" => &["sinks", "default"],
            _ => &[],
        }
    }

    /// Starts listening for the sound server's changes. Once only; the
    /// listener is stopped by `stop`.
    pub fn listen() {
        let mut command = std::process::Command::new("pactl");
        command
            .arg("subscribe")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        // SAFETY: prctl is safe to call between fork and exec; it only asks
        // the kernel to end pactl when Fader's thread that started it ends,
        // so a killed Fader leaves no listener behind.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                extern "C" {
                    fn prctl(option: i32, arg2: u64, arg3: u64, arg4: u64, arg5: u64) -> i32;
                }
                const PR_SET_PDEATHSIG: i32 = 1;
                const SIGTERM: u64 = 15;
                prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0);
                Ok(())
            });
        }
        let Ok(mut child) = command.spawn() else {
            return;
        };
        let Some(out) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };
        with(|c| {
            c.listening = true;
            c.child = Some(child);
        });
        let _ = std::thread::Builder::new()
            .name("pactl-subscribe".into())
            .spawn(move || {
                for line in BufReader::new(out).lines() {
                    let Ok(line) = line else { break };
                    let kinds = stale_kinds(&line);
                    if !kinds.is_empty() {
                        with(|c| {
                            for k in kinds {
                                *c.changes.entry(k).or_default() += 1;
                                c.answers.remove(k);
                            }
                        });
                    }
                }
                // The listener ended: stop keeping answers.
                with(|c| {
                    c.listening = false;
                    c.answers.clear();
                });
            });
    }

    pub fn stop() {
        if let Some(mut child) = with(|c| {
            c.listening = false;
            c.child.take()
        }) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn forget_all() {
        with(|c| {
            c.answers.clear();
            // Every kind, so an answer pactl was still giving isn't kept.
            for k in ["sinks", "sink-inputs", "default"] {
                *c.changes.entry(k).or_default() += 1;
            }
        });
    }

    /// Asks pactl, or answers from what was kept.
    pub fn ask(kind: &'static str, args: &[&str]) -> Result<String, String> {
        // A kept answer, or the count of changes so far if there's none.
        let kept: Result<String, u64> = with(|c| {
            let changes = c.changes.get(kind).copied().unwrap_or(0);
            match c.answers.get(kind) {
                Some((text, _, at)) if c.listening && at.elapsed() < KEEP_FOR => Ok(text.clone()),
                _ => Err(changes),
            }
        });
        let changes = match kept {
            Ok(text) => return Ok(text),
            Err(n) => n,
        };
        let text = finish(spawn(args)?)?;
        with(|c| {
            // Kept only if nothing changed while pactl was answering.
            if c.listening && c.changes.get(kind).copied().unwrap_or(0) == changes {
                c.answers
                    .insert(kind, (text.clone(), changes, Instant::now()));
            }
        });
        Ok(text)
    }
}

/// Starts keeping pactl's answers until the sound server reports a change.
pub fn listen_for_changes() {
    cache::listen();
}

/// Stops the change listener (pactl subscribe).
pub fn stop_listening() {
    cache::stop();
}

/// Logs a failure once per kind, so a missing or old `pactl` shows up in the
/// log without filling it.
fn log_once(e: &str) {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if let Ok(mut seen) = SEEN.lock() {
        if !seen.iter().any(|s| s == e) && seen.len() < 20 {
            seen.push(e.to_string());
            crate::linux::util::log(format!("Sound server: {e}"));
        }
    }
}

/// `pactl -f json` needs PulseAudio 16 or PipeWire 0.3.50 or newer.
fn list(kind: &str) -> Result<String, String> {
    let kept = match kind {
        "sinks" => Some("sinks"),
        "sink-inputs" => Some("sink-inputs"),
        _ => None,
    };
    let args = ["-f", "json", "list", kind];
    match kept {
        Some(k) => cache::ask(k, &args),
        None => pactl(&args),
    }
    .map_err(|e| {
        if e.contains("format") || e.contains("Invalid option") {
            "This pactl is too old for Fader (it needs PulseAudio 16 or PipeWire 0.3.50 or newer)."
                .into()
        } else if e.contains("Connection refused") || e.contains("pa_context_connect") {
            "Can't reach the sound server (PipeWire or PulseAudio). Is it running?".into()
        } else {
            e
        }
    })
}

pub fn try_streams() -> Result<Vec<Stream>, String> {
    list("sink-inputs").map(|j| parse_streams(&j))
}

pub fn try_sinks() -> Result<Vec<Sink>, String> {
    list("sinks").map(|j| parse_sinks(&j))
}

pub fn streams() -> Vec<Stream> {
    try_streams().unwrap_or_else(|e| {
        log_once(&e);
        Vec::new()
    })
}

pub fn sinks() -> Vec<Sink> {
    try_sinks().unwrap_or_else(|e| {
        log_once(&e);
        Vec::new()
    })
}

/// Level and mute of any output device, Fader's combined one included.
pub fn sink_state(name: &str) -> Option<(f32, bool)> {
    let json = list("sinks").ok()?;
    parse_all_sinks(&json)
        .into_iter()
        .find(|s| s.name == name)
        .map(|s| (s.level, s.muted))
}

pub fn devices(sinks: &[Sink]) -> Vec<DeviceInfo> {
    sinks
        .iter()
        .map(|s| DeviceInfo {
            id: s.name.clone(),
            name: s.description.clone(),
        })
        .collect()
}

pub fn default_sink() -> Option<String> {
    cache::ask("default", &["get-default-sink"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn pct(level: f32) -> String {
    format!("{}", ((level.clamp(0.0, 1.0) as f64) * NORM).round() as u32)
}

pub fn set_stream_level(index: u32, level: f32) -> Result<(), String> {
    pactl(&["set-sink-input-volume", &index.to_string(), &pct(level)]).map(|_| ())
}

pub fn set_stream_mute(index: u32, mute: bool) -> Result<(), String> {
    pactl(&[
        "set-sink-input-mute",
        &index.to_string(),
        if mute { "1" } else { "0" },
    ])
    .map(|_| ())
}

/// Sets many streams at once: all the `pactl` calls run side by side, so a
/// group of six apps takes as long as one.
pub fn set_streams(changes: &[(u32, Option<f32>, Option<bool>)]) {
    let mut running = Vec::new();
    for &(index, level, mute) in changes {
        let i = index.to_string();
        if let Some(l) = level {
            running.push(spawn(&["set-sink-input-volume", &i, &pct(l)]));
        }
        if let Some(m) = mute {
            running.push(spawn(&[
                "set-sink-input-mute",
                &i,
                if m { "1" } else { "0" },
            ]));
        }
    }
    for child in running.into_iter().flatten() {
        if let Err(e) = finish(child) {
            log_once(&e);
        }
    }
    cache::forget_all();
}

pub fn set_sink_level(name: &str, level: f32) -> Result<(), String> {
    pactl(&["set-sink-volume", name, &pct(level)]).map(|_| ())
}

pub fn set_sink_mute(name: &str, mute: bool) -> Result<(), String> {
    pactl(&["set-sink-mute", name, if mute { "1" } else { "0" }]).map(|_| ())
}

pub fn set_default_sink(name: &str) -> Result<(), String> {
    pactl(&["set-default-sink", name]).map(|_| ())
}

pub fn move_stream(index: u32, sink: &str) -> Result<(), String> {
    pactl(&["move-sink-input", &index.to_string(), sink]).map(|_| ())
}

/// The combined device's module, if one is loaded (from an earlier run too).
pub fn dual_module() -> Option<u32> {
    let out = pactl(&["-f", "json", "list", "modules"]).ok()?;
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&out) else {
        return None;
    };
    items.iter().find_map(|m| {
        let is_dual = m.get("name").and_then(Value::as_str) == Some("module-combine-sink")
            && m.get("argument")
                .and_then(Value::as_str)
                .is_some_and(|a| a.contains(DUAL_SINK));
        if is_dual {
            m.get("index").and_then(Value::as_u64).map(|i| i as u32)
        } else {
            None
        }
    })
}

/// Dual output on Linux: one combined device that feeds both outputs from
/// the same audio, so they stay in step (the sound server corrects the
/// clocks). Returns the module to unload when it's turned off.
pub fn start_dual(from: &str, to: &str) -> Result<u32, String> {
    if let Some(old) = dual_module() {
        let _ = pactl(&["unload-module", &old.to_string()]);
    }
    let args = format!("sink_name={DUAL_SINK} slaves={from},{to} sink_properties=device.description=Fader-dual-output");
    let module = pactl(&["load-module", "module-combine-sink", &args])?;
    module
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("Unexpected answer from the sound server: {module}"))
}

pub fn stop_dual(module: u32) {
    let _ = pactl(&["unload-module", &module.to_string()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_events_say_which_answers_are_stale() {
        let k = cache::stale_kinds;
        assert_eq!(k("Event 'change' on sink-input #12"), ["sink-inputs"]);
        assert_eq!(k("Event 'new' on sink #126"), ["sinks"]);
        assert_eq!(k("Event 'change' on server #-1"), ["sinks", "default"]);
        assert_eq!(k("Event 'change' on card #50"), ["sinks"]);
        assert!(k("Event 'change' on source-output #3").is_empty());
        assert!(k("Event 'new' on client #77").is_empty());
        assert!(k("garbage").is_empty());
    }

    #[test]
    fn an_app_known_only_by_its_name_reads_back_the_same() {
        use crate::core::config::{AppRule, Config};
        let exe = app_name_as_exe("Firefox Web/Browser");
        assert_eq!(exe, "firefox web browser");
        let toml = format!("[[group]]\nname = \"Web\"\napps = [\"{exe}\"]\n");
        let back = Config::parse(&toml).unwrap();
        assert_eq!(back.groups[0].apps, vec![AppRule::Exe(exe)]);
        assert_eq!(app_name_as_exe("  "), "");
    }

    #[test]
    fn a_long_answer_doesnt_stall() {
        let child = Command::new("sh")
            .args(["-c", "head -c 200000 /dev/zero"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert_eq!(finish(child).unwrap().len(), 200_000);
    }

    const STREAMS: &str = include_str!("../../tests/fixtures/sink-inputs.json");
    const SINKS: &str = include_str!("../../tests/fixtures/sinks.json");

    #[test]
    fn reads_app_streams() {
        let s = parse_streams(STREAMS);
        assert_eq!(s.len(), 2);
        let spotify = s.iter().find(|x| x.info.exe == "spotify").unwrap();
        assert!(spotify.info.pid > 0);
        assert_eq!(spotify.level, 1.0);
        assert!(!spotify.muted);
        assert!(s.iter().any(|x| x.info.exe == "discord"));
    }

    #[test]
    fn reads_devices() {
        let s = parse_sinks(SINKS);
        assert_eq!(
            s.iter().map(|x| x.description.as_str()).collect::<Vec<_>>(),
            ["Headphones", "Speakers"]
        );
        assert_eq!(devices(&s)[0].id, "headphones");
    }

    #[test]
    fn levels_and_events() {
        let json = r#"[{"index":5,"sink":1,"mute":true,"owner_module":7,
            "volume":{"front-left":{"value":32768},"front-right":{"value":16384}},
            "properties":{"application.name":"Firefox","media.role":"event"}},
            {"index":6,"sink":1,"mute":false,"volume":{"mono":{"value":49152}},
            "properties":{"application.name":"Steam","application.process.binary":"/usr/bin/Steam"}},
            {"index":8,"properties":{}}]"#;
        let s = parse_streams(json);
        assert_eq!(s.len(), 2, "a stream with no app name is skipped");
        assert!(s[0].info.system && s[0].muted);
        assert_eq!(s[0].level, 0.5, "the louder channel counts");
        assert_eq!(s[0].owner_module, Some(7));
        assert_eq!(s[1].info.exe, "steam");
        assert_eq!(s[1].level, 0.75);
        assert!(parse_streams("not json").is_empty());
    }

    #[test]
    fn levels_become_sound_server_units() {
        assert_eq!(pct(0.5), "32768");
        assert_eq!(pct(1.5), "65536");
    }
}
