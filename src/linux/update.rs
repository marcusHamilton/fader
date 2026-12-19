//! Fetching and installing updates on Linux: curl for HTTPS (on nearly every
//! system already) and an atomic swap of the program file.

use crate::core::update::Get;
use crate::linux::util;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

/// The read-only token for a private repository, if one is saved in
/// `~/.config/fader/update-token`. It's kept out of the settings file so an
/// export never carries it.
pub fn token() -> Option<String> {
    std::fs::read_to_string(util::config_dir().join("update-token")).ok()
}

/// One GET. Headers go through a private temporary file so the token never
/// shows in the process list, and curl doesn't pass it on when GitHub
/// redirects the download to its file host.
pub fn fetch(g: &Get) -> Result<(u32, Vec<u8>), String> {
    let dir = util::state_dir();
    let stamp = format!("{}-{:?}", std::process::id(), std::thread::current().id())
        .replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "");
    let headers = dir.join(format!("headers-{stamp}"));
    let body = dir.join(format!("download-{stamp}"));
    let cleanup = || {
        let _ = std::fs::remove_file(&headers);
        let _ = std::fs::remove_file(&body);
    };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&headers)
        .map_err(|e| e.to_string())?;
    for (k, v) in &g.headers {
        writeln!(f, "{k}: {v}").map_err(|e| e.to_string())?;
    }
    drop(f);
    let out = Command::new("curl")
        .args(["-sS", "-L", "--proto", "=https", "--max-time", "300", "-H"])
        .arg(format!("@{}", headers.display()))
        .arg("-o")
        .arg(&body)
        .args(["-w", "%{http_code}"])
        .arg(&g.url)
        .output();
    let result = match out {
        Err(e) => Err(format!(
            "curl isn't available ({e}), so Fader can't check for updates."
        )),
        Ok(o) if !o.status.success() => Err(format!(
            "Couldn't reach GitHub: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Ok(o) => {
            let status = String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse()
                .unwrap_or(0);
            Ok((status, std::fs::read(&body).unwrap_or_default()))
        }
    };
    cleanup();
    result
}

/// Puts the new program in place of the running one. The running copy keeps
/// working until it exits, because Linux keeps the old file open.
pub fn install(bytes: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("Can't tell where Fader is installed.")?;
    let new = dir.join(".fader.new");
    let write = || -> std::io::Result<()> {
        std::fs::write(&new, bytes)?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&new, &exe)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!(
            "Couldn't replace {} ({e}). Update it the way you installed it.",
            exe.display()
        )
    })?;
    Ok(exe)
}

/// Starts the new version; it waits for this one to exit first.
pub fn restart(exe: &PathBuf, open_window: bool) {
    let mut c = Command::new(exe);
    c.arg("--updated");
    if !open_window {
        c.arg("--background");
    }
    let _ = c
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
