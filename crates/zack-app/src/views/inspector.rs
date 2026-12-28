//! Issue inspector, 480 wide, over the list.
use super::widgets::*;
use super::{history, props};
use crate::icons;
use crate::model::*;
use crate::state::{Act, State};
use rune::{El, Icon, col, el, row, text_input};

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
        .child(icon_button(t, &icons::X, "Close, Esc", Act::Close))
        .children(history::watch(s, i));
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
    let mut body = scroll(&format!("inspector-{}", i.id))
        // Lines that arrive above what is being read do not move it.
        .scroll_anchor()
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
    body = body.child(props::chips(s, i));
    if let Some(x) = &i.stand {
        body = body.child(stand(s, x, true).mt(16.0));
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
    body = body.children(props::subs(s, i));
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
    body = body.child(history::section(s, i));
    let input = text_input(&s.comment, BODY)
        .key("comment")
        .label("Comment")
        .placeholder("Comment, or @ an agent to wake it", t.ink3)
        .color(t.ink)
        .wrap()
        .return_inserts_newline(true)
        .on_edit(|s: &mut State| &mut s.comment)
        .on_key_preview(|s: &mut State, e, tx| s.mention_key(e, tx))
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.run(Act::Comment, tx);
        });
    let send = if cfg!(target_os = "macos") {
        "⌘↵ to send"
    } else {
        "Ctrl ↵ to send"
    };
    let foot = col()
        .px(16.0)
        .pt(10.0)
        .pb(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .children(history::mentions(s))
        .child(field(t, input, s.comment.focused).child(txt(send, META, t.ink3)));
    let label = format!("{} {}", i.number(), i.title);
    drawer(s, "inspector", label, [head, body, foot])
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
    col()
        .px(13.0)
        .py(11.0)
        .gap(4.0)
        .radius(8.0)
        .border(1.0, t.line)
        .role("group")
        .label("Handoff stand")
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
