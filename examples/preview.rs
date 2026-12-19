//! Draws the window's screens to PNG files using the same layout the app
//! uses, so the design can be checked without Windows:
//!
//!     cargo run --example preview -- <regular.otf> <semibold.otf> <out-dir>
//!
//! Fonts and icons are stand-ins (the app uses Segoe UI and Windows' icon
//! font), so letter shapes differ slightly; sizes, colours and spacing match.

use fader::core::edit::KeyKind;
use fader::core::view::*;
use tiny_skia::{
    Color as SkColor, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

const SCALE: f32 = 2.0;

struct Fonts {
    regular: fontdue::Font,
    bold: fontdue::Font,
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
        pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h).unwrap());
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

#[allow(clippy::too_many_arguments)]
fn draw_text(
    pm: &mut Pixmap,
    fonts: &Fonts,
    r: Rect,
    text: &str,
    size: f32,
    bold: bool,
    color: Color,
    align: Align,
) {
    let font = fonts.font(bold);
    let px = size * SCALE;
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
    let lm = font.horizontal_line_metrics(px).unwrap();
    let baseline = r.center_y() * SCALE + (lm.ascent + lm.descent) / 2.0;
    let mut pen = x0 * SCALE;
    for ch in t.chars() {
        let (m, bmp) = font.rasterize(ch, px);
        if m.width > 0 && m.height > 0 {
            let mut g = Pixmap::new(m.width as u32, m.height as u32).unwrap();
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

fn stroke_path(pm: &mut Pixmap, pb: PathBuilder, color: Color, width: f32) {
    if let Some(path) = pb.finish() {
        let s = Stroke {
            width: width * SCALE,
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

fn icon(pm: &mut Pixmap, icon: Icon, cx: f32, cy: f32, size: f32, color: Color) {
    let s = size * SCALE / 2.0;
    let (cx, cy) = (cx * SCALE, cy * SCALE);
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
            stroke_path(pm, pb, color, lw);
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
            stroke_path(pm, pb, color, lw);
            let mut c = PathBuilder::new();
            c.push_circle(cx, cy + s * 0.3, s * 0.32);
            c.push_circle(cx, cy - s * 0.45, s * 0.12);
            fill_path(pm, c, color);
            return;
        }
        Icon::Gear => {
            pb.push_circle(cx, cy, s * 0.62);
            stroke_path(pm, pb, color, lw * 1.6);
            let mut c = PathBuilder::new();
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::PI / 4.0;
                c.move_to(cx + a.cos() * s * 0.7, cy + a.sin() * s * 0.7);
                c.line_to(cx + a.cos() * s * 0.98, cy + a.sin() * s * 0.98);
            }
            stroke_path(pm, c, color, lw * 1.4);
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
    stroke_path(pm, pb, color, lw);
}

fn render(l: &Layout, fonts: &Fonts, path: &str) {
    let mut pm = Pixmap::new((l.width * SCALE) as u32, (l.height * SCALE) as u32).unwrap();
    for p in &l.prims {
        match p {
            Prim::Rect {
                r,
                radius,
                fill,
                stroke,
            } => {
                let sr = Rect::new(r.x * SCALE, r.y * SCALE, r.w * SCALE, r.h * SCALE);
                let mut pb = PathBuilder::new();
                rrect(&mut pb, sr, radius * SCALE);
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
                            width: SCALE,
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
                pb.push_circle(cx * SCALE, cy * SCALE, radius * SCALE);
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
                            width: SCALE,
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
            } => draw_text(&mut pm, fonts, *r, text, *size, *bold, *color, *align),
            Prim::Icon {
                icon: i,
                cx,
                cy,
                size,
                color,
            } => icon(&mut pm, *i, *cx, *cy, *size, *color),
            Prim::Caret { x, y, h, color } => {
                let mut pb = PathBuilder::new();
                pb.push_rect(
                    tiny_skia::Rect::from_xywh(x * SCALE, y * SCALE, 1.5 * SCALE, h * SCALE)
                        .unwrap(),
                );
                fill_path(&mut pm, pb, *color);
            }
        }
    }
    pm.save_png(path).unwrap();
    println!("{path}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [regular, bold, out] = &args[..] else {
        eprintln!("usage: preview <regular font> <semibold font> <out dir>");
        std::process::exit(2);
    };
    let fonts = Fonts {
        regular: fontdue::Font::from_bytes(std::fs::read(regular).unwrap(), Default::default())
            .unwrap(),
        bold: fontdue::Font::from_bytes(std::fs::read(bold).unwrap(), Default::default()).unwrap(),
    };
    std::fs::create_dir_all(out).unwrap();

    let mixer = |mirror_on: bool| {
        Screen::Mixer(MixerView {
            output: "Headphones".into(),
            channels: vec![
                ChannelView {
                    name: "Everything".into(),
                    detail: "Valorant, Chrome +2  ·  F7 F8".into(),
                    level: 0.65,
                    muted: false,
                },
                ChannelView {
                    name: "Discord".into(),
                    detail: "Discord  ·  Shift+F7 Shift+F8".into(),
                    level: 0.4,
                    muted: false,
                },
            ],
            mirror: MirrorView {
                device: Some("Speakers".into()),
                on: mirror_on,
                level: 0.8,
                muted: false,
            },
        })
    };
    let groups = Screen::Groups(vec![
        GroupSummary {
            name: "Everything".into(),
            apps: "Everything else, Windows sounds".into(),
            keys: "F7  F8".into(),
        },
        GroupSummary {
            name: "Discord".into(),
            apps: "Discord".into(),
            keys: "Shift+F7  Shift+F8".into(),
        },
        GroupSummary {
            name: "Music".into(),
            apps: "Spotify".into(),
            keys: String::new(),
        },
    ]);
    let group = |recording, start| {
        Screen::Group(GroupEditView {
            index: 1,
            name: "Discord".into(),
            editing_name: false,
            apps: vec!["Discord".into(), "Teamspeak".into()],
            start,
            keys: [Some("Shift+F8".into()), Some("Shift+F7".into()), None],
            recording,
            error: None,
            confirm_delete: false,
        })
    };

    let settings = Screen::Settings(SettingsView {
        start_with_windows: true,
        popup: true,
        version: "Fader 0.1.0".into(),
        message: None,
    });
    let hover_slider = Interaction {
        hover: Some(Hit::Slider(Slot::Channel(0))),
        dragging: None,
    };
    for (theme, tag) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
        render(
            &layout(&mixer(true), &theme, &hover_slider, &fonts),
            &fonts,
            &format!("{out}/mixer-{tag}.png"),
        );
        render(
            &layout(&mixer(false), &theme, &Interaction::default(), &fonts),
            &fonts,
            &format!("{out}/mixer-dual-off-{tag}.png"),
        );
        render(
            &layout(
                &groups,
                &theme,
                &Interaction {
                    hover: Some(Hit::OpenGroup(1)),
                    dragging: None,
                },
                &fonts,
            ),
            &fonts,
            &format!("{out}/groups-{tag}.png"),
        );
        render(
            &layout(
                &group(Some(KeyKind::Mute), Some(0.5)),
                &theme,
                &Interaction::default(),
                &fonts,
            ),
            &fonts,
            &format!("{out}/group-{tag}.png"),
        );
        render(
            &layout(&settings, &theme, &Interaction::default(), &fonts),
            &fonts,
            &format!("{out}/settings-{tag}.png"),
        );
    }
}
