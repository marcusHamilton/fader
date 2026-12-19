//! The two fonts the window draws with, found on the system or given as files.

use crate::core::view::Measure;

pub struct Fonts {
    pub regular: fontdue::Font,
    pub bold: fontdue::Font,
}

impl Fonts {
    pub(super) fn font(&self, bold: bool) -> &fontdue::Font {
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
