//! The fader binary's command line, run for real against a private,
//! throwaway settings folder.

// Test code: a failed expect is a failed test, which is what it should be.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A settings folder for one test, removed afterwards.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("fader-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary folder");
        Home(dir)
    }

    /// Runs fader with `args`, with every settings, state and runtime
    /// folder inside this one.
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fader"))
            .args(args)
            .env("HOME", &self.0)
            .env("APPDATA", &self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .output()
            .expect("fader runs")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Where fader keeps its settings in this folder.
    fn settings(&self) -> PathBuf {
        if cfg!(windows) {
            self.0.join("Fader").join("fader.toml")
        } else {
            self.0.join("config").join("fader").join("fader.toml")
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Everything the command printed, on stdout and stderr.
fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn repo_settings() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fader.toml"))
}

#[test]
fn help_lists_the_commands_and_exits_cleanly() {
    let home = Home::new("help");
    let out = home.run(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(said(&out).contains("--check"), "{}", said(&out));
    assert_eq!(home.run(&["--no-such-thing"]).status.code(), Some(2));
}

#[test]
fn the_default_settings_pass_the_check() {
    let home = Home::new("check");
    let path = repo_settings().display().to_string();
    let out = home.run(&["--check", &path]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(said(&out).contains("2 groups"), "{}", said(&out));
}

#[test]
fn a_broken_settings_file_is_explained() {
    let home = Home::new("broken");
    let broken = home.file("broken.toml");
    std::fs::write(&broken, "[general]\nstep = 0\n").expect("write");
    let out = home.run(&["--check", &broken.display().to_string()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(said(&out).contains("general.step"), "{}", said(&out));
}

#[test]
fn a_setup_exports_and_imports_back() {
    let home = Home::new("move");
    let exported = home.file("my-setup.toml");
    let out = home.run(&["--export", &exported.display().to_string()]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let text = std::fs::read_to_string(&exported).expect("the export was written");
    assert!(text.contains("step = 5"), "{text}");
    let changed = text.replace("step = 5", "step = 10");
    std::fs::write(&exported, changed).expect("write");

    let out = home.run(&["--import", &exported.display().to_string()]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let now = std::fs::read_to_string(home.settings()).expect("the settings file");
    assert!(now.contains("step = 10"), "{now}");
}

#[test]
fn moving_a_setup_needs_a_file_name() {
    let home = Home::new("nofile");
    for command in ["--export", "--import"] {
        let out = home.run(&[command]);
        assert_eq!(out.status.code(), Some(2));
        assert!(said(&out).contains("Give a file"), "{}", said(&out));
    }
}

#[test]
fn a_setup_that_would_break_is_not_imported() {
    let home = Home::new("refuse");
    let exported = home.file("my-setup.toml");
    home.run(&["--export", &exported.display().to_string()]);
    let text = std::fs::read_to_string(&exported).expect("the export was written");
    // Renaming a group without its hotkeys leaves keys pointing nowhere.
    let broken = text.replace("name = \"Discord\"", "name = \"Team chat\"");
    std::fs::write(&exported, broken).expect("write");
    let out = home.run(&["--import", &exported.display().to_string()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(said(&out).contains("no group called"), "{}", said(&out));
    let kept = std::fs::read_to_string(home.settings()).expect("the settings file");
    assert!(kept.contains("name = \"Discord\""), "the old settings stay");
}
