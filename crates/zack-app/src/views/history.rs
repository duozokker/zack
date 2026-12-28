//! What happened to an issue.
use super::inspector;
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::state::history::{Do, Line};
use crate::state::{Act, State};
use rune::{El, col, el, row};
use std::hash::{DefaultHasher, Hash, Hasher};

fn act(d: Do) -> Act {
    Act::History(d)
}

/// Sends `d` when it comes on screen. Another `key` is another element, so it sends again.
fn on_new(key: String, d: fn() -> Do) -> El {
    el().key(key)
        .size(1.0, 1.0)
        .on_visible(move |s: &mut State, seen, tx| {
            if seen {
                s.run(act(d()), tx);
            }
        })
}

/// Asks for the history again after a new revision, comment or connection, and keeps the typed
/// comment after every change to it.
pub fn watch(s: &State, i: &Issue) -> Vec<El> {
    let mut hash = DefaultHasher::new();
    s.comment.text.hash(&mut hash);
    let typed = format!("history-typed/{}/{:x}", i.id, hash.finish());
    let mut all = vec![on_new(typed, || Do::Keep)];
    if let Some(r) = &i.remote {
        let comments = i.act.iter().filter(|a| a.say).count();
        let key = format!("history-load/{}/{}/{comments}/{}", i.id, r.rev, s.offline);
        all.push(on_new(key, || Do::Load));
    }
    all
}

/// The activity at the end of the inspector.
pub fn section(s: &State, i: &Issue) -> El {
    let t = &s.t;
    let timeline = s.timeline(i);
    let mut list = inspector::section(s, "Activity", "");
    if let Some(note) = timeline.note {
        list = list.child(txt(note, META, t.ink3));
    }
    if timeline.earlier > 0 {
        let label = format!("Show {} earlier", timeline.earlier);
        let more = row()
            .h(28.0)
            .items_center()
            .radius(6.0)
            .hover_fill(t.hover)
            .child(txt(label.clone(), MEDIUM, t.ink2));
        list = list.child(focusable(
            more.role("button")
                .label(label)
                .key("history-earlier")
                .on_press(on(act(Do::Earlier))),
            t,
        ));
    }
    for line in &timeline.lines {
        list = list.child(entry(s, i, line, false));
        if s.history.unfolded.contains(&line.key) {
            list = list.children(line.parts.iter().map(|part| entry(s, i, part, true)));
        }
    }
    list
}

fn words(s: &State, line: &Line) -> El {
    let t = &s.t;
    if line.say {
        return col()
            .child(txt(&line.name, MEDIUM, t.ink))
            .child(para(&line.text, BODY, t.ink).selectable(true));
    }
    let ink = if line.undone { t.ink3 } else { t.ink2 };
    let bold = if line.text.starts_with(&line.name) {
        line.name.len()
    } else {
        0
    };
    let who = rune::Span::new(0, bold)
        .weight(500.0)
        .color(if line.undone { t.ink3 } else { t.ink });
    let mut e = rune::rich(line.text.clone(), vec![who])
        .font(BODY)
        .color(ink)
        .wrap();
    if line.undone {
        e = e.strike(0, line.text.len(), None);
    }
    e
}

fn entry(s: &State, i: &Issue, line: &Line, inside: bool) -> El {
    let t = &s.t;
    let badge = row().w(18.0).h(20.0).items_center();
    let badge = if inside || line.who.is_empty() {
        badge
    } else {
        badge.child(super::widgets::badge(s, &line.who))
    };
    let mut e = row()
        .key(format!("history/{}", line.key))
        .py(6.0)
        .gap(10.0)
        .items_start()
        .hover_group()
        .hover_group_focus()
        .child(badge)
        .child(words(s, line).grow(1.0).w(0.0).min_w(0.0));
    if let Some(event) = &line.undo {
        // A line of this device is taken back the way it was before there were events.
        let press = if i.remote.is_some() {
            Some(act(Do::Undo(event.clone())))
        } else {
            event
                .parse()
                .ok()
                .map(|n| Act::UndoActivity(i.id.clone(), n))
        };
        if let Some(press) = press {
            let u = row()
                .h(20.0)
                .gap(4.0)
                .items_center()
                .radius(4.0)
                .group_opacity(0.0, 1.0)
                .child(ic(&icons::UNDO, 12.0, t.ink2))
                .child(txt("Undo", MEDIUM, t.ink2));
            let u = u.role("button").label(format!("Undo: {}", line.text));
            e = e.child(focusable(
                u.key(format!("undo-{}", line.key)).on_press(on(press)),
                t,
            ));
        }
    }
    if !line.parts.is_empty() {
        let open = s.history.unfolded.contains(&line.key);
        let name = if open { "Fold" } else { "Unfold" };
        let u = row()
            .h(20.0)
            .items_center()
            .radius(4.0)
            .hover_fill(t.hover)
            .child(txt(if open { "Less" } else { "More" }, MEDIUM, t.ink2));
        let u = u.role("button").label(format!("{name}: {}", line.text));
        e = e.child(focusable(
            u.key(format!("fold/{}", line.key))
                .on_press(on(act(Do::Fold(line.key.clone())))),
            t,
        ));
    }
    let on = On::Line {
        issue: i.id.clone(),
        line: line.key.clone(),
    };
    actions::menu(
        e.child(txt(&line.at, num(META).lh(20.0), t.ink3)),
        move |_| on.clone(),
    )
}

/// People and agents that fit what is typed after the `@`.
pub fn mentions(s: &State) -> Option<El> {
    let t = &s.t;
    let names = s.mentions();
    if names.is_empty() {
        return None;
    }
    let at = s.history.at.min(names.len() - 1);
    let rows = names.iter().enumerate().map(|(n, w)| {
        let mut e = row()
            .key(format!("mention-{n}"))
            .h(28.0)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover_fill(t.hover)
            .role("option")
            .label(w.name.clone())
            .child(super::widgets::badge(s, &w.id))
            .child(cut(w.name.clone(), BODY, t.ink).grow(1.0))
            .child(txt((n + 1).to_string(), KEY, t.ink3))
            // The field keeps the focus, or the list would be gone before the press lands.
            .keyboard_focus_only()
            .preserve_focus_on_press(true)
            .on_press(on(act(Do::Pick(n))));
        if n == at {
            e = e.fill(t.hover);
        }
        e
    });
    Some(col().key("mentions").mb(8.0).role("listbox").children(rows))
}
