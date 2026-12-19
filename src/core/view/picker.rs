//! The list for choosing an app or a device.

use super::*;

const ROW_H: f32 = 52.0;

pub(super) fn layout_picker(l: &mut Layout, v: &PickerView, t: &Theme, ui: &Interaction) {
    let header = page_header(l, t, ui, &v.title);
    let rows = v.items.len().max(1) as f32;
    let card = Rect::new(PAD, header.bottom() + 10.0, WIDTH - 2.0 * PAD, ROW_H * rows);
    card_box(l, t, card, t.card);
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
    for (i, item) in v.items.iter().enumerate() {
        let row = Rect::new(card.x, card.y + i as f32 * ROW_H, card.w, ROW_H);
        pick_row(l, t, ui, row, item, i);
    }
    l.height = card.bottom() + PAD;
}

/// One choice: its name, an optional detail line, and a dot if it's current.
fn pick_row(l: &mut Layout, t: &Theme, ui: &Interaction, row: Rect, item: &PickItem, i: usize) {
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
        divider(l, t, row);
    }
    let text_w = row.w - 60.0;
    let label_area = if item.detail.is_empty() {
        Rect::new(row.x + 16.0, row.y, text_w, row.h)
    } else {
        Rect::new(row.x + 16.0, row.y + 8.0, text_w, 20.0)
    };
    l.prims.push(Prim::Text {
        r: label_area,
        text: item.label.clone(),
        size: 13.5,
        bold: item.selected,
        color: t.text,
        align: Align::Left,
    });
    if !item.detail.is_empty() {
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
            fill: channel_color("", 0),
            stroke: None,
        });
    }
    l.hits.push((row, hit));
}
