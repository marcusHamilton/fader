use super::*;

fn fonts() -> Fonts {
    Fonts::system().expect("the test machine has a sans-serif font")
}

fn mixer() -> Screen {
    Screen::Mixer(MixerView {
        output: "Headphones".into(),
        groups: vec![MixerGroup {
            name: "Everything".into(),
            detail: "Chrome".into(),
            level: 0.5,
            muted: false,
        }],
        mirror: MirrorView {
            device: None,
            on: false,
            level: 1.0,
            muted: false,
        },
        banner: None,
    })
}

fn pixel(pm: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let p = pm.pixel(x, y).expect("inside the image");
    (p.red(), p.green(), p.blue())
}

#[test]
fn the_window_is_drawn_at_its_scale_over_the_theme_background() {
    let fonts = fonts();
    let l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts);
    let pm = render(&l, &fonts, 2.0).expect("a mixer has area");
    assert_eq!(pm.width(), (l.width * 2.0) as u32);
    assert_eq!(pm.height(), (l.height * 2.0) as u32);
    let bg = Theme::DARK.bg;
    assert_eq!(pixel(&pm, 0, 0), (bg.r, bg.g, bg.b));
}

#[test]
fn the_title_puts_ink_on_the_page() {
    let fonts = fonts();
    let l = layout(&mixer(), &Theme::LIGHT, &Interaction::default(), &fonts);
    let pm = render(&l, &fonts, 1.0).expect("a mixer has area");
    let bg = Theme::LIGHT.bg;
    // "Fader" sits at the top left, inside the padding.
    let inked = (16..60)
        .flat_map(|x| (14..44).map(move |y| (x, y)))
        .any(|(x, y)| pixel(&pm, x, y) != (bg.r, bg.g, bg.b));
    assert!(inked);
}

#[test]
fn a_layout_with_no_area_draws_nothing_instead_of_failing() {
    let mut l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts());
    l.width = 0.0;
    assert!(render(&l, &fonts(), 1.0).is_none());
}

#[test]
fn shapes_with_no_size_are_skipped() {
    let fonts = fonts();
    let mut l = layout(&mixer(), &Theme::DARK, &Interaction::default(), &fonts);
    l.prims.push(Prim::Rect {
        r: Rect::new(10.0, 10.0, 0.0, -5.0),
        radius: 0.0,
        fill: Theme::DARK.text,
        stroke: None,
    });
    l.prims.push(Prim::Caret {
        x: 5.0,
        y: 5.0,
        h: 0.0,
        color: Theme::DARK.text,
    });
    assert!(render(&l, &fonts, 1.0).is_some());
}
