//! Tools of the issue lists, and the list of saved views.
use super::widgets::*;
use crate::actions::{self, On};
use crate::model::Side;
use crate::state::{Act, State};
use rune::{El, col, row};

/// Where a dragged issue can land outside its list.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Project(String),
    Side(Side),
}
/// Makes `e` such a place.
pub fn place(_: &State, e: El, _: Place) -> El {
    e
}
/// Sales or Product, on the page of a product.
pub fn sides(s: &State) -> El {
    let part = |x: Side, l: &str| (None, l.to_string(), s.side == x, Act::Side(x));
    segment(
        &s.t,
        "Side",
        vec![part(Side::Sales, "Sales"), part(Side::Product, "Product")],
    )
}

/// Tools in the header of a list, before the layout switch.
pub fn tools(_: &State) -> Vec<El> {
    vec![]
}

pub fn saved_views(s: &State) -> El {
    let t = &s.t;
    let rows = s.db.views.iter().map(|v| {
        let n =
            s.db.issues
                .iter()
                .filter(|i| s.db.matches(i, &v.filter))
                .count();
        let e = table_row(t)
            .hover_fill(t.hover)
            .child(cell(240.0, row().child(cut(&v.name, MEDIUM, t.ink))))
            .child(cell(0.0, row().child(cut(&v.caption, BODY, t.ink2))))
            .child(
                cell(
                    60.0,
                    row()
                        .justify_end()
                        .child(txt(n.to_string(), num(BODY), t.ink)),
                )
                .pr(0.0),
            );
        let id = v.id.clone();
        let e = focusable(
            e.role("button")
                .label(&*v.name)
                .on_press(on(Act::View(v.name.clone()))),
            t,
        );
        actions::menu(e, move |_| On::View(id.clone()))
    });
    let (outer, inner) = tables("views");
    let head = table_head(t, &[("View", 240.0), ("Shows", 0.0), ("Issues", 60.0)]);
    let hint = txt("Filter any issue list, then press Save view.", META, t.ink3)
        .px(8.0)
        .mt(14.0);
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Views", vec![], vec![]))
        .child(outer.child(inner.child(head).children(rows).child(hint)))
}
