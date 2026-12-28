//! Inbox: open questions on the left, one full decision on the right.
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{ACCESS, Act, State, access_label};
use rune::{El, TextEdit, Tx, col, el, row, text_input};

/// Below this a line of the card no longer holds a label and its note side by side.
const TIGHT: f32 = 490.0;

pub fn view(s: &State, width: f32) -> El {
    // Room inside the card: the window less sidebar, list, page margin and card padding.
    let side = if s.mini { 52.0 } else { 220.0 };
    let tight = width - side - 10.0 - 341.0 - 64.0 - 50.0 < TIGHT;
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
    let ask = s.item.as_ref().and_then(|id| s.asked(id));
    let quiet = s
        .item
        .as_ref()
        .and_then(|id| d.quiet.iter().find(|q| q.id == *id));
    let body = match (ask, quiet) {
        (Some(a), _) => decision(s, a, tight),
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
    let body = motion::step(s.stepping.is_some() && s.stepping == s.item, body);
    let list = col()
        .key("inbox-side")
        .w(341.0)
        .min_h(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .child(title)
        .child(motion::still(list));
    let page = row().grow(1.0).min_h(0.0);
    page.child(list).child(
        scroll(&format!("card-{key}"))
            .fill(t.recess)
            .px(32.0)
            .pt(32.0)
            .pb(24.0)
            .items_center()
            .child(body),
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
        format!("{issue}, {}", s.db.name(from))
    };
    let e = e
        .held(t.pressed)
        .child(badge(s, from))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .w(0.0)
                .child(para(whole(s, q), style, ink))
                .child(cut(who, META.lh(20.0), t.ink3)),
        )
        .child(low20(txt(at, num(META).lh(20.0), t.ink3)));
    // Last and with a key, so the rest of the row keeps its place and its identity.
    let e = if cur { e.child(tick(t).key("tick")) } else { e };
    e.key(format!("item-{id}"))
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
                .child(txt(s.db.name(&q.from), MEDIUM, t.ink))
                .child(txt(at, num(BODY), t.ink3)),
        )
        .child(para(&q.q, QUESTION, t.ink).mt(14.0).mb(6.0))
        .child(para(&q.text, CONTEXT, t.ink2))
        .child(row().mt(16.0).child(issue_chip(s, &q.issue, true)));
    let b = |i, l: &str, k: &str, a| button(t, Kind::Quiet, Some(i), l, k, a);
    surface(s)
        .child(body)
        .child(footer(s).child(match q.receipt {
            Receipt::Key => b(&icons::KEY, "Open Vault", "", Act::OpenVault),
            Receipt::Undo if s.can_undo() => b(&icons::UNDO, "Undo", "Z", Act::Undo { sure: true }),
            _ => b(&icons::X, "Dismiss", "E", Act::Dismiss(q.id.clone())),
        }))
}

fn decision(s: &State, a: &Ask, tight: bool) -> El {
    let t = &s.t;
    let verb = match a.kind {
        AskKind::Handoff => "hands over",
        AskKind::Keys => "asks for keys",
        _ => "asks",
    };
    let ago = match a.at.as_str() {
        "" => verb.to_string(),
        "now" => format!("{verb}, just now"),
        at => format!("{verb}, {at} ago"),
    };
    let mut body = col()
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(badge(s, &a.from))
                .child(txt(s.db.name(&a.from), MEDIUM, t.ink))
                .child(txt(ago, num(BODY), t.ink3))
                .child(gap())
                .child(issue_chip(s, &a.issue, false)),
        )
        .child(
            s.watch(a, para(whole(s, &a.q), QUESTION, t.ink))
                .mt(14.0)
                .mb(6.0)
                .role("heading"),
        )
        .child(para(whole(s, &a.cx), CONTEXT, t.ink2));
    body = match a.kind {
        AskKind::Handoff => body
            .child(route(s, a))
            .child(facts(s, a, tight))
            .child(options(s, a, tight)),
        AskKind::Keys => body
            .child(keys(s, a))
            .child(access(s, a, true, tight))
            .child(options(s, a, tight)),
        AskKind::Single => body.child(options(s, a, tight)),
        AskKind::Multi => body.child(ticks(s, a, tight)).child(confirm(s, a)),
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
    let line = interrupted(s, tight).map(|e| {
        e.key("interrupted").on_press(|s: &mut State, tx: &mut Tx| {
            tx.instant();
            s.go_on();
            tx.focus_when_shown("reply", false);
        })
    });
    let input = line.unwrap_or_else(|| {
        field(t, input, focused).child(cap(t, Cap::T(if focused { "Enter" } else { "R" }), false))
    });
    body = body.child(input.mt(12.0));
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
        let words = format!("Unblocks {}", i.blocks.join(", "));
        foot = foot.child(low(txt(words, META, t.ink3)).pr(10.0));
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
fn route(s: &State, a: &Ask) -> El {
    let t = &s.t;
    let side = |who: &str, more: &str| {
        let machine =
            s.db.agent(who)
                .map(|a| a.machine.as_str())
                .unwrap_or("Unknown machine");
        row()
            .gap(10.0)
            .items_center()
            .min_w(0.0)
            .child(badge_sized(s, who, 28.0))
            .child(col().min_w(0.0).child(cut(who, MEDIUM, t.ink)).child(cut(
                format!("{machine}{more}"),
                META,
                t.ink3,
            )))
    };
    row()
        .mt(16.0)
        .gap(14.0)
        .items_center()
        .child(side(&a.from, ""))
        .child(ic(&icons::RIGHT, 16.0, t.ink3))
        .child(side(&a.to, ", waiting"))
}

fn access(s: &State, a: &Ask, standalone: bool, tight: bool) -> El {
    let t = &s.t;
    let now = s.access_of(a);
    if s.in_browser(a) {
        let time = format!("{} asked for, then it ends by itself", access_label(now));
        let e = txt(time, BODY, t.ink);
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
        .child(segment(t, "Access time", parts))
        .child(low(txt(note, META, t.ink3)));
    if standalone { e.mt(12.0) } else { e }
}

fn facts(s: &State, a: &Ask, tight: bool) -> El {
    let t = &s.t;
    let stand =
        s.db.issue(&a.issue)
            .and_then(|i| i.stand.clone())
            .unwrap_or_default();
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
            .child(first.child(txt(&a.key, MONO.lh(20.0), t.ink)).child(cut(
                scope,
                META_M.lh(20.0),
                t.ink2,
            )))
            .child(txt(
                format!("{} {}", a.to, zack_proto::receives(1)),
                META,
                t.ink3,
            ));
        rows.push(("Key", key));
        rows.push(("Access", access(s, a, false, tight)));
    }
    let line = |x: &str| para(x, BODY, t.ink);
    if !stand.done.is_empty() {
        rows.push(("Done", line(&stand.done)));
    }
    if !stand.next.is_empty() {
        rows.push(("Next", line(&stand.next)));
    }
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
            let e = e.child(v.grow(1.0).min_w(0.0));
            if n > 0 {
                e.border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            } else {
                e
            }
        }))
}

/// Label left and note right. In a tight card the note moves under the label, so neither is cut.
fn pair(label: El, note: El, tight: bool) -> El {
    if tight {
        col().py(8.0).child(label).child(note)
    } else {
        row()
            .items_center()
            .child(label)
            .child(gap())
            .child(low(note))
    }
    .grow(1.0)
    .min_w(0.0)
}

/// One answer: key cap, label, consequence.
fn option(
    s: &State,
    n: usize,
    [label, note]: [&str; 2],
    filled: bool,
    tight: bool,
    act: Act,
) -> El {
    let t = &s.t;
    let mut e = row()
        .min_h(40.0)
        .pl(11.0)
        .pr(13.0)
        .gap(10.0)
        .items_center()
        .radius(8.0);
    let (ink, sub) = if filled {
        (t.on, t.on2)
    } else {
        (t.ink, t.ink3)
    };
    e = if filled {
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
        .child(cap(t, Cap::T(&(n + 1).to_string()), filled))
        .child(if note.is_empty() {
            cut(label, MEDIUM, ink).grow(1.0)
        } else {
            let note = txt(note, if filled { META_M } else { META }, sub);
            pair(cut(label, MEDIUM, ink), note, tight)
        });
    if filled {
        e = e.child(cap(t, Cap::I(&icons::REPLY), true));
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
            .on_press(on(act)),
        t,
    )
}
fn options(s: &State, a: &Ask, tight: bool) -> El {
    let picked = a.keys.iter().filter(|k| k.on).count();
    let time = access_label(s.access_of(a));
    col()
        .mt(18.0)
        .gap(6.0)
        .children(a.opts.iter().enumerate().map(|(n, o)| {
            let act = Act::Choose(a.id.clone(), n);
            if n == 0 && s.in_browser(a) {
                let words = ["Release in browser", "Opens the decision page"];
                return option(s, 0, words, true, tight, act);
            }
            if a.kind == AskKind::Keys {
                let blocked = format!("{} stays blocked", a.issue);
                return match (n, picked) {
                    (0, 0) => option(s, 0, ["Select a key", ""], true, tight, act).opacity(0.45),
                    (0, 1) => option(
                        s,
                        0,
                        [
                            &format!("Approve 1 key for {time}"),
                            &format!("{} starts now", a.from),
                        ],
                        true,
                        tight,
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
                        tight,
                        act,
                    ),
                    _ => option(s, n, [&o.label, &blocked], false, tight, act),
                };
            }
            // The recommended answer repeats the time picked above, so Enter holds no surprise.
            if a.kind == AskKind::Handoff && n == 0 && !a.key.is_empty() {
                let label = format!("{} for {time}", o.label);
                return option(s, n, [&label, &o.note], true, tight, act);
            }
            option(s, n, [&o.label, &o.note], n == 0, tight, act)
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
            let e = if whole { e } else { e.child(checkbox(t, k.on)) };
            let e = e
                .child(cut(&k.name, MONO, t.ink))
                .child(gap())
                .child(txt(&k.right, META, t.ink3));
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

fn ticks(s: &State, a: &Ask, tight: bool) -> El {
    let t = &s.t;
    col()
        .mt(18.0)
        .gap(6.0)
        .children(a.opts.iter().enumerate().map(|(n, o)| {
            let mut e = row()
                .min_h(40.0)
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
                    cut(&o.label, MEDIUM, t.ink),
                    txt(&o.note, META, t.ink3),
                    tight,
                ));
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
    .radius(8.0);
    row()
        .mt(12.0)
        .child(if on_.is_empty() { b.opacity(0.45) } else { b })
        .child(el())
}
