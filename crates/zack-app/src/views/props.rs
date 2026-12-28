//! Properties in the inspector.
use super::inspector::{line, section};
use super::widgets::*;
use crate::model::*;
use crate::state::props::Sheet;
use crate::state::{Act, Prop, State};
use rune::{El, row};

/// What [`crate::state::Overlay::Props`] shows.
pub fn sheet(_: &State, _: (f32, f32), x: &Sheet) -> El {
    match *x {}
}

/// The row of chips under the title.
pub fn chips(s: &State, i: &Issue) -> El {
    let t = &s.t;
    let chip = |p: Prop, g: El, l: &str| {
        let act = Act::PropMenu(p, i.id.clone());
        prop_chip(s, format!("prop-{p:?}"), format!("{p:?}: {l}"), g, l, act)
    };
    let mut e = row()
        .flex_wrap()
        .gap(6.0)
        .mt(14.0)
        .child(chip(
            Prop::Status,
            issue_ring(t, i),
            if i.canceled() {
                "Canceled"
            } else {
                i.st.name()
            },
        ))
        .child(chip(
            Prop::Priority,
            prio(t, i.prio),
            PRIORITY[i.prio as usize],
        ))
        .child(chip(Prop::Who, badge(s, &i.who), s.db.name(&i.who)));
    if let Some(p) = s.db.project(&i.project) {
        e = e.child(chip(Prop::Project, bead(t, p.bead), &p.name));
    }
    e.children(
        i.labels
            .iter()
            .map(|l| tag(t, l).h(26.0).px(9.0).radius(6.0)),
    )
}

/// The issues inside this one.
pub fn subs(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    if i.subs.is_empty() {
        return None;
    }
    let subs: Vec<&Issue> = i.subs.iter().filter_map(|x| s.db.issue(x)).collect();
    let done = subs.iter().filter(|x| x.st == St::Done).count();
    Some(
        section(s, "Sub-issues", &format!("{done} of {}", subs.len())).children(subs.iter().map(
            |x| {
                line(s, &x.id)
                    .child(issue_ring(t, x))
                    .child(number(t, x, BODY, t.ink3))
                    .child(cut(&x.title, BODY, t.ink))
                    .child(gap())
                    .child(badge(s, &x.who))
            },
        )),
    )
}
