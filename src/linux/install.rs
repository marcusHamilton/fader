//! Installing Fader into your own folders: the program, its app menu
//! entry and its icon. No password is needed, and because the program sits
//! in a folder you own, updates can still replace it.

use crate::core::install::{menu_entry, Places};
use crate::core::settings::write_whole_with_mode;
use crate::linux::util;
use std::path::{Path, PathBuf};

/// The icon, built into the program so nothing else has to be downloaded.
const ICON: &[u8] = include_bytes!("../../docs/icon.png");

/// Where an installed Fader's files go, for this user.
pub fn places() -> Places {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    Places::new(&home, data_home.as_deref())
}

/// Whether this copy should offer to install itself: it isn't the
/// installed one, and isn't kept portable with a `fader.toml` beside it.
pub fn should_offer() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let portable = exe.parent().is_some_and(|d| d.join("fader.toml").is_file());
    !portable && !places().is_installed(&exe)
}

/// Copies this program into place and writes its menu entry and icon.
/// Start at login, when it's on, is pointed at the installed copy.
/// Returns the installed program.
pub fn install() -> Result<PathBuf, String> {
    let p = places();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !p.is_installed(&exe) {
        let bytes =
            std::fs::read(&exe).map_err(|e| format!("Couldn't read {}: {e}", exe.display()))?;
        write(&p.program, &bytes, Some(0o755))?;
    }
    write(&p.icon, ICON, None)?;
    write(
        &p.entry,
        menu_entry(&p.program.display().to_string()).as_bytes(),
        None,
    )?;
    if util::startup_enabled() {
        util::write_autostart(&p.program);
    }
    // Some desktops read the menu again only when told to. Missing tools
    // are fine: KDE and GNOME notice the new entry by themselves.
    util::spawn_quiet(
        "update-desktop-database",
        &[&p.entry
            .parent()
            .map(|d| d.display().to_string())
            .unwrap_or_default()],
    );
    util::log(format!("Installed to {}", p.program.display()));
    Ok(p.program)
}

/// Takes out the installed program, its menu entry, icon and start at
/// login. Settings stay.
pub fn uninstall() -> Result<(), String> {
    let p = places();
    for file in [&p.entry, &p.icon, &p.program] {
        match std::fs::remove_file(file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Couldn't remove {}: {e}", file.display())),
        }
    }
    util::set_startup(false);
    Ok(())
}

fn write(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    }
    write_whole_with_mode(path, bytes, mode)
        .map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

/// Starts the installed copy, which waits for this one to exit.
pub fn start_installed(program: &Path) {
    let _ = std::process::Command::new(program)
        .arg("--installed")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
