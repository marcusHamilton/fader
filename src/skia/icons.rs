//! Fader's icons, drawn as paths so Linux needs no icon font.

use super::paths::{fill_path, rrect, stroke_path};
use crate::core::view::{Color, Icon, Rect};
use tiny_skia::{PathBuilder, Pixmap};

/// Line width of an icon's strokes, in DIP.
const LINE: f32 = 1.4;

/// Where an icon goes: its centre and half its size, in pixels, and the
/// image and colour it's drawn with.
struct Pen<'a> {
    pm: &'a mut Pixmap,
    scale: f32,
    color: Color,
    cx: f32,
    cy: f32,
    /// Half the icon's size: shapes are drawn in units of this.
    s: f32,
}

impl Pen<'_> {
    /// A point `(dx, dy)` half-sizes from the centre.
    fn at(&self, dx: f32, dy: f32) -> (f32, f32) {
        (self.cx + self.s * dx, self.cy + self.s * dy)
    }

    /// Straight lines through `points`, in half-sizes from the centre.
    fn lines(&self, pb: &mut PathBuilder, points: &[(f32, f32)]) {
        for (i, &(dx, dy)) in points.iter().enumerate() {
            let (x, y) = self.at(dx, dy);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
    }

    fn stroke(&mut self, pb: PathBuilder, width: f32) {
        stroke_path(self.scale, self.pm, pb, self.color, width);
    }

    fn fill(&mut self, pb: PathBuilder) {
        fill_path(self.pm, pb, self.color);
    }
}

/// Draws `icon` centred on (`cx`, `cy`) DIP, `size` DIP across.
pub(super) fn icon(
    scale: f32,
    pm: &mut Pixmap,
    icon: Icon,
    (cx, cy): (f32, f32),
    size: f32,
    color: Color,
) {
    let mut pen = Pen {
        pm,
        scale,
        color,
        cx: cx * scale,
        cy: cy * scale,
        s: size * scale / 2.0,
    };
    match icon {
        Icon::Volume => speaker(&mut pen, false),
        Icon::Muted => speaker(&mut pen, true),
        Icon::Headphones => headphones(&mut pen),
        Icon::Speakers => speaker_box(&mut pen),
        Icon::Gear => gear(&mut pen),
        Icon::Chevron => outline(&mut pen, &[&[(-0.6, -0.3), (0.0, 0.3), (0.6, -0.3)]]),
        Icon::ChevronRight => outline(&mut pen, &[&[(-0.3, -0.6), (0.3, 0.0), (-0.3, 0.6)]]),
        Icon::Back => outline(
            &mut pen,
            &[
                &[(0.8, 0.0), (-0.8, 0.0)],
                &[(-0.2, -0.6), (-0.8, 0.0), (-0.2, 0.6)],
            ],
        ),
        Icon::Plus => outline(
            &mut pen,
            &[&[(-0.8, 0.0), (0.8, 0.0)], &[(0.0, -0.8), (0.0, 0.8)]],
        ),
        Icon::Close => outline(
            &mut pen,
            &[&[(-0.7, -0.7), (0.7, 0.7)], &[(0.7, -0.7), (-0.7, 0.7)]],
        ),
        Icon::Trash => outline(
            &mut pen,
            &[
                &[(-0.85, -0.55), (0.85, -0.55)],
                &[(-0.3, -0.55), (-0.3, -0.85), (0.3, -0.85), (0.3, -0.55)],
                &[(-0.6, -0.55), (-0.5, 0.85), (0.5, 0.85), (0.6, -0.55)],
            ],
        ),
        Icon::Pencil => pencil(&mut pen),
    }
}

/// Strokes each run of points as its own line.
fn outline(pen: &mut Pen, runs: &[&[(f32, f32)]]) {
    let mut pb = PathBuilder::new();
    for run in runs {
        pen.lines(&mut pb, run);
    }
    pen.stroke(pb, LINE);
}

/// A loudspeaker with sound waves, or with a cross when muted.
fn speaker(pen: &mut Pen, muted: bool) {
    let mut body = PathBuilder::new();
    pen.lines(
        &mut body,
        &[
            (-0.9, -0.3),
            (-0.45, -0.3),
            (0.05, -0.75),
            (0.05, 0.75),
            (-0.45, 0.3),
            (-0.9, 0.3),
        ],
    );
    body.close();
    pen.fill(body);
    if muted {
        outline(
            pen,
            &[
                &[(0.35, -0.35), (0.95, 0.35)],
                &[(0.95, -0.35), (0.35, 0.35)],
            ],
        );
        return;
    }
    let mut waves = PathBuilder::new();
    for (start, bend) in [(0.35, (0.6, 0.35)), (0.6, (1.05, 0.7))] {
        let (bend_x, reach) = bend;
        let (x0, y0) = pen.at(start, -reach);
        let (qx, qy) = pen.at(bend_x, 0.0);
        let (x1, y1) = pen.at(start, reach);
        waves.move_to(x0, y0);
        waves.quad_to(qx, qy, x1, y1);
    }
    pen.stroke(waves, LINE);
}

fn headphones(pen: &mut Pen) {
    let mut band = PathBuilder::new();
    let (x0, y0) = pen.at(-0.8, 0.3);
    let (c1x, c1y) = pen.at(-0.8, -1.0);
    let (c2x, c2y) = pen.at(0.8, -1.0);
    let (x1, y1) = pen.at(0.8, 0.3);
    band.move_to(x0, y0);
    band.cubic_to(c1x, c1y, c2x, c2y, x1, y1);
    pen.stroke(band, LINE);
    let s = pen.s;
    let mut cups = PathBuilder::new();
    for dx in [-0.95, 0.5] {
        let (x, y) = pen.at(dx, 0.05);
        rrect(&mut cups, Rect::new(x, y, s * 0.45, s * 0.8), s * 0.15);
    }
    pen.fill(cups);
}

/// A speaker cabinet: its box, woofer and tweeter.
fn speaker_box(pen: &mut Pen) {
    let s = pen.s;
    let mut cabinet = PathBuilder::new();
    let (x, y) = pen.at(-0.6, -0.9);
    rrect(&mut cabinet, Rect::new(x, y, s * 1.2, s * 1.8), s * 0.2);
    pen.stroke(cabinet, LINE);
    let mut drivers = PathBuilder::new();
    let (wx, wy) = pen.at(0.0, 0.3);
    let (tx, ty) = pen.at(0.0, -0.45);
    drivers.push_circle(wx, wy, s * 0.32);
    drivers.push_circle(tx, ty, s * 0.12);
    pen.fill(drivers);
}

/// A ring with eight teeth.
fn gear(pen: &mut Pen) {
    let s = pen.s;
    let mut ring = PathBuilder::new();
    ring.push_circle(pen.cx, pen.cy, s * 0.62);
    pen.stroke(ring, LINE * 1.6);
    let mut teeth = PathBuilder::new();
    for k in 0..8 {
        let angle = k as f32 * std::f32::consts::PI / 4.0;
        let (dx, dy) = (angle.cos(), angle.sin());
        teeth.move_to(pen.cx + dx * s * 0.7, pen.cy + dy * s * 0.7);
        teeth.line_to(pen.cx + dx * s * 0.98, pen.cy + dy * s * 0.98);
    }
    pen.stroke(teeth, LINE * 1.4);
}

fn pencil(pen: &mut Pen) {
    let mut pb = PathBuilder::new();
    pen.lines(
        &mut pb,
        &[
            (-0.75, 0.75),
            (-0.55, 0.15),
            (0.4, -0.8),
            (0.8, -0.4),
            (-0.15, 0.55),
        ],
    );
    pb.close();
    pen.stroke(pb, LINE);
}
