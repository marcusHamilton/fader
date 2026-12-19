//! Fader's tray icon, drawn in code: three mixer faders at different heights.

use crate::win::gdi::Owned;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};

const KNOB: u32 = 0xFF_3D_C8_A8; // ARGB teal
const TRACK: u32 = 0xB0_3D_C8_A8; // the same teal, partly see-through

/// Each fader's position across the icon and its knob's height, as fractions.
const FADERS: [(f32, f32); 3] = [(0.25, 0.62), (0.5, 0.30), (0.75, 0.50)];

/// The tray icon at the size Windows wants, or an empty icon if GDI fails.
pub fn make_icon() -> HICON {
    // SAFETY: takes a constant and returns a number.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    icon_from_pixels(size, &pixels(size)).unwrap_or_default()
}

/// The icon as `size`×`size` ARGB pixels, top row first.
fn pixels(size: i32) -> Vec<u32> {
    let mut px = vec![0u32; (size * size) as usize];
    let s = size as f32;
    let track_w = (s / 16.0).max(1.0) as i32;
    let knob_w = (s * 0.22) as i32;
    let knob_h = (s * 0.16).max(3.0) as i32;
    let mut fill = |x0: i32, y0: i32, w: i32, h: i32, color: u32| {
        for y in y0.max(0)..(y0 + h).min(size) {
            for x in x0.max(0)..(x0 + w).min(size) {
                px[(y * size + x) as usize] = color;
            }
        }
    };
    for (across, knob_at) in FADERS {
        let cx = (s * across) as i32;
        let top = (s * 0.08) as i32;
        fill(
            cx - track_w / 2,
            top,
            track_w,
            (s * 0.92) as i32 - top,
            TRACK,
        );
        let ky = (s * knob_at) as i32;
        fill(cx - knob_w / 2, ky - knob_h / 2, knob_w, knob_h, KNOB);
    }
    px
}

fn icon_from_pixels(size: i32, px: &[u32]) -> Option<HICON> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: `bmi` describes a 32-bit top-down bitmap and `bits` is a valid
    // place for GDI to write the pixel pointer.
    let color: HBITMAP =
        unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    let color = Owned::from_handle(HGDIOBJ(color.0));
    if bits.is_null() || px.len() != (size * size) as usize {
        return None;
    }
    // SAFETY: GDI allocated `size * size` 32-bit pixels at `bits`, which is
    // exactly `px.len()`, and the two buffers can't overlap.
    unsafe { std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u32>(), px.len()) };

    // A 1-bit mask of zeros: every pixel's alpha comes from the colour bitmap.
    let row_bytes = (size + 15) / 16 * 2;
    let mask_bits = vec![0u8; (row_bytes * size) as usize];
    // SAFETY: `mask_bits` holds one word-aligned 1-bit row per line, as
    // CreateBitmap expects, and outlives the call.
    let mask = unsafe { CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr().cast())) };
    let mask = Owned::from_handle(HGDIOBJ(mask.0));
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: HBITMAP(mask.handle().0),
        hbmColor: HBITMAP(color.handle().0),
    };
    // SAFETY: both bitmaps are valid; Windows copies them into the icon, so
    // they're free to be deleted when `mask` and `color` drop.
    unsafe { CreateIconIndirect(&info) }.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_has_three_knobs_and_a_clear_background() {
        let size = 32;
        let px = pixels(size);
        assert_eq!(px[0], 0, "corners stay see-through");
        let knobs = px.iter().filter(|&&p| p == KNOB).count();
        assert!(knobs > 3 * 9, "three knobs of at least 3x3 pixels");
    }

    #[test]
    fn tiny_icons_stay_inside_their_pixels() {
        for size in 1..=20 {
            assert_eq!(pixels(size).len(), (size * size) as usize);
        }
    }
}
