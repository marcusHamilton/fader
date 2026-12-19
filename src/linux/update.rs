//! Fetching and installing updates on Linux: curl for HTTPS (on nearly every
//! system already) and an atomic swap of the program file.

use crate::core::update::{self, Get};
use crate::linux::util;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

/// One GET, following redirects through `core::update::follow` so the token
/// is only ever sent to GitHub's API. Headers go through a private temporary
/// file so the token never shows in the process list.
pub fn fetch(g: &Get) -> Result<(u32, Vec<u8>), String> {
    let mut g = g.clone();
    for _ in 0..5 {
        match get_once(&g)? {
            (status, _, Some(location)) if (300..400).contains(&status) => {
                g = update::follow(&g, &location)?;
            }
            (status, body, _) => return Ok((status, body)),
        }
    }
    Err("Too many redirects from GitHub.".into())
}

fn get_once(g: &Get) -> Result<(u32, Vec<u8>, Option<String>), String> {
    let dir = util::state_dir();
    let stamp = format!("{}-{:?}", std::process::id(), std::thread::current().id())
        .replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "");
    let headers = dir.join(format!("headers-{stamp}"));
    let body = dir.join(format!("download-{stamp}"));
    let cleanup = || {
        let _ = std::fs::remove_file(&headers);
        let _ = std::fs::remove_file(&body);
    };
    let write_headers = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&headers)?;
        for (k, v) in &g.headers {
            writeln!(f, "{k}: {v}")?;
        }
        Ok(())
    };
    if let Err(e) = write_headers() {
        cleanup();
        return Err(e.to_string());
    }
    let out = Command::new("curl")
        .args(["-sS", "--proto", "=https", "--max-time", "300"])
        .args(["--max-filesize", &update::MAX_DOWNLOAD.to_string()])
        .arg("-H")
        .arg(format!("@{}", headers.display()))
        .arg("-o")
        .arg(&body)
        .args(["-w", "%{http_code} %{redirect_url}"])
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
            let w = String::from_utf8_lossy(&o.stdout).to_string();
            let mut parts = w.trim().splitn(2, ' ');
            let status = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let location = parts
                .next()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string);
            Ok((status, std::fs::read(&body).unwrap_or_default(), location))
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
