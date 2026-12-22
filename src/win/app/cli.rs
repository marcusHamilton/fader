//! The command line, for checking a setup from a terminal. The commands both
//! platforms share live in core::cli; this adds the Windows-only ones.

use super::*;
use crate::core::cli as shared;
use crate::core::config::Config;

const HELP: [(&str, &str); 5] = [
    ("fader", "open the window; Fader keeps running in the tray"),
    (
        "fader --background",
        "run in the tray without opening the window (used at sign-in)",
    ),
    ("fader --quit", "close the running Fader"),
    (
        "fader --check-mirror",
        "try opening the dual output devices",
    ),
    ("fader --key KEYS", "show how Fader reads a hotkey"),
];

pub(super) fn cli(args: &[String]) -> i32 {
    // SAFETY: plain Win32/COM setup calls for this thread, no pointers passed.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    println!();
    let path = config_path();
    let file_arg = args.get(1).map(String::as_str);
    match args[0].as_str() {
        "--devices" => with_audio(list_devices),
        "--apps" => with_audio(|devices| {
            let list = audio::sessions(devices, &mut NameCache::default());
            shared::apps(&settings_config(), &App::playing(&list, &[])).print()
        }),
        "--check" => shared::check(&file_arg.map_or(path, PathBuf::from)).print(),
        "--check-mirror" => with_audio(check_mirror),
        "--export" => match file_arg {
            Some(file) => shared::export(&path, file).print(),
            None => shared::needs_file("--export").print(),
        },
        "--import" => match file_arg {
            Some(file) => import(&path, file),
            None => shared::needs_file("--import").print(),
        },
        "--check-update" => shared::check_update(
            &win_update::fetch,
            &settings_config().updates.repo,
            update::read_token(&data_dir()),
        )
        .print(),
        "--quit" => {
            // Used by the installer and uninstaller to close a running Fader.
            if instance::close_running_copy() {
                println!("Fader is closing.");
            } else {
                println!("Fader isn't running.");
            }
            0
        }
        "--key" => {
            for keys in &args[1..] {
                match Hotkey::parse(keys) {
                    Ok(hotkey) => println!("{keys} -> {hotkey}"),
                    Err(e) => println!("{keys}: {e}"),
                }
            }
            0
        }
        other => shared::other(other, &HELP, &path).print(),
    }
}

fn settings_config() -> Config {
    SettingsFile::open(config_path()).0.config
}

fn import(path: &Path, file: &str) -> i32 {
    let code = shared::import(path, file).print();
    if code == 0 {
        println!("If Fader is running, pick Reload settings from its tray menu.");
    }
    code
}

/// Runs `command` with Windows' list of audio devices, or says it's missing.
fn with_audio(command: impl FnOnce(&IMMDeviceEnumerator) -> i32) -> i32 {
    match audio::enumerator() {
        Ok(devices) => command(&devices),
        Err(_) => {
            println!("Windows audio isn't available.");
            1
        }
    }
}

fn list_devices(devices: &IMMDeviceEnumerator) -> i32 {
    let default = audio::default_output_id(devices);
    for (device, _) in audio::outputs(devices).unwrap_or_default() {
        let mark = if Some(&device.id) == default.as_ref() {
            "  (default)"
        } else {
            ""
        };
        println!("{}{mark}", device.name);
    }
    0
}

/// Opens both dual output devices the way the copy would, and says how it went.
fn check_mirror(devices: &IMMDeviceEnumerator) -> i32 {
    let config = settings_config();
    let outputs: Vec<DeviceInfo> = audio::outputs(devices)
        .unwrap_or_default()
        .into_iter()
        .map(|(d, _)| d)
        .collect();
    let default = audio::default_output_id(devices);
    let from = pick_device(&outputs, &config.mirror.from, default.as_deref());
    let to = pick_device(&outputs, &config.mirror.to, default.as_deref());
    let (from, to) = match (from, to) {
        (Some(from), Some(to)) => (from, to),
        _ => {
            println!(
                "Couldn't find both devices (from \"{}\", to \"{}\"). Run fader --devices.",
                config.mirror.from, config.mirror.to
            );
            return 1;
        }
    };
    if from.id == to.id {
        println!("mirror.from and mirror.to both point at {}.", to.name);
        return 1;
    }
    match mirror::probe(&from.id, &to.id) {
        Ok(how) => {
            println!("Dual output can copy {} to {}: {how}", from.name, to.name);
            0
        }
        Err(e) => {
            println!(
                "Dual output from {} to {} won't work: {e}",
                from.name, to.name
            );
            1
        }
    }
}
