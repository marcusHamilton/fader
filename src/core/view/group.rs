//! Editing one group: its apps, hotkeys and starting level.

use super::*;

const CHIP_H: f32 = 30.0;
const CHIP_GAP: f32 = 8.0;
const KEY_ROW_H: f32 = 44.0;
/// From the bottom of one section to the next one's label.
const SECTION_GAP: f32 = 20.0;

pub(super) fn layout_group(
    l: &mut Layout,
    g: &GroupEditView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
) {
    let header = page_header(l, t, ui, &g.name);
    delete_button(l, g, t, ui, header);
    let accent = group_color(&g.name, g.index);
    let y = header.bottom() + 8.0;
    let y = section_label(l, t, y, "Name");
    let y = name_field(l, g, t, ui, me, y, accent) + SECTION_GAP;
    let y = section_label(l, t, y, "Apps");
    let y = apps_card(l, g, t, ui, me, y, accent) + SECTION_GAP;
    let y = section_label(l, t, y, "Hotkeys");
    let y = hotkeys_card(l, g, t, ui, me, y, accent);
    let y = section_label(l, t, y, "Start level");
    let y = start_level_card(l, g, t, ui, y, accent) + 12.0;
    let y = match &g.error {
        Some(e) => note_line(l, y, e, DANGER) + 4.0,
        None => y,
    };
    l.height = y + PAD - 4.0;
}

/// A trash button, or after one click a red "Delete group" to confirm.
fn delete_button(l: &mut Layout, g: &GroupEditView, t: &Theme, ui: &Interaction, header: Rect) {
    if !g.confirm_delete {
        let r = Rect::new(header.right() - 32.0, header.y + 2.0, 32.0, 32.0);
        let color = if ui.hover == Some(Hit::DeleteGroup) {
            DANGER
        } else {
            t.text2
        };
        icon_button(l, t, ui, r, Icon::Trash, color, Hit::DeleteGroup);
        return;
    }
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
        color: ON_ACCENT,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 30.0, r.y, r.w - 34.0, r.h),
        text: "Delete group".into(),
        size: BODY,
        bold: true,
        color: ON_ACCENT,
        align: Align::Left,
    });
    l.hits.push((r, Hit::DeleteGroup));
}

/// The group's name, editable in place. Returns the field's bottom.
fn name_field(
    l: &mut Layout,
    g: &GroupEditView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    y: f32,
    accent: Color,
) -> f32 {
    let field = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 40.0);
    let editing = g.editing_name;
    let hovered = ui.hover == Some(Hit::NameField);
    l.prims.push(Prim::Rect {
        r: field,
        radius: R_CTRL,
        fill: t.card,
        stroke: Some(if editing { t.strong(accent) } else { t.border }),
    });
    if hovered && !editing {
        hover_fill(l, t, field, R_CTRL);
    }
    if editing {
        // A firmer line along the bottom shows where typing goes.
        l.prims.push(Prim::Rect {
            r: Rect::new(
                field.x + R_CTRL,
                field.bottom() - 2.0,
                field.w - 2.0 * R_CTRL,
                2.0,
            ),
            radius: 1.0,
            fill: t.strong(accent),
            stroke: None,
        });
    }
    let text_x = field.x + 14.0;
    l.prims.push(Prim::Text {
        r: Rect::new(text_x, field.y, field.w - 28.0, field.h),
        text: g.name.clone(),
        size: BODY,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    if editing {
        let caret_x = (text_x + me.width(&g.name, BODY, false) + 1.0).min(field.right() - 14.0);
        l.prims.push(Prim::Caret {
            x: caret_x,
            y: field.y + 11.0,
            h: 18.0,
            color: accent,
        });
    }
    l.hits.push((field, Hit::NameField));
    field.bottom()
}

/// Places chips of `widths` left to right from (`left`, `top`), wrapping
/// before `right`. A chip wider than a whole line is cut to fit.
pub(super) fn flow_chips(widths: &[f32], left: f32, right: f32, top: f32) -> Vec<Rect> {
    let mut x = left;
    let mut y = top;
    let mut placed = Vec::with_capacity(widths.len());
    for &w in widths {
        if x + w > right && x > left {
            x = left;
            y += CHIP_H + CHIP_GAP;
        }
        placed.push(Rect::new(x, y, w.min(right - left), CHIP_H));
        x += w + CHIP_GAP;
    }
    placed
}

/// The group's apps as chips that wrap, then "Add app". Returns the card's bottom.
fn apps_card(
    l: &mut Layout,
    g: &GroupEditView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    y: f32,
    accent: Color,
) -> f32 {
    let left = PAD + 12.0;
    let right = WIDTH - PAD - 12.0;
    let mut widths: Vec<f32> = g
        .apps
        .iter()
        .map(|app| me.width(app, BODY, false) + 46.0)
        .collect();
    widths.push(me.width("Add app", BODY, true) + 44.0);
    let chips = flow_chips(&widths, left, right, y + 12.0);
    let last_bottom = chips.last().map_or(y + 12.0, |c| c.bottom());
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, last_bottom + 12.0 - y);
    card_box(l, t, card, t.card);
    for ((j, app), r) in g.apps.iter().enumerate().zip(&chips) {
        app_chip(l, t, ui, *r, app, j, accent);
    }
    if let Some(add) = chips.last() {
        add_app_chip(l, t, ui, *add, accent);
    }
    card.bottom()
}

fn app_chip(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    r: Rect,
    app: &str,
    index: usize,
    accent: Color,
) {
    l.prims.push(Prim::Rect {
        r,
        radius: CHIP_H / 2.0,
        fill: t.tint(accent, false),
        stroke: None,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 14.0, r.y, r.w - 40.0, r.h),
        text: app.into(),
        size: BODY,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    let remove = Rect::new(r.right() - 28.0, r.y + 3.0, 24.0, 24.0);
    let hit = Hit::RemoveApp(index);
    let hovered = ui.hover == Some(hit);
    if hovered {
        l.prims.push(Prim::Circle {
            cx: remove.x + 12.0,
            cy: remove.center_y(),
            radius: 10.0,
            fill: t.hover,
            stroke: None,
        });
    }
    l.prims.push(Prim::Icon {
        icon: Icon::Close,
        cx: remove.x + 12.0,
        cy: remove.center_y(),
        size: 9.0,
        color: if hovered { t.text } else { t.text2 },
    });
    l.hits.push((remove, hit));
}

fn add_app_chip(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, accent: Color) {
    let hovered = ui.hover == Some(Hit::AddApp);
    let ink = t.ink(accent);
    l.prims.push(Prim::Rect {
        r,
        radius: CHIP_H / 2.0,
        fill: t.card,
        stroke: Some(if hovered {
            ink
        } else {
            t.text2.with_alpha(120)
        }),
    });
    if hovered {
        hover_fill(l, t, r, CHIP_H / 2.0);
    }
    l.prims.push(Prim::Icon {
        icon: Icon::Plus,
        cx: r.x + 17.0,
        cy: r.center_y(),
        size: 11.0,
        color: ink,
    });
    l.prims.push(Prim::Text {
        r: Rect::new(r.x + 28.0, r.y, r.w - 32.0, r.h),
        text: "Add app".into(),
        size: BODY,
        bold: true,
        color: ink,
        align: Align::Left,
    });
    l.hits.push((r, Hit::AddApp));
}

/// One row per kind of hotkey: click a key, press the new one. Returns
/// where the next section starts.
fn hotkeys_card(
    l: &mut Layout,
    g: &GroupEditView,
    t: &Theme,
    ui: &Interaction,
    me: &dyn Measure,
    y: f32,
    accent: Color,
) -> f32 {
    let card = Rect::new(
        PAD,
        y,
        WIDTH - 2.0 * PAD,
        KEY_ROW_H * KeyKind::ALL.len() as f32,
    );
    card_box(l, t, card, t.card);
    for (k, kind) in KeyKind::ALL.iter().enumerate() {
        let row = Rect::new(card.x, card.y + k as f32 * KEY_ROW_H, card.w, KEY_ROW_H);
        if k > 0 {
            divider(l, t, row);
        }
        let key = KeyRow {
            kind: *kind,
            key: g.keys[k].as_deref(),
            recording: g.recording == Some(*kind),
            accent,
        };
        key_row(l, t, ui, me, row, &key);
    }
    let tip = if g.recording.is_some() {
        "Esc cancels, Backspace clears the key."
    } else {
        "Click a key, then press the new one. F keys work alone."
    };
    note_line(l, card.bottom() + 6.0, tip, t.text2) + SECTION_GAP - 6.0
}

/// One hotkey row: what the key does and the key, or "Press keys…".
struct KeyRow<'a> {
    kind: KeyKind,
    key: Option<&'a str>,
    recording: bool,
    accent: Color,
}

fn key_row(l: &mut Layout, t: &Theme, ui: &Interaction, me: &dyn Measure, row: Rect, k: &KeyRow) {
    let KeyRow {
        kind,
        key,
        recording,
        accent,
    } = *k;
    l.prims.push(Prim::Text {
        r: Rect::new(row.x + INSET, row.y, 120.0, row.h),
        text: kind.label().into(),
        size: BODY,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    let (label, color) = match (recording, key) {
        (true, _) => ("Press keys…", t.ink(accent)),
        (false, Some(key)) => (key, t.text),
        (false, None) => ("Not set", t.text2),
    };
    let width = (me.width(label, BODY, true) + 28.0).max(84.0);
    let chip = Rect::new(
        row.right() - INSET - width,
        row.y + 8.0,
        width,
        row.h - 16.0,
    );
    let hit = Hit::KeyChip(kind);
    l.prims.push(Prim::Rect {
        r: chip,
        radius: R_CTRL,
        fill: if recording {
            t.tint(accent, false)
        } else {
            t.control
        },
        stroke: Some(if recording {
            t.strong(accent)
        } else {
            t.border
        }),
    });
    if ui.hover == Some(hit) && !recording {
        hover_fill(l, t, chip, R_CTRL);
    }
    l.prims.push(Prim::Text {
        r: chip,
        text: label.into(),
        size: BODY,
        bold: true,
        color,
        align: Align::Center,
    });
    l.hits.push((chip.grow(4.0, 4.0), hit));
}

/// The switch for a fixed starting level and, when on, its slider.
/// Returns the card's bottom.
fn start_level_card(
    l: &mut Layout,
    g: &GroupEditView,
    t: &Theme,
    ui: &Interaction,
    y: f32,
    accent: Color,
) -> f32 {
    let card = Rect::new(
        PAD,
        y,
        WIDTH - 2.0 * PAD,
        if g.start.is_some() { 92.0 } else { 52.0 },
    );
    card_box(l, t, card, t.card);
    l.prims.push(Prim::Text {
        r: Rect::new(card.x + INSET, card.y + 6.0, card.w - 90.0, 40.0),
        text: "Set this level when an app opens".into(),
        size: BODY,
        bold: false,
        color: t.text,
        align: Align::Left,
    });
    let switch_at = Rect::new(card.right() - INSET - 42.0, card.y + 15.0, 42.0, 22.0);
    toggle(
        l,
        t,
        ui,
        switch_at,
        g.start.is_some(),
        accent,
        Hit::StartSwitch,
    );
    if let Some(level) = g.start {
        let track_x = card.x + INSET + 2.0;
        let track = Rect::new(
            track_x,
            card.y + 63.0,
            card.right() - INSET - LEVEL_W - track_x,
            4.0,
        );
        level_text(l, t, card.right() - INSET, track, level, false);
        let state = SliderState {
            slot: Slot::Start,
            level,
            muted: false,
            accent,
        };
        slider(l, t, ui, track, state);
    }
    card.bottom()
}

/// A small line of text under a card. Returns where the next thing goes.
fn note_line(l: &mut Layout, y: f32, text: &str, color: Color) -> f32 {
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, WIDTH - 2.0 * PAD - 8.0, 20.0),
        text: text.into(),
        size: SMALL,
        bold: false,
        color,
        align: Align::Left,
    });
    y + 20.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_wrap_before_the_edge_and_long_ones_are_cut() {
        let placed = flow_chips(&[40.0, 40.0, 40.0, 500.0], 0.0, 100.0, 10.0);
        assert_eq!((placed[0].x, placed[0].y), (0.0, 10.0));
        assert_eq!((placed[1].x, placed[1].y), (48.0, 10.0));
        assert_eq!((placed[2].x, placed[2].y), (0.0, 10.0 + CHIP_H + CHIP_GAP));
        let long = placed[3];
        assert_eq!(long.x, 0.0, "a long chip starts its own line");
        assert_eq!(long.w, 100.0, "and is cut to the line's width");
    }
}
