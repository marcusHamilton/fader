//! Drawing the window's layout with tiny-skia and fontdue: used by the
//! Linux window and by the preview example that renders screenshots.

mod fonts;
mod icons;
mod paths;
mod text;

pub use fonts::Fonts;

use crate::core::view::*;
use icons::icon;
use paths::{fill_path, paint, rrect};
use text::{draw_text, TextRun};
use tiny_skia::{FillRule, PathBuilder, Pixmap, Stroke, Transform};

/// Draws a layout at `scale` pixels per DIP. `None` when the layout has no
/// area to draw on.
pub fn render(l: &Layout, fonts: &Fonts, scale: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new((l.width * scale) as u32, (l.height * scale) as u32)?;
    for prim in &l.prims {
        draw(&mut pm, fonts, scale, prim);
    }
    Some(pm)
}

fn draw(pm: &mut Pixmap, fonts: &Fonts, scale: f32, prim: &Prim) {
    match prim {
        Prim::Rect {
            r,
            radius,
            fill,
            stroke,
        } => {
            let mut pb = PathBuilder::new();
            let scaled = Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
            rrect(&mut pb, scaled, radius * scale);
            filled_with_border(pm, pb, *fill, *stroke, scale);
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
            filled_with_border(pm, pb, *fill, *stroke, scale);
        }
        Prim::Text {
            r,
            text,
            size,
            bold,
            color,
            align,
        } => {
            let run = TextRun {
                r: *r,
                text,
                size: *size,
                bold: *bold,
                color: *color,
                align: *align,
            };
            draw_text(scale, pm, fonts, run);
        }
        Prim::Icon {
            icon: which,
            cx,
            cy,
            size,
            color,
        } => icon(scale, pm, *which, (*cx, *cy), *size, *color),
        Prim::Caret { x, y, h, color } => {
            let caret = tiny_skia::Rect::from_xywh(x * scale, y * scale, 1.5 * scale, h * scale);
            if let Some(caret) = caret {
                let mut pb = PathBuilder::new();
                pb.push_rect(caret);
                fill_path(pm, pb, *color);
            }
        }
    }
}

/// Fills a shape and draws a one-pixel border around it if it has one.
fn filled_with_border(
    pm: &mut Pixmap,
    pb: PathBuilder,
    fill: Color,
    border: Option<Color>,
    scale: f32,
) {
    let Some(path) = pb.finish() else {
        return;
    };
    pm.fill_path(
        &path,
        &paint(fill),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    if let Some(border) = border {
        let hairline = Stroke {
            width: scale,
            ..Default::default()
        };
        pm.stroke_path(
            &path,
            &paint(border),
            &hairline,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests;
