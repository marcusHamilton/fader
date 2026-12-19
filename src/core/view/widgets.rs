//! Buttons, headers, switches and sliders shared by every screen.

use super::*;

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
        size: 15.0,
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
        size: 11.5,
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

pub(super) fn badge(l: &mut Layout, cx: f32, cy: f32, b: Badge, fill: Color, fg: Color) {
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

/// A card with a badge, a name and detail, the level, a mute button and a
/// slider along the bottom.
pub(super) fn slider_card(l: &mut Layout, t: &Theme, ui: &Interaction, card: Rect, c: &SliderCard) {
    let active = ui
        .hover
        .is_some_and(|h| matches!(h, Hit::Card(s) | Hit::Slider(s) | Hit::Mute(s) if s == c.slot))
        || ui.dragging == Some(c.slot);
    card_box(l, t, card, if active { t.card_hover } else { t.card });
    l.hits.push((card, Hit::Card(c.slot)));

    let top = card.y + 12.0;
    let tint = c.accent.with_alpha(if t.dark { 70 } else { 40 });
    badge(l, card.x + 30.0, top + 17.0, c.badge, tint, c.accent);
    let is_mirror = c.slot == Slot::Mirror;
    // Leave room for the level, the mute button and (dual output) the switch.
    let text_w = card.w - 56.0 - if is_mirror { 162.0 } else { 108.0 };
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, top - 1.0, text_w, 20.0),
        text: c.name.into(),
        size: 14.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, top + 18.0, text_w, 18.0),
        text: c.detail.into(),
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    // Left of the switch for dual output.
    let right = if is_mirror {
        card.right() - 66.0
    } else {
        card.right() - 12.0
    };
    level_and_mute(l, t, ui, right, top, c);
    // The slider runs under the text, full width of the card's content.
    let track = Rect::new(
        card.x + 56.0,
        card.bottom() - 24.0,
        card.w - 56.0 - 24.0,
        4.0,
    );
    let state = SliderState {
        slot: c.slot,
        level: c.level,
        muted: c.muted,
        accent: c.accent,
    };
    slider(l, t, ui, track, state);
}

/// The level as a percentage (or "Muted") and the mute button, ending at `right`.
fn level_and_mute(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    right: f32,
    top: f32,
    c: &SliderCard,
) {
    let mute = Rect::new(right - 32.0, top + 1.0, 32.0, 32.0);
    if ui.hover == Some(Hit::Mute(c.slot)) || c.muted {
        l.prims.push(Prim::Rect {
            r: mute,
            radius: 8.0,
            fill: if c.muted {
                DANGER.with_alpha(40)
            } else {
                t.border
            },
            stroke: None,
        });
    }
    l.prims.push(Prim::Icon {
        icon: if c.muted { Icon::Muted } else { Icon::Volume },
        cx: mute.x + 16.0,
        cy: mute.center_y(),
        size: 15.0,
        color: if c.muted { DANGER } else { t.text2 },
    });
    l.hits.push((mute, Hit::Mute(c.slot)));
    l.prims.push(Prim::Text {
        r: Rect::new(mute.x - 56.0, top, 50.0, 34.0),
        text: if c.muted {
            "Muted".into()
        } else {
            pct(c.level)
        },
        size: 14.0,
        bold: true,
        color: if c.muted { t.text2 } else { t.text },
        align: Align::Right,
    });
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

/// A card's rounded box with a hairline border.
pub(super) fn card_box(l: &mut Layout, t: &Theme, r: Rect, fill: Color) {
    l.prims.push(Prim::Rect {
        r,
        radius: 10.0,
        fill,
        stroke: Some(t.border),
    });
}

/// The hairline between two rows of one card, along `row`'s top.
pub(super) fn divider(l: &mut Layout, t: &Theme, row: Rect) {
    l.prims.push(Prim::Rect {
        r: Rect::new(row.x + 14.0, row.y, row.w - 28.0, 1.0),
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
        r: Rect::new(row.x + 16.0, row.y + 12.0, width, 20.0),
        text: title.into(),
        size: 13.5,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + 16.0, row.y + 32.0, width, 18.0),
        text: detail.into(),
        size: 12.0,
        bold: false,
        color: detail_color,
        align: Align::Left,
    });
}
