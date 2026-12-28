//! Inbox: open questions on the left, one full decision on the right.
use super::Room;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{ACCESS, Act, State, access_label};
use crate::theme::Tokens;
use rune::{El, ScrollSpec, TextEdit, Tx, col, el, row, text_input};

/// Below this a line of the card no longer holds a label and its note side by side.
const TIGHT: f32 = 490.0;
const LIST: f32 = 341.0;
/// Below this the list and a card a person can read do not fit side by side.
const TWO: f32 = 785.0;
/// Below this height the answers come before what an agent did and does next. V-03.
const LOW: f32 = 790.0;
/// The bar that leads back to the list where there is one pane.
const BAR: f32 = 36.0;

/// How the decision is laid out in the room there is.
#[derive(Clone, Copy)]
struct Fit {
    /// Notes go below their labels.
    tight: bool,
    /// So low that an answer gets one line of 32 points and the question comes before who asks it.
    short: bool,
    /// In a low window: how much height is left above the answers.
    above: Option<f32>,
    /// Space around the card.
    margin: f32,
}
impl Fit {
    fn new(s: &State, room: Room, one: bool) -> Self {
        let low = room.window < LOW;
        let margin = match room.height {
            h if h < 420.0 => 10.0,
            h if low && h < 640.0 => 16.0,
            _ => 32.0,
        };
        let list = if one { 0.0 } else { LIST };
        // 24 points inside the card on each side, and its border.
        let card = (room.width - list - 2.0 * margin).min(592.0) - 50.0;
        let tight = card < TIGHT;
        let ask = s.item.as_ref().and_then(|id| s.ask(id));
        let more = match ask.map(|a| a.kind) {
            Some(AskKind::Multi) => 48.0,
            _ => 0.0,
        };
        // The field for an answer in own words has its place as well, until the text is so large that
        // the question or an answer would have to go for it.
        let reply = if s.shell.zoom() < 1.3 { 48.0 } else { 0.0 };
        let bar = if one { BAR } else { 0.0 };
        // The answers never scroll away, so whatever is above them gets what they leave.
        let above = |each: f32| {
            let answers = 22.0 + ask.map_or(0, |a| a.opts.len()) as f32 * each + more;
            room.height - bar - 2.0 * margin - answers - reply
        };
        let high = above(if tight { 60.0 } else { 46.0 });
        // Who asks, and a question of two lines, with the space around them.
        let short = low && high < 118.0;
        let above = if short { above(36.0) } else { high };
        Self {
            tight,
            short,
            above: low.then_some(above.max(66.0)),
            margin,
        }
    }
}

pub fn view(s: &State, room: Room) -> El {
    let one = room.width < TWO;
    let fit = Fit::new(s, room, one);
    let t = &s.t;
    let d = &s.db;
    let mut list = if one {
        scroll("inbox-list")
    } else {
        pane("inbox-list").w(LIST)
    };
    list = list
        .pt(4.0)
        .pb(8.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .role("listbox")
        .label("Inbox")
        .child(group(s, "Needs you", d.inbox.len(), None).window_drag());
    for a in &d.inbox {
        list = list.child(entry(s, &a.id, &a.from, &a.q, &a.issue, &a.at, false));
    }
    if d.inbox.is_empty() {
        let none = txt("All answered.", BODY, t.ink3);
        list = list.child(none.px(16.0).pt(6.0).pb(14.0).test_id("inbox-empty"));
    }
    list = list.child(group(s, "Handled", d.quiet.len(), Some(s.fold_quiet)).mt(8.0));
    if !s.fold_quiet {
        for q in &d.quiet {
            list = list.child(entry(s, &q.id, &q.from, &q.q, &q.issue, &q.at, true));
        }
    }
    let ask = s.item.as_ref().and_then(|id| s.ask(id));
    let quiet = s
        .item
        .as_ref()
        .and_then(|id| d.quiet.iter().find(|q| q.id == *id));
    let body = match (ask, quiet) {
        (Some(a), _) => decision(s, a, fit),
        (_, Some(q)) => receipt(s, q),
        _ => {
            let n = d.working().count();
            let body = match n {
                0 => "A question shows up here the moment an agent needs you.".into(),
                1 => "1 agent is working. A question shows up here the moment it stops.".into(),
                n => format!(
                    "{n} agents are working. A question shows up here the moment one of them stops."
                ),
            };
            let line = interrupted_alone(s);
            empty(t, "Nobody is waiting for you", &body, line)
        }
    };
    let key = s.item.clone().unwrap_or_default();
    let card = scroll(&format!("card-{key}"))
        .fill(t.recess)
        .px(fit.margin)
        .pt(fit.margin)
        .pb(fit.margin.min(24.0))
        .scroll_edge_fade(fit.margin.min(16.0))
        .items_center()
        .child(body);
    if !one {
        return row().grow(1.0).min_h(0.0).child(list).child(card);
    }
    if s.listing {
        return row().grow(1.0).min_h(0.0).child(list);
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(back(s, d.inbox.len()))
        .child(card)
}

/// Where only one pane fits: the way from the question to the others.
fn back(s: &State, n: usize) -> El {
    let t = &s.t;
    let words = match n {
        0 => "Inbox".into(),
        n => format!("Needs you {n}"),
    };
    let all = row()
        .key("inbox-back")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(ic(&icons::CHEVL, 14.0, t.ink3))
        .child(txt(words, num(MEDIUM), t.ink2))
        .role("button")
        .label("All questions")
        .on_press(on(Act::Listing));
    row()
        .h(BAR)
        .px(8.0)
        .items_center()
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(focusable(all, t))
}

fn group(s: &State, name: &str, n: usize, folded: Option<bool>) -> El {
    let t = &s.t;
    let mut e = row()
        .h(32.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .child(txt(name, MEDIUM, t.ink2).test_id(".name"))
        .child(txt(n.to_string(), num(BODY), t.ink3).test_id(".count"))
        .child(gap())
        .test_id("group");
    if let Some(f) = folded {
        let e2 = e.child(ic(
            if f { &icons::CHEV } else { &icons::DOWN },
            12.0,
            t.ink3,
        ));
        e = focusable(
            e2.role("button")
                .label(format!("Handled, {n}"))
                .expanded(!f)
                .on_press(on(Act::FoldQuiet)),
            t,
        );
    }
    e
}

fn entry(s: &State, id: &str, from: &str, q: &str, issue: &str, at: &str, quiet: bool) -> El {
    let t = &s.t;
    let cur = s.item.as_deref() == Some(id);
    let mut e = row()
        .mx(8.0)
        .mb(1.0)
        .px(8.0)
        .py(9.0)
        .gap(10.0)
        .items_start()
        .radius(6.0);
    if cur {
        e = e.fill(t.cursor);
    } else {
        e = e.hover_fill(t.hover);
    }
    let (style, ink) = if quiet {
        (BODY, t.ink2)
    } else {
        (MEDIUM, t.ink)
    };
    let who = if issue.is_empty() {
        s.db.name(from).to_string()
    } else {
        format!("{issue}, {}", s.db.name(from))
    };
    let e = e
        .child(badge(s, from))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .w(0.0)
                .child(para(whole(s, q), style, ink).test_id(".question"))
                .child(cut(who, META.lh(20.0), t.ink3).test_id(".who")),
        )
        .child(txt(at, num(META).lh(20.0), t.ink3).test_id(".at"));
    // Last and with a key, so the rest of the row keeps its place and its identity.
    let e = if cur { e.child(tick(t).key("tick")) } else { e };
    e.test_id(if quiet { "handled" } else { "entry" })
        .key(format!("item-{id}"))
        .role("option")
        .label(q)
        .checked(cur)
        .on_press(on(Act::Item(id.into())))
}

fn surface(s: &State) -> El {
    let t = &s.t;
    let [top, bottom] = t.card();
    let mut e = col()
        .key("decision")
        .w_full()
        .max_w(592.0)
        .gradient(top, bottom)
        .border(1.0, t.line)
        .radius(12.0);
    if let Some(x) = t.card_shadow() {
        e = e.box_shadow(x);
    }
    e
}
fn footer(s: &State) -> El {
    row()
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], s.t.line)
}

fn receipt(s: &State, q: &Quiet) -> El {
    let t = &s.t;
    let at = match q.at.as_str() {
        "" | "now" => q.at.clone(),
        at => format!("{at} ago"),
    };
    let body = col()
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(badge(s, &q.from))
                .child(txt(s.db.name(&q.from), MEDIUM, t.ink).test_id(".name"))
                .child(txt(at, num(BODY), t.ink3).test_id(".at"))
                .test_id("receipt-from"),
        )
        .child(
            para(&q.q, QUESTION, t.ink)
                .mt(14.0)
                .mb(6.0)
                .test_id("receipt-question"),
        )
        .child(para(&q.text, CONTEXT, t.ink2).test_id("receipt-text"))
        .children((!q.went.is_empty()).then(|| {
            let went = para(&q.went, CONTEXT, t.ink2).mt(6.0);
            went.test_id("receipt-went")
        }))
        .children((!q.line.is_empty()).then(|| {
            let copy = Act::CopyLine(q.id.clone());
            let copy = button(t, Kind::Secondary, Some(&icons::COPY), "Copy", "", copy);
            col()
                .mt(14.0)
                .gap(8.0)
                .items_start()
                .child(txt("Paste this there:", BODY, t.ink3).test_id("receipt-paste"))
                .child(para(&q.line, BODY, t.ink2).test_id("receipt-line"))
                .child(copy.key("copy-line").test_id("receipt-copy"))
        }))
        .children((!q.issue.is_empty()).then(|| {
            let chip = issue_chip(s, &q.issue, true);
            row().mt(16.0).child(chip.test_id("receipt-issue"))
        }));
    let b = |i, l: &str, k: &str, a| button(t, Kind::Quiet, Some(i), l, k, a);
    surface(s).child(body).child(
        footer(s).child(
            match q.receipt {
                Receipt::Key => b(&icons::KEY, "Open Vault", "", Act::OpenVault),
                Receipt::Undo if s.can_undo() => {
                    b(&icons::UNDO, "Undo", "Z", Act::Undo { sure: true })
                }
                _ => b(&icons::X, "Dismiss", "E", Act::Dismiss(q.id.clone())),
            }
            .test_id("receipt-action"),
        ),
    )
}

fn decision(s: &State, a: &Ask, fit: Fit) -> El {
    let t = &s.t;
    let tight = fit.tight;
    let verb = match a.kind {
        AskKind::Handoff => "hands over",
        AskKind::Keys => "asks for keys",
        AskKind::Notice => "waits in its own window",
        _ => "asks",
    };
    let ago = match a.at.as_str() {
        "" => verb.to_string(),
        "now" => format!("{verb}, just now"),
        at => format!("{verb}, {at} ago"),
    };
    let head = row()
        .gap(8.0)
        .items_center()
        .child(badge(s, &a.from))
        .child(cut(s.db.name(&a.from), MEDIUM, t.ink).test_id(".name"))
        .child(txt(ago, num(BODY), t.ink3).test_id(".ago"))
        .child(gap());
    // In a narrow card the title of the issue would push everything aside.
    let head = if tight {
        head.child(txt(&a.issue, num(META), t.ink3).test_id("ask-issue"))
    } else {
        head.child(issue_chip(s, &a.issue, false).test_id("ask-issue"))
    }
    .test_id("ask-from");
    // The words have a key of their own for every version.
    let words = para(whole(s, &a.q), QUESTION, t.ink)
        .role("heading")
        .test_id("ask-question");
    let question = col().key("asked").mb(6.0).child(s.watch(a, words));
    let mut top = if fit.short {
        col().child(question).child(head.mb(4.0))
    } else {
        col().child(head).child(question.mt(14.0))
    }
    .child(para(whole(s, &a.cx), CONTEXT, t.ink2).test_id("ask-context"));
    let low = fit.above.is_some();
    top = match a.kind {
        AskKind::Handoff => top
            .child(route(s, a, tight))
            .children(facts(s, a, tight, !low)),
        AskKind::Keys => top.child(keys(s, a)).child(access(s, a, true, tight)),
        AskKind::Single | AskKind::Multi | AskKind::Notice => top,
    };
    if let Some(h) = fit.above {
        top = top
            .key(format!("question-{}", a.id))
            .max_h(h)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .scroll_edge_fade(16.0);
    }
    let mut body = col()
        .px(24.0)
        .pt(if low { 0.0 } else { 20.0 })
        .pb(24.0)
        .child(match (low, fit.short) {
            (_, true) => top.pt(8.0),
            (true, _) => top.pt(16.0),
            _ => top,
        });
    body = match a.kind {
        AskKind::Multi => body.child(ticks(s, a, fit)).child(confirm(s, a)),
        AskKind::Notice => body,
        _ => body.child(options(s, a, fit)),
    };
    let none = TextEdit::default();
    let edit = s.reply.get(&a.id).unwrap_or(&none);
    let (card, sent) = (s.card(a), a.id.clone());
    let input = text_input(edit, BODY)
        .key("reply")
        .test_id("reply")
        .label("Answer in your own words")
        .placeholder("Or answer in your own words", t.ink3)
        .color(t.ink)
        .on_edit(move |s: &mut State| s.write(&card))
        .on_submit(move |s: &mut State, tx| {
            tx.instant();
            s.pointer = false;
            s.run(Act::Reply(sent.clone()), tx);
            // What did not go out stays under the cursor.
            if s.reply.get(&sent).is_none_or(|t| t.text.trim().is_empty()) {
                tx.blur();
            }
        });
    let focused = edit.focused;
    if a.kind != AskKind::Notice {
        let line = interrupted(s, tight).map(|e| {
            e.key("interrupted").on_press(|s: &mut State, tx: &mut Tx| {
                s.go_on();
                tx.focus_when_shown("reply", false);
            })
        });
        let input = line.unwrap_or_else(|| {
            let key = cap(t, Cap::T(if focused { "Enter" } else { "R" }), false);
            field(t, input, focused).child(key.test_id("reply-key"))
        });
        body = body.child(input.mt(12.0));
    }
    if low && a.kind == AskKind::Handoff {
        body = body.children(progress(s, a));
    }
    let mut foot = footer(s)
        .child(
            button(
                t,
                Kind::Quiet,
                Some(&icons::CLOCK),
                "Snooze",
                "H",
                Act::SnoozeMenu(a.id.clone()),
            )
            .key("snooze")
            .test_id("snooze"),
        )
        .child(
            button(
                t,
                Kind::Quiet,
                Some(&icons::X),
                "Dismiss",
                "E",
                Act::Dismiss(a.id.clone()),
            )
            .test_id("dismiss"),
        )
        .child(gap());
    if let Some(i) = s.db.issue(&a.issue).filter(|i| !i.blocks.is_empty()) {
        let unblocks = txt(format!("Unblocks {}", i.blocks.join(", ")), META, t.ink3);
        foot = foot.child(unblocks.pr(10.0).test_id("unblocks"));
    }
    sheen(
        t,
        surface(s)
            .child(body)
            .child(foot)
            .role("article")
            .label("Decision"),
    )
}

/// Where the person was typing when news took the question away: the keyboard is still there.
fn interrupted(s: &State, tight: bool) -> Option<El> {
    let t = &s.t;
    let (b, gone) = s.broken()?;
    let what = if gone {
        "The question you were on is closed."
    } else {
        "Your reply was interrupted."
    };
    let hint = |keys, what: &str| {
        let caps = row().gap(6.0).items_center().children(caps(t, keys));
        caps.child(txt(what, META, t.ink3).test_id(".label"))
    };
    let mut keys = row().gap(12.0).pr(4.0).child(hint("Esc", "Go on"));
    let mut words = what.to_string();
    if !b.text.is_empty() {
        words += if gone {
            " Copy your text before you go on."
        } else {
            " Your text is kept."
        };
        let copy = hint("copy", "Copy").key("copy-reply").test_id(".copy");
        let copy = copy.role("button");
        keys = keys.child(
            copy.label("Copy")
                .on_press(|s: &mut State, tx: &mut Tx| s.held_back(true, tx)),
        );
    }
    let label = words.clone();
    let words = para(words, BODY, t.ink).test_id(".words");
    let e = if tight || !b.text.is_empty() {
        field(t, col().gap(6.0).child(words).child(keys), true).py(8.0)
    } else {
        field(t, words, true).child(keys)
    };
    Some(e.role("status").label(label).test_id("interrupted"))
}

/// The same line where no other question took the place.
pub fn interrupted_alone(s: &State) -> Option<El> {
    let line = interrupted(s, true)?;
    let line = line
        .key("interrupted")
        .on_press(|s: &mut State, _: &mut Tx| s.go_on());
    Some(col().pt(14.0).child(line.w(300.0)))
}

/// From → to, with the machines.
fn route(s: &State, a: &Ask, tight: bool) -> El {
    let t = &s.t;
    let side = |name: &str, who: &str, more: &str| {
        let machine =
            s.db.agent(who)
                .map(|a| a.machine.as_str())
                .unwrap_or("Unknown machine");
        row()
            .gap(10.0)
            .items_center()
            .min_w(0.0)
            .child(badge_sized(s, who, 28.0))
            .child(
                col()
                    .min_w(0.0)
                    .child(cut(who, MEDIUM, t.ink).test_id(".who"))
                    .child(cut(format!("{machine}{more}"), META, t.ink3).test_id(".machine")),
            )
            .test_id(name)
    };
    let from = side("route-from", &a.from, "");
    let to = side("route-to", &a.to, ", waiting");
    if tight {
        return col().mt(16.0).gap(8.0).child(from).child(to);
    }
    row()
        .mt(16.0)
        .gap(14.0)
        .items_center()
        .child(from)
        .child(ic(&icons::RIGHT, 16.0, t.ink3))
        .child(to)
}

fn access(s: &State, a: &Ask, standalone: bool, tight: bool) -> El {
    let t = &s.t;
    let now = s.access_of(a);
    if s.in_browser(a) {
        let time = format!("{} asked for, then it ends by itself", access_label(now));
        let e = txt(time, BODY, t.ink).test_id("access-note");
        return if standalone { e.mt(12.0) } else { e };
    }
    let parts = ACCESS
        .map(|m| {
            (
                None,
                access_label(m),
                m == now,
                Act::Access(a.id.clone(), m),
            )
        })
        .to_vec();
    let machine =
        s.db.agent(&a.from)
            .map(|a| a.machine.clone())
            .unwrap_or_default();
    let note = if standalone {
        format!("on {machine} only, then access ends")
    } else {
        "then it ends by itself".into()
    };
    let e = if tight {
        col().gap(6.0).items_start()
    } else {
        row().gap(8.0).items_center()
    };
    let e = e
        .child(segment(t, "Access time", parts).test_id("access-time"))
        .child(txt(note, META, t.ink3).test_id("access-note"));
    if standalone { e.mt(12.0) } else { e }
}

fn facts(s: &State, a: &Ask, tight: bool, all: bool) -> Option<El> {
    let t = &s.t;
    let mut rows: Vec<(&str, El)> = vec![];
    if !a.key.is_empty() {
        // What the key may do, as the vault states it. Only a key we know nothing about shows its place.
        let scope =
            s.db.vault
                .iter()
                .filter(|c| c.name == a.collection)
                .flat_map(|c| &c.keys)
                .find(|k| k.0 == a.key)
                .map_or(a.collection.as_str(), |k| k.1.as_str());
        let first = if tight {
            col()
        } else {
            row().gap(10.0).items_center()
        };
        let key = col()
            .child(
                first
                    .child(txt(&a.key, MONO.lh(20.0), t.ink).test_id(".name"))
                    .child(cut(scope, META_M.lh(20.0), t.ink2).test_id(".scope")),
            )
            .child(
                txt(
                    format!("{} {}", a.to, zack_proto::receives(1)),
                    META,
                    t.ink3,
                )
                .test_id(".note"),
            );
        rows.push(("Key", key));
        rows.push(("Access", access(s, a, false, tight)));
    }
    if all {
        rows.extend(stand(s, a));
    }
    (!rows.is_empty()).then(|| table(t, rows))
}
/// What the agent did and what comes next.
fn stand(s: &State, a: &Ask) -> Vec<(&'static str, El)> {
    let Some(x) = s.db.issue(&a.issue).and_then(|i| i.stand.as_ref()) else {
        return vec![];
    };
    [("Done", &x.done), ("Next", &x.next)]
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(k, text)| (k, para(text, BODY, s.t.ink).test_id(".text")))
        .collect()
}
/// The same two in a low window, below the answers.
fn progress(s: &State, a: &Ask) -> Option<El> {
    let rows = stand(s, a);
    (!rows.is_empty()).then(|| table(&s.t, rows))
}
fn table(t: &Tokens, rows: Vec<(&str, El)>) -> El {
    col()
        .mt(16.0)
        .radius(8.0)
        .border(1.0, t.line)
        .children(rows.into_iter().enumerate().map(|(n, (k, v))| {
            let e = row().px(12.0).py(9.5).child(
                row()
                    .w(76.0)
                    .h(if k == "Access" { 28.0 } else { 20.0 })
                    .items_center()
                    .child(txt(k, BODY, t.ink3).test_id(".label")),
            );
            let e = e.child(v.grow(1.0).min_w(0.0));
            let e = e.test_id(format!("facts-{}", k.to_lowercase()));
            if n > 0 {
                e.border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            } else {
                e
            }
        }))
}

/// Label left and note right. In a tight card the note moves under the label, so neither is cut.
/// In a short one there is a single line, and the label has the first right to it.
fn pair(label: El, note: El, fit: Fit) -> El {
    if fit.short {
        row()
            .gap(10.0)
            .items_center()
            .child(label)
            .child(note.truncate().min_w(0.0).grow(1.0))
    } else if fit.tight {
        col().py(8.0).child(label).child(note)
    } else {
        row().items_center().child(label).child(gap()).child(note)
    }
    .grow(1.0)
    .min_w(0.0)
}
/// How high an answer is at least, and the space to the next.
fn step(fit: Fit) -> (f32, f32) {
    if fit.short { (32.0, 4.0) } else { (40.0, 6.0) }
}

/// One answer: key cap, label, consequence.
fn option(s: &State, n: usize, [label, note]: [&str; 2], filled: bool, fit: Fit, act: Act) -> El {
    let t = &s.t;
    let mut e = row()
        .min_h(step(fit).0)
        .pl(11.0)
        .pr(13.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .press_scale(0.98);
    let (ink, sub) = if filled {
        (t.on, t.on2)
    } else {
        (t.ink, t.ink3)
    };
    e = if filled {
        e.pr(10.0).fill(t.accent.solid).hover_fill(t.accent.hover)
    } else {
        e.fill(t.control).border(1.0, t.line2).hover_fill(t.hover)
    };
    e = e
        .child(cap(t, Cap::T(&(n + 1).to_string()), filled).test_id(".number"))
        .child(if note.is_empty() {
            cut(label, MEDIUM, ink).grow(1.0).test_id(".label")
        } else {
            let note = txt(note, if filled { META_M } else { META }, sub).test_id(".note");
            pair(cut(label, MEDIUM, ink).test_id(".label"), note, fit)
        });
    if filled {
        e = e.child(cap(t, Cap::I(&icons::REPLY), true).test_id(".enter"));
    }
    let name = if note.is_empty() {
        label.to_string()
    } else {
        format!("{label}. {note}")
    };
    focusable(
        e.key(format!("option-{}", n + 1))
            .role("button")
            .label(name)
            .test_id(if filled { "recommended" } else { "answer" })
            .on_press(on(act)),
        t,
    )
}
fn options(s: &State, a: &Ask, fit: Fit) -> El {
    let picked = a.keys.iter().filter(|k| k.on).count();
    let time = access_label(s.access_of(a));
    col()
        .mt(18.0)
        .gap(step(fit).1)
        .children(a.opts.iter().enumerate().map(|(n, o)| {
            let act = Act::Choose(a.id.clone(), n);
            if n == 0 && s.in_browser(a) {
                let words = ["Release in browser", "Opens the decision page"];
                return option(s, 0, words, true, fit, act);
            }
            if a.kind == AskKind::Keys {
                let blocked = format!("{} stays blocked", a.issue);
                return match (n, picked) {
                    (0, 0) => option(s, 0, ["Select a key", ""], true, fit, act).opacity(0.45),
                    (0, 1) => option(
                        s,
                        0,
                        [
                            &format!("Approve 1 key for {time}"),
                            &format!("{} starts now", a.from),
                        ],
                        true,
                        fit,
                        act,
                    ),
                    (0, k) => option(
                        s,
                        0,
                        [
                            &format!("Approve {k} keys for {time}"),
                            &format!("{} starts now", a.from),
                        ],
                        true,
                        fit,
                        act,
                    ),
                    _ => option(s, n, [&o.label, &blocked], false, fit, act),
                };
            }
            // The recommended answer repeats the time picked above, so Enter holds no surprise.
            if a.kind == AskKind::Handoff && n == 0 && !a.key.is_empty() {
                let label = format!("{} for {time}", o.label);
                return option(s, n, [&label, &o.note], true, fit, act);
            }
            option(s, n, [&o.label, &o.note], n == 0, fit, act)
        }))
}

fn keys(s: &State, a: &Ask) -> El {
    let t = &s.t;
    col()
        .mt(18.0)
        .radius(8.0)
        .border(1.0, t.line)
        .children(a.keys.iter().enumerate().map(|(n, k)| {
            let mut e = row().h(40.0).px(12.0).gap(10.0).items_center();
            if n > 0 {
                e = e.border_sides([1.0, 0.0, 0.0, 0.0], t.line);
            }
            // All keys of a request are released together, so there is nothing to tick.
            let whole = s.in_browser(a);
            let e = if whole {
                e
            } else {
                e.child(checkbox(t, k.on).test_id(".check"))
            };
            let e = e
                .child(cut(&k.name, MONO, t.ink).test_id(".name"))
                .child(gap())
                .child(txt(&k.right, META, t.ink3).test_id(".right"))
                .test_id("asked-key");
            if whole {
                return e;
            }
            focusable(
                e.hover_fill(t.hover)
                    .role("checkbox")
                    .checked(k.on)
                    .label(format!("{}, {}", k.name, k.right))
                    .on_press(on(Act::TickKey(a.id.clone(), n))),
                t,
            )
        }))
}

fn ticks(s: &State, a: &Ask, fit: Fit) -> El {
    let t = &s.t;
    col()
        .mt(18.0)
        .gap(step(fit).1)
        .children(a.opts.iter().enumerate().map(|(n, o)| {
            let mut e = row()
                .min_h(step(fit).0)
                .pl(11.0)
                .pr(13.0)
                .gap(10.0)
                .items_center()
                .radius(8.0)
                .press_scale(0.98);
            e = if o.on {
                e.fill(t.accent.tint).border(1.0, t.accent.mark)
            } else {
                e.fill(t.control).border(1.0, t.line2).hover_fill(t.hover)
            };
            let e = e
                .child(cap(t, Cap::T(&(n + 1).to_string()), false).test_id(".number"))
                .child(checkbox(t, o.on).test_id(".check"))
                .child(pair(
                    cut(&o.label, MEDIUM, t.ink).test_id(".label"),
                    txt(&o.note, META, t.ink3).test_id(".note"),
                    fit,
                ))
                .test_id("choice");
            let e = e
                .key(format!("option-{}", n + 1))
                .role("checkbox")
                .checked(o.on)
                .label(format!("{}, {}", o.label, o.note));
            focusable(e.on_press(on(Act::Tick(a.id.clone(), n))), t)
        }))
}
fn confirm(s: &State, a: &Ask) -> El {
    let t = &s.t;
    let on_: Vec<&str> = a
        .opts
        .iter()
        .filter(|o| o.on)
        .map(|o| o.label.as_str())
        .collect();
    let label = if on_.is_empty() {
        "Pick at least one".into()
    } else {
        format!("Confirm {}", on_.join(", "))
    };
    let b = button(
        t,
        Kind::Primary,
        None,
        &label,
        "ret",
        Act::Choose(a.id.clone(), 0),
    )
    .h(36.0)
    .px(14.0)
    .radius(8.0)
    .test_id("confirm");
    row()
        .mt(12.0)
        .child(if on_.is_empty() { b.opacity(0.45) } else { b })
        .child(el())
}
