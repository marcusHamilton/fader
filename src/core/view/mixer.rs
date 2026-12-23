//! The main screen: a card per group, the output picker and dual output.

use super::*;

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
        size: TITLE,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    output_button(l, &view.output, t, ui, me, header);
    let mut y = header.bottom() + 10.0;
    if let Some(b) = &view.banner {
        y = banner(l, b, t, ui, y) + GAP;
    }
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
    if view.groups.is_empty() {
        y = no_groups_card(l, t, ui, y) + GAP;
    }
    let y = if view.mirror.on {
        mirror_on_card(l, &view.mirror, t, ui, me, y)
    } else {
        mirror_off_card(l, &view.mirror, t, ui, me, y)
    } + GAP;
    footer(l, t, ui, y);
}

/// Something to set up, or a problem, with its button. Returns its bottom.
fn banner(l: &mut Layout, b: &Banner, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 64.0);
    card_box(l, t, card, t.card);
    let button_w = if b.action.is_some() { 88.0 } else { 0.0 };
    let detail = if b.error { DANGER } else { t.text2 };
    title_and_detail(
        l,
        t,
        card,
        card.w - 2.0 * INSET - button_w,
        (&b.title, &b.detail),
        detail,
    );
    if let Some(label) = &b.action {
        let r = Rect::new(
            card.right() - INSET - button_w,
            card.center_y() - 16.0,
            button_w,
            32.0,
        );
        accent_button(l, t, ui, r, label, Hit::BannerAction);
    }
    card.bottom()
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
    let width = (me.width(output, BODY, false) + 60.0).clamp(110.0, 220.0);
    let r = Rect::new(header.right() - width, header.y + 2.0, width, 32.0);
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill: t.card,
        stroke: Some(t.border),
    });
    if ui.hover == Some(Hit::Output) {
        hover_fill(l, t, r, r.h / 2.0);
    }
    l.prims.push(Prim::Icon {
        icon: device_icon(output),
        cx: r.x + 18.0,
        cy: r.center_y(),
        size: 14.0,
        color: t.text2,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 32.0, r.y, r.w - 56.0, r.h),
        text: output.into(),
        size: BODY,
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
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, CARD_H + 4.0);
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
    mirror_device_line(l, m, t, ui, me, (card.x + TEXT_X, card.y + 33.0));
    let switch_at = Rect::new(card.right() - INSET - 42.0, card.y + 19.0, 42.0, 22.0);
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
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 68.0);
    let hovered = ui.hover == Some(Hit::MirrorSwitch);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    l.hits.push((card, Hit::MirrorSwitch));
    badge(
        l,
        t,
        (card.x + BADGE_X, card.center_y()),
        Badge::Icon(Icon::Speakers),
        MIRROR_ACCENT,
    );
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + TEXT_X, card.y + 12.0, 200.0, 20.0),
        text: "Dual output".into(),
        size: STRONG,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    mirror_device_line(l, m, t, ui, me, (card.x + TEXT_X, card.y + 35.0));
    let switch_at = Rect::new(
        card.right() - INSET - 42.0,
        card.center_y() - 11.0,
        42.0,
        22.0,
    );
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
    let chip = Rect::new(x + lead_w + 6.0, y - 3.0, label_w + 32.0, 24.0);
    let hovered = ui.hover == Some(Hit::MirrorDevice);
    // In dual output's colour while it's on; plain while it's off.
    let (fill, ink) = if m.on {
        (t.tint(MIRROR_ACCENT, hovered), t.ink(MIRROR_ACCENT))
    } else {
        (t.control, t.text)
    };
    l.prims.push(Prim::Rect {
        r: chip,
        radius: chip.h / 2.0,
        fill,
        stroke: None,
    });
    if hovered && !m.on {
        hover_fill(l, t, chip, chip.h / 2.0);
    }
    l.prims.push(Prim::Text {
        r: Rect::new(chip.x + 11.0, chip.y, label_w + 2.0, chip.h),
        text: label.into(),
        size: SIZE,
        bold: false,
        color: ink,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::Chevron,
        cx: chip.right() - 12.0,
        cy: chip.center_y(),
        size: 8.0,
        color: ink,
    });
    l.hits.push((chip, Hit::MirrorDevice));
}

/// What shows where groups would be, before there are any.
fn no_groups_card(l: &mut Layout, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 68.0);
    let hovered = ui.hover == Some(Hit::EditGroups);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    l.hits.push((card, Hit::EditGroups));
    title_and_detail(
        l,
        t,
        card,
        card.w - 2.0 * INSET,
        ("No groups yet", "Make one in Edit groups"),
        t.text2,
    );
    card.bottom()
}

/// The icon for an output: headphones for anything worn, else a speaker.
fn device_icon(name: &str) -> Icon {
    let n = name.to_lowercase();
    let worn = ["head", "ear", "buds", "airpods"]
        .iter()
        .any(|w| n.contains(w));
    if worn {
        Icon::Headphones
    } else {
        Icon::Speakers
    }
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
