//! Asking a headset's dongle whether the headset is on, through hidraw.
//! Most systems let only root open hidraw devices; SETUP.md has the one
//! udev rule that lets you.

use crate::core::headset::{Dongle, Model};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// Linux's O_NONBLOCK, so a read with nothing waiting returns at once.
const O_NONBLOCK: i32 = 0o4000;
/// How long to wait for the reply to one question.
const ANSWER_WAIT: Duration = Duration::from_millis(500);

/// Finds the model's dongle among the hidraw devices and opens it.
pub fn open(model: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
    let Some(node) = find(model) else {
        return Ok(None);
    };
    match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(&node)
    {
        Ok(file) => Ok(Some(Box::new(Hidraw(file)))),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(format!(
            "Linux doesn't let Fader read {} (permission denied). SETUP.md has the udev rule that allows it.",
            node.display()
        )),
        Err(e) => Err(format!("couldn't open {}: {e}", node.display())),
    }
}

/// The /dev/hidraw node for the model's interface and usage, if plugged in.
fn find(model: &Model) -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = fs::read_dir("/sys/class/hidraw")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    nodes.sort();
    nodes
        .into_iter()
        .find(|n| matches(model, n))
        .and_then(|n| Some(Path::new("/dev").join(n.file_name()?)))
}

fn matches(model: &Model, node: &Path) -> bool {
    let device = node.join("device");
    let Ok(uevent) = fs::read_to_string(device.join("uevent")) else {
        return false;
    };
    // HID_ID=0003:00001038:00002232, for bus, vendor and product.
    let ids = uevent
        .lines()
        .find_map(|l| l.strip_prefix("HID_ID="))
        .map(|id| id.split(':').collect::<Vec<_>>());
    let Some([_, vendor, product]) = ids.as_deref() else {
        return false;
    };
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    if hex(vendor) != Some(u32::from(model.vendor))
        || !model
            .products
            .iter()
            .any(|p| hex(product) == Some(u32::from(*p)))
    {
        return false;
    }
    // The USB interface is the HID device's parent.
    let interface = fs::read_to_string(device.join("../bInterfaceNumber"))
        .ok()
        .and_then(|s| u8::from_str_radix(s.trim(), 16).ok());
    if interface != Some(model.interface) {
        return false;
    }
    fs::read(device.join("report_descriptor"))
        .is_ok_and(|d| has_usage(&d, model.usage_page, model.usage))
}

/// Whether a report descriptor opens a collection with this usage page
/// and usage, as the dongle's status interface does.
pub fn has_usage(descriptor: &[u8], page: u16, usage: u16) -> bool {
    let mut current_page = None;
    let mut i = 0;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        if prefix == 0xfe {
            // A long item: its size is in the next byte, then its tag.
            let Some(&len) = descriptor.get(i + 1) else {
                return false;
            };
            i += 3 + len as usize;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            n => n as usize,
        };
        let Some(data) = descriptor.get(i + 1..i + 1 + size) else {
            return false;
        };
        let value = data
            .iter()
            .rev()
            .fold(0u32, |v, b| (v << 8) | u32::from(*b));
        match prefix & 0xfc {
            // Usage Page
            0x04 => current_page = Some(value),
            // Usage, on the page set before it (or its own, when four bytes long)
            0x08 => {
                let (p, u) = if size == 4 {
                    (Some(value >> 16), value & 0xffff)
                } else {
                    (current_page, value)
                };
                if p == Some(u32::from(page)) && u == u32::from(usage) {
                    return true;
                }
            }
            _ => {}
        }
        i += 1 + size;
    }
    false
}

struct Hidraw(File);

impl Dongle for Hidraw {
    fn ask(&mut self, model: &Model) -> Result<Option<Vec<u8>>, String> {
        let mut buf = vec![0u8; model.report_len + 1];
        // Drops replies nobody read, so the next one answers this question.
        while self.read_now(&mut buf)?.is_some() {}
        let mut question = vec![0u8; model.report_len + 1];
        // Report id 0, which hidraw leaves off for a device without ids.
        question[1..=model.request.len()].copy_from_slice(model.request);
        self.0
            .write_all(&question)
            .map_err(|e| format!("couldn't ask the dongle: {e}"))?;
        let until = Instant::now() + ANSWER_WAIT;
        let mut other = None;
        while Instant::now() < until {
            match self.read_now(&mut buf)? {
                Some(n) if (model.read)(&buf[..n]).is_some() => return Ok(Some(buf[..n].to_vec())),
                // Something else the dongle had to say; kept for the log in
                // case nothing better comes.
                Some(n) => other = Some(buf[..n].to_vec()),
                None => thread::sleep(Duration::from_millis(20)),
            }
        }
        Ok(other)
    }
}

impl Hidraw {
    fn read_now(&mut self, buf: &mut [u8]) -> Result<Option<usize>, String> {
        match self.0.read(buf) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(format!("couldn't read the dongle: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_vendor_usage_in_a_report_descriptor() {
        // Usage Page (0xffc0), Usage (0x01), Collection (Application) ...
        let d = [0x06, 0xc0, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x15, 0x00, 0xc0];
        assert!(has_usage(&d, 0xffc0, 0x01));
        assert!(!has_usage(&d, 0xff00, 0x01));
        // Consumer controls on another interface.
        let c = [0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0xc0];
        assert!(!has_usage(&c, 0xffc0, 0x01));
        assert!(!has_usage(&[0x06, 0xc0], 0xffc0, 0x01), "cut short");
        // A long item before it is stepped over whole.
        let mut long = vec![0xfe, 0x02, 0x10, 0x09, 0x01];
        long.extend_from_slice(&d);
        assert!(has_usage(&long, 0xffc0, 0x01));
    }
}
