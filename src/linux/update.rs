//! Fetching and installing updates on Linux: curl for HTTPS (on nearly every
//! system already) and an atomic swap of the program file.

use crate::core::update::{self, Request, Response};
use crate::linux::util;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

/// One GET, following redirects through `core::update::follow` so the token
/// is only ever sent to GitHub's API.
pub fn fetch(g: &Request) -> Result<(u32, Vec<u8>), String> {
    update::fetch_following(g, get_once)
}

/// A file in Fader's state folder, only readable by you, removed on drop.
struct PrivateFile(PathBuf);

impl PrivateFile {
    fn new(kind: &str) -> PrivateFile {
        let stamp = format!("{}-{:?}", std::process::id(), std::thread::current().id())
            .replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "");
        PrivateFile(util::state_dir().join(format!("{kind}-{stamp}")))
    }

    fn write(&self, text: &str) -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&self.0)?
            .write_all(text.as_bytes())
    }
}

impl Drop for PrivateFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One request with curl. Headers and any form go through private files so
/// tokens never show in the process list.
fn get_once(g: &Request) -> Result<Response, String> {
    let headers = PrivateFile::new("headers");
    let body = PrivateFile::new("download");
    let form = PrivateFile::new("form");
    let mut form_args: Vec<String> = Vec::new();
    if let Some(text) = &g.form {
        form.write(text).map_err(|e| e.to_string())?;
        form_args = vec!["--data-binary".into(), format!("@{}", form.0.display())];
    }
    let header_lines: String = g
        .headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\n"))
        .collect();
    headers.write(&header_lines).map_err(|e| e.to_string())?;
    let out = Command::new("curl")
        .args(["-sS", "--proto", "=https", "--max-time", "300"])
        .args(["--max-filesize", &update::MAX_DOWNLOAD.to_string()])
        .arg("-H")
        .arg(format!("@{}", headers.0.display()))
        .args(&form_args)
        .arg("-o")
        .arg(&body.0)
        .args(["-w", "%{http_code} %{redirect_url}"])
        .arg(&g.url)
        .output()
        .map_err(|e| format!("curl isn't available ({e}), so Fader can't go online."))?;
    if !out.status.success() {
        return Err(format!(
            "Couldn't reach {}: {}",
            g.url.split('/').nth(2).unwrap_or("the server"),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let (status, location) = parse_write_out(&String::from_utf8_lossy(&out.stdout));
    Ok(Response {
        status,
        body: std::fs::read(&body.0).unwrap_or_default(),
        location,
    })
}

/// curl's `-w "%{http_code} %{redirect_url}"` output.
fn parse_write_out(text: &str) -> (u32, Option<String>) {
    let mut parts = text.trim().splitn(2, ' ');
    let status = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let location = parts
        .next()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string);
    (status, location)
}

/// Puts the new program in place of the running one. The running copy keeps
/// working until it exits, because Linux keeps the old file open.
pub fn install(bytes: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("Can't tell where Fader is installed.")?;
    let new = dir.join(".fader.new");
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&new)?;
        file.write_all(bytes)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        // On disk before it takes the old one's place, so a power cut can't
        // leave an empty program behind.
        file.sync_all()?;
        drop(file);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_reports_status_and_where_it_was_sent() {
        assert_eq!(
            parse_write_out("302 https://files.example.com/x\n"),
            (302, Some("https://files.example.com/x".into()))
        );
        assert_eq!(parse_write_out("200 "), (200, None));
        assert_eq!(parse_write_out(""), (0, None));
    }
}
