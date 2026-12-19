//! The drawing instructions a layout produces, and text measuring.

use super::*;

/// Text width in DIPs. Windows asks DirectWrite; tests use an estimate.
pub trait Measure {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32;
}

pub struct Approx;
impl Measure for Approx {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        text.chars().count() as f32 * size * if bold { 0.6 } else { 0.55 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Volume,
    Muted,
    Headphones,
    Speakers,
    Gear,
    Chevron,
    ChevronRight,
    Back,
    Plus,
    Close,
    Trash,
    Pencil,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    Rect {
        r: Rect,
        radius: f32,
        fill: Color,
        stroke: Option<Color>,
    },
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        fill: Color,
        stroke: Option<Color>,
    },
    /// Text is centred vertically in `r` and cut with "…" if too wide.
    Text {
        r: Rect,
        text: String,
        size: f32,
        bold: bool,
        color: Color,
        align: Align,
    },
    /// A text cursor.
    Caret {
        x: f32,
        y: f32,
        h: f32,
        color: Color,
    },
    Icon {
        icon: Icon,
        cx: f32,
        cy: f32,
        size: f32,
        color: Color,
    },
}

pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub prims: Vec<Prim>,
    pub(super) hits: Vec<(Rect, Hit)>,
    pub(super) tracks: Vec<(Slot, Rect)>,
}

impl Layout {
    /// The topmost thing under the pointer.
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| *h)
    }

    /// The level a slider would take with the pointer at `x`.
    pub fn slider_value(&self, slot: Slot, x: f32) -> Option<f32> {
        self.tracks
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, t)| ((x - t.x) / t.w).clamp(0.0, 1.0))
    }

    pub fn track(&self, slot: Slot) -> Option<Rect> {
        self.tracks
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, t)| *t)
    }
}
