//! Reading and writing string values under HKEY_CURRENT_USER.

use crate::win::util::wide;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, REG_SAM_FLAGS, REG_SZ,
};

/// Room for a value read back, in UTF-16 units; well past any path.
const VALUE_ROOM: usize = 1024;

/// An open key under HKEY_CURRENT_USER, closed on drop.
pub struct Key(HKEY);

impl Key {
    /// Opens `path` with `access`, or None if it doesn't exist or is refused.
    pub fn open(path: PCWSTR, access: REG_SAM_FLAGS) -> Option<Key> {
        let mut key = HKEY::default();
        // SAFETY: `path` is a NUL-terminated wide string and `key` a writable
        // local, which this value then owns.
        let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, Some(0), access, &mut key) };
        opened.is_ok().then_some(Key(key))
    }

    pub fn has(&self, name: PCWSTR) -> bool {
        // SAFETY: an open key and a NUL-terminated name; nothing is read back.
        unsafe { RegQueryValueExW(self.0, name, None, None, None, None) }.is_ok()
    }

    /// A string value, without its final NUL.
    pub fn string(&self, name: PCWSTR) -> Option<String> {
        let mut units = vec![0u16; VALUE_ROOM];
        let mut bytes = (units.len() * 2) as u32;
        // SAFETY: `units` is writable for `bytes` bytes and Windows writes no
        // more than that, reporting how much it wrote.
        unsafe {
            RegQueryValueExW(
                self.0,
                name,
                None,
                None,
                Some(units.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        }
        .ok()
        .ok()?;
        // Only trust `bytes` after success: on failure it can be the size the
        // value would need, which is bigger than the buffer.
        let len = (bytes as usize / 2).min(units.len());
        Some(
            String::from_utf16_lossy(&units[..len])
                .trim_end_matches('\0')
                .to_string(),
        )
    }

    pub fn set_string(&self, name: PCWSTR, value: &str) {
        let bytes: Vec<u8> = wide(value).iter().flat_map(|u| u.to_le_bytes()).collect();
        // SAFETY: an open key, a NUL-terminated name, and the string's bytes
        // (with its final NUL) as REG_SZ wants them.
        unsafe {
            let _ = RegSetValueExW(self.0, name, Some(0), REG_SZ, Some(&bytes));
        }
    }

    pub fn delete(&self, name: PCWSTR) {
        // SAFETY: an open key and a NUL-terminated name.
        unsafe {
            let _ = RegDeleteValueW(self.0, name);
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened for this value and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
