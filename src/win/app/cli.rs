//! The command line, for checking a setup from a terminal. The commands both
//! platforms share live in core::cli; this adds the Windows-only ones.

use super::*;
use crate::core::cli as shared;
use crate::core::config::Config;

fn say(s: shared::Said) -> i32 {
    println!("{}", s.text);
    s.code
}

fn settings_config() -> Config {
    SettingsFile::open(config_path()).0.config
}

pub(super) fn cli(args: &[String]) -> i32 {
    // SAFETY: plain Win32/COM setup calls for this thread, no pointers passed.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    println!();
    let path = config_path();
    match args[0].as_str() {
        "--devices" => {
            let Ok(en) = audio::enumerator() else {
                println!("Windows audio isn't available.");
                return 1;
            };
            let default = audio::default_output_id(&en);
            for (d, _) in audio::outputs(&en).unwrap_or_default() {
                let mark = if Some(&d.id) == default.as_ref() {
                    "  (default)"
                } else {
                    ""
                };
                println!("{}{mark}", d.name);
            }
            0
        }
        "--apps" => {
            let Ok(en) = audio::enumerator() else {
                println!("Windows audio isn't available.");
                return 1;
            };
            let list = audio::sessions(&en, &mut NameCache::default());
            say(shared::apps(&settings_config(), &App::playing(&list)))
        }
        "--check" => {
            let file = args.get(1).map(PathBuf::from).unwrap_or(path);
            say(shared::check(&file))
        }
        "--check-mirror" => {
            let Ok(en) = audio::enumerator() else {
                println!("Windows audio isn't available.");
                return 1;
            };
            let config = settings_config();
            let devs: Vec<DeviceInfo> = audio::outputs(&en)
                .unwrap_or_default()
                .into_iter()
                .map(|(d, _)| d)
                .collect();
            let default = audio::default_output_id(&en);
            let from = pick_device(&devs, &config.mirror.from, default.as_deref());
            let to = pick_device(&devs, &config.mirror.to, default.as_deref());
            match (from, to) {
                (Some(f), Some(t)) if f.id != t.id => match mirror::probe(&f.id, &t.id) {
                    Ok(s) => {
                        println!("Dual output can copy {} to {}: {s}", f.name, t.name);
                        0
                    }
                    Err(e) => {
                        println!("Dual output from {} to {} won't work: {e}", f.name, t.name);
                        1
                    }
                },
                (Some(_), Some(t)) => {
                    println!("mirror.from and mirror.to both point at {}.", t.name);
                    1
                }
                _ => {
                    println!(
                        "Couldn't find both devices (from \"{}\", to \"{}\"). Run fader --devices.",
                        config.mirror.from, config.mirror.to
                    );
                    1
                }
            }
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
                println!("If Fader is running, pick Reload settings from its tray menu.");
            }
            code
        }
        "--check-update" => say(shared::check_update(
            &win_update::fetch,
            &settings_config().updates.repo,
            update::read_token(&data_dir()),
        )),
        "--quit" => {
            // Used by the installer and uninstaller to close a running Fader.
            // SAFETY: finds and posts to a window by class name; no pointers kept.
            match unsafe { FindWindowW(w!("FaderMain"), None) } {
                Ok(h) => {
                    // SAFETY: a window handle just found; the message carries no pointers.
                    let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    println!("Fader is closing.");
                }
                Err(_) => println!("Fader isn't running."),
            }
            0
        }
        "--key" => {
            for k in &args[1..] {
                match Hotkey::parse(k) {
                    Ok(h) => println!("{k} -> {h}"),
                    Err(e) => println!("{k}: {e}"),
                }
            }
            0
        }
        other => {
            let lines = [
                ("fader", "run in the tray"),
                ("fader --quit", "close the running Fader"),
                (
                    "fader --check-mirror",
                    "try opening the dual output devices",
                ),
                ("fader --key KEYS", "show how Fader reads a hotkey"),
            ];
            println!("{}", shared::help(&lines, &path));
            shared::help_code(other)
        }
    }
}
