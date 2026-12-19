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
}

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
    pub muted_fill: Color,
}

impl Theme {
    pub const DARK: Theme = Theme {
        dark: true,
        bg: Color::hex(0x1C1C1E),
        card: Color::hex(0x2A2A2D),
        card_hover: Color::hex(0x323236),
        border: Color::hex(0x38383C),
        text: Color::hex(0xF5F5F7),
        text2: Color::hex(0x9A9AA0),
        track: Color::hex(0x46464B),
        thumb: Color::hex(0xF5F5F7),
        muted_fill: Color::hex(0x6E6E73),
    };
    pub const LIGHT: Theme = Theme {
        dark: false,
        bg: Color::hex(0xF2F2F5),
        card: Color::hex(0xFFFFFF),
        card_hover: Color::hex(0xFAFAFC),
        border: Color::hex(0xE3E3E8),
        text: Color::hex(0x1C1C1E),
        text2: Color::hex(0x6E6E73),
        track: Color::hex(0xDCDCE0),
        thumb: Color::hex(0xFFFFFF),
        muted_fill: Color::hex(0xAEAEB2),
    };
}

/// Each channel gets its own colour, used for its badge and its slider.
pub fn channel_color(name: &str, index: usize) -> Color {
    let n = name.to_ascii_lowercase();
    if n.contains("discord") || n.contains("chat") || n.contains("voice") {
        return Color::hex(0x5865F2);
    }
    const PALETTE: [u32; 5] = [0x2EC4A0, 0xF59E0B, 0xEC4899, 0x8B5CF6, 0x0EA5E9];
    Color::hex(PALETTE[index % PALETTE.len()])
}

pub const DANGER: Color = Color::hex(0xE5484D);
/// Text and knobs drawn on an accent colour.
pub const ON_ACCENT: Color = Color::hex(0xFFFFFF);
