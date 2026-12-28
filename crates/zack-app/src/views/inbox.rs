//! Inbox: open questions on the left, one full decision on the right.
use super::Room;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{ACCESS, Act, FADE, Sheet, State, access_label};
use crate::theme::Tokens;
use rune::text::{RichLayoutOptions, measure, measure_with};
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use zack_proto::card::{HIDDEN, Offer, spelled};

const CARD: f32 = 592.0;
/// Below this the access times no longer have room for their note beside them.
const TIGHT: f32 = 490.0;
const LIST: f32 = 341.0;
/// Below this the list and a card a person can read do not fit side by side.
const TWO: f32 = 785.0;
/// Below this height the answers come before what an agent did and does next. V-03.
const LOW: f32 = 790.0;
/// The bar that leads back to the list where there is one pane.
const BAR: f32 = 36.0;
/// Below the card or the list, always: for what Enter does while there is more to read, and for what
/// Zack has to say. So a message covers nothing, and nothing moves when it comes or goes.
const FOOT: f32 = 48.0;
/// In a low window the card ends this far above it.
const END: f32 = 4.0;
/// What an answer needs beside its text: the edges, the number, a mark. With a box to tick likewise.
const OPTION: f32 = 84.0;
const TICKS: f32 = 80.0;
/// Above and below text that stands in more than one line.
const PAD: f32 = 8.0;
const TOO_SMALL: &str = "This window is too small to show all of it.";

/// Whether these stand side by side in `room`, with `more` for what is between them. Otherwise they
/// stand below each other. No line of a card holds this many bytes, so longer text is not measured.
fn beside(texts: [(&str, TextStyle); 2], more: f32, room: f32) -> bool {
    let wide = |(s, style): (&str, TextStyle)| measure(s, &[], style, None).0.ceil();
    texts.iter().all(|t| t.0.len() < 400 && !t.0.contains('\n'))
        && texts.into_iter().map(wide).sum::<f32>() + more <= room
}

/// How the decision is laid out in the room there is.
#[derive(Clone, Copy)]
struct Fit {
    /// Width inside the card.
    room: f32,
    /// Notes go below their labels.
    tight: bool,
    /// So low that an answer is only 32 points high and the question comes before who asks it.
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
        let card = (room.width - list - 2.0 * margin).min(CARD) - 50.0;
        let mut fit = Self {
            room: card,
            tight: card < TIGHT,
            short: false,
            above: None,
            margin,
        };
        let ask = s.item.as_ref().and_then(|id| s.ask(id));
        let Some(a) = ask.filter(|_| low) else {
            return fit;
        };
        // The field for an answer in own words has its place as well, until the text is so large that
        // the question or an answer would have to go for it.
        let reply = match a.kind {
            AskKind::Proposal | AskKind::Notice => 0.0,
            _ if s.shell.zoom() < 1.3 => 48.0,
            _ => 0.0,
        };
        let bar = if one { BAR } else { 0.0 };
        // The answers never scroll away, so whatever is above them gets what they leave.
        let above = |fit: Fit| room.height - bar - margin - END - FOOT - below(s, a, fit) - reply;
        // Who asks, and a question of two lines, with the space around them.
        fit.short = above(fit) < 118.0;
        fit.above = Some(above(fit).max(66.0));
        fit
    }
}
/// The height of the answers as they are drawn, with the space above them.
fn below(s: &State, a: &Ask, fit: Fit) -> f32 {
    let (least, space) = step(fit);
    let high = |x: &str, style, room| {
        let how = RichLayoutOptions::new().wrap_anywhere();
        measure_with(x, &[], style, Some(room), how).1
    };
    let ticks = a.kind == AskKind::Multi && !s.cut(a);
    let (room, more) = match ticks {
        true => (fit.room - TICKS, 48.0),
        false => (fit.room - OPTION, 0.0),
    };
    if a.kind == AskKind::Notice {
        return 0.0;
    }
    let why = unread(s, a).map_or(0.0, |x| high(x, CONTEXT, fit.room) + space);
    let each = answers(s, a).into_iter().map(|x| {
        let note = if x.filled { META_M } else { META };
        let alone = x.note.is_empty();
        let text = if !alone && beside([(&x.label, MEDIUM), (&x.note, note)], 10.0, room) {
            0.0
        } else if alone {
            high(&x.label, MEDIUM, room) + 2.0 * PAD
        } else {
            high(&x.label, MEDIUM, room) + high(&x.note, note, room) + 2.0 * PAD
        };
        text.max(least) + space
    });
    22.0 + why + each.sum::<f32>() + more
}

pub fn view(s: &State, room: Room) -> El {
    let one = room.width < TWO;
    let fit = Fit::new(s, room, one);
    let t = &s.t;
    let d = &s.db;
    let title = head(t)
        .child(txt("Inbox", BOLD, t.ink).role("heading"))
        .child(txt(d.inbox.len().to_string(), num(BODY), t.ink3));
    let mut list = scroll("inbox-list")
        .pt(8.0)
        .pb(8.0)
        .role("listbox")
        .label("Inbox");
    for a in &d.inbox {
        list = list.child(entry(s, &a.id, &a.from, &a.q, &a.issue, &a.at, false));
    }
    if d.inbox.is_empty() {
        list = list.child(txt("All answered.", BODY, t.ink3).px(16.0).pt(6.0).pb(14.0));
    }
    list = list.child(handled(s).mt(12.0));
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
    let body = motion::step(s.stepping.is_some() && s.stepping == s.item, body);
    let list = col()
        .key("inbox-side")
        .min_h(0.0)
        .child(title)
        .child(motion::still(list));
    let page = row().grow(1.0).min_h(0.0);
    if one && s.listing {
        return page.child(list.grow(1.0).min_w(0.0).child(foot(s, fit, false)));
    }
    let pane = scroll(&s.pane())
        .fill(t.recess)
        .px(fit.margin)
        .pt(fit.margin)
        .pb(if fit.above.is_some() {
            END
        } else {
            fit.margin.min(24.0)
        })
        .scroll_edge_fade(fit.margin.min(FADE))
        .items_center()
        .child(body);
    // Always the same place in the tree, so nothing on the card starts anew when the line goes.
    // Named, or the drawer of the next page would pass for it and slide in from here.
    let side = col()
        .key("beside-list")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .children(one.then(|| back(s, d.inbox.len())))
        .child(s.frame(pane, false))
        .child(foot(s, fit, ask.is_some() && s.unread()).fill(t.recess));
    if one {
        return page.child(side);
    }
    let list = list.w(LIST).border_sides([0.0, 1.0, 0.0, 0.0], t.line);
    page.child(list).child(side)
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

/// As wide as the card: what Enter does on the left, what Zack says on the right.
fn foot(s: &State, fit: Fit, more: bool) -> El {
    let line = row()
        .grow(1.0)
        .min_w(0.0)
        .max_w(CARD)
        .gap(8.0)
        .items_center()
        .children(more.then(|| read_on(&s.t)))
        .child(gap())
        .children(super::overlays::seated(s));
    row()
        .key("foot")
        .h(FOOT)
        .px(fit.margin)
        .items_center()
        .justify_center()
        .child(line)
}
/// What Enter does while some of the question has not been in sight. The answers may be out of sight
/// themselves, so it stands below the pane.
fn read_on(t: &Tokens) -> El {
    let line = row()
        .key("read-on")
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .border(1.0, t.line2)
        .hover_fill(t.hover)
        .child(cap(t, Cap::T("Enter"), false))
        .child(txt("Read on", MEDIUM, t.ink));
    focusable(
        line.role("button")
            .label("Read on")
            .on_press(|s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.read_on(tx);
            }),
        t,
    )
}

/// The questions that are behind you, folded away until you want them.
fn handled(s: &State) -> El {
    let t = &s.t;
    let n = s.db.quiet.len();
    let open = !s.fold_quiet;
    let e = row()
        .h(32.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .hover_fill(t.hover)
        .held(t.pressed)
        .child(txt("Handled", MEDIUM, t.ink2))
        .child(txt(n.to_string(), num(BODY), t.ink3))
        .child(gap())
        .child(motion::turn(open, ic(&icons::CHEV, 14.0, t.ink3)));
    focusable(
        e.key("handled")
            .role("button")
            .label(format!("Handled, {n}"))
            .expanded(open)
            .on_press(|s: &mut State, tx: &mut rune::Tx| {
                s.pointer = !tx.by_keys();
                // By pointer the chevron turns. All else in the list is told to stand still.
                if !s.pointer {
                    tx.instant();
                }
                s.run(Act::FoldQuiet, tx);
            }),
        t,
    )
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
        format!("{}, {}", s.db.called(issue), s.db.name(from))
    };
    // Enough to know which one it is. The card beside it has the rest.
    let glance = glance(q);
    let e = e
        .held(t.pressed)
        .child(badge(s, from))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .w(0.0)
                .child(
                    para(spelled(&whole(s, &glance)), style, ink)
                        .wrap_anywhere()
                        .max_lines(3),
                )
                .child(cut(spelled(&who), META.lh(20.0), t.ink3)),
        )
        .child(low20(txt(at, num(META).lh(20.0), t.ink3)));
    // Last and with a key, so the rest of the row keeps its place and its identity.
    let e = if cur { e.child(tick(t).key("tick")) } else { e };
    e.key(format!("item-{id}"))
        .role("option")
        .label(spelled(q))
        .checked(cur)
        .on_press(on(Act::Item(id.into())))
}

fn surface(s: &State) -> El {
    let t = &s.t;
    let [top, bottom] = t.card();
    let mut e = col()
        .key("decision")
        .w_full()
        .max_w(CARD)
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
        .px(14.0)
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
                .child(txt(spelled(s.db.name(&q.from)), MEDIUM, t.ink))
                .child(txt(at, num(BODY), t.ink3)),
        )
        .child(
            para(spelled(&q.q), QUESTION, t.ink)
                .wrap_anywhere()
                .mt(14.0)
                .mb(6.0),
        )
        .child(para(spelled(&q.text), CONTEXT, t.ink2).wrap_anywhere())
        .children((!q.went.is_empty()).then(|| {
            para(spelled(&q.went), CONTEXT, t.ink2)
                .wrap_anywhere()
                .mt(6.0)
        }))
        .children((!q.line.is_empty()).then(|| {
            let copy = Act::CopyLine(q.id.clone());
            let copy = button(t, Kind::Secondary, Some(&icons::COPY), "Copy", "", copy);
            col()
                .mt(14.0)
                .gap(8.0)
                .items_start()
                .child(txt("Paste this there:", BODY, t.ink3))
                .child(para(spelled(&q.line), BODY, t.ink2).wrap_anywhere())
                .child(copy.key("copy-line"))
        }))
        .children((!q.issue.is_empty()).then(|| {
            let chip = issue_chip(s, &q.issue, true);
            row().mt(16.0).child(chip)
        }));
    let b = |i, l: &str, k: &str, a| button(t, Kind::Quiet, Some(i), l, k, a);
    surface(s)
        .child(body)
        .child(footer(s).child(match q.receipt {
            Receipt::Key => b(&icons::KEY, "Open Vault", "", Act::OpenVault),
            _ => b(&icons::X, "Dismiss", "E", Act::Dismiss(q.id.clone())),
        }))
}

fn decision(s: &State, a: &Ask, fit: Fit) -> El {
    let t = &s.t;
    let (room, tight, low) = (fit.room, fit.tight, fit.above.is_some());
    // In a low window what is above the answers scrolls by itself.
    let (sheet, upper) = (&s.sheet(a, false), &s.sheet(a, low));
    let verb = match a.kind {
        AskKind::Handoff => "hands over",
        AskKind::Keys => "asks for keys",
        AskKind::Proposal => "suggests",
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
        // The age goes below a name that needs the line for itself.
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .items_center()
                .flex_wrap()
                .child(upper.text("from", s.db.name(&a.from), MEDIUM, t.ink))
                .child(para(ago, num(BODY), t.ink3).shrink()),
        );
    // In a narrow card the title of the issue would push everything aside.
    let head = if tight {
        head.child(txt(s.db.called(&a.issue), num(META), t.ink3))
    } else {
        head.child(issue_chip(s, &a.issue, false))
    };
    // Letter by letter what the answer is for: a sign left out could turn a command into another one.
    // The words have a key of their own for every version.
    let words = upper.text("question", &whole(s, &a.q), QUESTION, t.ink);
    let words = s.watch(a, col().child(words.role("heading")));
    let question = col().key("asked").mb(6.0).child(words);
    let mut top = if fit.short {
        col().child(question).child(head.mb(4.0))
    } else {
        col().child(head).child(question.mt(14.0))
    }
    .child(match &a.suggested {
        Some(x) => changes(upper, x, room),
        None => upper.text("context", &whole(s, &a.cx), CONTEXT, t.ink2),
    });
    top = match a.kind {
        AskKind::Handoff => top
            .child(route(upper, a, room))
            .children(facts(upper, a, room, !low)),
        AskKind::Keys => top
            .child(keys(upper, a, room))
            .child(access(upper, a, true, tight)),
        _ => top,
    };
    if let Some(h) = fit.above {
        top = top
            .key(s.part())
            .max_h(h)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .scroll_edge_fade(FADE);
        top = s.frame(top, true);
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
        AskKind::Multi if !s.cut(a) => body.child(ticks(sheet, a, fit)).child(confirm(s, a, room)),
        AskKind::Notice => body,
        _ => body.child(options(sheet, a, fit)),
    };
    let none = TextEdit::default();
    let edit = s.reply.get(&a.id).unwrap_or(&none);
    let (card, sent) = (s.card(a), a.id.clone());
    let input = text_input(edit, BODY)
        .key("reply")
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
    let card = |body: El| surface(s).role("article").label("Decision").child(body);
    // Neither takes words of one's own, but the keyboard can still be with an older reply.
    let mute = matches!(a.kind, AskKind::Proposal | AskKind::Notice);
    let line = interrupted(s, tight).map(|e| {
        e.key("interrupted")
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.go_on();
                if !mute {
                    tx.focus_when_shown("reply", false);
                }
            })
    });
    if mute {
        body = body.children(line.map(|e| e.mt(12.0)));
        if a.kind == AskKind::Proposal {
            return sheen(t, card(body));
        }
    } else {
        let input = line.unwrap_or_else(|| {
            let key = if focused { "Enter" } else { "R" };
            field(t, input, focused).child(cap(t, Cap::T(key), false))
        });
        body = body.child(input.mt(12.0));
    }
    if low && a.kind == AskKind::Handoff {
        body = body.children(progress(sheet, a));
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
            .key("snooze"),
        )
        .child(button(
            t,
            Kind::Quiet,
            Some(&icons::X),
            "Dismiss",
            "E",
            Act::Dismiss(a.id.clone()),
        ))
        .child(gap());
    if let Some(i) = s.db.issue(&a.issue).filter(|i| !i.blocks.is_empty()) {
        let what = format!("Unblocks {}", i.blocks.join(", "));
        let what = para(what, META, t.ink3).wrap_anywhere().shrink();
        // On a line of its own where the buttons leave no room.
        foot = foot.flex_wrap().child(what.px(10.0));
    }
    sheen(t, card(body).child(foot))
}

/// Every change with what it replaces, each on its own, so no text can pass for another field. Then
/// why it cannot be approved here, if that is so.
fn changes(sheet: &Sheet, x: &Suggested, room: f32) -> El {
    let s = sheet.s;
    let t = &s.t;
    let shown = x.card.shown(x.full);
    let more = x.card.lines.len() - shown.len();
    let mut e = col().gap(10.0).mt(8.0);
    for (n, l) in shown.iter().enumerate() {
        let name = sheet.text(&format!("field-{n}"), &l.field, META, t.ink3);
        let after = sheet.text(&format!("after-{n}"), &l.after, CONTEXT, t.ink);
        let value = match &l.before {
            None => after,
            Some(b) => {
                let before = sheet.text(&format!("before-{n}"), b, CONTEXT, t.ink3);
                let both = [(b.as_str(), CONTEXT), (l.after.as_str(), CONTEXT)];
                let (line, arrow) = if beside(both, 28.0, room) {
                    (row().gap(8.0).items_center(), &icons::RIGHT)
                } else {
                    (col().gap(4.0), &icons::ARROWDOWN)
                };
                line.child(before)
                    .child(ic(arrow, 12.0, t.ink3))
                    .child(after)
            }
        };
        e = e.child(col().child(name).child(value));
    }
    if more > 0 {
        e = e.child(sheet.text("more", &format!("{more} more fields"), META, t.ink3));
    }
    match x.offer() {
        Offer::Never(why) => e.child(sheet.text("never", &why, CONTEXT, t.ink2)),
        _ => e,
    }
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
        caps.child(txt(what, META, t.ink3))
    };
    let mut keys = row().gap(12.0).pr(4.0).child(hint("Esc", "Go on"));
    let mut words = what.to_string();
    if !b.text.is_empty() {
        words += if gone {
            " Copy your text before you go on."
        } else {
            " Your text is kept."
        };
        let copy = hint("copy", "Copy").key("copy-reply").role("button");
        keys = keys.child(copy.label("Copy").on_press(|s: &mut State, tx: &mut Tx| {
            tx.instant();
            s.held_back(true, tx);
        }));
    }
    let label = words.clone();
    let words = para(words, BODY, t.ink);
    let e = if tight || !b.text.is_empty() {
        field(t, col().gap(6.0).child(words).child(keys), true).py(8.0)
    } else {
        field(t, words, true).child(keys)
    };
    Some(e.role("status").label(label))
}

/// The same line where no other question took the place.
pub fn interrupted_alone(s: &State) -> Option<El> {
    let line = interrupted(s, true)?;
    let line = line
        .key("interrupted")
        .on_press(|s: &mut State, tx: &mut Tx| {
            tx.instant();
            s.go_on();
        });
    Some(col().pt(14.0).child(line.w(300.0)))
}

/// From → to, with the machines.
fn route(sheet: &Sheet, a: &Ask, room: f32) -> El {
    let s = sheet.s;
    let t = &s.t;
    let side = |slot: &str, who: &str, more: &str| {
        let machine =
            s.db.agent(who)
                .map(|a| a.machine.as_str())
                .unwrap_or("Unknown machine");
        row()
            .gap(10.0)
            .items_center()
            .min_w(0.0)
            .shrink()
            .child(badge_sized(s, who, 28.0))
            .child(
                col()
                    .min_w(0.0)
                    .shrink()
                    .child(sheet.text(slot, who, MEDIUM, t.ink))
                    .child(sheet.text(
                        &format!("{slot}-machine"),
                        &format!("{machine}{more}"),
                        META,
                        t.ink3,
                    )),
            )
    };
    // Two badges, the arrow and the gaps take 120.
    let (line, arrow) = if beside([(&a.from, MEDIUM), (&a.to, MEDIUM)], 120.0, room) {
        (row().gap(14.0).items_center(), &icons::RIGHT)
    } else {
        (col().gap(8.0).items_start(), &icons::ARROWDOWN)
    };
    line.mt(16.0)
        .child(side("giver", &a.from, ""))
        .child(ic(arrow, 16.0, t.ink3))
        .child(side("taker", &a.to, ", waiting"))
}

fn access(sheet: &Sheet, a: &Ask, standalone: bool, tight: bool) -> El {
    let s = sheet.s;
    let t = &s.t;
    let now = s.access_of(a);
    if s.in_browser(a) {
        let time = format!("{} asked for, then it ends by itself", access_label(now));
        let e = sheet.text("access", &time, BODY, t.ink);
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
        .child(segments(t, "Access time", parts))
        .child(sheet.text("access", &note, META, t.ink3));
    if standalone { e.mt(12.0) } else { e }
}

fn facts(sheet: &Sheet, a: &Ask, room: f32, all: bool) -> Option<El> {
    let s = sheet.s;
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
        let (name, what) = (MONO.lh(20.0), META_M.lh(20.0));
        let first = if beside([(&a.key, name), (scope, what)], 112.0, room) {
            row().gap(10.0).items_center()
        } else {
            col()
        };
        let key = col()
            .child(
                first
                    .child(sheet.text("key", &a.key, name, t.ink))
                    .child(sheet.text("scope", scope, what, t.ink2)),
            )
            .child(sheet.text(
                "value",
                &format!("{} {}", a.to, zack_proto::receives(1)),
                META,
                t.ink3,
            ));
        rows.push(("Key", key));
        rows.push(("Access", access(sheet, a, false, room < TIGHT)));
    }
    if all {
        rows.extend(stand(sheet, a));
    }
    (!rows.is_empty()).then(|| table(t, rows))
}
/// What the agent did and what comes next.
fn stand(sheet: &Sheet, a: &Ask) -> Vec<(&'static str, El)> {
    let Some(x) = sheet.s.db.issue(&a.issue).and_then(|i| i.stand.as_ref()) else {
        return vec![];
    };
    [("Done", &x.done), ("Next", &x.next)]
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(k, text)| (k, sheet.text(k, text, BODY, sheet.s.t.ink)))
        .collect()
}
/// The same two in a low window, below the answers.
fn progress(sheet: &Sheet, a: &Ask) -> Option<El> {
    let rows = stand(sheet, a);
    (!rows.is_empty()).then(|| table(&sheet.s.t, rows))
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
                    .child(txt(k, BODY, t.ink3)),
            );
            let e = e.child(v.grow(1.0).min_w(0.0).shrink());
            if n > 0 {
                e.border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            } else {
                e
            }
        }))
}

/// How high an answer is at least, and the space to the next.
fn step(fit: Fit) -> (f32, f32) {
    if fit.short { (32.0, 4.0) } else { (40.0, 6.0) }
}

/// Label left and note right. If they do not fit, the note moves under the label.
fn pair(
    sheet: &Sheet,
    slot: &str,
    label: (&str, TextStyle, Color),
    note: (&str, TextStyle, Color),
    room: f32,
) -> El {
    let text = |slot: &str, x: (&str, TextStyle, Color)| sheet.text(slot, x.0, x.1, x.2);
    let left = text(slot, label);
    let right = (!note.0.is_empty()).then(|| text(&format!("{slot}-note"), note));
    if right.is_some() && beside([(label.0, label.1), (note.0, note.1)], 10.0, room) {
        row().items_center().child(left).child(gap())
    } else {
        col().py(PAD).child(left)
    }
    .children(right)
    .grow(1.0)
    .min_w(0.0)
    .shrink()
}

/// Why the answers of this question are not offered here.
fn unread(s: &State, a: &Ask) -> Option<&'static str> {
    let why = if s.hides(a) { HIDDEN } else { TOO_SMALL };
    s.cut(a).then_some(why)
}
/// One answer as it stands on the card.
struct Answer {
    label: String,
    note: String,
    filled: bool,
    /// Nothing is picked yet, so it does nothing.
    dim: bool,
}
fn answers(s: &State, a: &Ask) -> Vec<Answer> {
    let cut = s.cut(a);
    let picked = a.keys.iter().filter(|k| k.on).count();
    let time = access_label(s.access_of(a));
    let all = s.offered(a).into_iter().enumerate().map(|(n, o)| {
        let first = n == 0 && !cut;
        let (label, note) = if cut {
            (o.label, String::new())
        } else if first && s.in_browser(a) {
            (
                "Release in browser".into(),
                "Opens the decision page".into(),
            )
        } else if a.kind == AskKind::Keys {
            let starts = format!("{} starts now", a.from);
            match (n, picked) {
                (0, 0) => ("Select a key".into(), String::new()),
                (0, 1) => (format!("Approve 1 key for {time}"), starts),
                (0, k) => (format!("Approve {k} keys for {time}"), starts),
                _ => (o.label, format!("{} stays blocked", s.db.called(&a.issue))),
            }
        } else if first && a.kind == AskKind::Handoff && !a.key.is_empty() {
            // The recommended answer repeats the time picked above, so Enter holds no surprise.
            (format!("{} for {time}", o.label), o.note)
        } else {
            (o.label, o.note)
        };
        // Measured and read out as it is drawn.
        Answer {
            label: spelled(&label).into(),
            note: spelled(&note).into(),
            filled: n == 0 && (cut || a.kind != AskKind::Multi),
            dim: first && a.kind == AskKind::Keys && !s.in_browser(a) && picked == 0,
        }
    });
    all.collect()
}

/// One answer: key cap, label, consequence.
fn option(sheet: &Sheet, n: usize, a: &Answer, fit: Fit, act: Act) -> El {
    let s = sheet.s;
    let t = &s.t;
    let mut e = row()
        .min_h(step(fit).0)
        .pl(11.0)
        .pr(13.0)
        .gap(10.0)
        .items_center()
        .radius(8.0);
    let (ink, sub) = if a.filled {
        (t.on, t.on2)
    } else {
        (t.ink, t.ink3)
    };
    e = if a.filled {
        e.pr(10.0)
            .fill(t.accent.solid)
            .hover_fill(t.accent.hover)
            .held(t.accent.solid)
    } else {
        e.fill(t.control)
            .border(1.0, t.line2)
            .hover_fill(t.hover)
            .held(t.pressed)
    };
    e = e
        .child(cap(t, Cap::T(&(n + 1).to_string()), a.filled))
        .child(pair(
            sheet,
            &format!("option-{n}"),
            (&a.label, MEDIUM, ink),
            (&a.note, if a.filled { META_M } else { META }, sub),
            fit.room - OPTION,
        ));
    if a.filled && !s.unread() {
        e = e.child(cap(t, Cap::I(&icons::REPLY), true));
    }
    let name = if a.note.is_empty() {
        a.label.clone()
    } else {
        format!("{}. {}", a.label, a.note)
    };
    let e = if a.dim { e.opacity(0.45) } else { e };
    focusable(
        e.key(format!("option-{}", n + 1))
            .role("button")
            .label(name)
            .on_press(on(act)),
        t,
    )
}
fn options(sheet: &Sheet, a: &Ask, fit: Fit) -> El {
    let s = sheet.s;
    let why = unread(s, a);
    let all = answers(s, a).into_iter().enumerate();
    col()
        .mt(18.0)
        .gap(step(fit).1)
        .children(why.map(|x| para(x, CONTEXT, s.t.ink2).wrap_anywhere()))
        .children(all.map(|(n, x)| option(sheet, n, &x, fit, Act::Choose(a.id.clone(), n))))
}

fn keys(sheet: &Sheet, a: &Ask, room: f32) -> El {
    let s = sheet.s;
    let t = &s.t;
    col()
        .mt(18.0)
        .radius(8.0)
        .border(1.0, t.line)
        .children(a.keys.iter().enumerate().map(|(n, k)| {
            let mut e = row().min_h(40.0).px(12.0).gap(10.0).items_center();
            if n > 0 {
                e = e.border_sides([1.0, 0.0, 0.0, 0.0], t.line);
            }
            // All keys of a request are released together, so there is nothing to tick.
            let whole = s.in_browser(a);
            let e = if whole { e } else { e.child(checkbox(t, k.on)) };
            let e = e.child(pair(
                sheet,
                &format!("key-{n}"),
                (&k.name, MONO, t.ink),
                (&k.right, META, t.ink3),
                room - 54.0,
            ));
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

fn ticks(sheet: &Sheet, a: &Ask, fit: Fit) -> El {
    let s = sheet.s;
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
                .held(t.pressed);
            e = if o.on {
                e.fill(t.accent.tint).border(1.0, t.accent.mark)
            } else {
                e.fill(t.control).border(1.0, t.line2).hover_fill(t.hover)
            };
            let e = e
                .child(cap(t, Cap::T(&(n + 1).to_string()), false))
                .child(checkbox(t, o.on))
                .child(pair(
                    sheet,
                    &format!("option-{n}"),
                    (&o.label, MEDIUM, t.ink),
                    (&o.note, META, t.ink3),
                    fit.room - TICKS,
                ));
            let e = e
                .key(format!("option-{}", n + 1))
                .role("checkbox")
                .checked(o.on)
                .label(format!("{}, {}", o.label, o.note));
            focusable(e.on_press(on(Act::Tick(a.id.clone(), n))), t)
        }))
}
fn confirm(s: &State, a: &Ask, room: f32) -> El {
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
        // They stand above in full. A name that does not fit is not repeated here.
        let names = format!("Confirm {}", on_.join(", "));
        if beside([(&names, MEDIUM), ("", MEDIUM)], 60.0, room) {
            names
        } else {
            format!("Confirm {} answers", on_.len())
        }
    };
    let b = button(
        t,
        Kind::Primary,
        None,
        &label,
        // Until all of it was in sight, Enter reads on.
        if s.unread() { "" } else { "ret" },
        Act::Choose(a.id.clone(), 0),
    )
    .h(36.0)
    .px(14.0)
    .radius(8.0);
    row()
        .mt(12.0)
        .child(if on_.is_empty() { b.opacity(0.45) } else { b })
        .child(el())
}
