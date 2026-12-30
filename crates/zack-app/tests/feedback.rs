//! The dialog for a word about Zack, as a person sees it: in both languages, in all four themes, at
//! every size, and with the keyboard alone.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::cell::Cell;
use zack_app::state::feedback::Do;
use zack_app::state::{Act, Overlay, Screen, State};
use zack_app::theme::Theme;
use zack_app::{keys, views};
use zack_proto::FeedbackKind;

thread_local!(static SPOKEN: Cell<Option<usize>> = const { Cell::new(None) });
fn speak(locale: usize) {
    zack_i18n::ASKED.get_or_init(|| || SPOKEN.get());
    SPOKEN.set(Some(locale));
}
fn ui(size: (f32, f32), zoom: i32, theme: Theme, text: &str) -> Runtime<State> {
    let mut s = State::mock();
    s.apply(Act::Theme(theme));
    s.pointer = false;
    s.freeze();
    let mut rt = Runtime::new(s, views::view, size, Env::new(true, 1.0));
    rt.hooks.on_key_capture = Some(keys::capture);
    rt.update(|s, tx| {
        (0..zoom).for_each(|_| zack_app::platform::window::zoom(s, 1, tx));
        s.run(Do::Open.into(), tx);
        s.feedback.text.text = text.into();
    });
    draw(&mut rt);
    rt
}
fn draw(rt: &mut Runtime<State>) {
    for _ in 0..3 {
        rt.frame(0.0);
    }
}
fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    draw(rt);
}
fn words(rt: &Runtime<State>) -> Vec<String> {
    let all = rt.elements();
    all.iter().filter_map(|e| e.text.clone()).collect()
}
fn by_key(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let all = rt.elements();
    let e = all.iter().find(|e| e.key.as_deref() == Some(key));
    e.unwrap_or_else(|| panic!("no {key}")).rect
}

#[test]
fn the_dialog_shows_everything_that_goes_along() {
    let said = [
        [
            "Report a bug or give feedback",
            "Goes along",
            "Goes out as",
            "Bug",
            "Send",
        ],
        [
            "Fehler melden oder Feedback geben",
            "Geht mit",
            "Geht so raus",
            "Fehler",
            "Senden",
        ],
    ];
    for (locale, said) in said.into_iter().enumerate() {
        speak(locale);
        let rt = ui((1280.0, 800.0), 0, Theme::Light, "");
        assert!(
            !words(&rt).iter().any(|w| w == said[2]),
            "nothing to take out"
        );
        let text = "See https://example.com/secret and /home/mira/x";
        let rt = ui((1280.0, 800.0), 0, Theme::Light, text);
        let all = words(&rt);
        for word in said {
            assert!(all.iter().any(|w| w == word), "{word}: {all:?}");
        }
        assert!(all.iter().any(|w| w == "See [link] and [path]"), "{all:?}");
        let details = rt.state.feedback.details().unwrap();
        for line in details.lines() {
            assert!(all.iter().any(|w| w == line), "{line}: {all:?}");
        }
    }
}

/// The button is in the window, whatever its size, the zoom, the theme and the language.
#[test]
fn it_fits_everywhere() {
    for locale in [0, 1] {
        speak(locale);
        for theme in Theme::ALL {
            for (size, zoom) in [
                ((960.0, 600.0), 0),
                ((1440.0, 900.0), 0),
                ((960.0, 600.0), 4),
            ] {
                let rt = ui(size, zoom, theme, &"Word ".repeat(200));
                let k = rt.state.shell.zoom();
                let [x, y, w, h] = by_key(&rt, "send");
                let within = x >= 0.0 && x + w <= size.0 / k && y + h <= size.1 / k;
                assert!(
                    within && h > 0.0,
                    "{size:?} {zoom} {theme:?}: {x} {y} {w} {h}"
                );
            }
        }
    }
}

#[test]
fn the_keyboard_alone_sends_it() {
    speak(0);
    let mut rt = ui((1280.0, 800.0), 0, Theme::Dark, "");
    let cmd = Mods {
        cmd: true,
        ..Default::default()
    };
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let toast = |rt: &Runtime<State>| rt.state.toast.as_ref().unwrap().text.clone();
    // Nothing is written yet.
    press(&mut rt, Key::Enter, cmd);
    assert_eq!(toast(&rt), "Write a few words first.");
    for c in "It jumps".chars() {
        press(&mut rt, Key::Text(c.into()), Mods::default());
    }
    // Enter makes a line, and sends nothing.
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.feedback.text.text, "It jumps\n");
    // Back to the kinds, and to the one before the last.
    press(&mut rt, Key::Tab, shift);
    press(&mut rt, Key::Tab, shift);
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(rt.state.feedback.kind, FeedbackKind::Idea);
    press(&mut rt, Key::Enter, cmd);
    assert!(rt.state.ov.is_none(), "{}", toast(&rt));
}

/// Cmd K finds it by what people call it, and the Settings lead there as well.
#[test]
fn it_is_where_somebody_looks_for_it() {
    let cmd = Mods {
        cmd: true,
        ..Default::default()
    };
    for (locale, queries, expiry) in [
        (0, ["bug", "report", "give feedback", "problem"], "expiry"),
        (1, ["bug", "fehler", "feedback geben", "problem"], "ablauf"),
    ] {
        speak(locale);
        for query in queries.into_iter().chain([expiry]) {
            let (view, size) = (views::view, (1280.0, 800.0));
            let mut rt = Runtime::new(State::mock(), view, size, Env::new(true, 1.0));
            rt.hooks.on_key_capture = Some(keys::capture);
            draw(&mut rt);
            press(&mut rt, Key::Command('k'), cmd);
            for c in query.chars() {
                press(&mut rt, Key::Text(c.into()), Mods::default());
            }
            press(&mut rt, Key::Enter, Mods::default());
            if query == expiry {
                assert_eq!(rt.state.screen, Screen::Settings, "{query}");
            } else {
                let open = matches!(rt.state.ov, Some(Overlay::Feedback));
                assert!(open, "{query} in language {locale}");
            }
        }
    }
    speak(0);
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Settings));
    s.apply(Do::Open.into());
    assert!(matches!(s.ov, Some(Overlay::Feedback)));
}
