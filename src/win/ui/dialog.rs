//! The Windows "open file" and "save as" boxes.

use crate::win::util::{pcwstr, wide};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OPENFILENAMEW,
};

/// Room for the chosen path, in UTF-16 units; well past MAX_PATH.
const PATH_ROOM: usize = 1024;

/// Lets you pick an app's exe to add to a group.
pub fn choose_exe(owner: HWND) -> Option<String> {
    file_dialog(
        owner,
        "Apps (*.exe)\0*.exe\0",
        "Choose an app for this group",
        None,
    )
}

/// The "open file" box, or with `save_as` the "save as" box starting at that
/// name. `filter` is Windows' list of NUL-separated name and pattern pairs.
pub fn file_dialog(
    owner: HWND,
    filter: &str,
    title: &str,
    save_as: Option<&str>,
) -> Option<String> {
    let filter = wide(filter);
    let title = wide(title);
    let extension = wide("toml");
    let mut path = starting_path(save_as);
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: pcwstr(&filter),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: pcwstr(&title),
        lpstrDefExt: if save_as.is_some() {
            pcwstr(&extension)
        } else {
            PCWSTR::null()
        },
        Flags: OFN_NOCHANGEDIR
            | if save_as.is_some() {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // SAFETY: every pointer in `ofn` points into a buffer above that outlives
    // the call, and nMaxFile is the real length of `path`.
    let chosen = unsafe {
        if save_as.is_some() {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    chosen.as_bool().then(|| until_nul(&path))
}

/// A path buffer holding `name`, cut to fit with room for the final NUL.
fn starting_path(name: Option<&str>) -> Vec<u16> {
    let mut path = vec![0u16; PATH_ROOM];
    let name = name.unwrap_or("").encode_utf16().take(PATH_ROOM - 1);
    for (slot, unit) in path.iter_mut().zip(name) {
        *slot = unit;
    }
    path
}

fn until_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}
