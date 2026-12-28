//! The checker checked: a window with three planted defects, and the same window without them.
use super::check::{Kind, Window, check};
use super::fonts;
use rune::{Color, Cx, El, Env, Runtime, TextStyle, col, el, row, text};

const INK: Color = Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};
const PLATE: Color = Color {
    r: 0.2,
    g: 0.2,
    b: 0.2,
    a: 1.0,
};
const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0);

fn button(name: &'static str) -> El {
    row()
        .key(name)
        .size(80.0, 28.0)
        .fill(PLATE)
        .items_center()
        .child(text(name).font(BODY).color(INK))
        .role("button")
        .label(name)
        .on_press(|_: &mut bool| {})
}
fn view(broken: &bool, _: &mut Cx<bool>) -> El {
    let broken = *broken;
    let title = text("The quarterly invoice reminders for every customer")
        .font(BODY)
        .color(INK);
    let title = if broken {
        title
    } else {
        title.min_w(0.0).shrink().truncate()
    };
    // Two lines of words, the second one pushed up into the first.
    let lines = el()
        .size(200.0, 40.0)
        .child(text("First line").font(BODY).color(INK).absolute(0.0, 0.0))
        .child(
            text("Second line")
                .font(BODY)
                .color(INK)
                .absolute(0.0, if broken { 6.0 } else { 20.0 }),
        );
    // A plate that takes no clicks, painted over a button.
    let save = el().size(200.0, 28.0).child(button("Save")).child(
        el().key("plate")
            .absolute(if broken { 20.0 } else { 100.0 }, 0.0)
            .size(70.0, 28.0)
            .fill(PLATE),
    );
    col()
        .size(400.0, 300.0)
        .padding(20.0)
        .gap(20.0)
        .child(row().w(160.0).clip_rounded(4.0).child(title))
        .child(lines)
        .child(save)
}

fn found(broken: bool) -> Vec<(Kind, String)> {
    let mut rt = Runtime::with_text(
        broken,
        view,
        (400.0, 300.0),
        Env::new(true, 1.0),
        fonts::system(false),
    );
    rt.frame(0.0);
    rt.frame(0.0);
    let window = Window {
        zoom: 1.0,
        viewport: (400.0, 300.0),
        screen: "planted",
        overlay: "",
        names: &[],
        buttons: None,
    };
    let mut out: Vec<_> = check(&rt, window)
        .into_iter()
        .map(|f| (f.kind, f.cause))
        .collect();
    out.sort();
    out
}

#[test]
fn three_planted_defects_are_named_and_nothing_else() {
    assert_eq!(found(false), []);
    let found = found(true);
    let kinds: Vec<Kind> = found.iter().map(|f| f.0).collect();
    assert_eq!(
        kinds,
        [Kind::Covered, Kind::Overlap, Kind::Cut],
        "{found:#?}"
    );
    assert!(found[0].1.contains("button “Save”"), "{}", found[0].1);
    assert!(found[1].1.contains("First line") && found[1].1.contains("Second line"));
    assert!(found[2].1.contains("quarterly invoice"), "{}", found[2].1);
}
