//! What stands around the issue lists: tabs, chips, the archive, saved views, and what a dragged issue
//! lands on.
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
pub use crate::state::lists::Place;
use crate::state::lists::{Aim, Do, Over, Part};
use crate::state::{Act, Screen, State};
use rune::{El, Tx, col, el, row, text_input};

// ── Dragging ───────────────────────────────────────────────────────────────

/// The issue in the hand. A type of its own, so nothing made for contacts takes it.
pub(super) struct Hand;

/// Lets the hand take `e`. `label` follows the pointer, unless the thing itself does.
pub(super) fn grip(s: &State, e: El, i: &Issue, label: bool) -> El {
    if i.draft {
        return e;
    }
    let mut e = e.drag_payload(Hand);
    let many = if s.sel.contains(&i.id) {
        s.sel.len()
    } else {
        1
    };
    e = if many > 1 {
        e.drag_preview_label(format!("{many} issues"))
    } else if label {
        e.drag_preview_label(format!("{} {}", i.number(), clip(&i.title)))
    } else {
        // The card in the hand is solid, and the place it left is a hollow.
        e.drag_preview_opacity(1.0)
    };
    let id = i.id.clone();
    let e = e
        .on_payload_drag_start(move |s: &mut State, _, tx| {
            tx.instant();
            s.lift(&id);
        })
        .on_payload_drag_end(|s: &mut State, _, tx| {
            tx.instant();
            s.let_go();
        });
    if s.lists.held.contains(&i.id) {
        e.opacity(0.4)
    } else {
        e
    }
}
/// Runs `f` when the mouse really moves on `e`. A list that scrolls, or a window that closes under a
/// resting mouse, is no movement: the cursor stays where the keys have left it. `f` says whether it
/// changed anything.
pub(super) fn under_mouse(e: El, f: impl Fn(&mut State) -> bool + 'static) -> El {
    e.on_pointer_move_local(move |s: &mut State, _, tx| {
        // Whatever is in the hand keeps the cursor instead of leaving it to what it passes.
        if s.lift.is_none() && s.lists.held.is_empty() && f(s) {
            tx.instant();
        } else {
            tx.live_only();
        }
    })
}
/// A title short enough to follow the pointer.
fn clip(title: &str) -> String {
    let mut all = title.chars();
    let short: String = all.by_ref().take(48).collect();
    if all.next().is_some() {
        format!("{}…", short.trim_end())
    } else {
        short
    }
}
/// Lets issues fall on `e`. `at` says what they are over, given whether it is the lower half.
/// An impossible drop is not accepted, so the hand passes over it and nothing lights up.
pub(super) fn takes(e: El, at: impl Fn(bool) -> Over + Clone + 'static) -> El {
    let (may, over) = (at.clone(), at.clone());
    e.accepts_payload(move |s: &State, held| {
        if !held.is::<Hand>() {
            return false;
        }
        let [upper, lower] = [may(false), may(true)];
        // Asked on every move of the pointer. Where the hand is already, the answer is known.
        let known = |a: &Aim| a.over == upper || a.over == lower;
        s.lists.aim.as_ref().is_some_and(known)
            || s.aim(&s.lists.held, &upper).is_some()
            || (upper != lower && s.aim(&s.lists.held, &lower).is_some())
    })
    .on_payload_hover(move |s: &mut State, h, tx| {
        tx.instant();
        if h.left() {
            s.unhover(&over(false));
        } else if let Some(p) = h.point() {
            s.hover(over(p.y > p.h / 2.0));
        }
    })
    .on_payload_drop_as::<State, Hand>(move |s, _, p, tx| s.drop_here(&at(p.y > p.h / 2.0), tx))
}
/// Makes `e` a place outside the list where issues can land. It fills while they would.
pub fn place(s: &State, e: El, to: Place) -> El {
    let over = Over::Place(to);
    let aimed = s.lists.aim.as_ref().is_some_and(|a| a.over == over);
    let e = if aimed { e.fill(s.t.selected) } else { e };
    takes(e, move |_| over.clone())
}
/// Sales or Product: which side the project page shows, and where a dragged issue changes sides.
pub fn sides(s: &State) -> El {
    let t = &s.t;
    let side = |side: Side, name: &str| {
        let active = s.side == side;
        let e = row().h(22.0).px(9.0).items_center().radius(3.0);
        let e = if active {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover).held(t.pressed)
        };
        let ink = if active { t.ink } else { t.ink3 };
        let e = e
            .key(format!("side-{name}"))
            .child(txt(name, num(MEDIUM), ink))
            .role("radio")
            .checked(active)
            .label(name)
            .on_press(on(Act::Side(side)));
        place(s, focusable(e, t), Place::Side(side))
    };
    row()
        .h(28.0)
        .px(2.0)
        .gap(2.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line2)
        .role("radiogroup")
        .label("Side")
        .child(side(Side::Sales, "Sales"))
        .child(side(Side::Product, "Product"))
}
/// Whether letting go now would put them into this group.
pub(super) fn is_aimed(s: &State, part: &Part) -> bool {
    let aim = s.lists.aim.as_ref();
    aim.is_some_and(|a| a.into.as_ref() == Some(part))
}
/// The thin line where they would land, `air` outside the edge of this issue.
pub(super) fn line(s: &State, id: &str, air: f32) -> Option<El> {
    let (at, below) = s.lists.aim.as_ref()?.line.as_ref()?;
    if at != id {
        return None;
    }
    let line = el().key("landing").h(2.0).radius(1.0).inert();
    let line = line.fill(s.t.accent.mark);
    let (top, bottom) = if *below {
        (None, Some(-air))
    } else {
        (Some(-air), None)
    };
    Some(line.pin(Some(0.0), top, Some(0.0), bottom))
}

// ── Around the list ────────────────────────────────────────────────────────

/// Tools in the header of a list, before the layout switch.
pub fn tools(s: &State) -> Vec<El> {
    if !s.can_filter() {
        return vec![];
    }
    let t = &s.t;
    let e = button(
        t,
        Kind::Quiet,
        Some(&icons::FILTER),
        "Filter",
        "",
        Act::FilterMenu,
    );
    vec![e.key("filter")]
}

/// All, Active and the saved views, each with its own menu.
pub(super) fn tabs(s: &State) -> El {
    let t = &s.t;
    let tab = |id: &str, name: &str| {
        let active = s.view == id && !s.is_archived();
        let e = row().h(26.0).px(9.0).items_center().radius(6.0);
        let e = if active {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover).held(t.pressed)
        };
        let ink = if active { t.ink } else { t.ink3 };
        let mut e = e.max_w(200.0).child(cut(name, MEDIUM, ink));
        if active {
            // However a view was opened, its tab comes into sight.
            let key = format!("view-{id}");
            let here = el().size(0.0, 0.0).key(format!("here-{id}"));
            e = e.child(here.on_mount(move |_: &mut State, tx: &mut Tx| {
                tx.scroll_into_view(key.clone());
            }));
        }
        let e = e
            .key(format!("view-{id}"))
            .role("tab")
            .checked(active)
            .label(name)
            .on_press(on(Act::View(id.into())));
        focusable(e, t)
    };
    let saved = s.db.views.iter().map(|v| {
        let id = v.id.clone();
        actions::menu(tab(&v.id, &v.name), move |_| On::View(id.clone()))
    });
    row()
        .key("views")
        .gap(2.0)
        .min_w(0.0)
        .shrink()
        .scroll_x()
        .scroll_edge_fade(16.0)
        .py(4.0)
        .child(tab("All", "All"))
        .child(tab("Active", "Active"))
        .children(saved)
}

/// The field for the name of a view.
fn name_field(s: &State) -> El {
    let t = &s.t;
    let input = text_input(&s.lists.name, BODY)
        .key("view-name")
        .label("Name of the view")
        .placeholder("Name", t.ink3)
        .color(t.ink)
        .on_edit(|s: &mut State| &mut s.lists.name)
        .on_submit(on(Act::Lists(Do::Named)));
    row()
        .key("view-name-box")
        .h(26.0)
        .w(240.0)
        .px(8.0)
        .items_center()
        .radius(6.0)
        .fill(t.field)
        .border(1.0, t.accent.mark)
        .child(input.grow(1.0).min_w(0.0))
}

/// What the list is filtered by, and how to keep it.
pub(super) fn chips(s: &State) -> Option<El> {
    let t = &s.t;
    let naming = s
        .lists
        .naming
        .as_ref()
        .filter(|_| s.screen == Screen::Issues);
    let (filter, soon) = s.sieve();
    let same = s.open_saved().is_some_and(|v| v.filter == *filter) && soon.is_none();
    if naming.is_none() && (same || (filter.is_empty() && soon.is_none())) {
        return None;
    }
    let bar = row()
        .key("chips")
        .min_h(40.0)
        .pl(16.0)
        .pr(10.0)
        .py(6.0)
        .gap(6.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line);
    let chips = s.filter_parts().into_iter().map(|(key, name, without)| {
        let chip = row()
            .key(format!("chip-{key}"))
            .h(22.0)
            .px(8.0)
            .gap(5.0)
            .items_center()
            .radius(11.0)
            .border(1.0, t.line2)
            .hover_fill(t.hover)
            .held(t.pressed)
            .max_w(260.0)
            .child(cut(&name, META, t.ink2))
            .child(ic(&icons::X, 12.0, t.ink2));
        let chip = chip.role("button").label(format!("Remove filter {name}"));
        focusable(chip.on_press(on(without)), t)
    });
    let chips = row()
        .key("chip-row")
        .grow(1.0)
        .min_w(0.0)
        .flex_wrap()
        .gap(6.0)
        .children(chips);
    let quiet = |name: &str, act| button(t, Kind::Quiet, None, name, "", act);
    if naming.is_some() {
        return Some(
            bar.child(chips)
                .child(name_field(s))
                .child(quiet("Save", Act::Lists(Do::Named)).key("save-name")),
        );
    }
    let bar = bar.child(chips);
    if s.screen == Screen::My {
        return Some(bar);
    }
    // Days move on, so a view cannot keep them. The button says what it leaves out.
    let save = match soon {
        Some(x) => format!("Save view without “{}”", x.name()),
        None => "Save view".into(),
    };
    let update = s.changed_view().map(|v| {
        let act = Act::Lists(Do::Update(v.id.clone()));
        quiet("Update view", act).key("update-view")
    });
    let known = s.db.views.iter().any(|v| v.filter == *filter);
    let save = if s.can_save_view() {
        (!known).then(|| quiet(&save, Act::Lists(Do::Name(None))).key("save-view"))
    } else {
        let why = match soon.filter(|_| filter.is_empty()) {
            Some(x) => format!("“{}” can’t be saved", x.name()),
            None => "This filter can’t be saved".into(),
        };
        Some(txt(why, META, t.ink3).px(6.0).key("save-why"))
    };
    Some(bar.children(update).children(save))
}

/// What was put away, with the way back.
pub(super) fn archived(s: &State) -> El {
    let t = &s.t;
    let list = match s.archived() {
        None => return empty(t, "Looking for archived issues", "", None).role("status"),
        Some(Err(_)) => {
            let again = link(t, "Try again", t.ink2, Act::Lists(Do::Archived));
            let hint = "They are on the server, not on this device.";
            return empty(t, "Archived issues need a connection", hint, Some(again));
        }
        Some(Ok(list)) => list,
    };
    if list.is_empty() {
        return empty(t, "Nothing is archived", "", None);
    }
    let rows = list.into_iter().map(|g| {
        let project = s.db.project(&g.project).map(|p| {
            row()
                .w(120.0)
                .gap(7.0)
                .items_center()
                .child(bead(t, p.bead))
                .child(cut(&p.name, META, t.ink3))
        });
        let back = Act::Lists(Do::Restore(g.remote.clone(), g.number.clone()));
        let mut back = ghost(t, "Restore", t.ink2, back);
        back = back.label(format!("Restore {} {}", g.number, g.title));
        row()
            .key(format!("gone-{}", g.remote.id))
            .h(36.0)
            .px(16.0)
            .gap(10.0)
            .items_center()
            .child(txt(&g.number, num(META), t.ink3).w(44.0))
            .child(cut(&g.title, BODY, t.ink2).grow(1.0).min_w(0.0))
            .children(project)
            .child(back)
    });
    scroll("archived")
        .role("list")
        .label("Archived issues")
        .pt(8.0)
        .pb(24.0)
        .children(rows)
}

pub fn saved_views(s: &State) -> El {
    let t = &s.t;
    let rows = s.db.views.iter().map(|v| {
        let n =
            s.db.issues
                .iter()
                .filter(|i| s.db.matches(i, &v.filter))
                .count();
        let naming = matches!(&s.lists.naming, Some(Some(id)) if *id == v.id);
        let name = if naming {
            name_field(s)
        } else {
            let mut name = row().gap(6.0).child(cut(&v.name, MEDIUM, t.ink));
            if v.private {
                let lock = ic(&icons::LOCK, 12.0, t.ink3).role("image");
                name = name.child(lock.label("Private"));
            }
            name
        };
        let e = table_row(t)
            .hover_fill(t.hover)
            .held(t.pressed)
            .child(cell(260.0, name))
            .child(cell(0.0, row().child(cut(s.view_caption(v), BODY, t.ink2))))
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
            e.key(format!("saved-{}", v.id))
                .role("button")
                .label(&*v.name)
                .on_press(on(Act::View(v.id.clone()))),
            t,
        );
        actions::menu(e, move |_| On::View(id.clone()))
    });
    let (outer, inner) = tables("views");
    let head = table_head(t, &[("View", 260.0), ("Shows", 0.0), ("Issues", 60.0)]);
    let hint = txt("Filter any issue list, then press Save view.", META, t.ink3)
        .px(8.0)
        .mt(14.0);
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Views", vec![], vec![]))
        .child(outer.child(inner.child(head).children(rows).child(hint)))
}
