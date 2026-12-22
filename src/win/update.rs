//! Fetching and installing updates on Windows: WinHTTP (built into Windows,
//! uses the system's proxy settings) and swapping the exe in place.

use crate::core::update::{self, Request, Response, MAX_DOWNLOAD};
use crate::win::registry::Key;
use crate::win::util::wide;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Registry::{KEY_QUERY_VALUE, KEY_SET_VALUE};

/// Timeouts in ms: name lookup, connect, send, and each receive.
const TIMEOUTS_MS: (i32, i32, i32, i32) = (10_000, 10_000, 30_000, 60_000);
/// Room for a redirect's Location header, in UTF-16 units.
const LOCATION_ROOM: usize = 4096;
const UNINSTALL_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Fader");

/// One GET, following redirects through `core::update::follow` so the token
/// is only ever sent to GitHub's API, never to the file host it redirects to.
pub fn fetch(g: &Request) -> Result<(u32, Vec<u8>), String> {
    update::fetch_following(g, get_once)
}

fn get_once(g: &Request) -> Result<Response, String> {
    let (host, path) = split_https(&g.url)?;
    let session = Handle::session()?;
    let connection = session.connect(&host)?;
    let request = connection.request(&path, g.form.is_some())?;
    request.send(&host, &g.headers, g.form.as_deref())?;
    let status = request.status()?;
    let location = if is_redirect(status) {
        Some(request.location()?)
    } else {
        None
    };
    let body = if location.is_some() {
        Vec::new()
    } else {
        request.body()?
    };
    Ok(Response {
        status,
        body,
        location,
    })
}

fn is_redirect(status: u32) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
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

fn last_error(what: &str) -> String {
    format!(
        "Couldn't connect ({what}: {})",
        windows::core::Error::from_thread().message()
    )
}

/// A WinHTTP session, connection or request, closed on drop. Each one is
/// made from the one before and dropped before it, as WinHTTP requires.
struct Handle(*mut c_void);

impl Handle {
    fn checked(raw: *mut c_void, what: &str) -> Result<Handle, String> {
        if raw.is_null() {
            Err(last_error(what))
        } else {
            Ok(Handle(raw))
        }
    }

    fn session() -> Result<Handle, String> {
        // SAFETY: static strings and plain values; the new handle is owned.
        let raw = unsafe {
            WinHttpOpen(
                w!("Fader-updater"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
        let session = Handle::checked(raw, "open")?;
        let (resolve, connect, send, receive) = TIMEOUTS_MS;
        // SAFETY: a live session handle and plain values.
        unsafe {
            let _ = WinHttpSetTimeouts(session.0, resolve, connect, send, receive);
        }
        Ok(session)
    }

    fn connect(&self, host: &str) -> Result<Handle, String> {
        let host = wide(host);
        // SAFETY: a live session and a NUL-terminated host alive for the call.
        let raw = unsafe {
            WinHttpConnect(
                self.0,
                PCWSTR(host.as_ptr()),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            )
        };
        Handle::checked(raw, "connect")
    }

    /// An HTTPS GET (or POST) for `path` that never follows redirects by itself.
    fn request(&self, path: &str, post: bool) -> Result<Handle, String> {
        let path = wide(path);
        let verb = if post { w!("POST") } else { w!("GET") };
        // SAFETY: a live connection and NUL-terminated strings alive for the
        // call; null accept types mean "anything".
        let raw = unsafe {
            WinHttpOpenRequest(
                self.0,
                verb,
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        let request = Handle::checked(raw, "request")?;
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        // SAFETY: a live request and a local option value of the right size.
        unsafe {
            let _ = WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&never),
            );
        }
        Ok(request)
    }

    fn send(
        &self,
        host: &str,
        headers: &[(String, String)],
        form: Option<&str>,
    ) -> Result<(), String> {
        let mut text: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        if form.is_some() {
            text.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        let body = form.unwrap_or("").as_bytes();
        let body_ptr = (!body.is_empty()).then_some(body.as_ptr().cast::<c_void>());
        let len = body.len() as u32;
        // SAFETY: a live request; the header slice carries its own length and
        // lives through the call (WinHTTP copies it); the body is `len` bytes
        // that stay alive until the request has been sent and answered.
        unsafe {
            WinHttpSendRequest(self.0, Some(&units), body_ptr, len, len, 0)
                .map_err(|e| format!("Couldn't reach {host}: {}", e.message()))?;
            WinHttpReceiveResponse(self.0, std::ptr::null_mut())
                .map_err(|e| format!("No answer from {host}: {}", e.message()))
        }
    }

    fn status(&self) -> Result<u32, String> {
        let mut status = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        // SAFETY: `status` is a writable u32 and `len` says so.
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status as *mut u32).cast()),
                &mut len,
                std::ptr::null_mut(),
            )
        }
        .map_err(|e| e.message())?;
        Ok(status)
    }

    fn location(&self) -> Result<String, String> {
        let mut units = vec![0u16; LOCATION_ROOM];
        let mut bytes = (units.len() * 2) as u32;
        // SAFETY: `units` is writable for `bytes` bytes and WinHTTP writes no
        // more, reporting how many it wrote.
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(units.as_mut_ptr().cast()),
                &mut bytes,
                std::ptr::null_mut(),
            )
        }
        .map_err(|e| e.message())?;
        let len = (bytes as usize / 2).min(units.len());
        Ok(String::from_utf16_lossy(&units[..len]))
    }

    /// The whole response body, refusing anything over MAX_DOWNLOAD.
    fn body(&self) -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        loop {
            let mut waiting = 0u32;
            // SAFETY: a live request and a writable local.
            unsafe { WinHttpQueryDataAvailable(self.0, &mut waiting) }
                .map_err(|e| format!("The download stopped: {}", e.message()))?;
            if waiting == 0 {
                return Ok(body);
            }
            if (body.len() + waiting as usize) as u64 > MAX_DOWNLOAD {
                return Err("The download was far bigger than expected.".into());
            }
            let start = body.len();
            body.resize(start + waiting as usize, 0);
            let mut read = 0u32;
            // SAFETY: `body[start..]` has exactly `waiting` writable bytes and
            // WinHTTP reads no more than that, reporting how many it read.
            unsafe {
                WinHttpReadData(
                    self.0,
                    body[start..].as_mut_ptr().cast(),
                    waiting,
                    &mut read,
                )
            }
            .map_err(|e| format!("The download stopped: {}", e.message()))?;
            body.truncate(start + read as usize);
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle WinHTTP gave this value, closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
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
    crate::core::settings::write_whole(&new, bytes)
        .map_err(|e| format!("Couldn't save the update: {e}"))?;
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
    if let Some(dir) = exe_dir() {
        let _ = std::fs::remove_file(dir.join("fader.old.exe"));
    }
}

/// Keeps the Settings > Apps entry's version right for an installed copy.
/// A portable copy elsewhere leaves the installed one's entry alone.
pub fn note_version(version: &str) {
    let Some(here) = exe_dir() else {
        return;
    };
    let Some(key) = Key::open(UNINSTALL_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE) else {
        return;
    };
    let installed_here = key
        .string(w!("InstallLocation"))
        .is_some_and(|location| Path::new(&location) == here);
    if installed_here {
        key.set_string(w!("DisplayVersion"), version);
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
