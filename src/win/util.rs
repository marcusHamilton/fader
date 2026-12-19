use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Com::CoTaskMemFree;

/// A null-terminated UTF-16 copy of `s`, for passing to Windows.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pcwstr(w: &[u16]) -> PCWSTR {
    PCWSTR(w.as_ptr())
}

/// Reads and frees a string that Windows allocated for us.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: Windows handed over a NUL-terminated string allocated with the
    // COM allocator; it's read once and freed once, here.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        s
    }
}

/// `%APPDATA%\Fader`, made if missing.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("Fader");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// A `fader.toml` next to the exe wins (portable use), otherwise the one in
/// `%APPDATA%\Fader`.
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("fader.toml")))
    {
        if p.is_file() {
            return p;
        }
    }
    data_dir().join("fader.toml")
}

static LOG: Mutex<()> = Mutex::new(());

pub fn log(msg: impl AsRef<str>) {
    let _g = LOG.lock();
    let path = data_dir().join("fader.log");
    if fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = fs::rename(&path, data_dir().join("fader.old.log"));
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{secs}] {}", msg.as_ref());
    }
    if cfg!(debug_assertions) {
        eprintln!("{}", msg.as_ref());
    }
}
