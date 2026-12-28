//! The checker checked: windows with planted defects, and the same windows without them.
use super::check::{Finding, Kind, Window, check};
use super::fonts;
use rune::{Color, Cx, El, Env, Runtime, ScrollSpec, TextStyle, col, el, row, text};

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
        .color(INK)
        .test_id("title");
    let title = if broken {
        title
    } else {
        title.min_w(0.0).shrink().truncate()
    };
    // Two lines of words, the second one pushed up into the first.
    let lines = el()
        .size(200.0, 40.0)
        .child(
            text("First line")
                .font(BODY)
                .color(INK)
                .absolute(0.0, 0.0)
                .test_id("first"),
        )
        .child(
            text("Second line")
                .font(BODY)
                .color(INK)
                .absolute(0.0, if broken { 6.0 } else { 20.0 })
                .test_id("second"),
        );
    // A plate that takes no clicks, painted over a button.
    let save = el()
        .size(200.0, 28.0)
        .child(button("Save").test_id("save"))
        .child(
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

/// A card, and in it a row of choices that is wider than the card when broken.
fn card(broken: &bool, _: &mut Cx<bool>) -> El {
    let wide = if *broken { 240.0 } else { 160.0 };
    col().size(400.0, 300.0).padding(20.0).child(
        col().key("card").w(200.0).border(1.0, INK).child(
            row()
                .size(wide, 28.0)
                .border(1.0, INK)
                .test_id("access-time")
                .role("radiogroup")
                .label("Access time"),
        ),
    )
}

/// Three texts, each in a row too narrow for it when broken: one with a name, one that is the only
/// text in a named row, and one that is a named part of its row.
fn two_fields(broken: &bool, _: &mut Cx<bool>) -> El {
    let wide = if *broken { 100.0 } else { 380.0 };
    let words = |t: &'static str| text(t).font(BODY).color(INK);
    col()
        .size(400.0, 300.0)
        .padding(10.0)
        .gap(20.0)
        .child(
            row()
                .w(wide)
                .clip_rounded(4.0)
                .child(words("The quarterly invoice reminders").test_id("title")),
        )
        .child(
            row()
                .w(wide)
                .clip_rounded(4.0)
                .test_id("owner")
                .child(words("Maximiliane von Hohenstein")),
        )
        .child(
            row()
                .w(wide)
                .clip_rounded(4.0)
                .test_id("button")
                .child(words("Keep the value that is newest").test_id(".label")),
        )
}

/// Two texts without a name under one named box: neither can be told from the other.
fn nameless(_: &bool, _: &mut Cx<bool>) -> El {
    let words = |t: &'static str| text(t).font(BODY).color(INK);
    col().size(400.0, 300.0).padding(10.0).child(
        col()
            .test_id("card")
            .gap(8.0)
            .child(
                row()
                    .w(100.0)
                    .clip_rounded(4.0)
                    .child(words("The quarterly invoice reminders")),
            )
            .child(
                row()
                    .w(100.0)
                    .clip_rounded(4.0)
                    .child(words("Maximiliane von Hohenstein")),
            ),
    )
}

/// A list 120 high in a box that shows 80 of it when broken: scrolling never brings up its button.
fn last_row(broken: &bool, _: &mut Cx<bool>) -> El {
    let shown = if *broken { 80.0 } else { 120.0 };
    col().size(400.0, 300.0).padding(20.0).child(
        col().size(200.0, shown).clip_rounded(4.0).child(
            col()
                .key("rows")
                .size(200.0, 120.0)
                .min_h(120.0)
                .scroll(ScrollSpec::default())
                .child(el().size(200.0, 90.0))
                .child(button("Last").test_id("last")),
        ),
    )
}

/// A list in a column that is scrolled to sideways: nothing is wrong with its button.
fn far_column(_: &bool, _: &mut Cx<bool>) -> El {
    col().size(400.0, 300.0).padding(20.0).child(
        row()
            .key("columns")
            .size(200.0, 120.0)
            .scroll_x()
            .child(el().size(300.0, 120.0).min_w(300.0))
            .child(
                col()
                    .key("far-rows")
                    .size(100.0, 120.0)
                    .min_w(100.0)
                    .scroll(ScrollSpec::default())
                    .child(button("Last").test_id("last")),
            ),
    )
}

fn drawn(view: fn(&bool, &mut Cx<bool>) -> El, broken: bool) -> Vec<Finding> {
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
        buttons: None,
    };
    check(&mut rt, window)
}
fn found(view: fn(&bool, &mut Cx<bool>) -> El, broken: bool) -> Vec<(Kind, String)> {
    let mut out: Vec<_> = drawn(view, broken)
        .into_iter()
        .map(|f| (f.kind, f.cause))
        .collect();
    out.sort();
    out
}

#[test]
fn three_planted_defects_are_named_and_nothing_else() {
    assert_eq!(found(view, false), []);
    assert_eq!(
        found(view, true),
        [
            (Kind::Covered, "planted > save".into()),
            (Kind::Overlap, "planted > first × second".into()),
            (Kind::Cut, "planted > title".into()),
        ]
    );
}

#[test]
fn a_box_wider_than_its_card_is_named() {
    assert_eq!(found(card, false), []);
    assert_eq!(
        found(card, true),
        [(Kind::Spill, "planted > access-time".into())]
    );
}

/// With `title` on the list, the broken field beside it is still news.
#[test]
fn a_second_broken_field_is_a_finding_of_its_own() {
    assert_eq!(found(two_fields, false), []);
    assert_eq!(
        found(two_fields, true),
        [
            (Kind::Cut, "planted > button.label".into()),
            (Kind::Cut, "planted > owner:text".into()),
            (Kind::Cut, "planted > title".into()),
        ]
    );
}

#[test]
fn a_field_that_cannot_be_told_apart_has_no_name() {
    let found = drawn(nameless, false);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found.iter().all(|f| !f.named), "{found:#?}");
    assert_ne!(found[0].cause, found[1].cause);
}

#[test]
fn a_button_that_scrolling_never_reaches_is_named() {
    assert_eq!(found(far_column, false), []);
    assert_eq!(found(last_row, false), []);
    assert_eq!(
        found(last_row, true),
        [(Kind::Outside, "planted > last at the end".into())]
    );
}
