//! What happened to an issue.
use super::inspector;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, State};
use rune::{El, col, row};

/// The activity at the end of the inspector.
pub fn section(s: &State, i: &Issue) -> El {
    let t = &s.t;
    let mut list = i.act.clone();
    if list.is_empty() {
        list.push(Activity {
            who: i.who.clone(),
            text: "was assigned".into(),
            at: i.up.clone(),
            ..Activity::default()
        });
    }
    inspector::section(s, "Activity", "").children(list.into_iter().enumerate().map(|(n, a)| {
        let name = s.db.name(&a.who).to_string();
        let ink = if a.undone { t.ink3 } else { t.ink2 };
        let words = if a.say {
            col()
                .child(txt(&name, MEDIUM, t.ink))
                .child(para(&a.text, BODY, t.ink).selectable(true))
        } else {
            let all = format!("{name} {}", a.text);
            let who = rune::Span::new(0, name.len())
                .weight(500.0)
                .color(if a.undone { t.ink3 } else { t.ink });
            let mut e = rune::rich(all.clone(), vec![who])
                .font(BODY)
                .color(ink)
                .wrap();
            if a.undone {
                e = e.strike(0, all.len(), None);
            }
            e
        };
        let mut e = row()
            .py(6.0)
            .gap(10.0)
            .items_start()
            .child(row().h(20.0).items_center().child(badge(s, &a.who)))
            .child(words.grow(1.0).w(0.0).min_w(0.0));
        if a.undo.is_some() && !a.undone {
            let u = row()
                .h(20.0)
                .gap(4.0)
                .items_center()
                .radius(4.0)
                .hover_group()
                .child(ic(&icons::UNDO, 12.0, t.ink2).group_color(t.ink))
                .child(txt("Undo", MEDIUM, t.ink2).group_color(t.ink));
            let u = u.role("button").label(format!("Undo: {name} {}", a.text));
            e = e.child(focusable(
                u.key(format!("undo-{n}"))
                    .on_press(on(Act::UndoActivity(i.id.clone(), n))),
                t,
            ));
        }
        e.child(low20(txt(&a.at, num(META).lh(20.0), t.ink3)))
    }))
}
