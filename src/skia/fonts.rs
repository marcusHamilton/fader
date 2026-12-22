//! The two fonts the window draws with, found on the system or given as files.

use crate::core::view::Measure;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Fonts {
    pub regular: fontdue::Font,
    pub bold: fontdue::Font,
    /// Characters already drawn, by character, pixel size and weight, so a
    /// repaint doesn't draw every one from the outline again.
    glyphs: RefCell<HashMap<(char, u32, bool), Rc<Glyph>>>,
}

/// One character drawn at one size: its metrics and how much of each
/// pixel it covers.
pub(super) struct Glyph {
    pub metrics: fontdue::Metrics,
    pub coverage: Vec<u8>,
}

/// Enough for every character the window shows at a few sizes and scales;
/// past this the cache starts over rather than growing.
const MAX_GLYPHS: usize = 2048;

impl Fonts {
    fn new(regular: fontdue::Font, bold: fontdue::Font) -> Fonts {
        Fonts {
            regular,
            bold,
            glyphs: RefCell::default(),
        }
    }

    pub(super) fn font(&self, bold: bool) -> &fontdue::Font {
        if bold {
            &self.bold
        } else {
            &self.regular
        }
    }

    /// The character drawn at `px` pixels, from the cache when it's there.
    pub(super) fn glyph(&self, ch: char, px: f32, bold: bool) -> Rc<Glyph> {
        let key = (ch, px.to_bits(), bold);
        if let Some(g) = self.glyphs.borrow().get(&key) {
            return Rc::clone(g);
        }
        let (metrics, coverage) = self.font(bold).rasterize(ch, px);
        let glyph = Rc::new(Glyph { metrics, coverage });
        let mut glyphs = self.glyphs.borrow_mut();
        if glyphs.len() >= MAX_GLYPHS {
            glyphs.clear();
        }
        glyphs.insert(key, Rc::clone(&glyph));
        glyph
    }
}

impl Measure for Fonts {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let f = self.font(bold);
        text.chars().map(|c| f.metrics(c, size).advance_width).sum()
    }
}

impl Fonts {
    pub fn from_files(regular: &str, bold: &str) -> Result<Fonts, String> {
        let load = |p: &str| -> Result<fontdue::Font, String> {
            let bytes = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
            fontdue::Font::from_bytes(bytes, Default::default()).map_err(|e| format!("{p}: {e}"))
        };
        Ok(Fonts::new(load(regular)?, load(bold)?))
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
