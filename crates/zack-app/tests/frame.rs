//! The window's own buttons and ours never share a place, on any platform, size or zoom.
use rune::{ChromeInsets, Env, Runtime, Tx};
use zack_app::platform::update::Offer;
use zack_app::platform::{frame, window};
use zack_app::state::{Act, State};
use zack_app::{scenes, views};

const SIZES: [(f32, f32); 2] = [(1440.0, 900.0), (960.0, 600.0)];

/// Every size a person is likely to have, down to the smallest the window takes.
const EVERY: [(f32, f32); 5] = [
    (1440.0, 900.0),
    (1280.0, 800.0),
    (1024.0, 700.0),
    (1440.0, 600.0),
    (960.0, 600.0),
];

/// The window buttons, in window points: x, y, right, bottom, with the 8 points around the lights
/// that belong to nobody.
fn buttons(platform: &str, w: f32) -> Option<[f32; 4]> {
    match platform {
        "macos" => Some([8.0, 8.0, 84.0, 38.0]),
        "windows" => Some([w - 138.0, 0.0, w, 32.0]),
        "gnome" => Some([w - 44.0, 0.0, w, 32.0]),
        _ => None,
    }
}
fn open(
    platform: &str,
    size: (f32, f32),
    scene: &str,
    change: impl FnOnce(&mut State, &mut Tx),
) -> Runtime<State> {
    let mut s = State::mock();
    scenes::SCENES.iter().find(|x| x.0 == scene).unwrap().1(&mut s);
    let mut rt = Runtime::new(s, views::view, size, Env::new(true, 1.0));
    rt.set_chrome_insets(frame::pretend(platform).unwrap());
    rt.update(change);
    for _ in 0..3 {
        rt.frame(0.0);
    }
    rt
}
/// The change slides. This is where it ends.
fn settle(rt: &mut Runtime<State>, from: f64) {
    for n in 0..60 {
        rt.frame(from + f64::from(n) / 60.0);
    }
}
fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let all = rt.elements();
    let e = all.iter().find(|e| e.key.as_deref() == Some(key));
    e.unwrap_or_else(|| panic!("no {key}")).rect
}

#[test]
fn nothing_lies_under_the_window_buttons() {
    for platform in ["macos", "windows", "gnome"] {
        for size in SIZES {
            let zooms = (-2..=4).map(|z| (z, "issues-dark"));
            let others = ["inbox-dark", "welcome-address"].map(|s| [(-2, s), (4, s)]);
            for (zoom, scene) in zooms.chain(others.into_iter().flatten()) {
                for mini in [false, true] {
                    let rt = open(platform, size, scene, |s, tx| {
                        for _ in 0..i32::abs(zoom) {
                            window::zoom(s, zoom.signum(), tx);
                        }
                        s.mini = mini;
                        s.shell.update.pretend(Offer::Restart("9.9.9".into()));
                    });
                    let k = rt.state.shell.zoom();
                    let Some([x0, y0, x1, y1]) = buttons(platform, size.0) else {
                        continue;
                    };
                    for e in rt.elements() {
                        let drawn = e.text.is_some()
                            || matches!(e.role, "button" | "icon" | "image" | "tab");
                        let [x, y, w, h] = e.rect.map(|v| v * k);
                        let over =
                            x < x1 - 0.5 && x + w > x0 + 0.5 && y < y1 - 0.5 && y + h > y0 + 0.5;
                        assert!(
                            !drawn || !over,
                            "{platform} {size:?} zoom {k} mini {mini}: {} at {:?}",
                            e.path,
                            [x, y, w, h]
                        );
                    }
                }
            }
        }
    }
}

/// Inside `[x, y, w, h]`, and big enough to be hit.
fn within(e: [f32; 4], [x, y, w, h]: [f32; 4]) -> bool {
    let [ex, ey, ew, eh] = e;
    ew >= 14.0
        && eh >= 14.0
        && ex >= x - 0.5
        && ey >= y - 0.5
        && ex + ew <= x + w + 0.5
        && ey + eh <= y + h + 0.5
}

/// Nobody scrolls to find the question, an answer, the confirm step or the update, at any size, zoom
/// and platform. Up to 130 % that is true for the field for an own answer as well. What an agent did
/// and does next may scroll, and then something at the edge shows that there is more.
#[test]
fn answers_and_the_update_are_always_in_sight() {
    let asks: Vec<String> = State::mock()
        .db
        .inbox
        .iter()
        .map(|a| a.id.clone())
        .collect();
    assert!(asks.len() > 3);
    let mut bad = vec![];
    // The two that take the most: the widest collapsed sidebar and the highest band. An open sidebar
    // takes more than a collapsed one.
    for platform in ["macos", "windows"] {
        for size in EVERY {
            for zoom in -2..=4 {
                let mut rt = open(platform, size, "inbox-dark", |s, tx| {
                    for _ in 0..i32::abs(zoom) {
                        window::zoom(s, zoom.signum(), tx);
                    }
                    s.shell.update.pretend(Offer::Download("9.9.9".into()));
                });
                let k = rt.state.shell.zoom();
                let window = [0.0, 0.0, size.0 / k, size.1 / k];
                for (n, ask) in asks.iter().enumerate() {
                    rt.update(|s, tx| s.run(Act::Item(ask.clone()), tx));
                    for at in [0.0, 1.0, 9.0] {
                        rt.frame(10.0 * (n + 1) as f64 + at);
                    }
                    let panel = rect(&rt, "panel");
                    let mut note = |what: &str, r: [f32; 4]| {
                        bad.push(format!(
                            "{platform} {size:?} zoom {k} {ask}: {what} at {r:?}, panel {panel:?}"
                        ));
                    };
                    if !within(rect(&rt, "update"), window) {
                        note("update", rect(&rt, "update"));
                    }
                    let mut all = rt.elements();
                    all.retain(|e| !e.exiting);
                    let starts = |e: &Option<String>, with: &str| {
                        e.as_deref().is_some_and(|k| k.starts_with(with))
                    };
                    let answers: Vec<_> =
                        all.iter().filter(|e| starts(&e.key, "option-")).collect();
                    let n = rt.state.ask(ask).unwrap().opts.len();
                    assert_eq!(answers.len(), n, "{platform} {size:?} zoom {k} {ask}");
                    let confirm = all.iter().filter(|e| {
                        starts(&e.label, "Pick at least one") || starts(&e.label, "Confirm ")
                    });
                    for e in answers.into_iter().chain(confirm) {
                        if !within(e.rect, panel) {
                            note(e.label.as_deref().unwrap_or("answer"), e.rect);
                        }
                    }
                    // The whole question, also where the part around it scrolls.
                    let asked = rect(&rt, "asked");
                    let part = all.iter().find(|e| starts(&e.key, "question-"));
                    let part = part.map_or(panel, |e| e.rect);
                    if !within(asked, panel) || !within(asked, part) {
                        note("question", asked);
                    }
                    if k <= 1.3 && !within(rect(&rt, "reply"), panel) {
                        note("reply", rect(&rt, "reply"));
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{}:\n{}",
        bad.len(),
        bad[..bad.len().min(30)].join("\n")
    );
}

/// Everything in the sidebar is in the window or in the part of it that scrolls.
#[test]
fn the_sidebar_never_pushes_a_place_out_of_the_window() {
    for platform in ["macos", "windows"] {
        for size in EVERY {
            for zoom in -2..=4 {
                for mini in [false, true] {
                    let rt = open(platform, size, "inbox-dark", |s, tx| {
                        for _ in 0..i32::abs(zoom) {
                            window::zoom(s, zoom.signum(), tx);
                        }
                        s.mini = mini;
                        s.demo = true;
                        s.offline = true;
                        s.shell.update.pretend(Offer::Restart("9.9.9".into()));
                    });
                    let k = rt.state.shell.zoom();
                    let window = [0.0, 0.0, size.0 / k, size.1 / k];
                    let what = format!("{platform} {size:?} zoom {k} mini {mini}");
                    let places = rect(&rt, "places");
                    assert!(places[3] > 90.0, "{what}: {places:?} left to scroll");
                    assert!(within(places, window), "{what}: {places:?}");
                    let mut seen = 0;
                    for e in rt.elements() {
                        let Some(key) = e.key.as_deref() else {
                            continue;
                        };
                        let place = key.starts_with("nav-") || key == "presence";
                        if !place && !["update", "demo", "search"].contains(&key) {
                            continue;
                        }
                        seen += 1;
                        assert!(
                            e.path.contains("places") || within(e.rect, window),
                            "{what}: {key} at {:?}",
                            e.rect
                        );
                    }
                    assert!(seen >= 12, "{what}: only {seen}");
                }
            }
        }
    }
}

/// A diagram ends where its column does. What cannot shrink further scrolls sideways.
#[test]
fn a_wiki_diagram_stays_inside_its_column() {
    for size in EVERY {
        for zoom in -2..=4 {
            let rt = open("macos", size, "wiki-payments", |s, tx| {
                for _ in 0..i32::abs(zoom) {
                    window::zoom(s, zoom.signum(), tx);
                }
            });
            let k = rt.state.shell.zoom();
            let panel = rect(&rt, "panel");
            let all = rt.elements();
            let figure = all
                .iter()
                .find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("figure-")))
                .expect("the page has a diagram");
            let [x, _, w, _] = figure.rect;
            assert!(
                x >= panel[0] && x + w <= panel[0] + panel[2],
                "{size:?} zoom {k}: {:?} in {panel:?}",
                figure.rect
            );
            let drawing = all
                .iter()
                .find(|e| e.label.as_deref() == Some("Flow diagram"))
                .unwrap();
            // Nothing is lost on the left, where no scrolling would bring it back.
            assert!(
                drawing.rect[0] >= x - 0.5,
                "{size:?} zoom {k}: {:?} in {:?}",
                drawing.rect,
                figure.rect
            );
            if (size, zoom) == (SIZES[1], 0) {
                assert!(drawing.rect[2] <= w + 0.5, "{:?} in {w}", drawing.rect);
            }
        }
    }
}

#[test]
fn full_screen_gives_the_space_back_and_makes_room_for_the_menu_bar() {
    let size = SIZES[0];
    let mut rt = open("macos", size, "issues-dark", |_, _| {});
    let panel = rect(&rt, "panel");
    let search = rect(&rt, "search")[1];
    // No buttons, but the band keeps its height.
    let mut full = ChromeInsets::default();
    full.height = 28.0;
    rt.set_chrome_insets(full);
    settle(&mut rt, 1.0);
    assert_eq!(rect(&rt, "search")[1], search - 28.0);
    assert_eq!(rect(&rt, "panel"), panel);
    full.top = 52.0;
    rt.set_chrome_insets(full);
    settle(&mut rt, 2.0);
    let [_, y, _, h] = rect(&rt, "panel");
    assert_eq!((y, y + h), (60.0, size.1 - 8.0));
}

#[test]
fn the_band_drags_the_window_and_never_swallows_a_click() {
    let mut rt = open("macos", SIZES[0], "issues-dark", |_, _| {});
    // Press, move a little, let go. True if that moved the window.
    let drag = |rt: &mut Runtime<State>, x: f32, y: f32| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let at_once = rt.take_titlebar_action().is_some();
        rt.pointer_move(x + 12.0, y);
        let later = rt.take_titlebar_action().is_some();
        rt.pointer_up(x + 12.0, y);
        rt.frame(0.1);
        at_once || later
    };
    // Beside the lights, beside the wordmark, above the panel, in the panel's header.
    let [px, py, pw, _] = rect(&rt, "panel");
    for (x, y) in [
        (150.0, 14.0),
        (120.0, 54.0),
        (px + 300.0, 4.0),
        (px + pw * 0.7, py + 22.0),
    ] {
        assert!(drag(&mut rt, x, y), "{x} {y} does not move the window");
    }
    assert!(!drag(&mut rt, 100.0, 300.0), "the sidebar moves the window");
    // The inbox has no header. Its first title takes that part.
    let mut rt = open("macos", SIZES[0], "inbox-dark", |_, _| {});
    let [px, py, _, _] = rect(&rt, "panel");
    assert!(drag(&mut rt, px + 200.0, py + 20.0), "the inbox does not");
    // Before the first sign-in there is neither a sidebar nor a panel.
    let mut rt = open("macos", SIZES[0], "welcome-address", |_, _| {});
    for x in [150.0, 720.0, 1400.0] {
        assert!(drag(&mut rt, x, 14.0), "{x}: the first screen does not");
    }
    // Every button in the band takes a press at its very edge.
    let mut rt = open("macos", SIZES[0], "issues-dark", |_, _| {});
    let all = rt.elements();
    let band: Vec<_> = all
        .iter()
        .filter(|e| matches!(e.role, "button" | "tab") && e.rect[1] < py + 44.0)
        .collect();
    assert!(band.len() > 4, "{}", band.len());
    for e in band {
        let [x, y, _, h] = e.rect;
        let y = y + h / 2.0;
        rt.pointer_move(x + 1.0, y);
        rt.pointer_down(x + 1.0, y);
        rt.pointer_move(x + 13.0, y);
        assert!(
            rt.take_titlebar_action().is_none(),
            "{} moves the window",
            e.path
        );
        rt.cancel_pointer();
    }
}
