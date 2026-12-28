//! The New issue dialog.
use super::overlays::{details, foot, prop, title_input};
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::capture::{Do, chip_label};
use crate::state::*;
use rune::{El, KeyEvent, Tx, col, row};

/// What stands in the dialog.
pub fn view(s: &State) -> El {
    let t = &s.t;
    let d = &s.draft;
    let project = s.db.project(&d.project);
    let props = row()
        .mt(8.0)
        .gap(6.0)
        .flex_wrap()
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
        .child(prop(s, Prop::Who, badge(s, &d.who), s.db.name(&d.who)))
        .children(audience(s))
        .children(day(s))
        .children(labels(s));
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
    col()
        .child(body)
        .child(bar)
        // The key that turns a day back into words, or takes the offered one, as in the small
        // window.
        .on_key_preview(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            let act = match (s.draft_day(), s.title_day()) {
                (Some(_), _) => Do::NoDay,
                (None, Some(_)) => Do::TakeDay,
                (None, None) => return false,
            };
            let ours = e.is_command('d');
            if ours {
                s.run(Act::Capture(act), tx);
            }
            ours
        })
}

/// The frame of one chip.
fn chip(s: &State, key: &'static str, name: String) -> El {
    row()
        .key(key)
        .h(26.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, s.t.line)
        .hover_fill(s.t.hover)
        .role("button")
        .label(name)
}
/// A chip that does `d` and hands the caret back to the title.
fn press(s: &State, e: El, d: Do) -> El {
    focusable(
        e.on_press(move |s: &mut State, tx: &mut Tx| {
            let menu = matches!(d, Do::DayMenu | Do::LabelMenu);
            s.run(Act::Capture(d.clone()), tx);
            if !menu {
                tx.focus_when_shown("new-title", false);
            }
        }),
        &s.t,
    )
}
fn private(s: &State) -> El {
    let t = &s.t;
    let on = s.draft.private;
    let ink = if on { t.ink } else { t.ink3 };
    let e = chip(s, "new-private", "Private".into())
        .role("switch")
        .checked(on)
        .child(ic(&icons::LOCK, 13.0, ink))
        .child(txt("Private", META_M, ink));
    let e = if on {
        e.fill(t.selected).hover_fill(t.selected)
    } else {
        e
    };
    press(s, e, Do::Private)
}
/// The private switch, or the question where nobody knows yet who may see it.
fn audience(s: &State) -> Vec<El> {
    if !s.draft.ask {
        return vec![private(s)];
    }
    let t = &s.t;
    let answer = |key, name: &str, private| {
        let e = chip(s, key, name.into()).child(txt(name, META_M, t.ink));
        press(s, e, Do::Visible(private))
    };
    vec![
        txt("Who can see it?", META, t.ink2),
        answer("new-private", "Only me", true),
        answer("new-shared", "Everyone", false),
    ]
}
/// The day, picked or read from the title, and the × that takes it away.
fn day(s: &State) -> Vec<El> {
    let t = &s.t;
    let set = s.draft_day();
    let label = set.map_or("Due".into(), |d| chip_label(d, s.today()));
    let name = set.map_or("Due".into(), |_| format!("Due {label}"));
    let e = chip(s, "new-day", name)
        .child(ic(&icons::CALENDAR, 13.0, t.ink3))
        .child(txt(
            label.clone(),
            META_M,
            if set.is_some() { t.ink2 } else { t.ink3 },
        ));
    let mut all = vec![press(s, e, Do::DayMenu)];
    // A day the title names without asking for it: one press takes it.
    if let Some(offer) = s.title_day().filter(|_| set.is_none()) {
        let label = chip_label(offer.day, s.today());
        let e = chip(s, "new-offer", format!("Add date {label}")).child(txt(
            format!("Due {label}?"),
            META_M,
            t.ink3,
        ));
        all.push(press(s, e, Do::TakeDay));
    }
    if set.is_some() {
        let x = chip(s, "new-no-day", format!("Remove date {label}"))
            .px(6.0)
            .child(ic(&icons::X, 12.0, t.ink3));
        all.push(press(s, x, Do::NoDay));
    }
    all
}
/// Absent in a workspace without labels.
fn labels(s: &State) -> Option<El> {
    let t = &s.t;
    if s.label_names().is_empty() {
        return None;
    }
    let names = s.draft.labels.iter().map(|key| s.label_text(key));
    let chosen = names.collect::<Vec<_>>().join(", ");
    let (label, ink) = if chosen.is_empty() {
        ("Labels".to_string(), t.ink3)
    } else {
        (chosen, t.ink2)
    };
    let e = chip(s, "new-labels", format!("Labels: {label}"))
        .child(ic(&icons::TAG, 13.0, t.ink3))
        .child(txt(label, META_M, ink));
    Some(press(s, e, Do::LabelMenu))
}
