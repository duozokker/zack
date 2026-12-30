//! Issue inspector, 480 wide, over the list.
use super::voice::mic;
use super::widgets::*;
use super::{files, props};
use crate::icons;
use crate::model::*;
use crate::state::voice::Place;
use crate::state::{Act, Looked, State};
use crate::theme::Tokens;
use rune::{Align, Color, El, Side as Edge, col, el, row, text_input};
use zack_i18n::worded;
use zack_proto::nudge::Nudge;
use zack_proto::{StepKind, TalkReadOutput, TalkStep};

pub fn view(s: &State) -> El {
    let t = &s.t;
    let Some(i) = s.open.as_ref().and_then(|id| s.db.issue(id)) else {
        return super::crm_record::view(s).unwrap_or_else(el);
    };
    let mut head = head(t)
        .child(number(t, i, BODY, t.ink3))
        .children(lock(t, i.private));
    if let Some((n, st)) = i.pr {
        head = head.child(pr_chip(t, n, st, true));
    }
    let archive = Act::Archive(i.id.clone());
    let head = head
        .child(gap())
        .children(super::time::toggle(s, i))
        .children(
            (!i.draft).then(|| icon_button(t, &icons::ARCHIVE, t!("actions.archive"), archive)),
        )
        .child(icon_button(
            t,
            &icons::LINK,
            t!("actions.copy_link"),
            Act::CopyLink(i.id.clone()),
        ))
        .child(close(t));
    let mut body = scroll(&format!("inspector-{}", i.lasting()))
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .child(title(s));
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
                .child(
                    cut(
                        t!("inspector.draft_by", who = s.db.name(&i.who)),
                        BODY,
                        t.ink,
                    )
                    .grow(1.0),
                )
                .child(button(
                    t,
                    Kind::Quiet,
                    None,
                    t!("inspector.discard"),
                    "",
                    Act::Discard(i.id.clone()),
                ))
                .child(button(
                    t,
                    Kind::Primary,
                    None,
                    t!("actions.approve"),
                    "",
                    Act::Approve(i.id.clone()),
                )),
        );
    }
    body = body.child(props::chips(s, i));
    body = body.children(others(s, i)).children(quiet(s, i));
    if let Some(end) = i.ends {
        let end = end.format("%b %-d, %Y").to_string();
        let words = t!("first-morning.leaves_the_backlog", day = worded(&end));
        body = body.child(para(words, BODY, t.ink3).mt(10.0));
    }
    for pr in &i.pulls {
        body = body.child(
            row()
                .gap(8.0)
                .mt(8.0)
                .items_center()
                .child(crate::marks::one(&["github"], 15.0, t.ink2))
                .child(cut(pr.summary(zack_i18n::github::label), BODY, t.ink2).grow(1.0)),
        );
    }
    if let Some(x) = &i.stand {
        // What was open when the work ended is no question to anybody any more.
        let mut x = x.clone();
        if i.st == St::Done {
            x.needs.clear();
        }
        body = body.child(stand(s, &x, true).mt(16.0));
    }
    if let Some(e) = proof(s, i) {
        body = body.child(e.mt(16.0));
    }
    body = body.child(
        text_input(&s.desc_edit, CONTEXT)
            .key("issue-desc")
            .label(t!("inspector.description"))
            .placeholder(t!("inspector.add_details"), t.ink3)
            .color(t.ink)
            .wrap()
            .return_inserts_newline(true)
            .on_edit(|s: &mut State| &mut s.desc_edit)
            .on_input_paste(|s: &mut State, c, tx| files::paste(s, c, tx, false))
            .mt(18.0),
    );
    body = body
        .children(props::children(s, i))
        .children(props::relations(s, i))
        .children(files::files(s));
    if let Some(talk) = &s.talk {
        body = body.child(conversation(s, talk));
    }
    body = body.child(activity(s, i));
    let foot = foot(s, None, t!("first-morning.comment"), None);
    let foot = files::takes(foot, true);
    let label = format!("{} {}", i.number(), i.title);
    let e = drawer(s, "inspector", label, [head, body, foot]);
    if i.draft { e } else { files::takes(e, false) }
}
pub(super) fn close(t: &Tokens) -> El {
    icon_button(t, &icons::X, t!("contacts.close_esc"), Act::Close)
}
/// The name of what is open. Enter saves it, and so does leaving it.
pub(super) fn title(s: &State) -> El {
    text_input(&s.title_edit, QUESTION)
        .key("issue-title")
        .label(t!("inspector.title"))
        .placeholder(t!("inspector.title"), s.t.ink3)
        .color(s.t.ink)
        .wrap()
        .on_edit(|s: &mut State| &mut s.title_edit)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.pointer = false;
            s.commit_inspector();
            tx.blur();
        })
}
/// The box at the foot of the panel. Of a customer it begins with what is written down, and a line
/// can stand `under` it. Files go only to an issue.
pub(super) fn foot(s: &State, front: Option<El>, hint: &str, under: Option<El>) -> El {
    let t = &s.t;
    let files = front.is_none();
    let input = text_input(&s.comment, BODY)
        .key("comment")
        .label(t!("inspector.comment"))
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .on_edit(|s: &mut State| &mut s.comment)
        .on_input_change(|s: &mut State, _| s.mention = Some(0))
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.pointer = false;
            s.run(Act::Comment, tx);
        });
    let input = match files {
        true => input.on_input_paste(|s: &mut State, c, tx| files::paste(s, c, tx, true)),
        false => input,
    };
    let clip = files.then(|| {
        let name = t!("linear-edit.add_files");
        icon_button(t, &icons::CLIP, name, Act::PickFiles)
    });
    let input = field_after(t, front, lines(input, 160.0), s.comment.focused);
    let foot = col()
        .px(16.0)
        .pt(10.0)
        .pb(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .children(files.then(|| files::with_comment(s)).into_iter().flatten())
        .child(
            input
                .py(7.0)
                .children(clip)
                .children(mic(s, Place::Comment))
                .children(caps(t, "cmd ret", false)),
        )
        .children(under);
    foot.children(mentions(s))
}
/// People and agents for the "@" in the comment.
fn mentions(s: &State) -> Option<El> {
    let t = &s.t;
    let (_, who) = s.mentions()?;
    let rows = who.into_iter().enumerate().map(|(n, w)| {
        let e = row().h(32.0).px(8.0).gap(10.0).items_center().radius(6.0);
        let e = if Some(n) == s.mention {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover)
        };
        e.child(badge(s, &w.id))
            .child(cut(&w.name, BODY, t.ink))
            .key(format!("mention-{n}"))
            .role("option")
            .label(&*w.name)
            .checked(Some(n) == s.mention)
            .preserve_focus_on_press(true)
            .on_press(on(Act::Mention(n)))
    });
    let list = col()
        .w(260.0)
        .padding(4.0)
        .role("listbox")
        .label(t!("inspector.mention"));
    let list = overlay(t, list.children(rows)).key("mentions");
    let list = list.anchored("comment", Edge::Top, Align::Start, 14.0);
    Some(list.paint_order(30))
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
        .child(motion::slide(
            s.pointer,
            col().grow(1.0).min_h(0.0).children(parts),
        ));
    for x in t.overlay_shadow() {
        e = e.box_shadow(x);
    }
    if t.glass() {
        e = e.backdrop_blur(t.overlay_blur());
    }
    sheen(t, solid(e))
}

pub(super) fn section(s: &State, title: &str, note: &str) -> El {
    section_with(s, title, note, None)
}
/// The same with a button at its end.
pub(super) fn section_with(s: &State, title: &str, note: &str, end: Option<El>) -> El {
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
    let head = match end {
        // The button is higher than the words, and the head stays as high as others.
        Some(end) => head.h(20.0).child(gap()).child(end),
        None => head,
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
        .hover_fill(t.hover)
        .held(t.pressed);
    focusable(
        e.role("button")
            .label(name)
            .on_press(on(Act::Open(id.into()))),
        t,
    )
}

/// A property with its value. Pressing it opens the choices.
pub(super) fn prop_chip(s: &State, key: String, name: String, g: El, l: &str, act: Act) -> El {
    chip_in(s, key, name, Some(g), cut(l, META_M, s.t.ink2), act)
}
/// The same, still empty.
pub(super) fn empty_chip(s: &State, key: String, name: String, g: El, l: &str, act: Act) -> El {
    chip_in(s, key, name, Some(g), txt(l, META_M, s.t.ink3), act)
}
pub(super) fn chip_in(s: &State, key: String, name: String, g: Option<El>, l: El, act: Act) -> El {
    let t = &s.t;
    let e = row()
        .h(26.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line)
        .hover_fill(t.hover)
        .children(g)
        .child(l);
    focusable(
        e.max_w_full()
            .min_w(0.0)
            .key(key)
            .role("button")
            .label(name)
            .on_press(on(act)),
        t,
    )
}

/// What is done, what comes next, what is missing. `full` adds goal and place.
pub fn stand(s: &State, x: &Stand, full: bool) -> El {
    let t = &s.t;
    let by = match ago(&x.at).as_str() {
        "" => s.db.name(&x.by).to_string(),
        "now" => t!("inbox.just_now", verb = s.db.name(&x.by)),
        at => t!("inbox.ago", verb = s.db.name(&x.by), at = worded(at)),
    };
    let mut rows = vec![];
    if full && !x.goal.is_empty() {
        rows.push((t!("inspector.goal"), x.goal.clone(), t.ink));
    }
    rows.push((t!("model.done"), x.done.clone(), t.ink));
    rows.push((t!("inbox.next"), x.next.clone(), t.ink));
    if !x.at_place.is_empty() {
        rows.push((t!("agents.where"), x.at_place.clone(), t.ink));
    }
    if !x.needs.is_empty() {
        rows.push((t!("inspector.needs"), x.needs.clone(), t.needs.ink));
    }
    rows.push((t!("inspector.from"), by, t.ink2));
    facts(t, t!("inspector.handoff_stand"), rows)
}
/// What an ended issue rests on: the words, whose they are, and where they stand.
fn proof(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    let (_, looked) = s
        .proof
        .as_ref()
        .filter(|(r, _)| i.remote.as_ref() == Some(r))?;
    let name = if i.canceled() {
        t!("suggestion.reason")
    } else {
        t!("inspector.proof")
    };
    let mut rows = vec![];
    match looked {
        Looked::Asked | Looked::At(None) => return None,
        Looked::Failed => rows.push((
            name,
            t!("inspector.cannot_be_loaded_right_now").into(),
            t.ink2,
        )),
        Looked::At(Some(p)) => {
            rows.push((name, p.note.clone(), t.ink));
            if !p.quote.is_empty() {
                rows.push((t!("wiki.quote"), p.quote.clone(), t.ink));
            }
            rows.push((t!("inspector.word_of"), p.by.clone(), t.ink));
            rows.push((t!("inspector.source"), p.source.clone(), t.ink2));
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
                .child(low20(txt(k, META.lh(20.0), t.ink3)).w(52.0))
                .child(
                    para(
                        v,
                        if k == t!("inspector.needs") {
                            MEDIUM
                        } else {
                            BODY
                        },
                        c,
                    )
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
                )
        }))
}

/// What was said and done before, by the person and by each agent that had the issue. Folded, because
/// it is long and seldom needed.
fn conversation(s: &State, talk: &TalkReadOutput) -> El {
    let t = &s.t;
    let mut note = tn!("talk.steps", talk.total);
    if talk.keys > 0 {
        note += &format!(", {}", tn!("talk.keys", talk.keys));
    }
    let arrow = if s.talk_open {
        &icons::DOWN
    } else {
        &icons::RIGHT
    };
    let head = row()
        .h(28.0)
        .mx(-8.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(txt(t!("talk.conversation"), BOLD, t.ink))
        .child(txt(&note, num(BODY), t.ink3))
        .child(gap())
        .child(ic(arrow, 14.0, t.ink3))
        .key("conversation")
        .role("button")
        .label(format!("{}, {note}", t!("talk.conversation")))
        .expanded(s.talk_open)
        .on_press(on(Act::Talk));
    let all = col().mt(20.0).child(focusable(head, t));
    if !s.talk_open {
        return all;
    }
    let mut rows = vec![];
    let mut next = 1;
    let missing = |from: u32, to: u32| {
        let name = tn!("talk.show_more", to - from);
        row().child(button(t, Kind::Quiet, None, &name, "", Act::TalkFrom(from)))
    };
    let mut last = "";
    for step in &talk.steps {
        if step.n > next {
            rows.push(missing(next, step.n));
            last = "";
        }
        next = step.n + 1;
        let spoken = matches!(step.kind, StepKind::Person | StepKind::Agent);
        if spoken && last != step.by {
            let at = step
                .at
                .map(|at| worded(&ago(&at.to_rfc3339())).into_owned())
                .unwrap_or_default();
            let who = row()
                .pt(8.0)
                .items_center()
                .child(txt(&step.by, MEDIUM, t.ink));
            rows.push(who.child(gap()).child(txt(at, num(META), t.ink3)));
            last = &step.by;
        }
        rows.push(said(t, step));
    }
    if next <= talk.total {
        rows.push(missing(next, talk.total + 1));
    }
    all.child(col().mt(4.0).gap(6.0).children(rows))
}
fn said(t: &Tokens, step: &TalkStep) -> El {
    let (first, more) = step.text.split_once('\n').unwrap_or((&step.text, ""));
    match step.kind {
        StepKind::Person | StepKind::Agent => para(&step.text, BODY, t.ink).selectable(true),
        StepKind::Files => row()
            .gap(8.0)
            .items_start()
            .child(txt(t!("talk.changed"), META.lh(18.0), t.ink3))
            .child(para(&step.text, MONO, t.ink2).grow(1.0).w(0.0).min_w(0.0)),
        StepKind::Command => {
            let mut head = row().gap(8.0).child(cut(first, MONO, t.ink2)).child(gap());
            if step.failed == Some(true) {
                head = head.child(txt(t!("talk.failed"), META.lh(18.0), t.needs.ink));
            }
            // How it ended is at the end.
            let more: Vec<&str> = more.trim_end().lines().collect();
            let end = more[more.len().saturating_sub(3)..].join("\n");
            let e = col()
                .px(10.0)
                .py(6.0)
                .radius(6.0)
                .border(1.0, t.line)
                .child(head);
            match end.is_empty() {
                true => e,
                false => e.child(para(end, MONO, t.ink3).selectable(true)),
            }
        }
    }
}

/// What was said and what happened, newest first.
fn activity(s: &State, i: &Issue) -> El {
    let t = &s.t;
    let time = |at: &str| chrono::DateTime::parse_from_rfc3339(at).ok();
    let said: Vec<String> = i.act.iter().map(|a| a.at.clone()).collect();
    let words = i.act.iter().enumerate();
    // What was done here a moment ago has no time yet and stands on top.
    let words = words.map(|(n, a)| (time(&a.at), comment(s, i, n, a)));
    let past = s.past_lines(&said).into_iter();
    let past = past.map(|l| (time(&l.at), happened(s, l)));
    let mut all: Vec<_> = words.chain(past).collect();
    // Both are in order already, so the lines of a fold stay below it.
    all.sort_by_key(|x| (x.0.is_some(), std::cmp::Reverse(x.0)));
    let none = all.is_empty() && (s.live.is_none() || !s.past.events.is_empty());
    let none = none.then(|| {
        txt(
            t!("linear-edit.nothing_has_happened_here_yet"),
            BODY,
            t.ink3,
        )
    });
    let failed = s.past.failed.then(|| {
        let words = t!("linear-edit.what_happened_before_cannot_be_loaded");
        para(words, BODY, t.ink3).py(6.0)
    });
    let more = s.past.more.then(|| {
        let e = ghost(t, t!("linear-edit.show_earlier"), t.ink2, Act::EarlierPast);
        row().pt(6.0).child(e.key("past-earlier"))
    });
    section(s, t!("inspector.activity"), "")
        .children(all.into_iter().map(|x| x.1))
        .children(none)
        .children(failed)
        .children(more)
}
/// A sentence with the name at its start in bold, struck through once it was taken back.
fn told(s: &State, text: String, name: usize, undone: bool) -> El {
    let t = &s.t;
    let (ink, strong) = match undone {
        true => (t.ink3, t.ink3),
        false => (t.ink2, t.ink),
    };
    let who = rune::Span::new(0, name).weight(500.0).color(strong);
    let long = text.len();
    let e = rune::rich(text, vec![who]).font(BODY).color(ink).wrap();
    if undone { e.strike(0, long, None) } else { e }
}
fn undo(s: &State, key: String, what: &str, act: Act) -> El {
    let t = &s.t;
    let u = row()
        .h(20.0)
        .gap(4.0)
        .items_center()
        .radius(4.0)
        .hover_group()
        .child(ic(&icons::UNDO, 12.0, t.ink2).group_color(t.ink))
        .child(txt(t!("actions.undo"), MEDIUM, t.ink2).group_color(t.ink));
    let u = u.role("button").label(t!("linear-edit.undo", what = what));
    focusable(u.key(key).on_press(on(act)), t)
}
pub(super) fn entry(s: &State, mark: El, words: El, more: Option<El>, at: &str) -> El {
    row()
        .py(6.0)
        .gap(10.0)
        .items_start()
        .child(row().h(20.0).items_center().child(mark))
        .child(words.grow(1.0).w(0.0).min_w(0.0))
        .children(more)
        .child(low20(txt(worded(&ago(at)), num(META).lh(20.0), s.t.ink3)))
}
fn spoken(s: &State, a: &Activity, name: &str) -> El {
    let t = &s.t;
    let mut words = col().child(txt(name, MEDIUM, t.ink));
    if let Some(at) = &a.edited {
        words = words.child(txt(t!("edit.edited", at = at), META, t.ink3));
    }
    if let Some(c) = &a.comment
        && s.can_edit_comments()
    {
        let id = c.id.clone();
        if let Some(edit) = s.revisions.get(&id) {
            let key = id.clone();
            let submit = id.clone();
            let input = text_input(&edit.text, BODY)
                .key(format!("revision-{id}"))
                .label(t!("edit.comment"))
                .color(t.ink)
                .on_edit_opt(move |s: &mut State| s.revisions.get_mut(&key).map(|e| &mut e.text))
                .on_submit(move |s: &mut State, tx| s.run(Act::SaveComment(submit.clone()), tx));
            let save = Act::SaveComment(id.clone());
            let cancel = Act::CancelComment(id);
            return words
                .child(field(t, lines(input, 160.0), edit.text.focused).py(7.0))
                .child(
                    row()
                        .child(button(t, Kind::Primary, None, t!("phone.save"), "", save))
                        .child(button(
                            t,
                            Kind::Quiet,
                            None,
                            t!("overlays.cancel"),
                            "",
                            cancel,
                        )),
                );
        }
        words = words.child(button(
            t,
            Kind::Quiet,
            None,
            t!("contacts.edit"),
            "",
            Act::Revise(id),
        ));
    }
    words.child(files::said(s, &zack_i18n::own(&a.text)))
}

fn comment(s: &State, i: &Issue, n: usize, a: &Activity) -> El {
    // An agent that was archived is no longer among the people here, its words are.
    let name = match s.db.name(&a.who) {
        "" => t!("first-morning.someone_who_left").to_string(),
        name => name.to_string(),
    };
    let words = if a.say {
        spoken(s, a, &name)
    } else {
        told(s, format!("{name} {}", a.text), name.len(), a.undone)
    };
    let back = (a.undo.is_some() && !a.undone).then(|| {
        let act = Act::UndoActivity(i.id.clone(), n);
        undo(s, format!("undo-{n}"), &format!("{name} {}", a.text), act)
    });
    entry(s, badge(s, &a.who), words, back, &a.at)
}
pub(super) fn happened(s: &State, l: crate::state::history::Line) -> El {
    let t = &s.t;
    let words = told(s, l.text.clone(), l.name, l.undone);
    let back = l.undo.map(|id| {
        let key = format!("undo-{}", l.key);
        undo(s, key, &l.text, Act::UndoEvent(id))
    });
    let e = entry(s, badge(s, &l.who), words, back, &l.at);
    let e = if l.inner { e.ml(24.0) } else { e };
    let Some((id, _, open)) = l.fold else {
        return e;
    };
    let mark = if open { &icons::DOWN } else { &icons::CHEV };
    let e = e.child(row().h(20.0).items_center().child(ic(mark, 12.0, t.ink3)));
    focusable(
        e.key(format!("fold-{}", l.key))
            .radius(6.0)
            .hover_fill(t.hover)
            .role("button")
            .label(l.text)
            .expanded(open)
            .on_press(on(Act::FoldPast(id))),
        t,
    )
}

/// The open questions about this that somebody else answers. They are only told here.
fn others(s: &State, i: &Issue) -> Vec<El> {
    let t = &s.t;
    let here = s.db.elsewhere.iter();
    let here = here.filter(|a| a.issue == i.id && !a.asked.is_empty());
    let line = |a: &Ask| {
        let waits = t!("asks.waits_for", who = s.db.name(&a.asked));
        row()
            .key(format!("elsewhere-{}", a.id))
            .mt(12.0)
            .gap(8.0)
            .items_center()
            .child(badge(s, &a.asked))
            .child(txt(waits, BODY, t.ink))
            .child(cut(a.q.clone(), BODY, t.ink2).grow(1.0))
    };
    here.map(line).collect()
}

/// Your own agents that work on this and said nothing for a while: ask them, or stop them.
pub(crate) fn quiet(s: &State, i: &Issue) -> Vec<El> {
    let t = &s.t;
    let mine = |a: &&Agent| {
        a.on == i.id && s.db.person(&a.id).is_some_and(|w| w.boss == s.db.me) && !s.needs_proof()
    };
    let one = |a: &Agent| {
        let since = a.quiet(&s.db)?;
        let session = a.session.clone()?;
        let press = |label: &str, nudge: Nudge| {
            let act = Act::Nudge(session.clone(), nudge);
            button(t, Kind::Secondary, None, label, "", act).key(format!("{label}-{session}"))
        };
        let words = format!("{}: {}", s.db.name(&a.id), since);
        let line = row()
            .key(format!("quiet-{session}"))
            .mt(12.0)
            .pl(12.0)
            .pr(6.0)
            .py(6.0)
            .gap(8.0)
            .items_center()
            .radius(8.0)
            .border(1.0, t.line)
            .child(badge(s, &a.id))
            .child(cut(words, BODY, t.ink2).grow(1.0))
            .child(press(t!("asks.ask_it"), Nudge::Ask))
            .child(press(t!("asks.stop"), Nudge::Stop));
        Some(line)
    };
    s.db.agents.iter().filter(mine).filter_map(one).collect()
}
