//! Safe owners for the GDI objects the level popup and tray icon draw with.
//!
//! GDI hands out raw handles that must be deleted exactly once, and selected
//! objects must be put back before they are deleted. These types do both on
//! drop, so drawing code can't leak a brush or delete a selected pen.

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DRAW_TEXT_FORMAT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
    FONT_WEIGHT, HBRUSH, HDC, HGDIOBJ, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_NULL, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// A GDI object (brush, pen, font, bitmap) that is deleted when dropped.
pub struct Owned(HGDIOBJ);

impl Owned {
    /// A solid brush of `color` (0x00BBGGRR).
    pub fn brush(color: u32) -> Owned {
        // SAFETY: CreateSolidBrush takes a plain colour value and returns a
        // new handle (or null on failure), which this value then owns.
        let brush = unsafe { CreateSolidBrush(COLORREF(color)) };
        Owned(HGDIOBJ(brush.0))
    }

    /// A pen that draws nothing, so shapes are filled without an outline.
    pub fn no_pen() -> Owned {
        // SAFETY: plain values in, a new owned handle (or null) out.
        let pen = unsafe { CreatePen(PS_NULL, 0, COLORREF(0)) };
        Owned(HGDIOBJ(pen.0))
    }

    /// A Segoe UI font `height` pixels tall.
    pub fn font(height: i32, weight: FONT_WEIGHT) -> Owned {
        // SAFETY: the face name is a static, NUL-terminated wide string and
        // every other argument is a plain value. The handle is owned here.
        let font = unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                weight.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                FF_DONTCARE.0 as u32,
                windows::core::w!("Segoe UI"),
            )
        };
        Owned(HGDIOBJ(font.0))
    }

    /// Wraps a handle this code created and must delete.
    pub fn from_handle(handle: HGDIOBJ) -> Owned {
        Owned(handle)
    }

    pub fn handle(&self) -> HGDIOBJ {
        self.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.0.is_invalid() {
            return;
        }
        // SAFETY: the handle was created by GDI for this value alone and is
        // deleted only here. `Selected` guards borrow an `Owned`, so it can't
        // be dropped while still selected into a device context.
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}

/// An object selected into a device context; the previous one is put back
/// when this guard is dropped.
pub struct Selected<'a> {
    dc: &'a Canvas,
    previous: HGDIOBJ,
}

impl Drop for Selected<'_> {
    fn drop(&mut self) {
        // SAFETY: `previous` came from SelectObject on this same, still open
        // device context, so selecting it back is always valid.
        unsafe {
            SelectObject(self.dc.hdc, self.previous);
        }
    }
}

/// A window's device context for one WM_PAINT. Painting ends on drop.
pub struct Canvas {
    hwnd: HWND,
    hdc: HDC,
    paint: PAINTSTRUCT,
}

impl Canvas {
    /// Starts painting `hwnd`. Call only while handling WM_PAINT.
    pub fn begin(hwnd: HWND) -> Canvas {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: `paint` is a valid, writable PAINTSTRUCT that lives as long
        // as the Canvas, which passes it back to EndPaint on drop.
        let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
        // SAFETY: a valid device context and a plain value. Text is then
        // drawn without filling the space behind it.
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
        }
        Canvas { hwnd, hdc, paint }
    }

    /// The window's drawing area.
    pub fn bounds(&self) -> RECT {
        let mut rc = RECT::default();
        // SAFETY: `rc` is a valid, writable RECT for the call's duration.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        rc
    }

    /// Selects `object` until the returned guard is dropped.
    pub fn select<'a>(&'a self, object: &'a Owned) -> Selected<'a> {
        // SAFETY: both handles are valid for the guard's lifetime: the device
        // context lives as long as `self`, the object as long as `object`.
        let previous = unsafe { SelectObject(self.hdc, object.handle()) };
        Selected { dc: self, previous }
    }

    pub fn fill(&self, rect: &RECT, brush: &Owned) {
        // SAFETY: valid device context, rect and brush for the call.
        unsafe {
            FillRect(self.hdc, rect, HBRUSH(brush.handle().0));
        }
    }

    /// A filled rounded rectangle in the selected brush and pen.
    pub fn round_rect(&self, rect: &RECT, radius: i32) {
        // SAFETY: plain values and a valid device context.
        unsafe {
            let _ = RoundRect(
                self.hdc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                radius,
                radius,
            );
        }
    }

    /// One line of text, centred vertically in `rect`.
    pub fn text(&self, s: &str, rect: RECT, color: u32, align: DRAW_TEXT_FORMAT) {
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        let mut rect = rect;
        // SAFETY: `wide` and `rect` are valid and writable for the call, and
        // DrawTextW is given the slice's real length.
        unsafe {
            SetTextColor(self.hdc, COLORREF(color));
            DrawTextW(
                self.hdc,
                &mut wide,
                &mut rect,
                align | DT_SINGLELINE | DT_VCENTER,
            );
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: `paint` is the PAINTSTRUCT BeginPaint filled for this window.
        unsafe {
            let _ = EndPaint(self.hwnd, &self.paint);
        }
    }
}
