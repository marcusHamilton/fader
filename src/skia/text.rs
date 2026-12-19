//! One line of text, cut to fit with "…".

use super::fonts::Fonts;
use crate::core::view::{Align, Color, Measure, Rect};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

/// One line of text as a layout describes it.
pub(super) struct TextRun<'a> {
    pub r: Rect,
    pub text: &'a str,
    pub size: f32,
    pub bold: bool,
    pub color: Color,
    pub align: Align,
}

/// Draws a line of text, ending in "…" when it's too long for its box.
pub(super) fn draw_text(scale: f32, pm: &mut Pixmap, fonts: &Fonts, run: TextRun) {
    let TextRun {
        r,
        text,
        size,
        bold,
        color,
        align,
    } = run;
    let shown = fit(text, r.w, |t| fonts.width(t, size, bold));
    let width = fonts.width(&shown, size, bold);
    let left = match align {
        Align::Left => r.x,
        Align::Right => r.right() - width,
        Align::Center => r.x + (r.w - width) / 2.0,
    };
    let font = fonts.font(bold);
    let px = size * scale;
    // A font without horizontal metrics can't be laid out on a line.
    let Some(metrics) = font.horizontal_line_metrics(px) else {
        return;
    };
    let baseline = r.center_y() * scale + (metrics.ascent + metrics.descent) / 2.0;
    let mut x = left * scale;
    for ch in shown.chars() {
        x += draw_glyph(pm, font, ch, px, (x, baseline), color);
    }
}

/// `text` as it fits in `room`: whole, or cut and ended with "…".
pub(super) fn fit(text: &str, room: f32, width: impl Fn(&str) -> f32) -> String {
    if width(text) <= room {
        return text.to_string();
    }
    let mut cut = text.to_string();
    while !cut.is_empty() && width(&format!("{cut}…")) > room {
        cut.pop();
    }
    format!("{}…", cut.trim_end())
}

/// Draws one character with its origin at `pen` and returns how far the
/// pen moves on.
fn draw_glyph(
    pm: &mut Pixmap,
    font: &fontdue::Font,
    ch: char,
    px: f32,
    (pen_x, baseline): (f32, f32),
    color: Color,
) -> f32 {
    let (m, coverage) = font.rasterize(ch, px);
    if m.width == 0 || m.height == 0 {
        return m.advance_width;
    }
    let Some(mut glyph) = Pixmap::new(m.width as u32, m.height as u32) else {
        return m.advance_width;
    };
    for (pixel, cov) in glyph.pixels_mut().iter_mut().zip(&coverage) {
        let alpha = (u32::from(*cov) * u32::from(color.a) / 255) as u8;
        *pixel = tiny_skia::ColorU8::from_rgba(color.r, color.g, color.b, alpha).premultiply();
    }
    let x = (pen_x + m.xmin as f32).round() as i32;
    let y = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
    pm.draw_pixmap(
        x,
        y,
        glyph.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    m.advance_width
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn long_text_is_cut_and_ends_in_an_ellipsis() {
        let width = |t: &str| t.chars().count() as f32;
        assert_eq!(fit("Discord", 10.0, width), "Discord");
        assert_eq!(fit("Google Chrome", 8.0, width), "Google…");
        assert_eq!(fit("abc", 0.0, width), "…");
    }
}
