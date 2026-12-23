use super::*;

fn view(mirror_on: bool) -> MixerView {
    MixerView {
        output: "Headphones".into(),
        groups: vec![
            MixerGroup {
                name: "Everything".into(),
                detail: "Chrome, Spotify +2".into(),
                level: 0.7,
                muted: false,
            },
            MixerGroup {
                name: "Discord".into(),
                detail: "Discord".into(),
                level: 0.4,
                muted: true,
            },
        ],
        mirror: MirrorView {
            device: Some("Speakers".into()),
            on: mirror_on,
            level: 0.5,
            muted: false,
        },
        banner: None,
    }
}

fn mixer(mirror_on: bool) -> Screen {
    Screen::Mixer(view(mirror_on))
}

fn lay(s: &Screen) -> Layout {
    layout(s, &Theme::DARK, &Interaction::default(), &Approx)
}

fn find(l: &Layout, h: Hit) -> Option<(f32, f32)> {
    for yi in 0..(l.height as i32) {
        for xi in 0..(l.width as i32) {
            if l.hit(xi as f32, yi as f32) == Some(h) {
                return Some((xi as f32, yi as f32));
            }
        }
    }
    None
}

fn group(recording: Option<KeyKind>, start: Option<f32>) -> Screen {
    Screen::Group(GroupEditView {
        index: 1,
        name: "Discord".into(),
        editing_name: false,
        apps: vec![
            "Discord".into(),
            "Teamspeak".into(),
            "Everything else".into(),
            "Windows sounds".into(),
        ],
        start,
        keys: [Some("Shift+F8".into()), Some("Shift+F7".into()), None],
        recording,
        error: None,
        confirm_delete: false,
    })
}

#[test]
fn the_window_grows_with_its_groups() {
    let a = lay(&mixer(false));
    let b = lay(&mixer(true));
    assert!(b.height > a.height, "the dual output slider adds height");
    let mut v = view(false);
    v.groups.pop();
    assert!(lay(&Screen::Mixer(v)).height < a.height);
    assert_eq!(a.width, WIDTH);
}

#[test]
fn sliders_hit_and_map_to_levels() {
    let l = lay(&mixer(true));
    for slot in [Slot::Group(0), Slot::Group(1), Slot::Mirror] {
        let t = l.track(slot).unwrap();
        assert_eq!(
            l.hit(t.x + t.w / 2.0, t.center_y()),
            Some(Hit::Slider(slot)),
            "{slot:?}"
        );
        assert!((l.slider_value(slot, t.x + t.w / 2.0).unwrap() - 0.5).abs() < 1e-4);
        assert_eq!(l.slider_value(slot, t.x - 50.0), Some(0.0));
        assert_eq!(l.slider_value(slot, t.right() + 50.0), Some(1.0));
        // Grabbing slightly outside the thin track still counts.
        assert_eq!(
            l.hit(t.x - 6.0, t.center_y() + 10.0),
            Some(Hit::Slider(slot))
        );
    }
}

#[test]
fn every_mixer_button_can_be_clicked() {
    let l = layout(
        &mixer(false),
        &Theme::LIGHT,
        &Interaction::default(),
        &Approx,
    );
    for h in [
        Hit::Output,
        Hit::Settings,
        Hit::EditGroups,
        Hit::MirrorSwitch,
        Hit::Mute(Slot::Group(0)),
        Hit::Mute(Slot::Group(1)),
        Hit::Card(Slot::Group(1)),
    ] {
        assert!(find(&l, h).is_some(), "{h:?} can't be clicked");
    }
    assert!(
        find(&l, Hit::Slider(Slot::Mirror)).is_none(),
        "no dual output slider while it's off"
    );
}

#[test]
fn a_muted_group_says_muted_instead_of_its_level() {
    let l = lay(&mixer(false));
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "Muted")));
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "70%")));
    assert!(l.prims.iter().any(|p| matches!(
        p,
        Prim::Icon {
            icon: Icon::Muted,
            ..
        }
    )));
}

#[test]
fn every_group_row_opens_its_group() {
    let groups = vec![
        GroupSummary {
            name: "Everything".into(),
            apps: "Everything else, Windows sounds".into(),
            keys: "F7  F8".into(),
        },
        GroupSummary {
            name: "Discord".into(),
            apps: String::new(),
            keys: String::new(),
        },
    ];
    let l = lay(&Screen::Groups(groups));
    for h in [
        Hit::Back,
        Hit::AddGroup,
        Hit::OpenGroup(0),
        Hit::OpenGroup(1),
    ] {
        assert!(find(&l, h).is_some(), "{h:?}");
    }
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "No apps yet")));
    let empty = lay(&Screen::Groups(vec![]));
    assert!(find(&empty, Hit::AddGroup).is_some());
}

#[test]
fn the_group_editor_offers_every_control_and_stays_inside_the_window() {
    let l = lay(&group(None, None));
    for h in [
        Hit::Back,
        Hit::DeleteGroup,
        Hit::NameField,
        Hit::AddApp,
        Hit::StartSwitch,
        Hit::RemoveApp(0),
        Hit::RemoveApp(3),
    ] {
        assert!(find(&l, h).is_some(), "{h:?}");
    }
    for k in KeyKind::ALL {
        assert!(find(&l, Hit::KeyChip(k)).is_some(), "{k:?}");
    }
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "Not set")));
    assert!(l.track(Slot::Start).is_none());
    let with_start = lay(&group(Some(KeyKind::Mute), Some(0.4)));
    assert!(with_start.height > l.height);
    assert!(with_start.track(Slot::Start).is_some());
    assert!(with_start
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "Press keys…")));
    // Chips never leave the card.
    for p in &l.prims {
        if let Prim::Rect { r, .. } = p {
            assert!(r.right() <= WIDTH + 0.01, "{r:?} spills out");
        }
    }
}

#[test]
fn every_settings_row_works_from_anywhere_on_it() {
    let v = SettingsView {
        output: "Headphones".into(),
        mirror_device: Some("Speakers".into()),
        follow_headphones: true,
        start_at_login: false,
        startup_title: "Start with Windows".into(),
        popup: true,
        version: "Fader 0.1.0".into(),
        message: Some(Notice {
            text: "Imported".into(),
            error: false,
        }),
        updates: UpdatesView {
            auto: true,
            status: "You have the newest version".into(),
            action: Some("Check now".into()),
            error: false,
        },
        discord: DiscordView {
            on: true,
            title: "Discord music bot".into(),
            text: "Connected, with 2 others in your voice channel".into(),
            hint: None,
            connected: true,
            error: false,
            field: None,
        },
    };
    let l = lay(&Screen::Settings(v));
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "Imported")));
    for h in [
        Hit::Export,
        Hit::Import,
        Hit::Back,
        Hit::StartupSwitch,
        Hit::PopupSwitch,
        Hit::OpenFile,
        Hit::UpdateAction,
        Hit::AutoUpdateSwitch,
    ] {
        assert!(find(&l, h).is_some(), "{h:?}");
    }
    // Clicking the row's text flips it too.
    let label = l.prims.iter().find_map(|p| match p {
        Prim::Text { r, text, .. } if text == "Start with Windows" => Some(*r),
        _ => None,
    });
    let r = label.unwrap();
    assert_eq!(l.hit(r.x + 5.0, r.center_y()), Some(Hit::StartupSwitch));
}

#[test]
fn the_caret_shows_only_while_typing_a_name() {
    let mut g = group(None, None);
    assert!(!lay(&g)
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Caret { .. })));
    if let Screen::Group(e) = &mut g {
        e.editing_name = true;
    }
    assert!(lay(&g)
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Caret { .. })));
}

#[test]
fn app_names_read_nicely() {
    assert_eq!(summarize_apps(&[]), "Nothing playing");
    assert_eq!(summarize_apps(&["Chrome".into()]), "Chrome");
    assert_eq!(
        summarize_apps(&[
            "Chrome".into(),
            "Spotify".into(),
            "Steam".into(),
            "Valorant".into()
        ]),
        "Chrome, Spotify +2"
    );
    assert_eq!(pretty_app("discord"), "Discord");
    assert_eq!(pretty_app("valorant-win64-shipping"), "Valorant");
    assert_eq!(pretty_app("-x"), "-x");
}

#[test]
fn each_group_keeps_its_own_colour() {
    assert_eq!(group_color("Discord", 1), Color::hex(0x5865F2));
    assert_ne!(group_color("Everything", 0), group_color("Music", 2));
}

fn picker(items: Vec<PickItem>) -> Screen {
    Screen::Picker(PickerView {
        title: "Output".into(),
        items,
        empty: "No devices".into(),
    })
}

fn item(label: &str, detail: &str, selected: bool) -> PickItem {
    PickItem {
        label: label.into(),
        detail: detail.into(),
        selected,
    }
}

#[test]
fn every_choice_in_a_list_can_be_picked_and_the_current_one_is_marked() {
    let l = lay(&picker(vec![
        item("Headphones", "", true),
        item("Speakers", "Realtek", false),
    ]));
    assert!(find(&l, Hit::Pick(0)).is_some());
    assert!(find(&l, Hit::Pick(1)).is_some());
    assert!(find(&l, Hit::Back).is_some());
    let marks = l
        .prims
        .iter()
        .filter(|p| matches!(p, Prim::Circle { .. }))
        .count();
    assert_eq!(marks, 1, "only the current choice is marked");
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "Realtek")));
}

#[test]
fn an_empty_list_says_why() {
    let l = lay(&picker(Vec::new()));
    assert!(l
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text == "No devices")));
    assert!(find(&l, Hit::Pick(0)).is_none());
}

#[test]
fn hovering_a_choice_highlights_it() {
    let s = picker(vec![item("Headphones", "", false)]);
    let plain = lay(&s);
    let hovered = layout(
        &s,
        &Theme::DARK,
        &Interaction {
            hover: Some(Hit::Pick(0)),
            dragging: None,
        },
        &Approx,
    );
    assert_eq!(hovered.prims.len(), plain.prims.len() + 1);
}
