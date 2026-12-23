//! Putting Fader in the Linux app menu: where its files go, its desktop
//! entries, and what to say when a part of the system it needs is missing.
//! Everything goes in your own folders, so no password is needed and the
//! updater can still replace the program file.

use crate::core::view::Banner;
use std::path::{Path, PathBuf};

/// The name of Fader's desktop entry and icon, and its window's app id, so
/// the desktop matches the three up.
pub const APP_ID: &str = "fader";

/// Where an installed Fader's files live.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// The program: `~/.local/bin/fader`.
    pub program: PathBuf,
    /// The app menu entry: `~/.local/share/applications/fader.desktop`.
    pub entry: PathBuf,
    /// The icon, in the icon theme every desktop looks in.
    pub icon: PathBuf,
    /// That icon theme's folder, for a tray that is given a folder to look in.
    pub icons: PathBuf,
}

impl Places {
    /// From your home folder and `$XDG_DATA_HOME`, when it's set to a full
    /// path (the spec says to ignore it otherwise).
    pub fn new(home: &Path, data_home: Option<&Path>) -> Places {
        let data = data_home
            .filter(|d| d.is_absolute())
            .map_or_else(|| home.join(".local/share"), Path::to_path_buf);
        let icons = data.join("icons");
        Places {
            program: home.join(".local/bin").join(APP_ID),
            entry: data.join("applications").join(format!("{APP_ID}.desktop")),
            icon: icons
                .join("hicolor/128x128/apps")
                .join(format!("{APP_ID}.png")),
            icons,
        }
    }

    /// Whether `exe` is the installed copy.
    pub fn is_installed(&self, exe: &Path) -> bool {
        exe == self.program
    }
}

/// A path as a desktop entry's Exec line takes it: in quotes, with \ " `
/// and $ escaped and % written as %%. The entry file then escapes each
/// backslash once more, as every value in it does, so a backslash in the
/// path itself takes four.
pub fn exec_path(exe: &str) -> String {
    let mut quoted = String::from("\"");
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
    quoted.push('"');
    quoted.replace('\\', "\\\\").replace('\n', "\\n")
}

const COMMENT: &str = "Per-app volume, hotkeys and dual output";

/// The app menu entry.
pub fn menu_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Fader\nGenericName=Volume mixer\nComment={COMMENT}\nExec={}\nIcon={APP_ID}\nTerminal=false\nCategories=AudioVideo;Audio;Mixer;\nKeywords=volume;mixer;audio;hotkeys;\nStartupWMClass={APP_ID}\n",
        exec_path(exe)
    )
}

/// The entry that starts Fader in the background when you log in.
pub fn autostart_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Fader\nComment={COMMENT}\nExec={} --background\nIcon={APP_ID}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec_path(exe)
    )
}

/// Why Fader can't reach your sound, as the window says it.
#[derive(Debug, Clone, PartialEq)]
pub enum SoundProblem {
    /// The `pactl` program isn't installed.
    NoPactl,
    /// `pactl` is there, but no sound server answers it.
    NoServer,
    /// This `pactl` can't give its answers in JSON.
    TooOld,
}

impl SoundProblem {
    /// The window's card for it: a title, and what to do, with the command
    /// that fixes it on your distro when it's one Fader knows. `os_release`
    /// is the text of `/etc/os-release`.
    pub fn banner(&self, os_release: &str) -> Banner {
        let (title, detail) = match self {
            SoundProblem::NoPactl => (
                "Fader needs pactl",
                match pactl_install_command(os_release) {
                    Some(cmd) => format!("Install it with: {cmd}"),
                    None => "It comes with PipeWire's or PulseAudio's tools".into(),
                },
            ),
            SoundProblem::NoServer => (
                "Fader can't reach the sound server",
                "Check that PipeWire or PulseAudio is running".into(),
            ),
            SoundProblem::TooOld => (
                "Fader needs a newer pactl",
                "PulseAudio 16 or PipeWire 0.3.50 or newer".into(),
            ),
        };
        Banner {
            title: title.into(),
            detail,
            action: None,
            error: true,
        }
    }
}

/// The card that offers to put Fader in the app menu.
pub fn install_banner() -> Banner {
    Banner {
        title: "Add Fader to your app menu".into(),
        detail: "With its icon; updates keep working".into(),
        action: Some("Install".into()),
        error: false,
    }
}

/// The command that installs `pactl` on the distro `/etc/os-release` names.
pub fn pactl_install_command(os_release: &str) -> Option<&'static str> {
    let field = |name: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"').to_lowercase())
            .unwrap_or_default()
    };
    let names = format!("{} {}", field("ID"), field("ID_LIKE"));
    let is = |distro: &str| names.split_whitespace().any(|n| n == distro);
    if is("arch") {
        Some("sudo pacman -S libpulse")
    } else if is("debian") || is("ubuntu") {
        Some("sudo apt install pulseaudio-utils")
    } else if is("fedora") || is("rhel") {
        Some("sudo dnf install pulseaudio-utils")
    } else if is("opensuse") || is("suse") {
        Some("sudo zypper install pulseaudio-utils")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Unix paths: on Windows "/data" has no drive, so it isn't absolute.
    #[cfg(unix)]
    #[test]
    fn files_go_in_your_own_folders() {
        let p = Places::new(Path::new("/home/me"), None);
        assert_eq!(p.program, Path::new("/home/me/.local/bin/fader"));
        assert_eq!(
            p.entry,
            Path::new("/home/me/.local/share/applications/fader.desktop")
        );
        assert_eq!(
            p.icon,
            Path::new("/home/me/.local/share/icons/hicolor/128x128/apps/fader.png")
        );
        let custom = Places::new(Path::new("/home/me"), Some(Path::new("/data")));
        assert_eq!(custom.entry, Path::new("/data/applications/fader.desktop"));
        // A relative XDG_DATA_HOME is ignored, as the spec says.
        let relative = Places::new(Path::new("/home/me"), Some(Path::new("data")));
        assert_eq!(relative, p);
        assert!(p.is_installed(Path::new("/home/me/.local/bin/fader")));
        assert!(!p.is_installed(Path::new("/home/me/Downloads/fader")));
    }

    #[test]
    fn entries_quote_the_path_and_name_the_icon() {
        let e = menu_entry("/home/me/My Apps/fa$der");
        assert!(e.contains("Exec=\"/home/me/My Apps/fa\\\\$der\"\n"), "{e}");
        assert_eq!(exec_path("/a\\b"), "\"/a\\\\\\\\b\"");
        assert!(e.contains("Icon=fader\n"));
        assert!(e.contains("StartupWMClass=fader\n"));
        let a = autostart_entry("/home/me/100%/fader");
        assert!(
            a.contains("Exec=\"/home/me/100%%/fader\" --background\n"),
            "{a}"
        );
        assert!(a.starts_with("[Desktop Entry]\nType=Application"));
    }

    #[test]
    fn pactl_is_installed_the_distro_s_way() {
        let cachy = "NAME=\"CachyOS Linux\"\nID=cachyos\nID_LIKE=arch\n";
        assert_eq!(
            pactl_install_command(cachy),
            Some("sudo pacman -S libpulse")
        );
        let mint = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(
            pactl_install_command(mint),
            Some("sudo apt install pulseaudio-utils")
        );
        assert_eq!(
            pactl_install_command("ID=fedora\n"),
            Some("sudo dnf install pulseaudio-utils")
        );
        assert_eq!(
            pactl_install_command("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"),
            Some("sudo zypper install pulseaudio-utils")
        );
        assert_eq!(pactl_install_command("ID=nixos\n"), None);
        let card = SoundProblem::NoPactl.banner(cachy);
        assert_eq!(card.detail, "Install it with: sudo pacman -S libpulse");
        assert!(card.error && card.action.is_none());
        assert!(SoundProblem::NoPactl.banner("").detail.contains("PipeWire"));
        assert!(SoundProblem::NoServer
            .banner(cachy)
            .title
            .contains("sound server"));
        assert!(SoundProblem::TooOld
            .banner(cachy)
            .detail
            .contains("PipeWire 0.3.50"));
        assert_eq!(install_banner().action.as_deref(), Some("Install"));
    }
}
