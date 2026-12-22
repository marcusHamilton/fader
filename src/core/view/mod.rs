//! The mixer window's design: colours, layout and hit testing, as plain data.
//! Windows draws the result with Direct2D; the preview example draws the very
//! same shapes to a PNG, so what you see in a screenshot is what ships.

use crate::core::edit::KeyKind;

mod geometry;
mod group;
mod groups;
mod hits;
mod mixer;
mod picker;
mod prims;
mod screen;
mod settings;
mod text;
mod theme;
mod widgets;

pub use geometry::*;
pub use hits::*;
pub use prims::*;
pub use screen::*;
pub use text::{pretty_app, summarize_apps};
pub use theme::*;

use group::*;
use groups::*;
use mixer::*;
use picker::*;
use settings::*;
use text::*;
use widgets::*;

pub const WIDTH: f32 = 360.0;
pub(super) const PAD: f32 = 12.0;
pub(super) const CARD_H: f32 = 86.0;
pub(super) const GAP: f32 = 8.0;

pub fn layout(screen: &Screen, theme: &Theme, ui: &Interaction, m: &dyn Measure) -> Layout {
    let mut l = Layout {
        width: WIDTH,
        height: 0.0,
        prims: Vec::new(),
        hits: Vec::new(),
        tracks: Vec::new(),
    };
    match screen {
        Screen::Mixer(v) => layout_mixer(&mut l, v, theme, ui, m),
        Screen::Groups(g) => layout_groups(&mut l, g, theme, ui, m),
        Screen::Group(g) => layout_group(&mut l, g, theme, ui, m),
        Screen::Settings(v) => layout_settings(&mut l, v, theme, ui, m),
        Screen::Picker(v) => layout_picker(&mut l, v, theme, ui),
    }
    // Background goes first.
    l.prims.insert(
        0,
        Prim::Rect {
            r: Rect::new(0.0, 0.0, l.width, l.height),
            radius: 0.0,
            fill: theme.bg,
            stroke: None,
        },
    );
    l
}

#[cfg(test)]
mod tests;
