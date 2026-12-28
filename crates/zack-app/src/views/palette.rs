//! Cmd K: one field, everything it finds.
use super::lists::under_mouse;
use super::overlays::dialog;
use super::widgets::*;
use crate::icons;
use crate::state::*;
use rune::{El, ScrollSpec, col, row, text_input};

const LIST_PAD: f32 = 6.0;

pub fn view(s: &State, size: (f32, f32)) -> El {
    let sel = match &s.ov {
        Some(Overlay::Palette { sel }) => *sel,
        _ => 0,
    };
    let t = &s.t;
    let input = text_input(&s.query, BODY.lh(22.0))
        .key("palette-input")
        .font(rune::TextStyle::new(15.0, 400.0).lh(22.0).tracking(-0.09))
        .label("Search or run")
        // The thin space keeps the caret off the first letter.
        .placeholder("\u{2009}Search or run", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.query)
        .on_input_change(|s: &mut State, _tx| s.ov = Some(Overlay::Palette { sel: 0 }));
    let top = row()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ic(&icons::SEARCH, 16.0, t.ink3))
        .child(input.grow(1.0).min_w(0.0))
        .children(caps(t, "Esc"));
    let mut n = 0;
    let results = s.results();
    let query = s.query.text.trim().to_lowercase();
    // The list ends after a whole row, never inside one.
    let room = (size.1 * 0.6).min(430.0);
    let mut height = LIST_PAD;
    for r in &results {
        let next = height + if r.is_err() { 30.0 } else { 36.0 };
        if next > room {
            break;
        }
        height = next;
    }
    let rows = results.into_iter().map(|r| match r {
        Err(title) => txt(title, META, t.ink3).px(10.0).pt(8.0).pb(4.0),
        Ok(i) => {
            let at = n;
            n += 1;
            let mut e = row().h(36.0).px(10.0).gap(10.0).items_center().radius(6.0);
            if at == sel {
                e = e.fill(t.selected);
            }
            e = e.children(glyph(s, &i.glyph));
            if i.draft {
                e = e.child(draft_badge(t));
            } else if !i.number.is_empty() {
                e = e.child(txt(&i.number, num(BODY), t.ink3));
            }
            // What you typed stands out, the rest steps back a little.
            let marks = hits(&i.text, &query, t.ink);
            let ink = if marks.is_empty() { t.ink } else { t.ink2 };
            e = e.child(cut(&i.text, BODY, ink).spans(marks).grow(1.0));
            if at == sel && i.keys.is_empty() {
                let verb = if i.number.is_empty() && !i.draft {
                    "Run"
                } else {
                    "Open"
                };
                e = e
                    .children(caps(t, "ret"))
                    .child(low(txt(verb, META, t.ink2)).ml(-4.0));
            }
            let e = under_mouse(e.children(caps(t, i.keys)), move |s| {
                let moves = !matches!(s.ov, Some(Overlay::Palette { sel }) if sel == at);
                if moves {
                    s.ov = Some(Overlay::Palette { sel: at });
                }
                moves
            });
            e.key(format!("pal-{at}"))
                .role("option")
                .checked(at == sel)
                .label(if i.number.is_empty() {
                    i.text.clone()
                } else {
                    format!("{} {}", i.number, i.text)
                })
                .on_press(on(Act::PaletteRun(at)))
        }
    });
    let list = col()
        .key("palette-list")
        .max_h(height)
        .min_h(0.0)
        .px(6.0)
        .pt(LIST_PAD)
        .scroll(ScrollSpec::default())
        .role("listbox")
        .label("Results")
        .children(rows);
    dialog(
        s,
        size,
        "Search or run",
        600.0,
        col().pb(10.0).child(top).child(list),
    )
}
