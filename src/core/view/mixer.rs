//! The main screen: a card per group, the output picker and dual output.

use super::*;

/// Dual output's own accent, the same blue in both themes.
const MIRROR_ACCENT: Color = Color::hex(0x0EA5E9);

pub(super) fn layout_mixer(
    l: &mut Layout,
    view: &MixerView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
) {
    let header = Rect::new(PAD, PAD, WIDTH - 2.0 * PAD, 36.0);
    l.prims.push(Prim::Text {
        r: Rect::new(header.x + 4.0, header.y, 120.0, header.h),
        text: "Fader".into(),
        size: 15.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    output_button(l, &view.output, t, ui, me, header);
    let mut y = header.bottom() + 10.0;
    for (i, group) in view.groups.iter().enumerate() {
        let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, CARD_H);
        let c = SliderCard {
            slot: Slot::Group(i),
            accent: group_color(&group.name, i),
            name: &group.name,
            detail: &group.detail,
            level: group.level,
            muted: group.muted,
            badge: Badge::Letter(group.name.chars().next().unwrap_or('?')),
        };
        slider_card(l, t, ui, card, &c);
        y += CARD_H + GAP;
    }
    let y = if view.mirror.on {
        mirror_on_card(l, &view.mirror, t, ui, me, y)
    } else {
        mirror_off_card(l, &view.mirror, t, ui, me, y)
    } + GAP;
    footer(l, t, ui, y);
}

/// The current output as a button that opens the list of devices.
fn output_button(
    l: &mut Layout,
    output: &str,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    header: Rect,
) {
    let width = (me.width(output, 12.5, false) + 60.0).clamp(110.0, 220.0);
    let r = Rect::new(header.right() - width, header.y + 2.0, width, 32.0);
    l.prims.push(Prim::Rect {
        r,
        radius: 16.0,
        fill: if ui.hover == Some(Hit::Output) {
            t.card_hover
        } else {
            t.card
        },
        stroke: Some(t.border),
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Headphones,
        cx: r.x + 18.0,
        cy: r.center_y(),
        size: 14.0,
        color: t.text2,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 32.0, r.y, r.w - 56.0, r.h),
        text: output.into(),
        size: 12.5,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Chevron,
        cx: r.right() - 16.0,
        cy: r.center_y(),
        size: 10.0,
        color: t.text2,
    });
    l.hits.push((r, Hit::Output));
}

/// Dual output while on: its own slider card with the switch. Returns its bottom.
fn mirror_on_card(
    l: &mut Layout,
    m: &MirrorView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    y: f32,
) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, CARD_H + 10.0);
    let c = SliderCard {
        slot: Slot::Mirror,
        accent: MIRROR_ACCENT,
        name: "Dual output",
        detail: "",
        level: m.level,
        muted: m.muted,
        badge: Badge::Icon(Icon::Speakers),
    };
    slider_card(l, t, ui, card, &c);
    mirror_device_line(l, m, t, ui, me, (card.x + 56.0, card.y + 30.0));
    let switch_at = Rect::new(card.right() - 58.0, card.y + 16.0, 42.0, 22.0);
    switch(l, t, ui, switch_at, true, MIRROR_ACCENT);
    card.bottom()
}

/// Dual output while off: a row you click to turn it on. Returns its bottom.
fn mirror_off_card(
    l: &mut Layout,
    m: &MirrorView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    y: f32,
) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 64.0);
    let hovered = ui.hover == Some(Hit::MirrorSwitch);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    l.hits.push((card, Hit::MirrorSwitch));
    let tint = MIRROR_ACCENT.with_alpha(if t.dark { 70 } else { 40 });
    badge(
        l,
        card.x + 30.0,
        card.center_y(),
        Badge::Icon(Icon::Speakers),
        tint,
        MIRROR_ACCENT,
    );
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, card.y + 12.0, 200.0, 20.0),
        text: "Dual output".into(),
        size: 14.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    mirror_device_line(l, m, t, ui, me, (card.x + 56.0, card.y + 32.0));
    let switch_at = Rect::new(card.right() - 58.0, card.center_y() - 11.0, 42.0, 22.0);
    switch(l, t, ui, switch_at, false, MIRROR_ACCENT);
    card.bottom()
}

/// "Also on" and the second device as a button that lists the devices,
/// starting at `(x, y)`.
fn mirror_device_line(
    l: &mut Layout,
    m: &MirrorView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    (x, y): (f32, f32),
) {
    const SIZE: f32 = 12.0;
    let lead = "Also on";
    let lead_w = me.width(lead, SIZE, false);
    l.prims.push(Prim::Text {
        r: Rect::new(x, y, lead_w + 2.0, 18.0),
        text: lead.into(),
        size: SIZE,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    let label = m.device.as_deref().unwrap_or("choose a device");
    let label_w = me.width(label, SIZE, false).min(150.0);
    let chip = Rect::new(x + lead_w + 4.0, y - 2.0, label_w + 30.0, 22.0);
    let hovered = ui.hover == Some(Hit::MirrorDevice);
    l.prims.push(Prim::Rect {
        r: chip,
        radius: 11.0,
        fill: if hovered {
            MIRROR_ACCENT.with_alpha(if t.dark { 70 } else { 40 })
        } else {
            MIRROR_ACCENT.with_alpha(if t.dark { 40 } else { 22 })
        },
        stroke: None,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(chip.x + 10.0, chip.y, label_w + 2.0, chip.h),
        text: label.into(),
        size: SIZE,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Chevron,
        cx: chip.right() - 11.0,
        cy: chip.center_y(),
        size: 8.0,
        color: t.text2,
    });
    l.hits.push((chip, Hit::MirrorDevice));
}

/// Into the group editor, and the settings page.
fn footer(l: &mut Layout, t: &Theme, ui: &Interaction, y: f32) {
    let foot = Rect::new(PAD, y + 2.0, WIDTH - 2.0 * PAD, 30.0);
    let edit = Rect::new(foot.x, foot.y, 118.0, foot.h);
    text_button(l, t, ui, edit, Icon::Pencil, "Edit groups", Hit::EditGroups);
    let settings = Rect::new(foot.right() - 92.0, foot.y, 92.0, foot.h);
    text_button(l, t, ui, settings, Icon::Gear, "Settings", Hit::Settings);
    l.height = foot.bottom() + PAD;
}
