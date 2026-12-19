//! Draws a `core::view` layout with Direct2D and DirectWrite, and measures
//! text for the layout engine.

use crate::core::view::{self, Align, Color, Icon, Layout, Measure, Prim};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::InvalidateRect;

/// A text style: size in tenths of a DIP, bold, alignment and icon font.
type FormatKey = (u32, bool, u8, bool);

/// The Direct2D and DirectWrite objects the window draws with. The render
/// target is made on first paint and again after the graphics device is lost.
pub struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    target: Option<Target>,
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
    ui_font: HSTRING,
    icon_font: HSTRING,
}

/// A render target and the one brush every shape is drawn with.
#[derive(Clone)]
struct Target {
    rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
}

impl Gfx {
    pub fn new() -> windows::core::Result<Gfx> {
        // SAFETY: factory creation takes plain values and returns owned COM
        // objects, released when Gfx drops.
        let (d2d, dw) = unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            (d2d, dw)
        };
        // Windows 11's fonts, with Windows 10's as the fallback.
        let ui_font = first_font(&dw, "Segoe UI Variable Text", "Segoe UI");
        let icon_font = first_font(&dw, "Segoe Fluent Icons", "Segoe MDL2 Assets");
        Ok(Gfx {
            d2d,
            dw,
            target: None,
            formats: RefCell::new(HashMap::new()),
            ui_font: ui_font.into(),
            icon_font: icon_font.into(),
        })
    }

    /// Draws `layout` into `hwnd`, which is `width`×`height` pixels at `dpi`.
    pub fn draw(&mut self, hwnd: HWND, layout: &Layout, width: u32, height: u32, dpi: f32) {
        let Some(target) = self.target_for(hwnd, width, height, dpi) else {
            return;
        };
        let painter = Painter {
            gfx: self,
            target: &target,
        };
        // SAFETY: the target is a live render target for this window.
        unsafe { target.rt.BeginDraw() };
        for prim in &layout.prims {
            painter.draw(prim);
        }
        // SAFETY: matches the BeginDraw above.
        let lost = unsafe { target.rt.EndDraw(None, None) }.is_err();
        if lost {
            // The graphics device went away (driver update, sleep): make a
            // new target and paint again.
            self.target = None;
            // SAFETY: `hwnd` is the live window being painted.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    /// The window's render target at the right size and DPI.
    fn target_for(&mut self, hwnd: HWND, width: u32, height: u32, dpi: f32) -> Option<Target> {
        if self.target.is_none() {
            self.target = self.create_target(hwnd, width, height, dpi);
        }
        let target = self.target.clone()?;
        let size = D2D_SIZE_U { width, height };
        // SAFETY: a live render target and plain values.
        unsafe {
            let now = target.rt.GetPixelSize();
            if now.width != width || now.height != height {
                let _ = target.rt.Resize(&size);
            }
            target.rt.SetDpi(dpi, dpi);
        }
        Some(target)
    }

    fn create_target(&self, hwnd: HWND, width: u32, height: u32, dpi: f32) -> Option<Target> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let window = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: both property structs are fully initialised locals and
        // `hwnd` is the flyout's own live window.
        unsafe {
            let rt = self.d2d.CreateHwndRenderTarget(&props, &window).ok()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt
                .CreateSolidColorBrush(&color_f(Color::hex(0)), None)
                .ok()?;
            Some(Target { rt, brush })
        }
    }

    /// A text format for a style, made once and kept.
    fn format(&self, size: f32, bold: bool, align: Align, icon: bool) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, bold, align as u8, icon);
        if let Some(format) = self.formats.borrow().get(&key) {
            return Some(format.clone());
        }
        let format = self.create_format(size, bold, align, icon)?;
        self.formats.borrow_mut().insert(key, format.clone());
        Some(format)
    }

    fn create_format(
        &self,
        size: f32,
        bold: bool,
        align: Align,
        icon: bool,
    ) -> Option<IDWriteTextFormat> {
        let family = if icon { &self.icon_font } else { &self.ui_font };
        let weight = if bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let alignment = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        };
        // SAFETY: the family name is an HSTRING owned by `self` and the
        // locale a static empty string; the format is a new owned object.
        unsafe {
            let format = self
                .dw
                .CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )
                .ok()?;
            let _ = format.SetTextAlignment(alignment);
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if !icon {
                self.end_with_ellipsis(&format);
            }
            Some(format)
        }
    }

    /// Text too long for its box ends in "…" instead of being cut.
    fn end_with_ellipsis(&self, format: &IDWriteTextFormat) {
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        // SAFETY: `format` is a live text format and `trimming` a local.
        unsafe {
            if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(format) {
                let _ = format.SetTrimming(&trimming, &sign);
            }
        }
    }
}

impl Measure for Gfx {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        self.measured_width(text, size, bold)
            .unwrap_or_else(|| view::Approx.width(text, size, bold))
    }
}

impl Gfx {
    fn measured_width(&self, text: &str, size: f32, bold: bool) -> Option<f32> {
        let format = self.format(size, bold, Align::Left, false)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: `units` and `metrics` are locals that outlive the calls,
        // and `format` is a live text format.
        unsafe {
            let layout = self
                .dw
                .CreateTextLayout(&units, &format, 10_000.0, 100.0)
                .ok()?;
            layout.GetMetrics(&mut metrics).ok()?;
        }
        Some(metrics.widthIncludingTrailingWhitespace)
    }
}

/// Draws one frame's shapes, text and icons onto a target.
struct Painter<'a> {
    gfx: &'a Gfx,
    target: &'a Target,
}

impl Painter<'_> {
    fn draw(&self, prim: &Prim) {
        match prim {
            Prim::Rect {
                r,
                radius,
                fill,
                stroke,
            } => self.rect(*r, *radius, *fill, *stroke),
            Prim::Circle {
                cx,
                cy,
                radius,
                fill,
                stroke,
            } => self.circle(*cx, *cy, *radius, *fill, *stroke),
            Prim::Text {
                r,
                text,
                size,
                bold,
                color,
                align,
            } => {
                if let Some(format) = self.gfx.format(*size, *bold, *align, false) {
                    let units: Vec<u16> = text.encode_utf16().collect();
                    self.text(
                        &units,
                        &format,
                        rect_f(*r),
                        *color,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            Prim::Icon {
                icon,
                cx,
                cy,
                size,
                color,
            } => {
                if let Some(format) = self.gfx.format(*size, false, Align::Center, true) {
                    let around = D2D_RECT_F {
                        left: cx - size,
                        top: cy - size,
                        right: cx + size,
                        bottom: cy + size,
                    };
                    self.text(&[glyph(*icon)], &format, around, *color, Default::default());
                }
            }
            Prim::Caret { x, y, h, color } => {
                let caret = D2D_RECT_F {
                    left: *x,
                    top: *y,
                    right: x + 1.5,
                    bottom: y + h,
                };
                self.fill_rect(&caret, *color);
            }
        }
    }

    fn rect(&self, r: view::Rect, radius: f32, fill: Color, stroke: Option<Color>) {
        let shape = D2D1_ROUNDED_RECT {
            rect: rect_f(r),
            radiusX: radius,
            radiusY: radius,
        };
        if radius > 0.0 {
            self.set_color(fill);
            // SAFETY: live target and brush; `shape` is a local.
            unsafe {
                self.target
                    .rt
                    .FillRoundedRectangle(&shape, &self.target.brush)
            };
        } else {
            self.fill_rect(&shape.rect, fill);
        }
        let Some(stroke) = stroke else {
            return;
        };
        // A half-pixel inset keeps a 1 px border crisp.
        let inset = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: r.x + 0.5,
                top: r.y + 0.5,
                right: r.x + r.w - 0.5,
                bottom: r.y + r.h - 0.5,
            },
            radiusX: (radius - 0.5).max(0.0),
            radiusY: (radius - 0.5).max(0.0),
        };
        self.set_color(stroke);
        // SAFETY: live target and brush; `inset` is a local.
        unsafe {
            self.target
                .rt
                .DrawRoundedRectangle(&inset, &self.target.brush, 1.0, None)
        };
    }

    fn circle(&self, cx: f32, cy: f32, radius: f32, fill: Color, stroke: Option<Color>) {
        let disc = D2D1_ELLIPSE {
            point: windows_numerics::Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        self.set_color(fill);
        // SAFETY: live target and brush; `disc` is a local.
        unsafe { self.target.rt.FillEllipse(&disc, &self.target.brush) };
        let Some(stroke) = stroke else {
            return;
        };
        let ring = D2D1_ELLIPSE {
            radiusX: radius - 0.5,
            radiusY: radius - 0.5,
            ..disc
        };
        self.set_color(stroke);
        // SAFETY: live target and brush; `ring` is a local.
        unsafe {
            self.target
                .rt
                .DrawEllipse(&ring, &self.target.brush, 1.0, None)
        };
    }

    fn fill_rect(&self, rect: &D2D_RECT_F, color: Color) {
        self.set_color(color);
        // SAFETY: live target and brush; `rect` outlives the call.
        unsafe { self.target.rt.FillRectangle(rect, &self.target.brush) };
    }

    fn text(
        &self,
        units: &[u16],
        format: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: Color,
        options: D2D1_DRAW_TEXT_OPTIONS,
    ) {
        self.set_color(color);
        // SAFETY: live target, brush and format; `units` and `rect` outlive
        // the call, and the slice carries its own length.
        unsafe {
            self.target.rt.DrawText(
                units,
                format,
                &rect,
                &self.target.brush,
                options,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn set_color(&self, color: Color) {
        // SAFETY: a live brush and a local colour.
        unsafe { self.target.brush.SetColor(&color_f(color)) };
    }
}

/// `preferred` if Windows has it, otherwise `fallback`.
fn first_font(
    dw: &IDWriteFactory,
    preferred: &'static str,
    fallback: &'static str,
) -> &'static str {
    if font_exists(dw, preferred) {
        preferred
    } else {
        fallback
    }
}

fn font_exists(dw: &IDWriteFactory, name: &str) -> bool {
    let mut collection = None;
    let mut index = 0u32;
    let mut exists = windows::core::BOOL(0);
    // SAFETY: every out-parameter is a writable local, and the name is an
    // HSTRING that lives through the call.
    unsafe {
        if dw.GetSystemFontCollection(&mut collection, false).is_err() {
            return false;
        }
        let Some(collection) = collection else {
            return false;
        };
        collection
            .FindFamilyName(&HSTRING::from(name), &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}

fn color_f(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: f32::from(c.a) / 255.0,
    }
}

fn rect_f(r: view::Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

/// Glyphs from Windows' own icon font (Segoe Fluent Icons / MDL2 Assets).
fn glyph(icon: Icon) -> u16 {
    match icon {
        Icon::Volume => 0xE767,
        Icon::Muted => 0xE74F,
        Icon::Headphones => 0xE7F6,
        Icon::Speakers => 0xE7F5,
        Icon::Gear => 0xE713,
        Icon::Chevron => 0xE70D,
        Icon::ChevronRight => 0xE76C,
        Icon::Back => 0xE72B,
        Icon::Plus => 0xE710,
        Icon::Close => 0xE711,
        Icon::Trash => 0xE74D,
        Icon::Pencil => 0xE70F,
    }
}
