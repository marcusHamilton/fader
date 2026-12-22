//! The Settings screen.

use super::*;

const ROW_H: f32 = 64.0;
/// Room the switch takes at a row's right end.
const SWITCH_ROOM: f32 = 90.0;

pub(super) fn layout_settings(l: &mut Layout, v: &SettingsView, t: &Theme, ui: &Interaction) {
    let header = page_header(l, t, ui, "Settings");
    let y = header.bottom() + 10.0;
    let y = sound_card(l, v, t, ui, y) + GAP;
    let y = match &v.discord {
        Some(d) => discord_card(l, t, d, y) + GAP,
        None => y,
    };
    let y = switches_card(l, v, t, ui, y) + GAP;
    let y = settings_file_card(l, t, ui, y) + GAP;
    let y = backup_card(l, v, t, ui, y);
    let y = updates_card(l, &v.updates, t, ui, y);
    l.prims.push(Prim::Text {
        r: Rect::new(PAD + 4.0, y, WIDTH - 2.0 * PAD - 8.0, 26.0),
        text: v.version.clone(),
        size: SMALL,
        bold: false,
        color: t.text2,
        align: Align::Left,
    });
    l.height = y + 26.0 + PAD;
}

/// Where the sound goes: the main output and dual output's second device,
/// each opening the list of devices, and the Follow headphones switch.
/// Returns the card's bottom.
fn sound_card(l: &mut Layout, v: &SettingsView, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let second = v.mirror_device.as_deref().unwrap_or("Not chosen yet");
    let rows = [
        ("Main output", v.output.as_str(), Hit::Output),
        ("Dual output also plays on", second, Hit::MirrorDevice),
    ];
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H * (rows.len() + 1) as f32);
    card_box(l, t, card, t.card);
    let row_at = |i: usize| Rect::new(card.x, card.y + i as f32 * ROW_H, card.w, ROW_H);
    for (i, (title, detail, hit)) in rows.into_iter().enumerate() {
        if i > 0 {
            divider(l, t, row_at(i));
        }
        list_row(l, t, ui, row_at(i), (title, detail), hit);
    }
    let last = row_at(rows.len());
    divider(l, t, last);
    switch_row(
        l,
        t,
        ui,
        last,
        (
            "Follow headphones",
            "Switch to them when they're plugged in",
        ),
        v.follow_headphones,
        Hit::FollowHeadphonesSwitch,
    );
    card.bottom()
}

/// A row that opens something: title, detail and a chevron, lit on hover.
fn list_row(l: &mut Layout, t: &Theme, ui: &Interaction, row: Rect, text: (&str, &str), hit: Hit) {
    if ui.hover == Some(hit) {
        hover_fill(l, t, row.grow(-4.0, -4.0), R_CTRL);
    }
    title_and_detail(l, t, row, row.w - 60.0, text, t.text2);
    l.prims.push(Prim::Icon {
        icon: Icon::ChevronRight,
        cx: row.right() - 18.0,
        cy: row.center_y(),
        size: 11.0,
        color: t.text2,
    });
    l.hits.push((row, hit));
}

/// Start at sign-in and the level popup. Returns the card's bottom.
fn switches_card(l: &mut Layout, v: &SettingsView, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let rows = [
        (
            v.startup_title.as_str(),
            "Runs in the background from sign-in",
            v.start_at_login,
            Hit::StartupSwitch,
        ),
        (
            "Level popup",
            "Show the level when a hotkey changes it",
            v.popup,
            Hit::PopupSwitch,
        ),
    ];
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H * rows.len() as f32);
    card_box(l, t, card, t.card);
    for (i, (title, detail, on, hit)) in rows.into_iter().enumerate() {
        let row = Rect::new(card.x, card.y + i as f32 * ROW_H, card.w, ROW_H);
        if i > 0 {
            divider(l, t, row);
        }
        switch_row(l, t, ui, row, (title, detail), on, hit);
    }
    card.bottom()
}

/// Opens the settings file. Returns the card's bottom.
fn settings_file_card(l: &mut Layout, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H);
    let hovered = ui.hover == Some(Hit::OpenFile);
    card_box(l, t, card, if hovered { t.card_hover } else { t.card });
    title_and_detail(
        l,
        t,
        card,
        card.w - 60.0,
        ("Settings file", "Hotkeys, output cycle, routes and more"),
        t.text2,
    );
    l.prims.push(Prim::Icon {
        icon: Icon::ChevronRight,
        cx: card.right() - 18.0,
        cy: card.center_y(),
        size: 11.0,
        color: t.text2,
    });
    l.hits.push((card, Hit::OpenFile));
    card.bottom()
}

/// Export and import the whole settings file, and what the last one did.
/// Returns where the next card starts.
fn backup_card(l: &mut Layout, v: &SettingsView, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H);
    card_box(l, t, card, t.card);
    title_and_detail(
        l,
        t,
        card,
        card.w - 200.0,
        ("Back up or move", "One file, any PC"),
        t.text2,
    );
    let buttons = [("Import", Hit::Import), ("Export", Hit::Export)];
    for (k, (label, hit)) in buttons.into_iter().enumerate() {
        let k = k as f32;
        let r = Rect::new(
            card.right() - INSET - (k + 1.0) * 80.0 - k * 8.0,
            card.center_y() - 16.0,
            80.0,
            32.0,
        );
        outlined_button(l, t, ui, r, label, hit);
    }
    let mut y = card.bottom() + 6.0;
    if let Some(msg) = &v.message {
        l.prims.push(Prim::Text {
            r: Rect::new(PAD + 4.0, y, card.w - 8.0, 22.0),
            text: msg.text.clone(),
            size: SMALL,
            bold: false,
            color: if msg.error {
                DANGER
            } else {
                t.ink(group_color("", 0))
            },
            align: Align::Left,
        });
        y += 24.0;
    }
    y + GAP - 6.0
}

/// Where the last update check stands, its button, and the automatic switch.
/// Returns where the version line goes.
fn updates_card(l: &mut Layout, u: &UpdatesView, t: &Theme, ui: &Interaction, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H * 2.0);
    card_box(l, t, card, t.card);
    let button_w = if u.action.is_some() { 104.0 } else { 0.0 };
    let status_color = if u.error { DANGER } else { t.text2 };
    title_and_detail(
        l,
        t,
        card,
        card.w - 40.0 - button_w,
        ("Updates", &u.status),
        status_color,
    );
    if let Some(label) = &u.action {
        let r = Rect::new(
            card.right() - INSET - button_w,
            card.y + ROW_H / 2.0 - 16.0,
            button_w,
            32.0,
        );
        accent_button(l, t, ui, r, label, Hit::UpdateAction);
    }
    let row = Rect::new(card.x, card.y + ROW_H, card.w, ROW_H);
    divider(l, t, row);
    switch_row(
        l,
        t,
        ui,
        row,
        (
            "Update automatically",
            "Install new versions as soon as they're out",
        ),
        u.auto,
        Hit::AutoUpdateSwitch,
    );
    card.bottom() + 6.0
}

/// Where the link to Discord stands, in one row with a status dot.
/// Returns the card's bottom.
fn discord_card(l: &mut Layout, t: &Theme, d: &DiscordView, y: f32) -> f32 {
    let card = Rect::new(PAD, y, WIDTH - 2.0 * PAD, ROW_H);
    card_box(l, t, card, t.card);
    let color = if d.error { DANGER } else { t.text2 };
    title_and_detail(l, t, card, card.w - 50.0, ("Discord", &d.text), color);
    let dot = if d.error {
        DANGER
    } else if d.connected {
        CONNECTED
    } else {
        t.text2
    };
    l.prims.push(Prim::Circle {
        cx: card.right() - 22.0,
        cy: card.center_y(),
        radius: 4.0,
        fill: dot,
        stroke: None,
    });
    card.bottom()
}

/// A row with a title, a detail line and a switch; the whole row flips it.
fn switch_row(
    l: &mut Layout,
    t: &Theme,
    ui: &Interaction,
    row: Rect,
    words: (&str, &str),
    on: bool,
    hit: Hit,
) {
    title_and_detail(l, t, row, row.w - SWITCH_ROOM, words, t.text2);
    let switch_at = Rect::new(
        row.right() - INSET - 42.0,
        row.center_y() - 11.0,
        42.0,
        22.0,
    );
    toggle(l, t, ui, switch_at, on, group_color("", 0), hit);
    l.hits.push((row, hit));
}

/// A pill with a border, for a secondary action.
fn outlined_button(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, label: &str, hit: Hit) {
    let hovered = ui.hover == Some(hit);
    l.prims.push(Prim::Rect {
        r,
        radius: r.h / 2.0,
        fill: t.control,
        // On a white card a light fill needs an edge; on a dark one it doesn't.
        stroke: (!t.dark).then_some(t.border),
    });
    if hovered {
        hover_fill(l, t, r, r.h / 2.0);
    }
    l.prims.push(Prim::Text {
        r,
        text: label.into(),
        size: BODY,
        bold: true,
        color: t.text,
        align: Align::Center,
    });
    l.hits.push((r, hit));
}

/// A tinted pill in the accent colour that fills in on hover.
fn accent_button(l: &mut Layout, t: &Theme, ui: &Interaction, r: Rect, label: &str, hit: Hit) {
    let hovered = ui.hover == Some(hit);
    let accent = group_color("", 0);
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
