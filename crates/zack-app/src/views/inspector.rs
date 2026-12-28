//! Issue inspector, 480 wide, over the list.
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, Looked, Prop, State};
use crate::theme::Tokens;
use rune::{Color, El, Icon, Transition, col, el, row, text_input};

pub fn view(s: &State) -> El {
    let t = &s.t;
    let Some(i) = s.open.as_ref().and_then(|id| s.db.issue(id)) else {
        return el();
    };
    let mut head = head(t).child(number(t, i, BODY, t.ink3));
    if let Some((n, st)) = i.pr {
        head = head.child(pr_chip(t, n, st, true));
    }
    let head = head
        .child(gap())
        .child(icon_button(
            t,
            &icons::LINK,
            "Copy link",
            Act::CopyLink(i.id.clone()),
        ))
        .child(icon_button(t, &icons::X, "Close, Esc", Act::Close));
    let commit = |s: &mut State, tx: &mut rune::Tx| {
        s.commit_inspector();
        tx.blur();
    };
    let title = text_input(&s.title_edit, QUESTION)
        .key("issue-title")
        .label("Title")
        .placeholder("Title", t.ink3)
        .color(t.ink)
        .wrap()
        .on_edit(|s: &mut State| &mut s.title_edit)
        .on_submit(commit);
    let mut body = scroll(&format!("inspector-{}", i.lasting()))
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .child(title);
    if i.draft {
        body = body.child(
            row()
                .mt(12.0)
                .pl(12.0)
                .pr(6.0)
                .py(6.0)
                .gap(8.0)
                .items_center()
                .radius(8.0)
                .border(1.0, t.idle)
                .border_dash(3.0, 3.0)
                .child(cut(format!("Draft by {}", s.db.name(&i.who)), BODY, t.ink).grow(1.0))
                .child(button(
                    t,
                    Kind::Quiet,
                    None,
                    "Discard",
                    "",
                    Act::Discard(i.id.clone()),
                ))
                .child(button(
                    t,
                    Kind::Primary,
                    None,
                    "Approve",
                    "",
                    Act::Approve(i.id.clone()),
                )),
        );
    }
    body = body.child(props(s, i));
    if let Some(x) = &i.stand {
        body = body.child(stand(s, x, true).mt(16.0));
    }
    if let Some(e) = proof(s, i) {
        body = body.child(e.mt(16.0));
    }
    body = body.child(
        text_input(&s.desc_edit, CONTEXT)
            .key("issue-desc")
            .label("Description")
            .placeholder("Add details", t.ink3)
            .color(t.ink)
            .wrap()
            .return_inserts_newline(true)
            .on_edit(|s: &mut State| &mut s.desc_edit)
            .mt(18.0),
    );
    if !i.subs.is_empty() {
        let subs: Vec<&Issue> = i.subs.iter().filter_map(|x| s.db.issue(x)).collect();
        let done = subs.iter().filter(|x| x.st == St::Done).count();
        body = body.child(
            section(s, "Sub-issues", &format!("{done} of {}", subs.len())).children(
                subs.iter().map(|x| {
                    line(s, &x.id)
                        .child(issue_ring(t, x))
                        .child(number(t, x, BODY, t.ink3))
                        .child(cut(&x.title, BODY, t.ink))
                        .child(gap())
                        .child(badge(s, &x.who))
                }),
            ),
        );
    }
    let by = s.db.blockers(&i.id);
    if !by.is_empty() || !i.blocks.is_empty() {
        let rel = |g: &'static Icon, l: &str, x: &Issue| {
            line(s, &x.id)
                .child(
                    row()
                        .w(88.0)
                        .gap(6.0)
                        .items_center()
                        .child(ic(g, 14.0, t.ink3))
                        .child(txt(l, BODY, t.ink3)),
                )
                .child(issue_ring(t, x))
                .child(number(t, x, BODY, t.ink3))
                .child(cut(&x.title, BODY, t.ink))
        };
        body = body.child(
            section(s, "Relations", "")
                .children(by.into_iter().map(|x| rel(&icons::BLOCK, "Blocked by", x)))
                .children(
                    i.blocks
                        .iter()
                        .filter_map(|x| s.db.issue(x))
                        .map(|x| rel(&icons::RIGHT, "Blocks", x)),
                ),
        );
    }
    body = body.child(activity(s, i));
    let input = text_input(&s.comment, BODY)
        .key("comment")
        .label("Comment")
        .placeholder("Comment, or @ an agent to wake it", t.ink3)
        .color(t.ink)
        .on_edit(|s: &mut State| &mut s.comment)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.run(Act::Comment, tx);
        });
    let foot = col()
        .px(16.0)
        .pt(10.0)
        .pb(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(field(t, input, s.comment.focused).children(caps(t, "ret")));
    let label = format!("{} {}", i.number(), i.title);
    drawer(s, "inspector", label, [head, body, foot])
}
/// Width of the panel.
pub(super) const DRAWER: f32 = 480.0;
/// The panel over the right side of a list, with its header, its scrolling body and its foot.
pub(super) fn drawer(s: &State, key: &'static str, label: String, parts: [El; 3]) -> El {
    let t = &s.t;
    let mut e = col()
        .key(key)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .w(DRAWER)
        .max_w_full()
        .fill(t.drawer)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.line2)
        .role("complementary")
        .label(label)
        .children(parts);
    for x in t.overlay_shadow() {
        e = e.box_shadow(x);
    }
    if t.glass() {
        e = e.backdrop_blur(t.overlay_blur());
    }
    if s.pointer {
        e = e.transition(Transition::asymmetric(
            Transition::offset(16.0, 0.0).combined(Transition::opacity()),
            Transition::none(),
        ));
    } else {
        e = e.transition(Transition::none());
    }
    sheen(t, solid(e))
}

pub(super) fn section(s: &State, title: &str, note: &str) -> El {
    let t = &s.t;
    let head = row()
        .mb(8.0)
        .gap(6.0)
        .items_center()
        .child(txt(title, BOLD, t.ink).role("heading"));
    let head = if note.is_empty() {
        head
    } else {
        head.child(txt(note, num(BODY), t.ink3))
    };
    col().mt(24.0).child(head)
}
/// Pressable line that opens another issue.
pub(super) fn line(s: &State, id: &str) -> El {
    let t = &s.t;
    let name =
        s.db.issue(id)
            .map(|i| format!("{} {}", i.number(), i.title))
            .unwrap_or_default();
    let e = row()
        .h(32.0)
        .mx(-8.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover);
    focusable(
        e.role("button")
            .label(name)
            .on_press(on(Act::Open(id.into()))),
        t,
    )
}

/// A property with its value. Pressing it opens the choices.
pub(super) fn prop_chip(s: &State, key: String, name: String, g: El, l: &str, act: Act) -> El {
    let t = &s.t;
    let e = row()
        .h(26.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line)
        .hover_fill(t.hover)
        .child(g)
        .child(txt(l, META_M, t.ink2));
    focusable(e.key(key).role("button").label(name).on_press(on(act)), t)
}

fn props(s: &State, i: &Issue) -> El {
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

/// What is done, what comes next, what is missing. `full` adds goal and place.
pub fn stand(s: &State, x: &Stand, full: bool) -> El {
    let t = &s.t;
    let by = match x.at.as_str() {
        "" => s.db.name(&x.by).to_string(),
        "now" => format!("{}, just now", s.db.name(&x.by)),
        at => format!("{}, {at} ago", s.db.name(&x.by)),
    };
    let mut rows = vec![];
    if full && !x.goal.is_empty() {
        rows.push(("Goal", x.goal.clone(), t.ink));
    }
    rows.push(("Done", x.done.clone(), t.ink));
    rows.push(("Next", x.next.clone(), t.ink));
    if !x.at_place.is_empty() {
        rows.push(("Where", x.at_place.clone(), t.ink));
    }
    if !x.needs.is_empty() {
        rows.push(("Needs", x.needs.clone(), t.needs.ink));
    }
    rows.push(("From", by, t.ink2));
    facts(t, "Handoff stand", rows)
}
/// What an ended issue rests on: the words, whose they are, and where they stand.
fn proof(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    let (_, looked) = s
        .proof
        .as_ref()
        .filter(|(r, _)| i.remote.as_ref() == Some(r))?;
    let name = if i.canceled() { "Reason" } else { "Proof" };
    let mut rows = vec![];
    match looked {
        Looked::Asked | Looked::At(None) => return None,
        Looked::Failed => rows.push((name, "Cannot be loaded right now.".into(), t.ink2)),
        Looked::At(Some(p)) => {
            rows.push((name, p.note.clone(), t.ink));
            if !p.quote.is_empty() {
                rows.push(("Quote", p.quote.clone(), t.ink));
            }
            rows.push(("Word of", p.by.clone(), t.ink));
            rows.push(("Source", p.source.clone(), t.ink2));
        }
    }
    Some(facts(t, name, rows))
}
fn facts(t: &Tokens, label: &str, rows: Vec<(&'static str, String, Color)>) -> El {
    col()
        .px(13.0)
        .py(11.0)
        .gap(4.0)
        .radius(8.0)
        .border(1.0, t.line)
        .role("group")
        .label(label)
        .children(rows.into_iter().map(|(k, v, c)| {
            row()
                .gap(8.0)
                .child(txt(k, META.lh(20.0), t.ink3).w(52.0))
                .child(
                    para(v, if k == "Needs" { MEDIUM } else { BODY }, c)
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0),
                )
        }))
}

fn activity(s: &State, i: &Issue) -> El {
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
    section(s, "Activity", "").children(list.into_iter().enumerate().map(|(n, a)| {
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
        e.child(txt(&a.at, num(META).lh(20.0), t.ink3))
    }))
}
