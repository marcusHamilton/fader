//! Buttons, headers, switches and sliders shared by every screen.

use super::*;

/// The overlay that shows what's under the pointer, drawn over whatever is
/// there already.
pub(super) fn hover_fill(l: &mut Layout, t: &Theme, r: Rect, radius: f32) {
    l.prims.push(Prim::Rect {
        r,
        radius,
        fill: t.hover,
        stroke: None,
    });
}

pub(super) fn text_button(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    icon: Icon,
    label: &str,
    hit: Hit,
) {
    if ui.hover == Some(hit) {
        hover_fill(l, t, r, R_CTRL);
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
        size: BODY,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    l.hits.push((r, hit));
}

pub(super) fn icon_button(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    icon: Icon,
    color: Color,
    hit: Hit,
) {
    if ui.hover == Some(hit) {
        hover_fill(l, t, r, R_CTRL);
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
pub(super) fn page_header(l: &mut Layout, t: &Theme, ui: &Interaction, title: &str) -> Rect {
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
        size: TITLE,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    header
}

pub(super) fn section_label(l: &mut Layout, t: &Theme, y: f32, text: &str) -> f32 {
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, 200.0, 18.0),
        text: text.into(),
        size: SMALL,
        bold: true,
        color: t.text2,
        align: Align::Left,
    });
    y + 22.0
}

#[derive(Clone, Copy)]
pub(super) enum Badge {
    Letter(char),
    Icon(Icon),
}

/// How far a card's text column sits from the card's left edge, past the badge.
pub(super) const TEXT_X: f32 = 60.0;
/// Where a badge's centre sits from the card's left edge.
pub(super) const BADGE_X: f32 = 32.0;

/// A round badge in the accent's tint, with a letter or an icon in its ink.
pub(super) fn badge(l: &mut Layout, t: &Theme, (cx, cy): (f32, f32), b: Badge, accent: Color) {
    let fg = t.ink(accent);
    l.prims.push(Prim::Circle {
        cx,
        cy,
        radius: 16.0,
        fill: t.tint(accent, false),
        stroke: None,
    });
    match b {
        Badge::Letter(c) => l.prims.push(Prim::Text {
            r: Rect::new(cx - 16.0, cy - 16.0, 32.0, 32.0),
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

pub(super) fn switch(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    on: bool,
    accent: Color,
) {
    toggle(l, t, ui, r, on, accent, Hit::MirrorSwitch)
}

pub(super) fn toggle(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    on: bool,
    accent: Color,
    hit: Hit,
) {
    let hover = ui.hover == Some(hit);
    let fill = match (on, hover) {
        (true, false) => t.strong(accent),
        (true, true) => {
            let toward = if t.dark { ON_ACCENT } else { Color::hex(0) };
            t.strong(accent).mix(toward, 0.1)
        }
        (false, _) => t.card,
    };
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill,
        stroke: if on { None } else { Some(t.text2) },
    });
    if hover && !on {
        hover_fill(l, t, r, r.h / 2.0);
    }
    let knob_r = if on { 7.0 } else { 6.0 };
    let cx = if on { r.right() - 11.0 } else { r.x + 11.0 };
    let knob = if on { ON_ACCENT } else { t.text2 };
    l.prims.push(Prim::Circle {
        cx,
        cy: r.center_y(),
        radius: knob_r,
        fill: knob,
        stroke: None,
    });
    l.hits.push((r.grow(6.0, 6.0), hit));
}

/// What a slider card shows: a group, or dual output.
pub(super) struct SliderCard<'a> {
    pub slot: Slot,
    pub accent: Color,
    pub name: &'a str,
    pub detail: &'a str,
    pub level: f32,
    pub muted: bool,
    pub badge: Badge,
}

/// Room at the right end of a slider row for its level.
pub(super) const LEVEL_W: f32 = 48.0;

/// A card with a badge, a name and detail, a mute button, and the slider
/// along the bottom with its level at the end.
pub(super) fn slider_card(l: &mut Layout, t: &Theme, ui: &Interaction, card: Rect, c: &SliderCard) {
    let active = ui
        .hover
        .is_some_and(|h| matches!(h, Hit::Card(s) | Hit::Slider(s) | Hit::Mute(s) if s == c.slot))
        || ui.dragging == Some(c.slot);
    card_box(l, t, card, if active { t.card_hover } else { t.card });
    l.hits.push((card, Hit::Card(c.slot)));

    let top = card.y + 14.0;
    badge(l, t, (card.x + BADGE_X, top + 16.0), c.badge, c.accent);
    let is_mirror = c.slot == Slot::Mirror;
    // Leave room for the mute button and (dual output) the switch.
    let right = if is_mirror {
        card.right() - 70.0
    } else {
        card.right() - 10.0
    };
    let text_w = right - 36.0 - (card.x + TEXT_X);
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + TEXT_X, top - 2.0, text_w, 20.0),
        text: c.name.into(),
        size: STRONG,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + TEXT_X, top + 17.0, text_w, 18.0),
        text: c.detail.into(),
        size: SMALL,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    mute_button(l, t, ui, Rect::new(right - 32.0, top, 32.0, 32.0), c);
    // The slider runs under the text, with the level at its end.
    let track_x = card.x + TEXT_X;
    let track = Rect::new(
        track_x,
        card.bottom() - 24.0,
        card.right() - INSET - LEVEL_W - track_x,
        4.0,
    );
    level_text(l, t, card.right() - INSET, track, c.level, c.muted);
    let state = SliderState {
        slot: c.slot,
        level: c.level,
        muted: c.muted,
        accent: c.accent,
    };
    slider(l, t, ui, track, state);
}

/// The level as a percentage, or "Muted", right-aligned to `right` beside
/// the slider `track`.
pub(super) fn level_text(
    l: &mut Layout,
    t: &Theme,
    right: f32,
    track: Rect,
    level: f32,
    muted: bool,
) {
    l.prims.push(Prim::Text {
        r: Rect::new(
            right - LEVEL_W + 4.0,
            track.center_y() - 10.0,
            LEVEL_W - 4.0,
            20.0,
        ),
        text: if muted { "Muted".into() } else { pct(level) },
        size: BODY,
        bold: true,
        color: if muted { t.text2 } else { t.text },
        align: Align::Right,
    });
}

/// The speaker button that mutes a group, red while it's muted.
fn mute_button(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, c: &SliderCard) {
    if c.muted {
        l.prims.push(Prim::Rect {
            r,
            radius: R_CTRL,
            fill: DANGER.with_alpha(40),
            stroke: None,
        });
    }
    if ui.hover == Some(Hit::Mute(c.slot)) {
        hover_fill(l, t, r, R_CTRL);
    }
    l.prims.push(Prim::Icon {
        icon: if c.muted { Icon::Muted } else { Icon::Volume },
        cx: r.center_x(),
        cy: r.center_y(),
        size: 15.0,
        color: if c.muted { DANGER } else { t.text2 },
    });
    l.hits.push((r, Hit::Mute(c.slot)));
}

/// What a slider shows and which level it moves.
#[derive(Clone, Copy)]
pub(super) struct SliderState {
    pub slot: Slot,
    pub level: f32,
    pub muted: bool,
    pub accent: Color,
}

/// A track, its filled part and a knob; dragging it moves `state.slot`.
pub(super) fn slider(l: &mut Layout, t: &Theme, ui: &Interaction, track: Rect, state: SliderState) {
    let SliderState {
        slot,
        level,
        muted,
        accent,
    } = state;
    let fill = if muted {
        t.muted_fill
    } else {
        t.strong(accent)
    };
    l.prims.push(Prim::Rect {
        r: track,
        radius: track.h / 2.0,
        fill: t.track,
        stroke: None,
    });
    let fw = track.w * level.clamp(0.0, 1.0);
    if fw > 0.5 {
        l.prims.push(Prim::Rect {
            r: Rect::new(track.x, track.y, fw, track.h),
            radius: track.h / 2.0,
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
        stroke: Some(t.thumb_ring),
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

/// A card's rounded box with a hairline border.
pub(super) fn card_box(l: &mut Layout, t: &Theme, r: Rect, fill: Color) {
    l.prims.push(Prim::Rect {
        r,
        radius: R_CARD,
        fill,
        stroke: Some(t.border),
    });
}

/// The hairline between two rows of one card, along `row`'s top.
pub(super) fn divider(l: &mut Layout, t: &Theme, row: Rect) {
    l.prims.push(Prim::Rect {
        r: Rect::new(row.x + INSET, row.y, row.w - 2.0 * INSET, 1.0),
        radius: 0.0,
        fill: t.border,
        stroke: None,
    });
}

/// A row's bold title with a smaller detail line under it, `width` wide.
pub(super) fn title_and_detail(
    l: &mut Layout,
    t: &Theme,
    row: Rect,
    width: f32,
    (title, detail): (&str, &str),
    detail_color: Color,
) {
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + INSET, row.y + 12.0, width, 20.0),
        text: title.into(),
        size: STRONG,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + INSET, row.y + 32.0, width, 18.0),
        text: detail.into(),
        size: SMALL,
        bold: false,
        color: detail_color,
        align: Align::Left,
    });
}

/// A tinted pill in the accent colour that fills in on hover.
pub(super) fn accent_button(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    label: &str,
    hit: Hit,
) {
    let hovered = ui.hover == Some(hit);
    let accent = ACCENT;
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill: t.tint(accent, hovered),
        stroke: None,
    });
    l.prims.push(Prim::Text {
        r,
        text: label.into(),
        size: BODY,
        bold: true,
        color: t.ink(accent),
        align: Align::Center,
    });
    l.hits.push((r, hit));
}
