//! The window's behaviour: clicks, keys, drags and typing.

use super::*;
use crate::core::view::*;

fn group_screen() -> Screen {
    Screen::Group(GroupEditView {
        index: 1,
        name: "Discord".into(),
        editing_name: false,
        apps: vec!["Discord".into()],
        start: None,
        keys: [None, None, None],
        recording: None,
        error: None,
        confirm_delete: false,
    })
}

fn mixer_screen() -> Screen {
    Screen::Mixer(MixerView {
        output: "Headphones".into(),
        groups: vec![MixerGroup {
            name: "Everything".into(),
            detail: String::new(),
            level: 0.5,
            muted: false,
        }],
        mirror: MirrorView {
            device: Some("Speakers".into()),
            on: false,
            level: 1.0,
            muted: false,
        },
        banner: None,
    })
}

fn center_of(c: &Controller, h: Hit) -> (f32, f32) {
    let l = c.layout.as_ref().unwrap();
    for yi in 0..(l.height as i32) {
        for xi in 0..(l.width as i32) {
            if l.hit(xi as f32 + 0.5, yi as f32 + 0.5) == Some(h) {
                return (xi as f32 + 2.5, yi as f32 + 2.5);
            }
        }
    }
    panic!("{h:?} not on screen");
}

fn ctl(screen: Screen, page: Page) -> Controller {
    let mut c = Controller::new(Theme::DARK);
    c.page = page;
    c.set_screen(screen, &Approx);
    c
}

#[test]
fn records_a_hotkey() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::KeyChip(KeyKind::Louder));
    let out = c.mouse_down(x, y);
    assert_eq!(out.cmds, vec![UiCmd::Recording(true), UiCmd::Refresh]);
    // Holding Ctrl alone does nothing yet.
    assert!(c
        .key(0x11, crate::core::hotkey::MOD_CONTROL)
        .cmds
        .is_empty());
    // A bare letter is refused with a reason.
    let out = c.key(b'M' as u32, 0);
    assert!(c.error.as_deref().unwrap().contains("typing"), "{out:?}");
    assert!(c.recording.is_some());
    let out = c.key(0x78, 0); // F9
    assert_eq!(
        out.cmds,
        vec![
            UiCmd::Recording(false),
            UiCmd::Edit(Edit::SetKey(1, KeyKind::Louder, Hotkey::parse("F9").ok()))
        ]
    );
    assert!(c.recording.is_none());
}

#[test]
fn backspace_clears_and_escape_cancels_a_key() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::KeyChip(KeyKind::Mute));
    c.mouse_down(x, y);
    assert_eq!(
        c.key(VK_BACK, 0).cmds,
        vec![
            UiCmd::Recording(false),
            UiCmd::Edit(Edit::SetKey(1, KeyKind::Mute, None))
        ]
    );
    c.mouse_down(x, y);
    assert_eq!(
        c.key(VK_ESCAPE, 0).cmds,
        vec![UiCmd::Recording(false), UiCmd::Refresh]
    );
}

#[test]
fn renames_by_typing() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::NameField);
    c.mouse_down(x, y);
    assert_eq!(c.editing_name(), Some("Discord"));
    for _ in 0..7 {
        c.key(VK_BACK, 0);
    }
    for ch in "Voice;🎧".chars() {
        c.char(ch);
    }
    assert_eq!(c.editing_name(), Some("Voice🎧"), "; is left out");
    let out = c.key(VK_RETURN, 0);
    assert_eq!(out.cmds[0], UiCmd::Edit(Edit::Rename(1, "Voice🎧".into())));
}

#[test]
fn clicking_away_saves_the_name() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::NameField);
    c.mouse_down(x, y);
    c.char('!');
    let out = c.mouse_down(1.0, 1.0);
    assert!(out
        .cmds
        .contains(&UiCmd::Edit(Edit::Rename(1, "Discord!".into()))));
}

#[test]
fn delete_needs_two_clicks() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::DeleteGroup);
    assert_eq!(c.mouse_down(x, y).cmds, vec![UiCmd::Refresh]);
    assert!(c.confirm_delete);
    // The screen redraws with the confirm button; it's still under the pointer.
    if let Some(Screen::Group(g)) = &mut c.screen {
        g.confirm_delete = true;
    }
    c.relayout(&Approx);
    let (x, y) = center_of(&c, Hit::DeleteGroup);
    let out = c.mouse_down(x, y);
    assert_eq!(out.cmds[0], UiCmd::Edit(Edit::Delete(1)));
    assert_eq!(c.page, Page::Groups);
}

#[test]
fn slider_drag() {
    let mut c = ctl(mixer_screen(), Page::Mixer);
    let t = c.layout.as_ref().unwrap().track(Slot::Group(0)).unwrap();
    let out = c.mouse_down(t.x + t.w * 0.25, t.center_y());
    assert_eq!(out.capture, Some(true));
    assert!(matches!(out.cmds[0], UiCmd::SetLevel(Slot::Group(0), v) if (v - 0.25).abs() < 0.01));
    let out = c.mouse_move(t.x + t.w * 2.0, t.center_y() + 80.0, &Approx);
    assert_eq!(
        out.cmds,
        vec![UiCmd::SetLevel(Slot::Group(0), 1.0)],
        "dragging past the end and off the track still works"
    );
    let out = c.mouse_up();
    assert_eq!(out.capture, Some(false));
    assert_eq!(out.cmds, vec![UiCmd::EndDrag(Slot::Group(0), 1.0)]);
}

#[test]
fn wheel_steps_per_notch() {
    let mut c = ctl(mixer_screen(), Page::Mixer);
    let t = c.layout.as_ref().unwrap().track(Slot::Group(0)).unwrap();
    let (x, y) = (t.x + 10.0, t.center_y());
    let mut steps = 0;
    for _ in 0..12 {
        steps += c.wheel(x, y, 30).cmds.len();
    }
    assert_eq!(steps, 3, "360 units of touchpad scroll = 3 notches");
    assert_eq!(
        c.wheel(x, y, -120).cmds,
        vec![UiCmd::Wheel(Slot::Group(0), false)]
    );
}

#[test]
fn escape_walks_back_then_closes() {
    let mut c = ctl(group_screen(), Page::Group(1));
    c.key(VK_ESCAPE, 0);
    assert_eq!(c.page, Page::Groups);
    c.key(VK_ESCAPE, 0);
    assert_eq!(c.page, Page::Mixer);
    assert!(c.key(VK_ESCAPE, 0).close);
    assert!(!c.key(b'A' as u32, 0).handled);
}

#[test]
fn hover_and_cursor() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let (x, y) = center_of(&c, Hit::NameField);
    assert!(c.mouse_move(x, y, &Approx).redraw);
    assert_eq!(c.cursor(), Cursor::Text);
    assert!(
        !c.mouse_move(x, y, &Approx).redraw,
        "no repaint when nothing changed"
    );
    let (x, y) = center_of(&c, Hit::Back);
    c.mouse_move(x, y, &Approx);
    assert_eq!(c.cursor(), Cursor::Hand);
    assert!(c.mouse_leave(&Approx).redraw);
    assert_eq!(c.cursor(), Cursor::Arrow);
}

#[test]
fn list_page_picks_and_goes_back() {
    let mut c = ctl(group_screen(), Page::Group(1));
    let cmds = c.open_picker(Pick::App(1));
    assert_eq!(c.page, Page::Picker(Pick::App(1)));
    assert!(cmds.contains(&UiCmd::Refresh));
    let picker = Screen::Picker(PickerView {
        title: "Add an app".into(),
        items: vec![
            PickItem {
                label: "Game".into(),
                detail: "Playing now".into(),
                selected: false,
            },
            PickItem {
                label: "Spotify".into(),
                detail: String::new(),
                selected: false,
            },
        ],
        empty: String::new(),
    });
    c.set_screen(picker, &Approx);
    let (x, y) = center_of(&c, Hit::Pick(1));
    let out = c.mouse_down(x, y);
    assert_eq!(out.cmds[0], UiCmd::Picked(Pick::App(1), 1));
    assert_eq!(c.page, Page::Group(1), "back to the group after picking");

    c.open_picker(Pick::Output);
    c.key(VK_ESCAPE, 0);
    assert_eq!(
        c.page,
        Page::Group(1),
        "Esc goes back to where the list was opened"
    );
}

#[test]
fn mute_clicks_and_wheel_turns_act_like_hotkeys() {
    use crate::core::config::{Action, Target};
    assert_eq!(
        UiCmd::Wheel(Slot::Group(1), true).as_action(),
        Some(Action::Up(Target::Group(1)))
    );
    assert_eq!(
        UiCmd::Wheel(Slot::Mirror, false).as_action(),
        Some(Action::Down(Target::Mirror))
    );
    assert_eq!(
        UiCmd::ToggleMute(Slot::Group(0)).as_action(),
        Some(Action::ToggleMute(Target::Group(0)))
    );
    assert_eq!(UiCmd::Wheel(Slot::Start, true).as_action(), None);
    assert_eq!(UiCmd::Refresh.as_action(), None);
}

#[test]
fn commands_name_the_group_they_change() {
    assert_eq!(UiCmd::SetLevel(Slot::Group(2), 0.5).group(), Some(2));
    assert_eq!(UiCmd::AddAppMenu(4).group(), Some(4));
    assert_eq!(UiCmd::SetLevel(Slot::Mirror, 0.5).group(), None);
    assert_eq!(percent(0.456), 46);
    assert_eq!(percent(1.7), 100);
}

#[test]
fn double_clicking_a_group_opens_its_settings() {
    let mut c = ctl(mixer_screen(), Page::Mixer);
    let (x, y) = center_of(&c, Hit::Card(Slot::Group(0)));
    c.mouse_down(x, y);
    assert_eq!(c.page, Page::Mixer, "one click only selects");
    let out = c.double_click(x, y);
    assert_eq!(c.page, Page::Group(0));
    assert_eq!(out.cmds, vec![UiCmd::Refresh]);
}

#[test]
fn double_clicks_are_quick_and_in_one_place() {
    let mut d = DoubleClicks::default();
    let t = Instant::now();
    assert!(!d.is_double(t, 10.0, 10.0));
    assert!(d.is_double(t + Duration::from_millis(300), 12.0, 11.0));
    assert!(
        !d.is_double(t + Duration::from_millis(400), 12.0, 11.0),
        "a third click starts again"
    );
    assert!(
        !d.is_double(t + Duration::from_millis(1200), 12.0, 11.0),
        "too slow"
    );
    assert!(
        !d.is_double(t + Duration::from_millis(1300), 40.0, 11.0),
        "moved away"
    );
}

#[test]
fn dual_output_with_no_device_asks_for_one_first() {
    let mut screen = mixer_screen();
    if let Screen::Mixer(m) = &mut screen {
        m.mirror.device = None;
    }
    let mut c = ctl(screen, Page::Mixer);
    let (x, y) = center_of(&c, Hit::MirrorSwitch);
    let out = c.mouse_down(x, y);
    assert_eq!(out.cmds, vec![UiCmd::MirrorDeviceMenu]);
}

#[test]
fn a_list_page_goes_back_where_it_was_opened() {
    let mut c = ctl(mixer_screen(), Page::Settings);
    c.open_picker(Pick::MirrorDevice);
    c.key(VK_ESCAPE, 0);
    assert_eq!(c.page, Page::Settings);
    c.page = Page::Mixer;
    c.open_picker(Pick::Output);
    c.key(VK_ESCAPE, 0);
    assert_eq!(c.page, Page::Mixer);
}

#[test]
fn an_unchanged_screen_needs_no_redraw() {
    let mut c = ctl(mixer_screen(), Page::Mixer);
    assert!(!c.set_screen(mixer_screen(), &Approx));
    c.set_theme(Theme::LIGHT);
    assert!(
        c.set_screen(mixer_screen(), &Approx),
        "a new theme draws again"
    );
}

#[test]
fn dragging_sends_a_level_only_when_the_percent_changes() {
    let mut c = ctl(mixer_screen(), Page::Mixer);
    let (x, y) = center_of(&c, Hit::Slider(Slot::Group(0)));
    c.mouse_down(x, y);
    let sent: usize = (0..40)
        .map(|i| c.mouse_move(x + i as f32 * 0.1, y, &Approx).cmds.len())
        .sum();
    assert!(sent <= 2, "4 pixels moved, {sent} levels sent");
}

#[test]
fn the_wheel_moves_the_start_level() {
    let mut screen = group_screen();
    if let Screen::Group(g) = &mut screen {
        g.start = Some(0.5);
    }
    let mut c = ctl(screen, Page::Group(1));
    let (x, y) = center_of(&c, Hit::Slider(Slot::Start));
    let out = c.wheel(x, y, 120);
    assert_eq!(out.cmds.len(), 1);
    assert!(matches!(
        out.cmds[0],
        UiCmd::Edit(Edit::SetStartLevel(1, Some(_)))
    ));
}

fn settings_with_app_id_box(saved: &str) -> Screen {
    Screen::Settings(SettingsView {
        output: "Headphones".into(),
        mirror_device: None,
        follow_headphones: false,
        start_at_login: false,
        startup_title: "Start with Windows".into(),
        popup: true,
        version: String::new(),
        message: None,
        updates: UpdatesView {
            auto: true,
            status: String::new(),
            action: None,
            error: false,
        },
        discord: DiscordView {
            on: true,
            title: "Connect Discord".into(),
            text: String::new(),
            hint: None,
            connected: false,
            error: false,
            field: Some(AppIdField {
                text: saved.into(),
                editing: false,
            }),
        },
    })
}

#[test]
fn an_application_id_is_typed_or_pasted_and_saved() {
    let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
    let (x, y) = center_of(&c, Hit::AppIdField);
    c.mouse_down(x, y);
    assert_eq!(c.editing_app_id(), Some("12"));
    assert!(c.typing());
    c.char('3');
    c.char('x');
    assert_eq!(c.editing_app_id(), Some("123"), "only digits");
    let out = c.key(0x56, crate::core::hotkey::MOD_CONTROL);
    assert_eq!(out.cmds, vec![UiCmd::Paste]);
    c.paste(" Application ID: 4567\n");
    assert_eq!(c.editing_app_id(), Some("1234567"));
    let out = c.key(VK_RETURN, 0);
    assert!(out
        .cmds
        .contains(&UiCmd::Edit(Edit::SetDiscordApp("1234567".into()))));
    assert!(!c.typing());
}

#[test]
fn closing_keeps_a_typed_application_id_and_ignores_an_untouched_one() {
    let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
    let (x, y) = center_of(&c, Hit::AppIdField);
    c.mouse_down(x, y);
    assert!(!c.close().iter().any(|m| matches!(m, UiCmd::Edit(_))));
    assert!(!c.typing(), "nothing left half typed when it opens again");
    let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
    c.mouse_down(x, y);
    c.char('3');
    assert!(c
        .close()
        .contains(&UiCmd::Edit(Edit::SetDiscordApp("123".into()))));
}

#[test]
fn clicking_elsewhere_leaves_an_untouched_application_id_alone() {
    let mut c = ctl(settings_with_app_id_box("12"), Page::Settings);
    let (x, y) = center_of(&c, Hit::AppIdField);
    c.mouse_down(x, y);
    let (sx, sy) = center_of(&c, Hit::DiscordSwitch);
    let out = c.mouse_down(sx, sy);
    assert!(!out
        .cmds
        .iter()
        .any(|m| matches!(m, UiCmd::Edit(Edit::SetDiscordApp(_)))));
    assert!(!c.typing());
}

#[test]
fn the_discord_switch_flips() {
    let mut c = ctl(settings_with_app_id_box(""), Page::Settings);
    let (x, y) = center_of(&c, Hit::DiscordSwitch);
    let out = c.mouse_down(x, y);
    assert!(out.cmds.contains(&UiCmd::Edit(Edit::SetDiscord(false))));
}
