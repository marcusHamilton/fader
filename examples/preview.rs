//! Draws the window's screens to PNG files using the same layout and
//! drawing code the Linux window uses, so the design can be checked anywhere:
//!
//!     cargo run --example preview -- <regular font> <semibold font> <out-dir>

#[cfg(windows)]
fn main() {
    eprintln!("The preview draws with the Linux renderer; run it on Linux or macOS.");
}

#[cfg(not(windows))]
use fader::core::edit::KeyKind;
#[cfg(not(windows))]
use fader::core::view::*;
#[cfg(not(windows))]
use fader::skia::{render, Fonts};

#[cfg(not(windows))]
fn save(l: &Layout, fonts: &Fonts, path: &str) {
    let saved = render(l, fonts, 2.0)
        .ok_or_else(|| "the layout has no area".to_string())
        .and_then(|pm| pm.save_png(path).map_err(|e| e.to_string()));
    match saved {
        Ok(()) => println!("{path}"),
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [regular, bold, out] = &args[..] else {
        eprintln!("usage: preview <regular font> <semibold font> <out dir>");
        std::process::exit(2);
    };
    let fonts = Fonts::from_files(regular, bold).unwrap_or_else(|e| {
        eprintln!("Couldn't load the fonts: {e}");
        std::process::exit(1);
    });
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("Couldn't make {out}: {e}");
        std::process::exit(1);
    }

    let mixer = |mirror_on: bool| {
        Screen::Mixer(MixerView {
            output: "Headphones".into(),
            groups: vec![
                MixerGroup {
                    name: "Everything".into(),
                    detail: "Valorant, Chrome +2  ·  F7 F8".into(),
                    level: 0.65,
                    muted: false,
                },
                MixerGroup {
                    name: "Discord".into(),
                    detail: "Discord  ·  Shift+F7 Shift+F8".into(),
                    level: 0.4,
                    muted: false,
                },
            ],
            mirror: MirrorView {
                device: Some("Speakers".into()),
                on: mirror_on,
                level: 0.8,
                muted: false,
            },
        })
    };
    let groups = Screen::Groups(vec![
        GroupSummary {
            name: "Everything".into(),
            apps: "Everything else, Windows sounds".into(),
            keys: "F7  F8".into(),
        },
        GroupSummary {
            name: "Discord".into(),
            apps: "Discord".into(),
            keys: "Shift+F7  Shift+F8".into(),
        },
        GroupSummary {
            name: "Music".into(),
            apps: "Spotify".into(),
            keys: String::new(),
        },
    ]);
    let group = |recording, start| {
        Screen::Group(GroupEditView {
            index: 1,
            name: "Discord".into(),
            editing_name: false,
            apps: vec!["Discord".into(), "Teamspeak".into()],
            start,
            keys: [Some("Shift+F8".into()), Some("Shift+F7".into()), None],
            recording,
            error: None,
            confirm_delete: false,
        })
    };

    let settings = Screen::Settings(SettingsView {
        output: "Headphones".into(),
        mirror_device: Some("Speakers".into()),
        start_at_login: true,
        startup_title: "Start with Windows".into(),
        popup: true,
        version: "Fader 0.1.0 (build 12)".into(),
        message: None,
        updates: UpdatesView {
            auto: true,
            status: "You have the newest version".into(),
            action: Some("Check now".into()),
            error: false,
        },
    });
    let hover_slider = Interaction {
        hover: Some(Hit::Slider(Slot::Group(0))),
        dragging: None,
    };
    for (theme, tag) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
        save(
            &layout(&mixer(true), &theme, &hover_slider, &fonts),
            &fonts,
            &format!("{out}/mixer-{tag}.png"),
        );
        save(
            &layout(&mixer(false), &theme, &Interaction::default(), &fonts),
            &fonts,
            &format!("{out}/mixer-dual-off-{tag}.png"),
        );
        save(
            &layout(
                &groups,
                &theme,
                &Interaction {
                    hover: Some(Hit::OpenGroup(1)),
                    dragging: None,
                },
                &fonts,
            ),
            &fonts,
            &format!("{out}/groups-{tag}.png"),
        );
        save(
            &layout(
                &group(Some(KeyKind::Mute), Some(0.5)),
                &theme,
                &Interaction::default(),
                &fonts,
            ),
            &fonts,
            &format!("{out}/group-{tag}.png"),
        );
        save(
            &layout(&settings, &theme, &Interaction::default(), &fonts),
            &fonts,
            &format!("{out}/settings-{tag}.png"),
        );
    }
}
