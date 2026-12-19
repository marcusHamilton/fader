//! Drawing the window's layout with tiny-skia and fontdue: used by the
//! Linux window and by the preview example that renders screenshots.

use crate::core::view::*;
use tiny_skia::{
    Color as SkColor, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

pub struct Fonts {
    pub regular: fontdue::Font,
    pub bold: fontdue::Font,
}

impl Fonts {
    fn font(&self, bold: bool) -> &fontdue::Font {
        if bold {
            &self.bold
        } else {
            &self.regular
        }
    }
}

impl Measure for Fonts {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let f = self.font(bold);
        text.chars().map(|c| f.metrics(c, size).advance_width).sum()
    }
}

fn sk(c: Color) -> SkColor {
    SkColor::from_rgba8(c.r, c.g, c.b, c.a)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(sk(c));
    p.anti_alias = true;
    p
}

fn rrect(pb: &mut PathBuilder, r: Rect, radius: f32) {
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0);
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    if rad <= 0.0 {
        // A rectangle with no area draws nothing.
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            pb.push_rect(rect);
        }
        return;
    }
    let k = 0.5523 * rad;
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
}

/// One line of text as a layout describes it.
struct TextRun<'a> {
    r: Rect,
    text: &'a str,
    size: f32,
    bold: bool,
    color: Color,
    align: Align,
}

/// Draws a line of text, ending in "…" when it's too long for its box.
fn draw_text(scale: f32, pm: &mut Pixmap, fonts: &Fonts, run: TextRun) {
    let TextRun {
        r,
        text,
        size,
        bold,
        color,
        align,
    } = run;
    let font = fonts.font(bold);
    let px = size * scale;
    let mut t: String = text.to_string();
    if fonts.width(&t, size, bold) > r.w {
        while !t.is_empty() && fonts.width(&format!("{t}…"), size, bold) > r.w {
            t.pop();
        }
        t = format!("{}…", t.trim_end());
    }
    let w = fonts.width(&t, size, bold);
    let x0 = match align {
        Align::Left => r.x,
        Align::Right => r.right() - w,
        Align::Center => r.x + (r.w - w) / 2.0,
    };
    // A font without horizontal metrics can't be laid out on a line.
    let Some(lm) = font.horizontal_line_metrics(px) else {
        return;
    };
    let baseline = r.center_y() * scale + (lm.ascent + lm.descent) / 2.0;
    let mut pen = x0 * scale;
    for ch in t.chars() {
        let (m, bmp) = font.rasterize(ch, px);
        if m.width > 0 && m.height > 0 {
            let Some(mut g) = Pixmap::new(m.width as u32, m.height as u32) else {
                continue;
            };
            for (i, cov) in bmp.iter().enumerate() {
                let a = (*cov as u32 * color.a as u32 / 255) as u8;
                let c = tiny_skia::ColorU8::from_rgba(color.r, color.g, color.b, a).premultiply();
                g.pixels_mut()[i] = c;
            }
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
            pm.draw_pixmap(
                gx,
                gy,
                g.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        pen += m.advance_width;
    }
}

fn stroke_path(scale: f32, pm: &mut Pixmap, pb: PathBuilder, color: Color, width: f32) {
    if let Some(path) = pb.finish() {
        let s = Stroke {
            width: width * scale,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(&path, &paint(color), &s, Transform::identity(), None);
    }
}

fn fill_path(pm: &mut Pixmap, pb: PathBuilder, color: Color) {
    if let Some(path) = pb.finish() {
        pm.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn icon(scale: f32, pm: &mut Pixmap, icon: Icon, cx: f32, cy: f32, size: f32, color: Color) {
    let s = size * scale / 2.0;
    let (cx, cy) = (cx * scale, cy * scale);
    let lw = 1.4;
    let mut pb = PathBuilder::new();
    match icon {
        Icon::Volume | Icon::Muted => {
            let mut body = PathBuilder::new();
            body.move_to(cx - s * 0.9, cy - s * 0.3);
            body.line_to(cx - s * 0.45, cy - s * 0.3);
            body.line_to(cx + s * 0.05, cy - s * 0.75);
            body.line_to(cx + s * 0.05, cy + s * 0.75);
            body.line_to(cx - s * 0.45, cy + s * 0.3);
            body.line_to(cx - s * 0.9, cy + s * 0.3);
            body.close();
            fill_path(pm, body, color);
            if icon == Icon::Muted {
                pb.move_to(cx + s * 0.35, cy - s * 0.35);
                pb.line_to(cx + s * 0.95, cy + s * 0.35);
                pb.move_to(cx + s * 0.95, cy - s * 0.35);
                pb.line_to(cx + s * 0.35, cy + s * 0.35);
            } else {
                pb.move_to(cx + s * 0.35, cy - s * 0.35);
                pb.quad_to(cx + s * 0.6, cy, cx + s * 0.35, cy + s * 0.35);
                pb.move_to(cx + s * 0.6, cy - s * 0.7);
                pb.quad_to(cx + s * 1.05, cy, cx + s * 0.6, cy + s * 0.7);
            }
        }
        Icon::Headphones => {
            pb.move_to(cx - s * 0.8, cy + s * 0.3);
            pb.cubic_to(
                cx - s * 0.8,
                cy - s,
                cx + s * 0.8,
                cy - s,
                cx + s * 0.8,
                cy + s * 0.3,
            );
            stroke_path(scale, pm, pb, color, lw);
            let mut cups = PathBuilder::new();
            rrect(
                &mut cups,
                Rect::new(cx - s * 0.95, cy + s * 0.05, s * 0.45, s * 0.8),
                s * 0.15,
            );
            rrect(
                &mut cups,
                Rect::new(cx + s * 0.5, cy + s * 0.05, s * 0.45, s * 0.8),
                s * 0.15,
            );
            fill_path(pm, cups, color);
            return;
        }
        Icon::Speakers => {
            rrect(
                &mut pb,
                Rect::new(cx - s * 0.6, cy - s * 0.9, s * 1.2, s * 1.8),
                s * 0.2,
            );
            stroke_path(scale, pm, pb, color, lw);
            let mut c = PathBuilder::new();
            c.push_circle(cx, cy + s * 0.3, s * 0.32);
            c.push_circle(cx, cy - s * 0.45, s * 0.12);
            fill_path(pm, c, color);
            return;
        }
        Icon::Gear => {
            pb.push_circle(cx, cy, s * 0.62);
            stroke_path(scale, pm, pb, color, lw * 1.6);
            let mut c = PathBuilder::new();
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::PI / 4.0;
                c.move_to(cx + a.cos() * s * 0.7, cy + a.sin() * s * 0.7);
                c.line_to(cx + a.cos() * s * 0.98, cy + a.sin() * s * 0.98);
            }
            stroke_path(scale, pm, c, color, lw * 1.4);
            return;
        }
        Icon::Chevron => {
            pb.move_to(cx - s * 0.6, cy - s * 0.3);
            pb.line_to(cx, cy + s * 0.3);
            pb.line_to(cx + s * 0.6, cy - s * 0.3);
        }
        Icon::ChevronRight => {
            pb.move_to(cx - s * 0.3, cy - s * 0.6);
            pb.line_to(cx + s * 0.3, cy);
            pb.line_to(cx - s * 0.3, cy + s * 0.6);
        }
        Icon::Back => {
            pb.move_to(cx + s * 0.8, cy);
            pb.line_to(cx - s * 0.8, cy);
            pb.move_to(cx - s * 0.2, cy - s * 0.6);
            pb.line_to(cx - s * 0.8, cy);
            pb.line_to(cx - s * 0.2, cy + s * 0.6);
        }
        Icon::Plus => {
            pb.move_to(cx - s * 0.8, cy);
            pb.line_to(cx + s * 0.8, cy);
            pb.move_to(cx, cy - s * 0.8);
            pb.line_to(cx, cy + s * 0.8);
        }
        Icon::Close => {
            pb.move_to(cx - s * 0.7, cy - s * 0.7);
            pb.line_to(cx + s * 0.7, cy + s * 0.7);
            pb.move_to(cx + s * 0.7, cy - s * 0.7);
            pb.line_to(cx - s * 0.7, cy + s * 0.7);
        }
        Icon::Trash => {
            pb.move_to(cx - s * 0.85, cy - s * 0.55);
            pb.line_to(cx + s * 0.85, cy - s * 0.55);
            pb.move_to(cx - s * 0.3, cy - s * 0.55);
            pb.line_to(cx - s * 0.3, cy - s * 0.85);
            pb.line_to(cx + s * 0.3, cy - s * 0.85);
            pb.line_to(cx + s * 0.3, cy - s * 0.55);
            pb.move_to(cx - s * 0.6, cy - s * 0.55);
            pb.line_to(cx - s * 0.5, cy + s * 0.85);
            pb.line_to(cx + s * 0.5, cy + s * 0.85);
            pb.line_to(cx + s * 0.6, cy - s * 0.55);
        }
        Icon::Pencil => {
            pb.move_to(cx - s * 0.75, cy + s * 0.75);
            pb.line_to(cx - s * 0.55, cy + s * 0.15);
            pb.line_to(cx + s * 0.4, cy - s * 0.8);
            pb.line_to(cx + s * 0.8, cy - s * 0.4);
            pb.line_to(cx - s * 0.15, cy + s * 0.55);
            pb.close();
        }
    }
    stroke_path(scale, pm, pb, color, lw);
}

/// Draws a layout at `scale` pixels per DIP. `None` when the layout has no
/// area to draw on.
pub fn render(l: &Layout, fonts: &Fonts, scale: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new((l.width * scale) as u32, (l.height * scale) as u32)?;
    for p in &l.prims {
        match p {
            Prim::Rect {
                r,
                radius,
                fill,
                stroke,
            } => {
                let sr = Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
                let mut pb = PathBuilder::new();
                rrect(&mut pb, sr, radius * scale);
                if let Some(path) = pb.finish() {
                    pm.fill_path(
                        &path,
                        &paint(*fill),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    if let Some(s) = stroke {
                        let st = Stroke {
                            width: scale,
                            ..Default::default()
                        };
                        pm.stroke_path(&path, &paint(*s), &st, Transform::identity(), None);
                    }
                }
            }
            Prim::Circle {
                cx,
                cy,
                radius,
                fill,
                stroke,
            } => {
                let mut pb = PathBuilder::new();
                pb.push_circle(cx * scale, cy * scale, radius * scale);
                if let Some(path) = pb.finish() {
                    pm.fill_path(
                        &path,
                        &paint(*fill),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    if let Some(s) = stroke {
                        let st = Stroke {
                            width: scale,
                            ..Default::default()
                        };
                        pm.stroke_path(&path, &paint(*s), &st, Transform::identity(), None);
                    }
                }
            }
            Prim::Text {
                r,
                text,
                size,
                bold,
                color,
                align,
            } => draw_text(
                scale,
                &mut pm,
                fonts,
                TextRun {
                    r: *r,
                    text,
                    size: *size,
                    bold: *bold,
                    color: *color,
                    align: *align,
                },
            ),
            Prim::Icon {
                icon: i,
                cx,
                cy,
                size,
                color,
            } => icon(scale, &mut pm, *i, *cx, *cy, *size, *color),
            Prim::Caret { x, y, h, color } => {
                let mut pb = PathBuilder::new();
                let Some(rect) =
                    tiny_skia::Rect::from_xywh(x * scale, y * scale, 1.5 * scale, h * scale)
                else {
                    continue;
                };
                pb.push_rect(rect);
                fill_path(&mut pm, pb, *color);
            }
        }
    }
    Some(pm)
}

impl Fonts {
    pub fn from_files(regular: &str, bold: &str) -> Result<Fonts, String> {
        let load = |p: &str| -> Result<fontdue::Font, String> {
            let bytes = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
            fontdue::Font::from_bytes(bytes, Default::default()).map_err(|e| format!("{p}: {e}"))
        };
        Ok(Fonts {
            regular: load(regular)?,
            bold: load(bold)?,
        })
    }

    /// The desktop's own sans-serif font (via fontconfig), with common
    /// fallbacks if that can't be asked.
    pub fn system() -> Result<Fonts, String> {
        let ask = |pattern: &str| -> Option<String> {
            let out = std::process::Command::new("fc-match")
                .args(["-f", "%{file}", pattern])
                .output()
                .ok()?;
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (out.status.success() && std::path::Path::new(&p).is_file()).then_some(p)
        };
        let known = [
            (
                "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
                "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            ),
            (
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            ),
            (
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            ),
            (
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ),
        ];
        if let (Some(r), Some(b)) = (
            ask("sans-serif:weight=regular"),
            ask("sans-serif:weight=semibold"),
        ) {
            if let Ok(f) = Fonts::from_files(&r, &b) {
                return Ok(f);
            }
        }
        for (r, b) in known {
            if let Ok(f) = Fonts::from_files(r, b) {
                return Ok(f);
            }
        }
        Err("No usable font found. Install fonts-noto or fonts-dejavu.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Fonts {
        Fonts::system().expect("the test machine has a sans-serif font")
    }

    fn mixer() -> Screen {
        Screen::Mixer(MixerView {
            output: "Headphones".into(),
            channels: vec![ChannelView {
                name: "Everything".into(),
                detail: "Chrome".into(),
                level: 0.5,
                muted: false,
            }],
            mirror: MirrorView {
                device: None,
                on: false,
                level: 1.0,
                muted: false,
            },
        })
    }

    fn pixel(pm: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
        let p = pm.pixel(x, y).expect("inside the image");
        (p.red(), p.green(), p.blue())
    }

    #[test]
    fn the_window_is_drawn_at_its_scale_over_the_theme_background() {
        let fonts = fonts();
        let l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts);
        let pm = render(&l, &fonts, 2.0).expect("a mixer has area");
        assert_eq!(pm.width(), (l.width * 2.0) as u32);
        assert_eq!(pm.height(), (l.height * 2.0) as u32);
        let bg = Theme::DARK.bg;
        assert_eq!(pixel(&pm, 0, 0), (bg.r, bg.g, bg.b));
    }

    #[test]
    fn the_title_puts_ink_on_the_page() {
        let fonts = fonts();
        let l = layout(&mixer(), &Theme::LIGHT, &Interaction::default(), &fonts);
        let pm = render(&l, &fonts, 1.0).expect("a mixer has area");
        let bg = Theme::LIGHT.bg;
        // "Fader" sits at the top left, inside the padding.
        let inked = (16..60)
            .flat_map(|x| (14..44).map(move |y| (x, y)))
            .any(|(x, y)| pixel(&pm, x, y) != (bg.r, bg.g, bg.b));
        assert!(inked);
    }

    #[test]
    fn a_layout_with_no_area_draws_nothing_instead_of_failing() {
        let mut l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts());
        l.width = 0.0;
        assert!(render(&l, &fonts(), 1.0).is_none());
    }

    #[test]
    fn shapes_with_no_size_are_skipped() {
        let fonts = fonts();
        let mut l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts);
        l.prims.push(Prim::Rect {
            r: Rect::new(10.0, 10.0, 0.0, -5.0),
            radius: 0.0,
            fill: Theme::DARK.text,
            stroke: None,
        });
        l.prims.push(Prim::Caret {
            x: 5.0,
            y: 5.0,
            h: 0.0,
            color: Theme::DARK.text,
        });
        assert!(render(&l, &fonts, 1.0).is_some());
    }
}
