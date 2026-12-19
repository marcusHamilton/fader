//! The command line. The commands both platforms share live in core::cli;
//! this adds the ones that talk to the running Fader through its socket.

use super::*;
use crate::core::cli as shared;
use crate::core::config::Config;

fn say(s: shared::Said) -> i32 {
    println!("{}", s.text);
    s.code
}

fn settings_repo() -> String {
    std::fs::read_to_string(util::config_path())
        .ok()
        .and_then(|t| Config::parse(&t).ok())
        .map(|c| c.updates.repo)
        .unwrap_or_default()
}

pub(super) fn cli(args: &[String]) -> i32 {
    let sock = util::socket_path();
    let path = util::config_path();
    match args[0].as_str() {
        "do" | "open" | "quit" | "reload" => {
            if args[0] == "do" && args.len() < 2 {
                println!("Say what to do, e.g. fader do \"up Everything\"");
                return 2;
            }
            match ipc::send(&sock, &args.join(" ")) {
                Ok(a) if a.starts_with("error") => {
                    println!("{a}");
                    1
                }
                Ok(a) => {
                    if args[0] == "do" {
                        println!("{a}");
                    }
                    0
                }
                Err(_) if args[0] == "open" => run(Vec::new()),
                Err(_) => {
                    println!("Fader isn't running. Start it with: fader");
                    1
                }
            }
        }
        "--devices" => {
            let default = pulse::default_sink();
            match pulse::try_sinks() {
                Ok(sinks) => {
                    for s in sinks {
                        let mark = if Some(&s.name) == default.as_ref() {
                            "  (default)"
                        } else {
                            ""
                        };
                        println!("{}{mark}", s.description);
                    }
                    0
                }
                Err(e) => {
                    println!("{e}");
                    1
                }
            }
        }
        "--apps" => {
            let (s, _) = SettingsFile::open(path);
            match pulse::try_streams() {
                Ok(list) => say(shared::apps(&s.config, &App::playing(&list))),
                Err(e) => {
                    println!("{e}");
                    1
                }
            }
        }
        "--check" => {
            let file = args.get(1).map(PathBuf::from).unwrap_or(path);
            say(shared::check(&file))
        }
        "--export" | "--import" => {
            let Some(file) = args.get(1) else {
                println!("Give a file, e.g. fader {} fader-settings.toml", args[0]);
                return 2;
            };
            if args[0] == "--export" {
                return say(shared::export(&path, file));
            }
            let code = say(shared::import(&path, file));
            if code == 0 {
                let _ = ipc::send(&sock, "reload");
            }
            code
        }
        "--check-update" => say(shared::check_update(
            &linux_update::fetch,
            &settings_repo(),
            update::read_token(&util::config_dir()),
        )),
        other => {
            let lines = [
                ("fader", "start in the background and open the window"),
                (
                    "fader --background",
                    "start without the window (used at log in)",
                ),
                ("fader open", "open the window of the running Fader"),
                (
                    "fader do \"ACTIONS\"",
                    "e.g. fader do \"up Everything; down Discord\"",
                ),
                ("fader reload | quit", "reload the settings, or stop Fader"),
            ];
            println!("{}", shared::help(&lines, &path));
            println!("\nOn Wayland, bind keys to `fader do \"...\"` in your desktop's keyboard shortcuts.");
            shared::help_code(other)
        }
    }
}
