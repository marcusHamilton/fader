//! The list of groups.

use super::*;

const ROW_H: f32 = 64.0;

pub(super) fn layout_groups(
    l: &mut Layout,
    groups: &[GroupSummary],
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
) {
    let header = page_header(l, t, ui, "Groups");
    new_group_button(l, t, ui, header);
    let mut y = header.bottom() + 10.0;
    if groups.is_empty() {
        empty_card(l, t, y);
        y += ROW_H + GAP;
    }
    for (i, group) in groups.iter().enumerate() {
        group_row(
            l,
            t,
            ui,
            me,
            Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H),
            group,
            i,
        );
        y += ROW_H + GAP;
    }
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, WIDTH - 2.0 * PAD - 8.0, 26.0),
        text: "Changes save as you make them.".into(),
        size: 11.5,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.height = y + 26.0 + PAD;
}

fn new_group_button(l: &mut Layout, t: &Theme, ui: &Interaction, header: Rect) {
    let r = Rect::new(header.right() - 78.0, header.y + 2.0, 78.0, 32.0);
    let hovered = ui.hover == Some(Hit::AddGroup);
    let accent = channel_color("", 0);
    let tint = accent.with_alpha(if t.dark { 60 } else { 36 });
    l.prims.push(Prim::Rect {
        r,
        radius: 16.0,
        fill: if hovered { accent } else { tint },
        stroke: None,
    });
    let fg = if hovered { ON_ACCENT } else { accent };
    l.prims.push(Prim::Icon {
        icon: Icon::Plus,
        cx: r.x + 18.0,
        cy: r.center_y(),
        size: 12.0,
        color: fg,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 28.0, r.y, r.w - 32.0, r.h),
        text: "New".into(),
        size: 12.5,
        bold: true,
        color: fg,
        align: Align::Left,
    });
    l.hits.push((r, Hit::AddGroup));
}

fn empty_card(l: &mut Layout, t: &Theme, y: f32) {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H);
    card_box(l, t, card, t.card);
    l.prims.push(Prim::Text {
        r: card,
        text: "No groups yet. Press New to make one.".into(),
        size: 12.5,
        bold: false,
        color: t.text2,
        align: Align::Center,
    });
}

/// A group's badge, name, apps and hotkeys; the whole row opens it.
fn group_row(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    card: Rect,
    group: &GroupSummary,
    index: usize,
) {
    let hit = Hit::OpenGroup(index);
    let hovered = ui.hover == Some(hit);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    let accent = channel_color(&group.name, index);
    badge(
        l,
        card.x + 30.0,
        card.center_y(),
        Badge::Letter(group.name.chars().next().unwrap_or('?')),
        accent.with_alpha(if t.dark { 70 } else { 40 }),
        accent,
    );
    let keys_w = if group.keys.is_empty() {
        0.0
    } else {
        me.width(&group.keys, 11.5, false).min(110.0) + 8.0
    };
    let text_w = card.w - 56.0 - 36.0 - keys_w;
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, card.y + 11.0, text_w, 20.0),
        text: group.name.clone(),
        size: 14.0,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + 56.0, card.y + 31.0, text_w, 18.0),
        text: if group.apps.is_empty() {
            "No apps yet".to_string()
        } else {
            group.apps.clone()
        },
        size: 12.0,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    if keys_w > 0.0 {
        l.prims.push(Prim::Text {
            r: Rect::new(card.right() - 36.0 - keys_w, card.y, keys_w, card.h),
            text: group.keys.clone(),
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
}
