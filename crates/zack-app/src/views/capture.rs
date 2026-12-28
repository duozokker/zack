//! The small window of the global shortcut. Its field has the key `capture-input`.
use super::widgets::*;
use crate::icons;
use crate::state::capture::{Do, chip_label};
use crate::state::{Act, State};
use rune::{Cx, El, Key, KeyEvent, SharedWindowSpec, Tx, col, el, row, text_input};
use std::hash::{DefaultHasher, Hash, Hasher};

/// The key of the small window.
pub const WINDOW: &str = "capture";
const FIELD: &str = "capture-input";

/// What stands in the window. `Overlay::Capture` shows it.
pub fn view(s: &State) -> El {
    line(s, false)
}

/// The window of the global shortcut: the line alone, in the middle of the screen.
pub fn window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(WINDOW, "Quick capture", (560.0, 92.0), alone)
        .centered()
        .fit_content_height()
        // `autofocus` does not reach a second window, so the line takes the caret when it does.
        .on_focus(|_, focused, tx| {
            if focused {
                tx.focus_when_shown(FIELD, false);
            }
        })
        .on_close(|s: &mut State, _| s.capture.window = false)
}

fn alone(s: &State, _: &mut Cx<State>) -> El {
    col()
        .w(560.0)
        .fill(s.t.canvas)
        .border(1.0, s.t.line2)
        .child(line(s, true))
}

/// Shows the small window, or brings it to the front.
pub fn show(s: &mut State, tx: &mut Tx) {
    s.load_line();
    if s.capture.window {
        tx.focus_window(WINDOW);
    } else {
        s.capture.window = true;
        tx.open_shared_window(window());
    }
}

fn run(s: &mut State, d: Do, tx: &mut Tx) {
    s.run(Act::Capture(d), tx);
}

/// The keys of the field. `window`: the line is its own window, which closes when it is done.
fn keys(s: &mut State, e: &KeyEvent, window: bool, tx: &mut Tx) -> bool {
    let at = s.capture.list;
    match &e.key {
        Key::Tab if !e.mods.shift => run(s, Do::Places(at.is_none()), tx),
        Key::Up | Key::Down if at.is_some() => {
            run(s, Do::Step(if e.key == Key::Up { -1 } else { 1 }), tx)
        }
        Key::Enter => match at.and_then(|n| s.places().into_iter().nth(n)) {
            Some((place, _)) => run(s, Do::Place(place), tx),
            None => {
                let filled = !s.capture.text.text.trim().is_empty();
                run(s, Do::Save, tx);
                if window && filled && s.capture.text.text.is_empty() {
                    tx.close_window();
                }
            }
        },
        Key::Escape if at.is_some() => run(s, Do::Places(false), tx),
        Key::Escape if window => tx.close_window(),
        // The words stay as typed and no longer set the day.
        _ if e.is_command('d') && s.line_day().is_some() => run(s, Do::Plain, tx),
        // Anything else is typing: the list goes, the key goes on to the field.
        _ => {
            if at.is_some() {
                run(s, Do::Places(false), tx);
            }
            return false;
        }
    }
    true
}

fn line(s: &State, window: bool) -> El {
    let t = &s.t;
    let l = &s.capture;
    let input = text_input(&l.text, SECTION)
        .key(FIELD)
        .label("What needs doing?")
        .placeholder("What needs doing?", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.capture.text)
        .on_key_preview(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| keys(s, e, window, tx));
    let places = s.places();
    let name = places
        .iter()
        .find(|p| p.0 == l.place)
        .map_or("Private", |p| &p.1)
        .to_string();
    let mut under = row().mt(10.0).gap(6.0).items_center().child(chip(
        s,
        "capture-place",
        format!("Goes to {name}"),
        mark(s, &l.place),
        &name,
        Do::Places(l.list.is_none()),
    ));
    let found = s.line_day();
    let undo = found.as_ref().map(|_| {
        let key = if cfg!(target_os = "macos") {
            "⌘D"
        } else {
            "Ctrl D"
        };
        txt(format!("{key} as text"), META, t.ink3)
    });
    if let Some(found) = found {
        let day = chip_label(found.day, s.today());
        under = under.child(
            chip(
                s,
                "capture-day",
                format!("Remove date {day}"),
                ic(&icons::CALENDAR, 13.0, t.ink3),
                &day,
                Do::Plain,
            )
            .child(ic(&icons::X, 12.0, t.ink3)),
        );
    }
    let under = under
        .child(gap())
        .children(undo)
        .child(txt("Tab where", META, t.ink3))
        .children(caps(t, "ret"));
    let mut hash = DefaultHasher::new();
    l.text.text.hash(&mut hash);
    let mut body = col().px(20.0).pt(18.0).pb(14.0).child(input).child(under);
    if let Some(at) = l.list {
        let rows = places.into_iter().enumerate().map(|(n, (place, name))| {
            let e = row()
                .key(format!("place-{n}"))
                .h(28.0)
                .px(9.0)
                .gap(8.0)
                .items_center()
                .radius(6.0)
                .hover_fill(t.hover)
                .child(mark(s, &place))
                .child(txt(name.clone(), MEDIUM, t.ink))
                .child(gap())
                .children((place == l.place).then(|| ic(&icons::CHECK, 14.0, t.ink2)));
            let e = if n == at { e.fill(t.hover) } else { e };
            e.role("option")
                .label(name)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    run(s, Do::Place(place.clone()), tx);
                    tx.focus_when_shown(FIELD, false);
                })
        });
        body = body.child(
            pane("capture-places")
                .mt(8.0)
                .max_h(232.0)
                .role("listbox")
                .label("Where it goes")
                .children(rows),
        );
    }
    body.child(
        el().key(format!("capture-typed/{:x}", hash.finish()))
            .size(1.0, 1.0)
            .absolute(0.0, 0.0)
            .on_visible(|s: &mut State, seen, tx| {
                if seen {
                    run(s, Do::Keep, tx);
                }
            }),
    )
}

/// The name of a new collection, below the collection choice of the Add key sheet.
pub fn collection(s: &State) -> Option<El> {
    let t = &s.t;
    let typed = s.capture.collection.as_ref()?;
    let input = text_input(typed, BODY)
        .key("collection-name")
        .label("Collection name")
        .placeholder("Name of the new collection", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| s.capture.collection.get_or_insert_default())
        .on_submit(on(Act::Capture(Do::CreateCollection)));
    let top = row()
        .gap(6.0)
        .items_center()
        .child(field(t, input, typed.focused).grow(1.0))
        .child(button(
            t,
            Kind::Secondary,
            None,
            "Create collection",
            "",
            Act::Capture(Do::CreateCollection),
        ));
    let name = s.collection_name();
    let note = (!name.is_empty() && name != typed.text)
        .then(|| txt(format!("Saved as {name}"), META, t.ink3));
    Some(col().gap(4.0).child(top).children(note))
}

/// A project's bead, or the lock of a private issue.
fn mark(s: &State, place: &str) -> El {
    if place.is_empty() {
        ic(&icons::LOCK, 13.0, s.t.ink3)
    } else {
        project_bead(s, place)
    }
}

/// A chip under the line. The pointer leaves the caret in the field.
fn chip(s: &State, key: &'static str, name: String, g: El, l: &str, d: Do) -> El {
    let t = &s.t;
    let e = row()
        .key(key)
        .h(26.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line)
        .hover_fill(t.hover)
        .child(g)
        .child(txt(l, META_M, t.ink2))
        .role("button")
        .label(name);
    focusable(
        e.on_press(move |s: &mut State, tx: &mut Tx| {
            run(s, d.clone(), tx);
            tx.focus_when_shown(FIELD, false);
        }),
        t,
    )
}
