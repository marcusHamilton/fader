//! Fetching and installing updates on Windows: WinHTTP (built into Windows,
//! uses the system's proxy settings) and swapping the exe in place.

use crate::core::update::Get;
use crate::win::util::{data_dir, wide};
use std::ffi::c_void;
use std::path::PathBuf;
use windows::Win32::Networking::WinHttp::*;

/// The read-only token for a private repository, if one is saved in
/// `%APPDATA%\Fader\update-token`. It's kept out of the settings file so an
/// export never carries it.
pub fn token() -> Option<String> {
    std::fs::read_to_string(data_dir().join("update-token")).ok()
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn last_error(what: &str) -> String {
    format!(
        "Couldn't reach GitHub ({what}: {})",
        windows::core::Error::from_win32().message()
    )
}

/// Splits `https://host/path` into its host and path. Only HTTPS is fetched.
fn split_https(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("Updates only come over HTTPS.")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains(['@', ':']) {
        return Err("The update address isn't valid.".into());
    }
    Ok((host.to_string(), path.to_string()))
}

/// One GET, following redirects itself so the token is only ever sent to the
/// host it was meant for (GitHub's API), never to the file host it redirects to.
pub fn fetch(g: &Get) -> Result<(u32, Vec<u8>), String> {
    let first_host = split_https(&g.url)?.0;
    let mut url = g.url.clone();
    for _ in 0..5 {
        let (host, path) = split_https(&url)?;
        let headers: Vec<(String, String)> = g
            .headers
            .iter()
            .filter(|(k, _)| host == first_host || !k.eq_ignore_ascii_case("Authorization"))
            .cloned()
            .collect();
        match get_once(&host, &path, &headers)? {
            Step::Done(status, body) => return Ok((status, body)),
            Step::Redirect(to) => {
                url = if to.starts_with('/') {
                    format!("https://{host}{to}")
                } else {
                    to
                }
            }
        }
    }
    Err("Too many redirects from GitHub.".into())
}

enum Step {
    Done(u32, Vec<u8>),
    Redirect(String),
}

fn get_once(host: &str, path: &str, headers: &[(String, String)]) -> Result<Step, String> {
    unsafe {
        let session = Handle(WinHttpOpen(
            windows::core::w!("Fader-updater"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(last_error("open"));
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 60_000);
        let host_w = wide(host);
        let connect = Handle(WinHttpConnect(
            session.0,
            windows::core::PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ));
        if connect.0.is_null() {
            return Err(last_error("connect"));
        }
        let path_w = wide(path);
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            windows::core::w!("GET"),
            windows::core::PCWSTR(path_w.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(last_error("request"));
        }
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        let _ = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&never),
        );
        let header_text: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        let header_w: Vec<u16> = header_text.encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&header_w), None, 0, 0, 0)
            .map_err(|e| format!("Couldn't reach GitHub: {}", e.message()))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("No answer from GitHub: {}", e.message()))?;

        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            windows::core::PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| e.message())?;

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut buf = vec![0u16; 4096];
            let mut len = (buf.len() * 2) as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                windows::core::PCWSTR::null(),
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut len,
                std::ptr::null_mut(),
            )
            .map_err(|e| e.message())?;
            let to = String::from_utf16_lossy(&buf[..(len / 2) as usize]);
            return Ok(Step::Redirect(to));
        }

        let mut body = Vec::new();
        loop {
            let mut avail = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| format!("The download stopped: {}", e.message()))?;
            if avail == 0 {
                break;
            }
            if body.len() + avail as usize > 64 * 1024 * 1024 {
                return Err("The download was far bigger than expected.".into());
            }
            let start = body.len();
            body.resize(start + avail as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            )
            .map_err(|e| format!("The download stopped: {}", e.message()))?;
            body.truncate(start + read as usize);
        }
        Ok(Step::Done(status, body))
    }
}

/// Puts the new exe in place. Windows lets a running exe be renamed but not
/// overwritten, so the running one steps aside as fader.old.exe, which the
/// new version deletes when it starts.
pub fn install(bytes: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("Can't tell where Fader is installed.")?;
    let new = dir.join("fader.new.exe");
    let old = dir.join("fader.old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::write(&new, bytes).map_err(|e| format!("Couldn't save the update: {e}"))?;
    if let Err(e) = std::fs::rename(&exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("Couldn't replace Fader: {e}"));
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        // Put the old one back so Fader still starts next time.
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Couldn't replace Fader: {e}"));
    }
    Ok(exe)
}

/// Removes the copy an update set aside.
pub fn clean_up_old() {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.to_path_buf()))
    {
        let _ = std::fs::remove_file(dir.join("fader.old.exe"));
    }
}

/// Keeps the Settings > Apps entry's version right for an installed copy.
pub fn note_version(version: &str) {
    use windows::Win32::System::Registry::*;
    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.to_path_buf()))
    else {
        return;
    };
    unsafe {
        let mut key = HKEY::default();
        let path =
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Fader");
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            path,
            Some(0),
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        )
        .is_err()
        {
            return;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            key,
            windows::core::w!("InstallLocation"),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut len),
        )
        .is_ok();
        let here = String::from_utf16_lossy(&buf[..(len as usize / 2)]);
        let here = here.trim_end_matches('\0');
        if ok && std::path::Path::new(here) == exe_dir {
            let v = wide(version);
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(
                key,
                windows::core::w!("DisplayVersion"),
                Some(0),
                REG_SZ,
                Some(bytes),
            );
        }
        let _ = RegCloseKey(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses() {
        assert_eq!(
            split_https("https://api.github.com/repos/a/b").unwrap(),
            ("api.github.com".into(), "/repos/a/b".into())
        );
        assert!(split_https("http://example.com/").is_err());
        assert!(split_https("https://user@example.com/").is_err());
    }
}
