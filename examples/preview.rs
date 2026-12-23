//! Draws the window's screens to PNG files using the same layout and
//! drawing code the Linux window uses, so the design can be checked anywhere:
//!
//!     cargo run --example preview -- <regular font> <semibold font> <out-dir>

#[cfg(windows)]
fn main() {
    eprintln!("The preview draws with the Linux renderer; run it on Linux or macOS.");
}

#[cfg(not(windows))]
fn main() {
    shots::run();
}

#[cfg(not(windows))]
mod shots {
    use fader::core::edit::KeyKind;
    use fader::core::view::*;
    use fader::skia::{render, Fonts};

    /// One picture: its file name (before the theme), the screen and what
    /// the pointer is over.
    struct Shot {
        name: &'static str,
        screen: Screen,
        ui: Interaction,
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [regular, bold, out] = &args[..] else {
            fail(2, "usage: preview <regular font> <semibold font> <out dir>");
        };
        let fonts = Fonts::from_files(regular, bold)
            .unwrap_or_else(|e| fail(1, &format!("Couldn't load the fonts: {e}")));
        if let Err(e) = std::fs::create_dir_all(out) {
            fail(1, &format!("Couldn't make {out}: {e}"));
        }
        for (theme, tag) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            for shot in shots() {
                let l = layout(&shot.screen, &theme, &shot.ui, &fonts);
                save(&l, &fonts, &format!("{out}/{}-{tag}.png", shot.name));
            }
        }
    }

    fn shots() -> Vec<Shot> {
        vec![
            Shot {
                name: "mixer",
                screen: mixer(true),
                ui: hovering(Hit::Slider(Slot::Group(0))),
            },
            Shot {
                name: "mixer-dual-off",
                screen: mixer(false),
                ui: Interaction::default(),
            },
            Shot {
                name: "mixer-install",
                screen: with_banner(fader::core::install::install_banner()),
                ui: hovering(Hit::BannerAction),
            },
            Shot {
                name: "mixer-no-pactl",
                screen: with_banner(
                    fader::core::install::SoundProblem::NoPactl
                        .banner("ID=cachyos\nID_LIKE=arch\n"),
                ),
                ui: Interaction::default(),
            },
            Shot {
                name: "groups",
                screen: groups(),
                ui: hovering(Hit::OpenGroup(1)),
            },
            Shot {
                name: "group",
                screen: group(Some(KeyKind::Mute), Some(0.5)),
                ui: Interaction::default(),
            },
            Shot {
                name: "settings",
                screen: settings(),
                ui: Interaction::default(),
            },
            Shot {
                name: "settings-connect-discord",
                screen: connect_discord(),
                ui: Interaction::default(),
            },
        ]
    }

    fn hovering(hit: Hit) -> Interaction {
        Interaction {
            hover: Some(hit),
            dragging: None,
        }
    }

    fn mixer(mirror_on: bool) -> Screen {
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
            banner: None,
        })
    }

    fn with_banner(banner: Banner) -> Screen {
        match mixer(false) {
            Screen::Mixer(mut view) => {
                view.banner = Some(banner);
                Screen::Mixer(view)
            }
            other => other,
        }
    }

    fn groups() -> Screen {
        Screen::Groups(vec![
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
        ])
    }

    fn group(recording: Option<KeyKind>, start: Option<f32>) -> Screen {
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
    }

    fn settings() -> Screen {
        Screen::Settings(SettingsView {
            output: "Headphones".into(),
            mirror_device: Some("Speakers".into()),
            follow_headphones: true,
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
            discord: DiscordView {
                on: true,
                title: "Discord music bot".into(),
                text: "Connected, with 2 others in your voice channel".into(),
                hint: None,
                connected: true,
                error: false,
                field: None,
            },
        })
    }

    /// Settings while Discord needs your own app's ID, typed half way.
    fn connect_discord() -> Screen {
        let Screen::Settings(mut v) = settings() else {
            return settings();
        };
        v.discord = DiscordView {
            on: true,
            title: "Connect Discord".into(),
            text: "Paste your Discord app's Application ID".into(),
            hint: Some("SETUP.md (A Discord music bot) shows how to make an app in a few minutes. Everything else in Fader works without it.".into()),
            connected: false,
            error: false,
            field: Some(AppIdField {
                text: "1452".into(),
                editing: true,
            }),
        };
        Screen::Settings(v)
    }

    fn save(l: &Layout, fonts: &Fonts, path: &str) {
        let saved = render(l, fonts, 2.0)
            .ok_or_else(|| "the layout has no area".to_string())
            .and_then(|pm| pm.save_png(path).map_err(|e| e.to_string()));
        match saved {
            Ok(()) => println!("{path}"),
            Err(e) => fail(1, &format!("{path}: {e}")),
        }
    }

    fn fail(code: i32, message: &str) -> ! {
        eprintln!("{message}");
        std::process::exit(code)
    }
}
