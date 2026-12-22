//! The list of groups.

use super::*;

const ROW_H: f32 = 64.0;
const EMPTY_H: f32 = 88.0;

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
        empty_card(l, t, ui, y);
        y += EMPTY_H + GAP;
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
        size: SMALL,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.height = y + 26.0 + PAD;
}

fn new_group_button(l: &mut Layout, t: &Theme, ui: &Interaction, header: Rect) {
    let r = Rect::new(header.right() - 78.0, header.y + 2.0, 78.0, 32.0);
    let hovered = ui.hover == Some(Hit::AddGroup);
    let accent = group_color("", 0);
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill: t.tint(accent, hovered),
        stroke: None,
    });
    let ink = t.ink(accent);
    l.prims.push(Prim::Icon {
        icon: Icon::Plus,
        cx: r.x + 18.0,
        cy: r.center_y(),
        size: 12.0,
        color: ink,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 28.0, r.y, r.w - 32.0, r.h),
        text: "New".into(),
        size: BODY,
        bold: true,
        color: ink,
        align: Align::Left,
    });
    l.hits.push((r, Hit::AddGroup));
}

/// Before there are any groups: what one is, and a click to make the first.
fn empty_card(l: &mut Layout, t: &Theme, ui: &Interaction, y: f32) {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, EMPTY_H);
    let hovered = ui.hover == Some(Hit::AddGroup);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    l.hits.push((card, Hit::AddGroup));
    badge(
        l,
        t,
        (card.x + BADGE_X, card.center_y()),
        Badge::Icon(Icon::Plus),
        group_color("", 0),
    );
    l.prims.push(Prim::Text {
        r: Rect::new(
            card.x + TEXT_X,
            card.center_y() - 20.0,
            card.w - TEXT_X - INSET,
            20.0,
        ),
        text: "No groups yet".into(),
        size: STRONG,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(
            card.x + TEXT_X,
            card.center_y() + 1.0,
            card.w - TEXT_X - INSET,
            18.0,
        ),
        text: "One slider and hotkey for several apps.".into(),
        size: SMALL,
        bold: false,
        color: t.text2,
        align: Align::Left,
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
    badge(
        l,
        t,
        (card.x + BADGE_X, card.center_y()),
        Badge::Letter(group.name.chars().next().unwrap_or('?')),
        group_color(&group.name, index),
    );
    let keys_right = card.right() - 34.0;
    let keys_w = keycaps(l, t, me, &group.keys, keys_right, card.center_y());
    let text_w = keys_right - keys_w - 8.0 - (card.x + TEXT_X);
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + TEXT_X, card.y + 11.0, text_w, 20.0),
        text: group.name.clone(),
        size: STRONG,
        bold: true,
        color: t.text,
        align: Align::Left,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + TEXT_X, card.y + 31.0, text_w, 18.0),
        text: if group.apps.is_empty() {
            "No apps yet".to_string()
        } else {
            group.apps.clone()
        },
        size: SMALL,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.prims.push(Prim::Icon {
        icon: Icon::ChevronRight,
        cx: card.right() - 18.0,
        cy: card.center_y(),
        size: 11.0,
        color: t.text2,
    });
    l.hits.push((card, hit));
}

/// The most room the keycaps of one row may take.
const KEYS_MAX_W: f32 = 130.0;

/// A group's hotkeys as small keycaps ending at `right`, as many as fit.
/// `keys` holds them two spaces apart. Returns the width they took.
fn keycaps(l: &mut Layout, t: &Theme, me: &dyn Measure, keys: &str, right: f32, cy: f32) -> f32 {
    let all: Vec<&str> = keys
        .split("  ")
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .collect();
    let mut caps: Vec<(String, f32)> = Vec::new();
    let mut used = 0.0;
    for (n, key) in all.iter().enumerate() {
        // Keep room for a "+2" cap when later keys won't fit.
        let left = all.len() - n - 1;
        let room = if left > 0 {
            KEYS_MAX_W - 34.0
        } else {
            KEYS_MAX_W
        };
        let w = me.width(key, SMALL, true) + 14.0;
        let extra = if caps.is_empty() { w } else { w + 4.0 };
        if used + extra > room {
            let more = format!("+{}", all.len() - n);
            let w = me.width(&more, SMALL, true) + 14.0;
            used += if caps.is_empty() { w } else { w + 4.0 };
            caps.push((more, w));
            break;
        }
        used += extra;
        caps.push((key.to_string(), w));
    }
    let mut x = right - used;
    for (key, w) in caps {
        let cap = Rect::new(x, cy - 10.0, w, 20.0);
        l.prims.push(Prim::Rect {
            r: cap,
            radius: 6.0,
            fill: t.control,
            stroke: Some(t.border),
        });
        l.prims.push(Prim::Text {
            r: cap,
            text: key,
            size: SMALL,
            bold: true,
            color: t.text2,
            align: Align::Center,
        });
        x += w + 4.0;
    }
    used
}
