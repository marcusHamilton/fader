//! Colours: the light and dark themes and each group's accent.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn hex(rgb: u32) -> Color {
        Color {
            r: (rgb >> 16) as u8,
            g: (rgb >> 8) as u8,
            b: rgb as u8,
            a: 255,
        }
    }
    pub const fn with_alpha(self, a: u8) -> Color {
        Color { a, ..self }
    }

    /// `amount` (0–1) of the way from this colour to `other`.
    pub fn mix(self, other: Color, amount: f32) -> Color {
        let k = amount.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
        Color {
            r: m(self.r, other.r),
            g: m(self.g, other.g),
            b: m(self.b, other.b),
            a: self.a,
        }
    }
}

const BLACK: Color = Color::hex(0x000000);
const WHITE: Color = Color::hex(0xFFFFFF);

/// The four type sizes: page titles, names and levels, body and labels,
/// and details.
pub const TITLE: f32 = 16.0;
pub const STRONG: f32 = 14.0;
pub const BODY: f32 = 13.0;
pub const SMALL: f32 = 12.0;

/// Corner radii: cards, and controls inside them. Pills are fully round.
pub const R_CARD: f32 = 12.0;
pub const R_CTRL: f32 = 8.0;
/// How far a card's content sits from its edges.
pub const INSET: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub card: Color,
    pub card_hover: Color,
    pub border: Color,
    pub text: Color,
    pub text2: Color,
    pub track: Color,
    pub thumb: Color,
    /// The ring round a slider's knob.
    pub thumb_ring: Color,
    pub muted_fill: Color,
    /// Laid over anything under the pointer.
    pub hover: Color,
    /// Key chips and secondary buttons: a step off the card.
    pub control: Color,
}

impl Theme {
    pub const DARK: Theme = Theme {
        dark: true,
        bg: Color::hex(0x1C1C1E),
        card: Color::hex(0x2A2A2D),
        card_hover: Color::hex(0x323236),
        border: Color::hex(0x38383C),
        text: Color::hex(0xF5F5F7),
        text2: Color::hex(0xA8A8AD),
        track: Color::hex(0x4A4A50),
        thumb: Color::hex(0xF5F5F7),
        thumb_ring: Color::hex(0x38383C),
        muted_fill: Color::hex(0x6E6E73),
        hover: WHITE.with_alpha(0x14),
        control: Color::hex(0x3A3A3F),
    };
    pub const LIGHT: Theme = Theme {
        dark: false,
        bg: Color::hex(0xF2F2F5),
        card: Color::hex(0xFFFFFF),
        card_hover: Color::hex(0xF5F5F8),
        border: Color::hex(0xE3E3E8),
        text: Color::hex(0x1C1C1E),
        text2: Color::hex(0x636366),
        track: Color::hex(0xDCDCE0),
        thumb: Color::hex(0xFFFFFF),
        thumb_ring: Color::hex(0xC7C7CC),
        muted_fill: Color::hex(0xAEAEB2),
        hover: BLACK.with_alpha(0x0F),
        control: Color::hex(0xF2F2F5),
    };

    /// An accent dark (light theme) or light (dark theme) enough to read as
    /// text or an icon on its own tint or on a card: 4.5:1 or better.
    pub fn ink(&self, accent: Color) -> Color {
        if self.dark {
            accent.mix(WHITE, 0.45)
        } else {
            accent.mix(BLACK, 0.4)
        }
    }

    /// An accent's soft fill behind a badge, chip or button, a little
    /// stronger under the pointer.
    pub fn tint(&self, accent: Color, hovered: bool) -> Color {
        let alpha = match (self.dark, hovered) {
            (true, false) => 56,
            (true, true) => 84,
            (false, false) => 36,
            (false, true) => 60,
        };
        accent.with_alpha(alpha)
    }

    /// An accent filling a control (a switch that's on, a slider's level),
    /// deepened in light theme so it stands 3:1 against a white card.
    pub fn strong(&self, accent: Color) -> Color {
        if self.dark {
            accent
        } else {
            accent.mix(BLACK, 0.2)
        }
    }
}

/// Each group gets its own colour, used for its badge and its slider.
pub fn group_color(name: &str, index: usize) -> Color {
    let n = name.to_ascii_lowercase();
    if n.contains("discord") || n.contains("chat") || n.contains("voice") {
        return Color::hex(0x5865F2);
    }
    const PALETTE: [u32; 5] = [0x2EC4A0, 0xF59E0B, 0xEC4899, 0x8B5CF6, 0x0EA5E9];
    Color::hex(PALETTE[index % PALETTE.len()])
}

/// Fader's own accent, which the first group also takes.
pub const ACCENT: Color = Color::hex(0x2EC4A0);

pub const DANGER: Color = Color::hex(0xE5484D);
/// Dual output's own accent, the same blue in both themes.
pub const MIRROR_ACCENT: Color = Color::hex(0x0EA5E9);
/// A link that's working, like Discord connected.
pub const CONNECTED: Color = Color::hex(0x30A46C);
/// Text and knobs drawn on an accent colour.
pub const ON_ACCENT: Color = Color::hex(0xFFFFFF);

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// A translucent fill as it looks over `under`.
    fn over(top: Color, under: Color) -> Color {
        under.mix(top.with_alpha(255), top.a as f32 / 255.0)
    }

    #[test]
    fn accent_text_reads_on_its_tint_and_on_cards() {
        for t in [Theme::DARK, Theme::LIGHT] {
            for i in 0..6 {
                let accent = group_color(if i == 5 { "Discord" } else { "x" }, i);
                let ink = t.ink(accent);
                let tinted = over(t.tint(accent, true), t.card);
                assert!(contrast(ink, tinted) >= 4.5, "{accent:?} dark={}", t.dark);
                assert!(contrast(ink, t.card) >= 4.5);
                assert!(contrast(t.strong(accent), t.card) >= 2.2);
            }
        }
    }

    #[test]
    fn text_reads_in_both_themes() {
        for t in [Theme::DARK, Theme::LIGHT] {
            assert!(contrast(t.text2, t.card) >= 4.5);
            assert!(contrast(t.text2, t.bg) >= 4.5);
            assert!(contrast(t.text2, over(t.hover, t.card)) >= 4.5);
            assert!(contrast(t.text, t.control) >= 7.0);
        }
    }
}
