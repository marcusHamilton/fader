//! The command line. The commands both platforms share live in core::cli;
//! this adds the ones that talk to the running Fader through its socket.

use super::*;
use crate::core::cli as shared;
use crate::core::config::Config;

const HELP: [(&str, &str); 7] = [
    (
        "fader",
        "run Fader and open its window; closing the window keeps it running",
    ),
    (
        "fader --background",
        "run without opening the window (used at login)",
    ),
    ("fader open", "open the window of the running Fader"),
    (
        "fader do \"ACTIONS\"",
        "e.g. fader do \"up Everything; down Discord\"",
    ),
    ("fader reload | quit", "reload the settings, or stop Fader"),
    (
        "fader --install",
        "put Fader in your app menu (~/.local/bin, no password needed)",
    ),
    (
        "fader --uninstall",
        "take it out of the app menu again; your settings stay",
    ),
];

pub(super) fn cli(args: &[String]) -> i32 {
    let path = util::config_path();
    let file_arg = args.get(1).map(String::as_str);
    match args[0].as_str() {
        "do" if args.len() < 2 => {
            println!("Say what to do, e.g. fader do \"up Everything\"");
            2
        }
        "do" | "open" | "quit" | "reload" => tell_running_copy(args),
        "--devices" => list_devices(),
        "--install" => match crate::linux::install::install() {
            Ok(program) => {
                println!(
                    "Fader is in your app menu now, run from {}.",
                    program.display()
                );
                0
            }
            Err(e) => failed(&e),
        },
        "--uninstall" => {
            match crate::linux::install::uninstall() {
                Ok(()) => {
                    println!("Fader is out of your app menu. Your settings are still in ~/.config/fader.");
                    0
                }
                Err(e) => failed(&e),
            }
        }
        "--apps" => match pulse::try_streams() {
            Ok(list) => {
                let (settings, _) = SettingsFile::open(path);
                shared::apps(&settings.config, &App::playing(&list, &[])).print()
            }
            Err(e) => failed(&e),
        },
        "--check" => shared::check(&file_arg.map_or(path, PathBuf::from)).print(),
        "--export" => match file_arg {
            Some(file) => shared::export(&path, file).print(),
            None => shared::needs_file("--export").print(),
        },
        "--import" => match file_arg {
            Some(file) => import(&path, file),
            None => shared::needs_file("--import").print(),
        },
        "--check-update" => shared::check_update(
            &linux_update::fetch,
            &settings_repo(),
            update::read_token(&util::config_dir()),
        )
        .print(),
        other => {
            let code = shared::other(other, &HELP, &path).print();
            if other != "--version" && other != "-V" && other != "version" {
                println!("\nOn Wayland, bind keys to `fader do \"...\"` in your desktop's keyboard shortcuts.");
            }
            code
        }
    }
}

fn failed(why: &str) -> i32 {
    eprintln!("{why}");
    1
}

/// Where updates come from, read without making a settings file.
fn settings_repo() -> String {
    std::fs::read_to_string(util::config_path())
        .ok()
        .and_then(|t| Config::parse(&t).ok())
        .map(|c| c.updates.repo)
        .unwrap_or_default()
}

/// Sends `do`, `open`, `quit` or `reload` to the running Fader. `open`
/// starts one when none is running.
fn tell_running_copy(args: &[String]) -> i32 {
    match ipc::send(&util::socket_path(), &args.join(" ")) {
        Ok(answer) if answer.starts_with("error") => failed(&answer),
        Ok(answer) => {
            if args[0] == "do" {
                println!("{answer}");
            }
            0
        }
        Err(_) if args[0] == "open" => run(Vec::new()),
        Err(_) => failed("Fader isn't running. Start it with: fader"),
    }
}

fn list_devices() -> i32 {
    let sinks = match pulse::try_sinks() {
        Ok(sinks) => sinks,
        Err(e) => return failed(&e),
    };
    let default = pulse::default_sink();
    for sink in sinks {
        let mark = if Some(&sink.name) == default.as_ref() {
            "  (default)"
        } else {
            ""
        };
        println!("{}{mark}", sink.description);
    }
    0
}

/// Imports a settings file, then has the running Fader load it.
fn import(path: &Path, file: &str) -> i32 {
    let code = shared::import(path, file).print();
    if code == 0 {
        let _ = ipc::send(&util::socket_path(), "reload");
    }
    code
}
