//! The New issue dialog.
use super::overlays::{details, foot, prop, title_input};
use super::widgets::*;
use crate::model::*;
use crate::state::*;
use rune::{El, col, row};

/// What stands in the dialog.
pub fn view(s: &State) -> El {
    let t = &s.t;
    let d = &s.draft;
    let project = s.db.project(&d.project);
    let props = row()
        .mt(8.0)
        .gap(6.0)
        .child(prop(
            s,
            Prop::Project,
            project_bead(s, &d.project),
            project.map_or("No project", |p| &p.name),
        ))
        .child(prop(
            s,
            Prop::Priority,
            prio(t, d.prio),
            PRIORITY[d.prio as usize],
        ))
        .child(prop(s, Prop::Who, badge(s, &d.who), s.db.name(&d.who)));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .child(title_input(
            s,
            "new-title",
            "Title",
            "What needs to happen?",
            Act::Create,
        ))
        .child(details(s, "Details", "Details", 3.0))
        .child(props);
    let bar = foot(s)
        .child(button(
            t,
            Kind::Quiet,
            None,
            "Cancel",
            "",
            Act::CloseOverlay,
        ))
        .child(button(
            t,
            Kind::Primary,
            None,
            "Create issue",
            "ret",
            Act::Create,
        ));
    col().child(body).child(bar)
}
