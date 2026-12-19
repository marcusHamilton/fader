//! Where Fader keeps things on Linux, and the log.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(fallback)
        })
}

/// `~/.config/fader`, made if missing.
pub fn config_dir() -> PathBuf {
    let d = xdg("XDG_CONFIG_HOME", ".config").join("fader");
    let _ = fs::create_dir_all(&d);
    d
}

/// A `fader.toml` next to the binary wins (portable use).
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("fader.toml")))
    {
        if p.is_file() {
            return p;
        }
    }
    config_dir().join("fader.toml")
}

/// `~/.local/state/fader`, for the log and the command socket. Only you can
/// open it, since the log names your apps and devices.
pub fn state_dir() -> PathBuf {
    let d = xdg("XDG_STATE_HOME", ".local/state").join("fader");
    let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&d);
    // Folders made by older versions were open to read; close them.
    let _ = fs::set_permissions(&d, fs::Permissions::from_mode(0o700));
    d
}

static LOG: Mutex<()> = Mutex::new(());

pub fn log(msg: impl AsRef<str>) {
    let _g = LOG.lock();
    let path = state_dir().join("fader.log");
    if fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = fs::rename(&path, state_dir().join("fader.old.log"));
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
    {
        let _ = writeln!(f, "[{secs}] {}", msg.as_ref());
    }
    if cfg!(debug_assertions) {
        eprintln!("{}", msg.as_ref());
    }
}

fn autostart_file() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
        .join("autostart")
        .join("fader.desktop")
}

/// The desktop entry that starts Fader when you log in.
pub fn autostart_entry(exe: &str) -> String {
    // The desktop entry spec: quote the path, escape \\ " ` $ inside the
    // quotes, and write % as %%.
    let mut quoted = String::new();
    for c in exe.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Fader\nComment=Per-app volume, hotkeys and dual output\nExec=\"{quoted}\" --background\nIcon=audio-volume-high\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

pub fn startup_enabled() -> bool {
    autostart_file().is_file()
}

pub fn set_startup(on: bool) {
    let f = autostart_file();
    if on {
        if let Ok(exe) = std::env::current_exe() {
            let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
            let _ = fs::write(&f, autostart_entry(&exe.display().to_string()));
        }
    } else {
        let _ = fs::remove_file(&f);
    }
}

/// The command socket: `$XDG_RUNTIME_DIR/fader.sock`, or without that, in
/// Fader's own state folder. Both are folders only you can open, unlike
/// `/tmp`, where someone else could make the folder first.
pub fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(state_dir)
        .join("fader.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_entry_quotes_the_path() {
        let e = autostart_entry("/home/me/My Apps/fader");
        assert!(e.contains("Exec=\"/home/me/My Apps/fader\" --background\n"));
        assert!(e.starts_with("[Desktop Entry]\nType=Application"));
        let odd = autostart_entry("/opt/100% $HOME/fader");
        assert!(odd.contains("Exec=\"/opt/100%% \\$HOME/fader\" --background"));
    }
}
