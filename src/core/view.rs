//! The mixer window's design: colours, layout and hit testing, as plain data.
//! Windows draws the result with Direct2D; the preview example draws the very
//! same shapes to a PNG, so what you see in a screenshot is what ships.

use crate::core::edit::KeyKind;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center_y(&self) -> f32 {
        self.y + self.h / 2.0
    }
    /// The rectangle grown by `dx` and `dy` on every side.
    fn grow(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(
            self.x - dx,
            self.y - dy,
            self.w + 2.0 * dx,
            self.h + 2.0 * dy,
        )
    }
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelView {
    pub name: String,
    /// Who's in it right now, e.g. "Chrome, Spotify +2" or "Nothing playing".
    pub detail: String,
    pub level: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorView {
    /// The second device's short name, or None when settings don't name one.
    pub device: Option<String>,
    pub on: bool,
    pub level: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixerView {
    pub output: String,
    pub channels: Vec<ChannelView>,
    pub mirror: MirrorView,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupSummary {
    pub name: String,
    /// "Everything else, Windows sounds"
    pub apps: String,
    /// "F7  F8  Ctrl+F7"
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupEditView {
    pub index: usize,
    pub name: String,
    pub editing_name: bool,
    pub apps: Vec<String>,
    pub start: Option<f32>,
    /// Louder, Quieter, Mute.
    pub keys: [Option<String>; 3],
    pub recording: Option<KeyKind>,
    pub error: Option<String>,
    /// The delete button was pressed once and now asks to be pressed again.
    pub confirm_delete: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsView {
    pub start_with_windows: bool,
    /// "Start with Windows", or "Start when you log in" on Linux.
    pub startup_title: String,
    pub popup: bool,
    pub version: String,
    /// The result of the last export or import.
    pub message: Option<Notice>,
    pub updates: UpdatesView,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatesView {
    pub auto: bool,
    /// Where the last check stands, in words.
    pub status: String,
    /// The button's label ("Check now", "Update now"), if there's one.
    pub action: Option<String>,
    pub error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// One choice in a list page.
#[derive(Debug, Clone, PartialEq)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub selected: bool,
}

/// A page with a list to pick one thing from, for places that have no
/// native popup menu (Linux).
#[derive(Debug, Clone, PartialEq)]
pub struct PickerView {
    pub title: String,
    pub items: Vec<PickItem>,
    /// Shown when the list is empty.
    pub empty: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Mixer(MixerView),
    Groups(Vec<GroupSummary>),
    Group(GroupEditView),
    Settings(SettingsView),
    Picker(PickerView),
}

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
pub enum Slot {
    Channel(usize),
    Mirror,
    /// The start level slider in the group editor.
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Slider(Slot),
    Mute(Slot),
    /// Anywhere on a card: the mouse wheel changes that level.
    Card(Slot),
    MirrorSwitch,
    Output,
    Settings,
    EditGroups,
    Back,
    AddGroup,
    OpenGroup(usize),
    NameField,
    RemoveApp(usize),
    AddApp,
    StartSwitch,
    KeyChip(KeyKind),
    DeleteGroup,
    StartupSwitch,
    PopupSwitch,
    OpenFile,
    Export,
    Import,
    Pick(usize),
    UpdateAction,
    AutoUpdateSwitch,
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

#[derive(Debug, Clone, Default)]
pub struct Interaction {
    pub hover: Option<Hit>,
    pub dragging: Option<Slot>,
}

pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub prims: Vec<Prim>,
    hits: Vec<(Rect, Hit)>,
    tracks: Vec<(Slot, Rect)>,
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

pub const WIDTH: f32 = 360.0;
const PAD: f32 = 12.0;
const CARD_H: f32 = 86.0;
const GAP: f32 = 8.0;

fn pct(level: f32) -> String {
    format!("{}%", (level * 100.0).round() as i32)
}

pub const DANGER: Color = Color::hex(0xE5484D);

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
        Screen::Settings(v) => layout_settings(&mut l, v, theme, ui),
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

fn layout_mixer(
    l: &mut Layout,
    view: &MixerView,
    theme: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
) {
    let t = theme;
    let hovered = |h: Hit| ui.hover == Some(h);

    // Header: title, and the current output as a button that opens a list.
    let header = Rect::new(PAD, PAD, WIDTH - 2.0 * PAD, 36.0);
    l.prims.push(Prim::Text {
        r: Rect::new(header.x + 4.0, header.y, 120.0, header.h),
        text: "Fader".into(),
        size: 15.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    let out_w = (me.width(&view.output, 12.5, false) + 60.0).clamp(110.0, 220.0);
    let out = Rect::new(header.right() - out_w, header.y + 2.0, out_w, 32.0);
    l.prims.push(Prim::Rect {
        r: out,
        radius: 16.0,
        fill: if hovered(Hit::Output) {
            t.card_hover
        } else {
            t.card
        },
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Headphones,
        cx: out.x + 18.0,
        cy: out.center_y(),
        size: 14.0,
        color: t.text2,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(out.x + 32.0, out.y, out.w - 56.0, out.h),
        text: view.output.clone(),
        size: 12.5,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Chevron,
        cx: out.right() - 16.0,
        cy: out.center_y(),
        size: 10.0,
        color: t.text2,
    });
    l.hits.push((out, Hit::Output));

    let mut y = header.bottom() + 10.0;
    let card_w = WIDTH - 2.0 * PAD;

    for (i, ch) in view.channels.iter().enumerate() {
        let slot = Slot::Channel(i);
        let accent = channel_color(&ch.name, i);
        let card = Rect::new(PAD, y, card_w, CARD_H);
        slider_card(
            l,
            t,
            ui,
            card,
            slot,
            accent,
            &ch.name,
            &ch.detail,
            ch.level,
            ch.muted,
            Badge::Letter(ch.name.chars().next().unwrap_or('?')),
        );
        y += CARD_H + GAP;
    }

    // Dual output: a switch, and its own slider while it's on.
    let m = &view.mirror;
    let accent = Color::hex(0x0EA5E9);
    if m.on {
        let card = Rect::new(PAD, y, card_w, CARD_H + 10.0);
        let detail = format!("Also on {}", m.device.as_deref().unwrap_or("second device"));
        slider_card(
            l,
            t,
            ui,
            card,
            Slot::Mirror,
            accent,
            "Dual output",
            &detail,
            m.level,
            m.muted,
            Badge::Icon(Icon::Speakers),
        );
        switch(
            l,
            t,
            ui,
            Rect::new(card.right() - 58.0, card.y + 16.0, 42.0, 22.0),
            true,
            accent,
        );
        y += card.h + GAP;
    } else {
        let card = Rect::new(PAD, y, card_w, 64.0);
        l.prims.push(Prim::Rect {
            r: card,
            radius: 10.0,
            fill: if hovered(Hit::MirrorSwitch) {
                t.card_hover
            } else {
                t.card
            },
            stroke: Some(t.border),
        });
        badge(
            l,
            card.x + 30.0,
            card.center_y(),
            Badge::Icon(Icon::Speakers),
            accent.with_alpha(if t.dark { 70 } else { 40 }),
            accent,
        );
        l.prims.push(Prim::Text {
            r: Rect::new(card.x + 56.0, card.y + 12.0, 200.0, 20.0),
            text: "Dual output".into(),
            size: 14.0,
            bold: true,
            color: t.text,
            align: Align::Left,
        });
        let detail = match &m.device {
            Some(d) => format!("Also play on {d}"),
            None => "Name a second device in settings".into(),
        };
        l.prims.push(Prim::Text {
            r: Rect::new(card.x + 56.0, card.y + 32.0, 220.0, 18.0),
            text: detail,
            size: 12.0,
            bold: false,
            color: t.text2,
            align: Align::Left,
        });
        switch(
            l,
            t,
            ui,
            Rect::new(card.right() - 58.0, card.center_y() - 11.0, 42.0, 22.0),
            false,
            accent,
        );
        l.hits.push((card, Hit::MirrorSwitch));
        y += card.h + GAP;
    }

    // Footer: into the group editor, and the settings file.
    let foot = Rect::new(PAD, y + 2.0, card_w, 30.0);
    text_button(
        l,
        t,
        ui,
        Rect::new(foot.x, foot.y, 118.0, foot.h),
        Icon::Pencil,
        "Edit groups",
        Hit::EditGroups,
    );
    text_button(
        l,
        t,
        ui,
        Rect::new(foot.right() - 92.0, foot.y, 92.0, foot.h),
        Icon::Gear,
        "Settings",
        Hit::Settings,
    );
    l.height = foot.bottom() + PAD;
}

fn text_button(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    icon: Icon,
    label: &str,
    hit: Hit,
) {
    if ui.hover == Some(hit) {
        l.prims.push(Prim::Rect {
            r,
            radius: 8.0,
            fill: t.card_hover,
            stroke: None,
        });
    }
    l.prims.push(Prim::Icon {
        icon,
        cx: r.x + 18.0,
        cy: r.center_y(),
        size: 13.0,
        color: t.text2,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 32.0, r.y, r.w - 36.0, r.h),
        text: label.into(),
        size: 12.5,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    l.hits.push((r, hit));
}

fn icon_button(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    icon: Icon,
    color: Color,
    hit: Hit,
) {
    if ui.hover == Some(hit) {
        l.prims.push(Prim::Rect {
            r,
            radius: 8.0,
            fill: t.card_hover,
            stroke: None,
        });
    }
    l.prims.push(Prim::Icon {
        icon,
        cx: r.x + r.w / 2.0,
        cy: r.center_y(),
        size: 14.0,
        color,
    });
    l.hits.push((r, hit));
}

/// Back arrow, title, and room for one button on the right.
fn page_header(l: &mut Layout, t: &Theme, ui: &Interaction, title: &str) -> Rect {
    let header = Rect::new(PAD, PAD, WIDTH - 2.0 * PAD, 36.0);
    icon_button(
        l,
        t,
        ui,
        Rect::new(header.x, header.y + 2.0, 32.0, 32.0),
        Icon::Back,
        t.text,
        Hit::Back,
    );
    l.prims.push(Prim::Text {
        r: Rect::new(header.x + 40.0, header.y, header.w - 140.0, header.h),
        text: title.into(),
        size: 15.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    header
}

fn section_label(l: &mut Layout, t: &Theme, y: f32, text: &str) -> f32 {
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, 200.0, 18.0),
        text: text.into(),
        size: 11.5,
        bold: true,
        color: t.text2,
        align: Align::Left,
    });
    y + 22.0
}

fn layout_settings(l: &mut Layout, v: &SettingsView, t: &Theme, ui: &Interaction) {
    let header = page_header(l, t, ui, "Settings");
    let accent = channel_color("", 0);
    let w = WIDTH - 2.0 * PAD;
    let mut y = header.bottom() + 10.0;

    let row_h = 64.0;
    let rows = [
        (
            v.startup_title.as_str(),
            "Runs in the background from sign-in",
            v.start_with_windows,
            Hit::StartupSwitch,
        ),
        (
            "Level popup",
            "Show the level when a hotkey changes it",
            v.popup,
            Hit::PopupSwitch,
        ),
    ];
    let card = Rect::new(PAD, y, w, row_h * rows.len() as f32);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    for (i, (title, detail, on, hit)) in rows.into_iter().enumerate() {
        let row = Rect::new(card.x, card.y + i as f32 * row_h, card.w, row_h);
        if i > 0 {
            l.prims.push(Prim::Rect {
                r: Rect::new(row.x + 14.0, row.y, row.w - 28.0, 1.0),
                radius: 0.0,
                fill: t.border,
                stroke: None,
            });
        }
        l.prims.push(Prim::Text {
            r: Rect::new(row.x + 16.0, row.y + 12.0, row.w - 90.0, 20.0),
            text: title.into(),
            size: 13.5,
            bold: true,
            color: t.text,
            align: Align::Left,
        });
        l.prims.push(Prim::Text {
            r: Rect::new(row.x + 16.0, row.y + 32.0, row.w - 90.0, 18.0),
            text: detail.into(),
            size: 12.0,
            bold: false,
            color: t.text2,
            align: Align::Left,
        });
        toggle(
            l,
            t,
            ui,
            Rect::new(row.right() - 58.0, row.center_y() - 11.0, 42.0, 22.0),
            on,
            accent,
            hit,
        );
        // The whole row flips the switch, not just the switch itself.
        l.hits.push((row, hit));
    }
    y = card.bottom() + GAP;

    let file = Rect::new(PAD, y, w, row_h);
    let hov = ui.hover == Some(Hit::OpenFile);
    l.prims.push(Prim::Rect {
        r: file,
        radius: 10.0,
        fill: if hov { t.card_hover } else { t.card },
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Text {
        r: Rect::new(file.x + 16.0, file.y + 12.0, file.w - 60.0, 20.0),
        text: "Settings file".into(),
        size: 13.5,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(file.x + 16.0, file.y + 32.0, file.w - 60.0, 18.0),
        text: "Dual output devices, routes and more".into(),
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::ChevronRight,
        cx: file.right() - 18.0,
        cy: file.center_y(),
        size: 11.0,
        color: t.text2,
    });
    l.hits.push((file, Hit::OpenFile));
    y = file.bottom() + GAP;

    // Back up or move a setup: the whole settings file in one go.
    let card = Rect::new(PAD, y, w, row_h);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 16.0, card.y + 12.0, card.w - 200.0, 20.0),
        text: "Back up or move".into(),
        size: 13.5,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 16.0, card.y + 32.0, card.w - 200.0, 18.0),
        text: "Groups, keys and devices".into(),
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    for (k, (label, hit)) in [("Import", Hit::Import), ("Export", Hit::Export)]
        .into_iter()
        .enumerate()
    {
        let r = Rect::new(
            card.right() - 14.0 - (k as f32 + 1.0) * 80.0 - k as f32 * 8.0,
            card.center_y() - 16.0,
            80.0,
            32.0,
        );
        let hov = ui.hover == Some(hit);
        l.prims.push(Prim::Rect {
            r,
            radius: 16.0,
            fill: if hov { t.card_hover } else { t.bg },
            stroke: Some(t.border),
        });
        l.prims.push(Prim::Text {
            r,
            text: label.into(),
            size: 12.5,
            bold: true,
            color: t.text,
            align: Align::Center,
        });
        l.hits.push((r, hit));
    }
    y = card.bottom() + 6.0;
    if let Some(msg) = &v.message {
        l.prims.push(Prim::Text {
            r: Rect::new(PAD + 4.0, y, w - 8.0, 22.0),
            text: msg.text.clone(),
            size: 12.0,
            bold: false,
            color: if msg.error {
                DANGER
            } else {
                channel_color("", 0)
            },
            align: Align::Left,
        });
        y += 24.0;
    }
    y += GAP - 6.0;

    // Updates: where the last check stands, a button, and the automatic switch.
    let u = &v.updates;
    let card = Rect::new(PAD, y, w, row_h * 2.0);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    let button_w = if u.action.is_some() { 104.0 } else { 0.0 };
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 16.0, card.y + 12.0, card.w - 40.0 - button_w, 20.0),
        text: "Updates".into(),
        size: 13.5,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 16.0, card.y + 32.0, card.w - 40.0 - button_w, 18.0),
        text: u.status.clone(),
        size: 12.0,
        bold: false,
        color: if u.error { DANGER } else { t.text2 },
        align: Align::Left,
    });
    if let Some(label) = &u.action {
        let r = Rect::new(
            card.right() - 14.0 - button_w,
            card.y + row_h / 2.0 - 16.0,
            button_w,
            32.0,
        );
        let hov = ui.hover == Some(Hit::UpdateAction);
        let accent = channel_color("", 0);
        l.prims.push(Prim::Rect {
            r,
            radius: 16.0,
            fill: if hov {
                accent
            } else {
                accent.with_alpha(if t.dark { 60 } else { 36 })
            },
            stroke: None,
        });
        l.prims.push(Prim::Text {
            r,
            text: label.clone(),
            size: 12.5,
            bold: true,
            color: if hov { Color::hex(0xFFFFFF) } else { accent },
            align: Align::Center,
        });
        l.hits.push((r, Hit::UpdateAction));
    }
    let row = Rect::new(card.x, card.y + row_h, card.w, row_h);
    l.prims.push(Prim::Rect {
        r: Rect::new(row.x + 14.0, row.y, row.w - 28.0, 1.0),
        radius: 0.0,
        fill: t.border,
        stroke: None,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + 16.0, row.y + 12.0, row.w - 90.0, 20.0),
        text: "Update automatically".into(),
        size: 13.5,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + 16.0, row.y + 32.0, row.w - 90.0, 18.0),
        text: "Install new versions as soon as they're out".into(),
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    toggle(
        l,
        t,
        ui,
        Rect::new(row.right() - 58.0, row.center_y() - 11.0, 42.0, 22.0),
        u.auto,
        channel_color("", 0),
        Hit::AutoUpdateSwitch,
    );
    l.hits.push((row, Hit::AutoUpdateSwitch));
    y = card.bottom() + 6.0;
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, w - 8.0, 26.0),
        text: v.version.clone(),
        size: 11.5,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.height = y + 26.0 + PAD;
}

fn layout_picker(l: &mut Layout, v: &PickerView, t: &Theme, ui: &Interaction) {
    let header = page_header(l, t, ui, &v.title);
    let w = WIDTH - 2.0 * PAD;
    let mut y = header.bottom() + 10.0;
    let row_h = 52.0;
    let card = Rect::new(PAD, y, w, row_h * v.items.len().max(1) as f32);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    if v.items.is_empty() {
        l.prims.push(Prim::Text {
            r: card,
            text: v.empty.clone(),
            size: 12.5,
            bold: false,
            color: t.text2,
            align: Align::Center,
        });
    }
    let accent = channel_color("", 0);
    for (i, item) in v.items.iter().enumerate() {
        let row = Rect::new(card.x, card.y + i as f32 * row_h, card.w, row_h);
        let hit = Hit::Pick(i);
        if ui.hover == Some(hit) {
            l.prims.push(Prim::Rect {
                r: row.grow(-4.0, -3.0),
                radius: 8.0,
                fill: t.card_hover,
                stroke: None,
            });
        }
        if i > 0 {
            l.prims.push(Prim::Rect {
                r: Rect::new(row.x + 14.0, row.y, row.w - 28.0, 1.0),
                radius: 0.0,
                fill: t.border,
                stroke: None,
            });
        }
        let text_w = row.w - 60.0;
        if item.detail.is_empty() {
            l.prims.push(Prim::Text {
                r: Rect::new(row.x + 16.0, row.y, text_w, row.h),
                text: item.label.clone(),
                size: 13.5,
                bold: item.selected,
                color: t.text,
                align: Align::Left,
            });
        } else {
            l.prims.push(Prim::Text {
                r: Rect::new(row.x + 16.0, row.y + 8.0, text_w, 20.0),
                text: item.label.clone(),
                size: 13.5,
                bold: item.selected,
                color: t.text,
                align: Align::Left,
            });
            l.prims.push(Prim::Text {
                r: Rect::new(row.x + 16.0, row.y + 27.0, text_w, 17.0),
                text: item.detail.clone(),
                size: 11.5,
                bold: false,
                color: t.text2,
                align: Align::Left,
            });
        }
        if item.selected {
            l.prims.push(Prim::Circle {
                cx: row.right() - 24.0,
                cy: row.center_y(),
                radius: 5.0,
                fill: accent,
                stroke: None,
            });
        }
        l.hits.push((row, hit));
    }
    y = card.bottom() + PAD;
    l.height = y;
}

fn layout_groups(
    l: &mut Layout,
    groups: &[GroupSummary],
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
) {
    let header = page_header(l, t, ui, "Groups");
    let add = Rect::new(header.right() - 78.0, header.y + 2.0, 78.0, 32.0);
    let hov = ui.hover == Some(Hit::AddGroup);
    let accent = channel_color("", 0);
    l.prims.push(Prim::Rect {
        r: add,
        radius: 16.0,
        fill: if hov {
            accent
        } else {
            accent.with_alpha(if t.dark { 60 } else { 36 })
        },
        stroke: None,
    });
    let fg = if hov { Color::hex(0xFFFFFF) } else { accent };
    l.prims.push(Prim::Icon {
        icon: Icon::Plus,
        cx: add.x + 18.0,
        cy: add.center_y(),
        size: 12.0,
        color: fg,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(add.x + 28.0, add.y, add.w - 32.0, add.h),
        text: "New".into(),
        size: 12.5,
        bold: true,
        color: fg,
        align: Align::Left,
    });
    l.hits.push((add, Hit::AddGroup));

    let mut y = header.bottom() + 10.0;
    let w = WIDTH - 2.0 * PAD;
    if groups.is_empty() {
        let card = Rect::new(PAD, y, w, 64.0);
        l.prims.push(Prim::Rect {
            r: card,
            radius: 10.0,
            fill: t.card,
            stroke: Some(t.border),
        });
        l.prims.push(Prim::Text {
            r: card,
            text: "No groups yet. Press New to make one.".into(),
            size: 12.5,
            bold: false,
            color: t.text2,
            align: Align::Center,
        });
        y += 64.0 + GAP;
    }
    for (i, g) in groups.iter().enumerate() {
        let card = Rect::new(PAD, y, w, 64.0);
        let hit = Hit::OpenGroup(i);
        l.prims.push(Prim::Rect {
            r: card,
            radius: 10.0,
            fill: if ui.hover == Some(hit) {
                t.card_hover
            } else {
                t.card
            },
            stroke: Some(t.border),
        });
        let accent = channel_color(&g.name, i);
        badge(
            l,
            card.x + 30.0,
            card.center_y(),
            Badge::Letter(g.name.chars().next().unwrap_or('?')),
            accent.with_alpha(if t.dark { 70 } else { 40 }),
            accent,
        );
        let keys_w = if g.keys.is_empty() {
            0.0
        } else {
            me.width(&g.keys, 11.5, false).min(110.0) + 8.0
        };
        let text_w = card.w - 56.0 - 36.0 - keys_w;
        l.prims.push(Prim::Text {
            r: Rect::new(card.x + 56.0, card.y + 11.0, text_w, 20.0),
            text: g.name.clone(),
            size: 14.0,
            bold: true,
            color: t.text,
            align: Align::Left,
        });
        let apps = if g.apps.is_empty() {
            "No apps yet".to_string()
        } else {
            g.apps.clone()
        };
        l.prims.push(Prim::Text {
            r: Rect::new(card.x + 56.0, card.y + 31.0, text_w, 18.0),
            text: apps,
            size: 12.0,
            bold: false,
            color: t.text2,
            align: Align::Left,
        });
        if keys_w > 0.0 {
            l.prims.push(Prim::Text {
                r: Rect::new(card.right() - 36.0 - keys_w, card.y, keys_w, card.h),
                text: g.keys.clone(),
                size: 11.5,
                bold: false,
                color: t.text2,
                align: Align::Right,
            });
        }
        l.prims.push(Prim::Icon {
            icon: Icon::ChevronRight,
            cx: card.right() - 18.0,
            cy: card.center_y(),
            size: 11.0,
            color: t.text2,
        });
        l.hits.push((card, hit));
        y += 64.0 + GAP;
    }
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, w - 8.0, 26.0),
        text: "Changes save as you make them.".into(),
        size: 11.5,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.height = y + 26.0 + PAD;
}

fn layout_group(l: &mut Layout, g: &GroupEditView, t: &Theme, ui: &Interaction, me: &dyn Measure) {
    let header = page_header(l, t, ui, &g.name);
    if g.confirm_delete {
        let r = Rect::new(header.right() - 118.0, header.y + 2.0, 118.0, 32.0);
        l.prims.push(Prim::Rect {
            r,
            radius: 16.0,
            fill: DANGER,
            stroke: None,
        });
        l.prims.push(Prim::Icon {
            icon: Icon::Trash,
            cx: r.x + 18.0,
            cy: r.center_y(),
            size: 12.0,
            color: Color::hex(0xFFFFFF),
        });
        l.prims.push(Prim::Text {
            r: Rect::new(r.x + 30.0, r.y, r.w - 34.0, r.h),
            text: "Delete group".into(),
            size: 12.5,
            bold: true,
            color: Color::hex(0xFFFFFF),
            align: Align::Left,
        });
        l.hits.push((r, Hit::DeleteGroup));
    } else {
        let del = Rect::new(header.right() - 32.0, header.y + 2.0, 32.0, 32.0);
        let color = if ui.hover == Some(Hit::DeleteGroup) {
            DANGER
        } else {
            t.text2
        };
        icon_button(l, t, ui, del, Icon::Trash, color, Hit::DeleteGroup);
    }
    let accent = channel_color(&g.name, g.index);
    let w = WIDTH - 2.0 * PAD;
    let mut y = header.bottom() + 8.0;

    // Name
    y = section_label(l, t, y, "NAME");
    let field = Rect::new(PAD, y, w, 40.0);
    let focus = g.editing_name;
    l.prims.push(Prim::Rect {
        r: field,
        radius: 8.0,
        fill: if focus {
            t.card
        } else if ui.hover == Some(Hit::NameField) {
            t.card_hover
        } else {
            t.card
        },
        stroke: Some(if focus { accent } else { t.border }),
    });
    let tx = field.x + 14.0;
    l.prims.push(Prim::Text {
        r: Rect::new(tx, field.y, field.w - 28.0, field.h),
        text: g.name.clone(),
        size: 13.5,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    if focus {
        let cx = (tx + me.width(&g.name, 13.5, false) + 1.0).min(field.right() - 14.0);
        l.prims.push(Prim::Caret {
            x: cx,
            y: field.y + 11.0,
            h: 18.0,
            color: accent,
        });
    }
    l.hits.push((field, Hit::NameField));
    y = field.bottom() + 16.0;

    // Apps, as chips that wrap.
    y = section_label(l, t, y, "APPS");
    let inner_x = PAD + 12.0;
    let max_x = PAD + w - 12.0;
    let chip_h = 30.0;
    let mut cx = inner_x;
    let mut cy = y + 12.0;
    let mut chips: Vec<(Rect, Option<usize>, String)> = Vec::new();
    for (j, app) in g.apps.iter().enumerate() {
        let cw = me.width(app, 12.5, false) + 46.0;
        if cx + cw > max_x && cx > inner_x {
            cx = inner_x;
            cy += chip_h + 8.0;
        }
        chips.push((
            Rect::new(cx, cy, cw.min(max_x - inner_x), chip_h),
            Some(j),
            app.clone(),
        ));
        cx += cw + 8.0;
    }
    let add_w = me.width("Add app", 12.5, true) + 44.0;
    if cx + add_w > max_x && cx > inner_x {
        cx = inner_x;
        cy += chip_h + 8.0;
    }
    chips.push((Rect::new(cx, cy, add_w, chip_h), None, "Add app".into()));
    let card = Rect::new(PAD, y, w, cy + chip_h + 12.0 - y);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    for (r, j, label) in chips {
        match j {
            Some(j) => {
                l.prims.push(Prim::Rect {
                    r,
                    radius: chip_h / 2.0,
                    fill: accent.with_alpha(if t.dark { 55 } else { 30 }),
                    stroke: None,
                });
                l.prims.push(Prim::Text {
                    r: Rect::new(r.x + 14.0, r.y, r.w - 40.0, r.h),
                    text: label,
                    size: 12.5,
                    bold: false,
                    color: t.text,
                    align: Align::Left,
                });
                let x = Rect::new(r.right() - 28.0, r.y + 3.0, 24.0, 24.0);
                let hov = ui.hover == Some(Hit::RemoveApp(j));
                if hov {
                    l.prims.push(Prim::Circle {
                        cx: x.x + 12.0,
                        cy: x.center_y(),
                        radius: 10.0,
                        fill: t.border,
                        stroke: None,
                    });
                }
                l.prims.push(Prim::Icon {
                    icon: Icon::Close,
                    cx: x.x + 12.0,
                    cy: x.center_y(),
                    size: 9.0,
                    color: if hov { t.text } else { t.text2 },
                });
                l.hits.push((x, Hit::RemoveApp(j)));
            }
            None => {
                let hov = ui.hover == Some(Hit::AddApp);
                l.prims.push(Prim::Rect {
                    r,
                    radius: chip_h / 2.0,
                    fill: if hov { t.card_hover } else { t.card },
                    stroke: Some(if hov { accent } else { t.text2.with_alpha(120) }),
                });
                l.prims.push(Prim::Icon {
                    icon: Icon::Plus,
                    cx: r.x + 17.0,
                    cy: r.center_y(),
                    size: 11.0,
                    color: accent,
                });
                l.prims.push(Prim::Text {
                    r: Rect::new(r.x + 28.0, r.y, r.w - 32.0, r.h),
                    text: label,
                    size: 12.5,
                    bold: true,
                    color: accent,
                    align: Align::Left,
                });
                l.hits.push((r, Hit::AddApp));
            }
        }
    }
    y = card.bottom() + 16.0;

    // Hotkeys: click a key, press the new one.
    y = section_label(l, t, y, "HOTKEYS");
    let row_h = 44.0;
    let card = Rect::new(PAD, y, w, row_h * 3.0);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    for (k, kind) in KeyKind::ALL.iter().enumerate() {
        let row = Rect::new(card.x, card.y + k as f32 * row_h, card.w, row_h);
        if k > 0 {
            l.prims.push(Prim::Rect {
                r: Rect::new(row.x + 14.0, row.y, row.w - 28.0, 1.0),
                radius: 0.0,
                fill: t.border,
                stroke: None,
            });
        }
        l.prims.push(Prim::Text {
            r: Rect::new(row.x + 16.0, row.y, 120.0, row.h),
            text: kind.label().into(),
            size: 13.0,
            bold: false,
            color: t.text,
            align: Align::Left,
        });
        let recording = g.recording == Some(*kind);
        let (label, color) = if recording {
            ("Press keys…".to_string(), accent)
        } else {
            match &g.keys[k] {
                Some(key) => (key.clone(), t.text),
                None => ("Not set".to_string(), t.text2),
            }
        };
        let kw = (me.width(&label, 12.5, true) + 28.0).max(84.0);
        let chip = Rect::new(row.right() - 14.0 - kw, row.y + 8.0, kw, row_h - 16.0);
        let hit = Hit::KeyChip(*kind);
        l.prims.push(Prim::Rect {
            r: chip,
            radius: 7.0,
            fill: if recording {
                accent.with_alpha(if t.dark { 50 } else { 28 })
            } else if ui.hover == Some(hit) {
                t.card_hover
            } else {
                t.bg
            },
            stroke: Some(if recording { accent } else { t.border }),
        });
        l.prims.push(Prim::Text {
            r: chip,
            text: label,
            size: 12.5,
            bold: true,
            color,
            align: Align::Center,
        });
        l.hits.push((chip.grow(4.0, 4.0), hit));
    }
    y = card.bottom() + 6.0;
    let tip = if g.recording.is_some() {
        "Esc cancels, Backspace clears the key."
    } else {
        "Click a key, then press the new one. F keys work alone."
    };
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, w - 8.0, 20.0),
        text: tip.into(),
        size: 11.5,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    y += 20.0 + 12.0;

    // Start level
    y = section_label(l, t, y, "START LEVEL");
    let on = g.start.is_some();
    let card = Rect::new(PAD, y, w, if on { 92.0 } else { 52.0 });
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 16.0, card.y + 6.0, card.w - 90.0, 40.0),
        text: "Set this level when an app opens".into(),
        size: 13.0,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    let sw = Rect::new(card.right() - 58.0, card.y + 15.0, 42.0, 22.0);
    toggle(l, t, ui, sw, on, accent, Hit::StartSwitch);
    if let Some(level) = g.start {
        l.prims.push(Prim::Text {
            r: Rect::new(card.right() - 66.0, card.y + 50.0, 50.0, 30.0),
            text: pct(level),
            size: 13.0,
            bold: true,
            color: t.text,
            align: Align::Right,
        });
        let track = Rect::new(card.x + 18.0, card.y + 63.0, card.w - 18.0 - 82.0, 4.0);
        slider(l, t, ui, track, Slot::Start, level, false, accent);
    }
    y = card.bottom() + 10.0;

    if let Some(e) = &g.error {
        l.prims.push(Prim::Text {
            r: Rect::new(PAD + 4.0, y, w - 8.0, 20.0),
            text: e.clone(),
            size: 12.0,
            bold: false,
            color: DANGER,
            align: Align::Left,
        });
        y += 24.0;
    }
    l.height = y + PAD - 4.0;
}

enum Badge {
    Letter(char),
    Icon(Icon),
}

fn badge(l: &mut Layout, cx: f32, cy: f32, b: Badge, fill: Color, fg: Color) {
    l.prims.push(Prim::Circle {
        cx,
        cy,
        radius: 17.0,
        fill,
        stroke: None,
    });
    match b {
        Badge::Letter(c) => l.prims.push(Prim::Text {
            r: Rect::new(cx - 17.0, cy - 17.0, 34.0, 34.0),
            text: c.to_uppercase().collect(),
            size: 15.0,
            bold: true,
            color: fg,
            align: Align::Center,
        }),
        Badge::Icon(i) => l.prims.push(Prim::Icon {
            icon: i,
            cx,
            cy,
            size: 16.0,
            color: fg,
        }),
    }
}

fn switch(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, on: bool, accent: Color) {
    toggle(l, t, ui, r, on, accent, Hit::MirrorSwitch)
}

fn toggle(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, on: bool, accent: Color, hit: Hit) {
    let hover = ui.hover == Some(hit);
    let fill = if on {
        accent
    } else if hover {
        t.card_hover
    } else {
        t.card
    };
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill,
        stroke: if on { None } else { Some(t.text2) },
    });
    let knob_r = if on { 7.0 } else { 6.0 };
    let cx = if on { r.right() - 11.0 } else { r.x + 11.0 };
    let knob = if on { Color::hex(0xFFFFFF) } else { t.text2 };
    l.prims.push(Prim::Circle {
        cx,
        cy: r.center_y(),
        radius: knob_r,
        fill: knob,
        stroke: None,
    });
    l.hits.push((r.grow(6.0, 6.0), hit));
}

#[allow(clippy::too_many_arguments)]
fn slider_card(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    card: Rect,
    slot: Slot,
    accent: Color,
    name: &str,
    detail: &str,
    level: f32,
    muted: bool,
    b: Badge,
) {
    let active = ui
        .hover
        .is_some_and(|h| matches!(h, Hit::Card(s) | Hit::Slider(s) | Hit::Mute(s) if s == slot))
        || ui.dragging == Some(slot);
    l.prims.push(Prim::Rect {
        r: card,
        radius: 10.0,
        fill: if active { t.card_hover } else { t.card },
        stroke: Some(t.border),
    });
    l.hits.push((card, Hit::Card(slot)));

    let top = card.y + 12.0;
    badge(
        l,
        card.x + 30.0,
        top + 17.0,
        b,
        accent.with_alpha(if t.dark { 70 } else { 40 }),
        accent,
    );
    let is_mirror = slot == Slot::Mirror;
    // Leave room for the level, the mute button and (dual output) the switch.
    let text_w = card.w - 56.0 - if is_mirror { 162.0 } else { 108.0 };
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, top - 1.0, text_w, 20.0),
        text: name.into(),
        size: 14.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, top + 18.0, text_w, 18.0),
        text: detail.into(),
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });

    // Level and mute button on the right (left of the switch for dual output).
    let right = if is_mirror {
        card.right() - 66.0
    } else {
        card.right() - 12.0
    };
    let mute = Rect::new(right - 32.0, top + 1.0, 32.0, 32.0);
    if ui.hover == Some(Hit::Mute(slot)) || muted {
        l.prims.push(Prim::Rect {
            r: mute,
            radius: 8.0,
            fill: if muted {
                Color::hex(0xE5484D).with_alpha(40)
            } else {
                t.border
            },
            stroke: None,
        });
    }
    l.prims.push(Prim::Icon {
        icon: if muted { Icon::Muted } else { Icon::Volume },
        cx: mute.x + 16.0,
        cy: mute.center_y(),
        size: 15.0,
        color: if muted { Color::hex(0xE5484D) } else { t.text2 },
    });
    l.hits.push((mute, Hit::Mute(slot)));
    l.prims.push(Prim::Text {
        r: Rect::new(mute.x - 56.0, top, 50.0, 34.0),
        text: if muted { "Muted".into() } else { pct(level) },
        size: 14.0,
        bold: true,
        color: if muted { t.text2 } else { t.text },
        align: Align::Right,
    });

    // The slider runs under the text, full width of the card's content.
    let track = Rect::new(
        card.x + 56.0,
        card.bottom() - 24.0,
        card.w - 56.0 - 24.0,
        4.0,
    );
    slider(l, t, ui, track, slot, level, muted, accent);
}

#[allow(clippy::too_many_arguments)]
fn slider(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    track: Rect,
    slot: Slot,
    level: f32,
    muted: bool,
    accent: Color,
) {
    let fill = if muted { t.muted_fill } else { accent };
    l.prims.push(Prim::Rect {
        r: track,
        radius: 2.0,
        fill: t.track,
        stroke: None,
    });
    let fw = track.w * level.clamp(0.0, 1.0);
    if fw > 0.5 {
        l.prims.push(Prim::Rect {
            r: Rect::new(track.x, track.y, fw, track.h),
            radius: 2.0,
            fill,
            stroke: None,
        });
    }
    let grabbing = ui.dragging == Some(slot) || ui.hover == Some(Hit::Slider(slot));
    let tx = track.x + fw;
    l.prims.push(Prim::Circle {
        cx: tx,
        cy: track.center_y(),
        radius: 10.0,
        fill: t.thumb,
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Circle {
        cx: tx,
        cy: track.center_y(),
        radius: if grabbing { 6.5 } else { 5.0 },
        fill,
        stroke: None,
    });
    l.tracks.push((slot, track));
    l.hits.push((
        Rect::new(track.x - 12.0, track.y - 14.0, track.w + 24.0, 32.0),
        Hit::Slider(slot),
    ));
}

/// "Chrome, Spotify +2" from a list of app names.
pub fn summarize_apps(names: &[String]) -> String {
    if names.is_empty() {
        return "Nothing playing".into();
    }
    let shown: Vec<&str> = names.iter().take(2).map(String::as_str).collect();
    let more = names.len().saturating_sub(2);
    if more > 0 {
        format!("{} +{more}", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// `discord` -> `Discord`, `valorant-win64-shipping` -> `Valorant`.
pub fn pretty_app(exe: &str) -> String {
    let base = exe.split(['-', '_']).next().unwrap_or(exe);
    let base = if base.is_empty() { exe } else { base };
    let mut c = base.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(mirror_on: bool) -> MixerView {
        MixerView {
            output: "Headphones".into(),
            channels: vec![
                ChannelView {
                    name: "Everything".into(),
                    detail: "Chrome, Spotify +2".into(),
                    level: 0.7,
                    muted: false,
                },
                ChannelView {
                    name: "Discord".into(),
                    detail: "Discord".into(),
                    level: 0.4,
                    muted: true,
                },
            ],
            mirror: MirrorView {
                device: Some("Speakers".into()),
                on: mirror_on,
                level: 0.5,
                muted: false,
            },
        }
    }

    fn mixer(mirror_on: bool) -> Screen {
        Screen::Mixer(view(mirror_on))
    }

    fn lay(s: &Screen) -> Layout {
        layout(s, &Theme::DARK, &Interaction::default(), &Approx)
    }

    fn find(l: &Layout, h: Hit) -> Option<(f32, f32)> {
        for yi in 0..(l.height as i32) {
            for xi in 0..(l.width as i32) {
                if l.hit(xi as f32, yi as f32) == Some(h) {
                    return Some((xi as f32, yi as f32));
                }
            }
        }
        None
    }

    fn group(recording: Option<KeyKind>, start: Option<f32>) -> Screen {
        Screen::Group(GroupEditView {
            index: 1,
            name: "Discord".into(),
            editing_name: false,
            apps: vec![
                "Discord".into(),
                "Teamspeak".into(),
                "Everything else".into(),
                "Windows sounds".into(),
            ],
            start,
            keys: [Some("Shift+F8".into()), Some("Shift+F7".into()), None],
            recording,
            error: None,
            confirm_delete: false,
        })
    }

    #[test]
    fn grows_with_content() {
        let a = lay(&mixer(false));
        let b = lay(&mixer(true));
        assert!(b.height > a.height, "the dual output slider adds height");
        let mut v = view(false);
        v.channels.pop();
        assert!(lay(&Screen::Mixer(v)).height < a.height);
        assert_eq!(a.width, WIDTH);
    }

    #[test]
    fn sliders_hit_and_map_to_levels() {
        let l = lay(&mixer(true));
        for slot in [Slot::Channel(0), Slot::Channel(1), Slot::Mirror] {
            let t = l.track(slot).unwrap();
            assert_eq!(
                l.hit(t.x + t.w / 2.0, t.center_y()),
                Some(Hit::Slider(slot)),
                "{slot:?}"
            );
            assert!((l.slider_value(slot, t.x + t.w / 2.0).unwrap() - 0.5).abs() < 1e-4);
            assert_eq!(l.slider_value(slot, t.x - 50.0), Some(0.0));
            assert_eq!(l.slider_value(slot, t.right() + 50.0), Some(1.0));
            // Grabbing slightly outside the thin track still counts.
            assert_eq!(
                l.hit(t.x - 6.0, t.center_y() + 10.0),
                Some(Hit::Slider(slot))
            );
        }
    }

    #[test]
    fn buttons_are_reachable() {
        let l = layout(
            &mixer(false),
            &Theme::LIGHT,
            &Interaction::default(),
            &Approx,
        );
        for h in [
            Hit::Output,
            Hit::Settings,
            Hit::EditGroups,
            Hit::MirrorSwitch,
            Hit::Mute(Slot::Channel(0)),
            Hit::Mute(Slot::Channel(1)),
            Hit::Card(Slot::Channel(1)),
        ] {
            assert!(find(&l, h).is_some(), "{h:?} can't be clicked");
        }
        assert!(
            find(&l, Hit::Slider(Slot::Mirror)).is_none(),
            "no dual output slider while it's off"
        );
    }

    #[test]
    fn muted_shows_muted() {
        let l = lay(&mixer(false));
        assert!(l
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "Muted")));
        assert!(l
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "70%")));
        assert!(l.prims.iter().any(|p| matches!(
            p,
            Prim::Icon {
                icon: Icon::Muted,
                ..
            }
        )));
    }

    #[test]
    fn groups_page() {
        let groups = vec![
            GroupSummary {
                name: "Everything".into(),
                apps: "Everything else, Windows sounds".into(),
                keys: "F7  F8".into(),
            },
            GroupSummary {
                name: "Discord".into(),
                apps: String::new(),
                keys: String::new(),
            },
        ];
        let l = lay(&Screen::Groups(groups));
        for h in [
            Hit::Back,
            Hit::AddGroup,
            Hit::OpenGroup(0),
            Hit::OpenGroup(1),
        ] {
            assert!(find(&l, h).is_some(), "{h:?}");
        }
        assert!(l
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "No apps yet")));
        let empty = lay(&Screen::Groups(vec![]));
        assert!(find(&empty, Hit::AddGroup).is_some());
    }

    #[test]
    fn group_editor() {
        let l = lay(&group(None, None));
        for h in [
            Hit::Back,
            Hit::DeleteGroup,
            Hit::NameField,
            Hit::AddApp,
            Hit::StartSwitch,
            Hit::RemoveApp(0),
            Hit::RemoveApp(3),
        ] {
            assert!(find(&l, h).is_some(), "{h:?}");
        }
        for k in KeyKind::ALL {
            assert!(find(&l, Hit::KeyChip(k)).is_some(), "{k:?}");
        }
        assert!(l
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "Not set")));
        assert!(l.track(Slot::Start).is_none());
        let with_start = lay(&group(Some(KeyKind::Mute), Some(0.4)));
        assert!(with_start.height > l.height);
        assert!(with_start.track(Slot::Start).is_some());
        assert!(with_start
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "Press keys…")));
        // Chips never leave the card.
        for p in &l.prims {
            if let Prim::Rect { r, .. } = p {
                assert!(r.right() <= WIDTH + 0.01, "{r:?} spills out");
            }
        }
    }

    #[test]
    fn settings_page() {
        let v = SettingsView {
            start_with_windows: false,
            startup_title: "Start with Windows".into(),
            popup: true,
            version: "Fader 0.1.0".into(),
            message: Some(Notice {
                text: "Imported".into(),
                error: false,
            }),
            updates: UpdatesView {
                auto: true,
                status: "You have the newest version".into(),
                action: Some("Check now".into()),
                error: false,
            },
        };
        let l = lay(&Screen::Settings(v));
        assert!(l
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text == "Imported")));
        for h in [
            Hit::Export,
            Hit::Import,
            Hit::Back,
            Hit::StartupSwitch,
            Hit::PopupSwitch,
            Hit::OpenFile,
            Hit::UpdateAction,
            Hit::AutoUpdateSwitch,
        ] {
            assert!(find(&l, h).is_some(), "{h:?}");
        }
        // Clicking the row's text flips it too.
        let label = l.prims.iter().find_map(|p| match p {
            Prim::Text { r, text, .. } if text == "Start with Windows" => Some(*r),
            _ => None,
        });
        let r = label.unwrap();
        assert_eq!(l.hit(r.x + 5.0, r.center_y()), Some(Hit::StartupSwitch));
    }

    #[test]
    fn caret_only_while_typing() {
        let mut g = group(None, None);
        assert!(!lay(&g)
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Caret { .. })));
        if let Screen::Group(e) = &mut g {
            e.editing_name = true;
        }
        assert!(lay(&g)
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Caret { .. })));
    }

    #[test]
    fn app_names_read_nicely() {
        assert_eq!(summarize_apps(&[]), "Nothing playing");
        assert_eq!(summarize_apps(&["Chrome".into()]), "Chrome");
        assert_eq!(
            summarize_apps(&[
                "Chrome".into(),
                "Spotify".into(),
                "Steam".into(),
                "Valorant".into()
            ]),
            "Chrome, Spotify +2"
        );
        assert_eq!(pretty_app("discord"), "Discord");
        assert_eq!(pretty_app("valorant-win64-shipping"), "Valorant");
        assert_eq!(pretty_app("-x"), "-x");
    }

    #[test]
    fn colours_by_channel() {
        assert_eq!(channel_color("Discord", 1), Color::hex(0x5865F2));
        assert_ne!(channel_color("Everything", 0), channel_color("Music", 2));
    }
}
