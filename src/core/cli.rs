//! The command line's shared commands. Each returns what to print and the
//! exit code, so both platforms say the same thing and tests can check it.

use crate::core::config::Config;
use crate::core::edit::SYSTEM_SOUNDS;
use crate::core::mixer::Matcher;
use crate::core::screens::Playing;
use crate::core::settings::SettingsFile;
use crate::core::update::{self, Fetch};
use std::path::Path;

pub struct Said {
    pub text: String,
    pub code: i32,
}

impl Said {
    /// Prints the text, to stderr when something went wrong, and gives the
    /// exit code.
    pub fn print(self) -> i32 {
        if self.code == 0 {
            println!("{}", self.text);
        } else {
            eprintln!("{}", self.text);
        }
        self.code
    }
}

/// For `--export` or `--import` given no file.
pub fn needs_file(command: &str) -> Said {
    Said {
        text: format!("Give a file, e.g. fader {command} fader-settings.toml"),
        code: 2,
    }
}

fn ok(text: impl Into<String>) -> Said {
    Said {
        text: text.into(),
        code: 0,
    }
}

fn fail(text: impl Into<String>) -> Said {
    Said {
        text: text.into(),
        code: 1,
    }
}

/// `--check [file]`: whether a settings file is fine, and its hotkeys.
pub fn check(path: &Path) -> Said {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return fail(format!("Couldn't read {}: {e}", path.display())),
    };
    match Config::parse(&text) {
        Err(e) => fail(format!("{} has problems:\n{e}", path.display())),
        Ok(c) => {
            let n = |k: usize, one: &str, many: &str| {
                format!("{k} {}", if k == 1 { one } else { many })
            };
            let mut out = format!(
                "{} is fine: {}, {}.",
                path.display(),
                n(c.groups.len(), "group", "groups"),
                n(c.bindings.len(), "hotkey", "hotkeys")
            );
            for b in &c.bindings {
                out.push_str(&format!("\n  {:<22} {}", b.hotkey.to_string(), b.text));
            }
            ok(out)
        }
    }
}

/// `--apps`: what's playing, its level and its groups.
pub fn apps(config: &Config, playing: &[Playing]) -> Said {
    let m = Matcher::new(&config.groups);
    let mut out = String::new();
    for p in playing {
        let groups: Vec<&str> = config
            .groups
            .iter()
            .enumerate()
            .filter(|(i, _)| m.group_matches(*i, &p.info, Some(&p.info.exe)))
            .map(|(_, c)| c.name.as_str())
            .collect();
        let name = if p.info.system {
            format!("({SYSTEM_SOUNDS})")
        } else {
            p.info.exe.clone()
        };
        out.push_str(&format!(
            "{name:<28} pid {:<7} {:>4}%{}  {}\n",
            p.info.pid,
            (p.level * 100.0).round(),
            if p.muted { " muted" } else { "" },
            if groups.is_empty() {
                "-".to_string()
            } else {
                groups.join(", ")
            }
        ));
    }
    if playing.is_empty() {
        out.push_str("Nothing is playing.\n");
    }
    out.push_str("\n(Groups with the window in front are shown as if that app were in front.)");
    ok(out)
}

/// `--export file`
pub fn export(settings: &Path, file: &str) -> Said {
    let (s, _) = SettingsFile::open(settings.to_path_buf());
    match s.export(Path::new(file)) {
        Ok(()) => ok(format!("Exported to {file}.")),
        Err(e) => fail(e),
    }
}

/// `--import file`. The caller tells a running Fader to reload afterwards.
pub fn import(settings: &Path, file: &str) -> Said {
    let (mut s, err) = SettingsFile::open(settings.to_path_buf());
    if let Some(e) = err {
        return fail(format!(
            "The current settings file has a problem, so nothing was imported:\n{e}"
        ));
    }
    match s.import_file(Path::new(file)) {
        Ok(said) => ok(format!(
            "{said} The old settings are in {}.",
            crate::core::settings::BACKUP_NAME
        )),
        Err(e) => fail(e),
    }
}

/// `--check-update`: looks without installing.
pub fn check_update(fetch: Fetch, config_repo: &str, token: Option<String>) -> Said {
    let mut out = format!("{}\n", update::version_text());
    let Some(src) = update::source(config_repo, token) else {
        out.push_str(&update::Status::Off.text());
        return ok(out);
    };
    out.push_str(&format!(
        "Looking in {}{}\n",
        src.repo,
        if src.token.is_some() {
            " with a token"
        } else {
            ""
        }
    ));
    match update::check(fetch, &src, update::VERSION, update::current_build()) {
        Ok(None) => ok(out + &update::Status::UpToDate.text()),
        Ok(Some(m)) => ok(out + &format!("{} is available: {}", m.label(), m.notes)),
        Err(e) => fail(out + &e),
    }
}

/// The help text, with the platform's own commands listed first.
pub fn help(platform_lines: &[(&str, &str)], settings: &Path) -> String {
    let mut out = format!(
        "Fader {}: per-app volume, hotkeys and dual output.\n\n",
        env!("CARGO_PKG_VERSION")
    );
    let shared = [
        ("fader --devices", "list output devices"),
        ("fader --apps", "list apps playing and their groups"),
        ("fader --check [FILE]", "check a settings file"),
        ("fader --export FILE", "save your settings to FILE"),
        (
            "fader --import FILE",
            "use the settings in FILE (the old ones are backed up)",
        ),
        ("fader --check-update", "look for a newer version"),
        ("fader --version", "show which version this is"),
    ];
    for (cmd, what) in platform_lines.iter().chain(shared.iter()) {
        out.push_str(&format!("  {cmd:<22} {what}\n"));
    }
    out.push_str(&format!("\nSettings: {}", settings.display()));
    out
}

/// What `fader ARG` says when ARG isn't a command the platform knows:
/// the version, the help, or the help after naming what it didn't know.
pub fn other(arg: &str, platform_lines: &[(&str, &str)], settings: &Path) -> Said {
    if matches!(arg, "--version" | "-V" | "version") {
        return Said {
            text: crate::core::update::version_text(),
            code: 0,
        };
    }
    let help = help(platform_lines, settings);
    if matches!(arg, "--help" | "-h" | "help" | "/?") {
        Said {
            text: help,
            code: 0,
        }
    } else {
        Said {
            text: format!("Fader doesn't know \"{arg}\".\n\n{help}"),
            code: 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::DEFAULT_CONFIG;
    use crate::core::mixer::SessionInfo;

    #[test]
    fn check_reports_mistakes_and_hotkeys() {
        let d = std::env::temp_dir().join(format!("fader-cli-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let good = d.join("good.toml");
        std::fs::write(&good, DEFAULT_CONFIG).unwrap();
        let s = check(&good);
        assert_eq!(s.code, 0);
        assert!(s.text.contains("2 groups, 11 hotkeys"));
        let bad = d.join("bad.toml");
        std::fs::write(&bad, "[general]\nstep = 0\n").unwrap();
        assert_eq!(check(&bad).code, 1);
        assert_eq!(check(&d.join("missing.toml")).code, 1);
    }

    #[test]
    fn apps_lists_groups() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        let playing = vec![Playing {
            info: SessionInfo {
                pid: 7,
                exe: "discord".into(),
                system: false,
            },
            level: 0.5,
            muted: true,
        }];
        let s = apps(&c, &playing);
        assert!(s.text.contains("discord"));
        assert!(s.text.contains("50% muted  Discord"));
        assert!(apps(&c, &[]).text.contains("Nothing is playing"));
    }

    #[test]
    fn help_and_codes() {
        let h = help(&[("fader", "run")], Path::new("x.toml"));
        assert!(h.contains("--check-update") && h.contains("x.toml"));
        let p = Path::new("fader.toml");
        assert_eq!(other("--help", &[], p).code, 0);
        let unknown = other("--nope", &[], p);
        assert_eq!(unknown.code, 2);
        assert!(unknown.text.starts_with("Fader doesn't know \"--nope\"."));
        let version = other("--version", &[], p);
        assert_eq!(version.code, 0);
        assert!(version.text.starts_with("Fader "), "{}", version.text);
    }
}
