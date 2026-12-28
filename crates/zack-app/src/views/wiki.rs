//! Wiki & Memory: page tree, the page you write in, its facts and backlinks, its versions.
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::wiki::{Choice, Do, History, Pop, TITLE, field_key, row_key};
use crate::state::{Act, State};
use rune::{Cx, El, GrowthSpec, ScrollSpec, Side, col, el, row, text_input};
use std::borrow::Cow;

#[path = "wiki_block.rs"]
mod block;

/// What the shortcut list says about writing.
#[cfg(target_os = "macos")]
macro_rules! cmd {
    ($k:literal) => {
        concat!("Cmd ", $k)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! cmd {
    ($k:literal) => {
        concat!("Ctrl ", $k)
    };
}
pub const KEYS: [(&str, &[(&str, &str)]); 2] = [
    (
        "Writing",
        &[
            ("Insert a block", "/"),
            ("Link a page or issue", "[["),
            ("Bold", cmd!("B")),
            ("Italic", cmd!("I")),
            ("Code", cmd!("E")),
            ("Undo", cmd!("Z")),
        ],
    ),
    (
        "Blocks",
        &[
            ("Nest, unnest", "Tab"),
            ("Tick a to-do", cmd!("Enter")),
            ("Select the block", "Esc"),
            ("Select more blocks", "Shift ↑ ↓"),
            ("Move up or down", "Alt ↑ ↓"),
            ("Duplicate", cmd!("D")),
        ],
    ),
];

fn act(a: Do) -> Act {
    Act::Wiki(a)
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let Some(p) = s.db.page(&s.page) else {
        let new = button(
            t,
            Kind::Secondary,
            Some(&icons::PLUS),
            "New page",
            "",
            act(Do::New(None)),
        );
        let none = empty(
            t,
            "No pages yet",
            "Decisions and facts your agents write down appear here.",
            Some(new),
        );
        return col()
            .grow(1.0)
            .child(header(t, "Wiki", vec![], vec![]))
            .child(none);
    };
    let mut top = head(t)
        .child(txt("Wiki", BODY, t.ink3))
        .child(txt("/", BODY, t.ink3));
    if let Some(q) = p.parent.as_ref().and_then(|q| s.db.page(q)) {
        top = top
            .child(link(t, &q.name, t.ink2, Act::OpenPage(q.id.clone())))
            .child(txt("/", BODY, t.ink3));
    }
    let (words, more) = status(s, p);
    top = top
        .child(cut(name(s, p), BOLD, t.ink).role("heading"))
        .child(gap())
        .child(cut(words, BODY, t.ink3).role("status").mr(6.0));
    if let Some((label, a)) = more {
        top = top.child(ghost(t, label, t.ink, act(a)));
    }
    let open = s.wiki.history.is_some();
    let ink = if open { t.ink } else { t.ink2 };
    top = top.child(ghost(t, "History", ink, act(Do::History)));
    let n = p.back.len();
    if n > 0 {
        let l = if n == 1 {
            "1 backlink".into()
        } else {
            format!("{n} backlinks")
        };
        top = top.child(ghost(t, &l, t.ink2, Act::Jump("back")));
    }
    let version = s.wiki.history.as_ref().and_then(|h| h.shown.as_ref());
    let page = match version {
        Some(_) => version_page(s),
        None => page(s, p),
    };
    let mut body = row()
        .grow(1.0)
        .min_h(0.0)
        .child(tree(s))
        .child(page.grow(1.0).min_w(0.0));
    if let Some(h) = &s.wiki.history {
        body = body.child(history(s, h));
    }
    let mut e = col().grow(1.0).min_h(0.0).child(top).child(body);
    if let Some(menu) = popup(s, cx) {
        e = e.child(menu);
    }
    e.on_paste_content(|s: &mut State, c, tx| {
        s.wiki_paste(c, tx);
    })
}

/// The title as it is being written.
fn name(s: &State, p: &Page) -> String {
    let open = s.wiki.page == p.id;
    let title = if open {
        s.wiki.title.text.trim()
    } else {
        &p.name
    };
    if title.is_empty() { "Untitled" } else { title }.into()
}

/// Where the text is right now, and what can be done about it.
fn status(s: &State, p: &Page) -> (String, Option<(&'static str, Do)>) {
    if s.disputed() {
        return ("Two versions, choose one".into(), None);
    }
    if let Some(why) = s.kept().and_then(|k| k.why.as_ref()) {
        let why = why.trim_end_matches('.');
        let label = if s.needs_proof() {
            "Add evidence"
        } else {
            "Try again"
        };
        return (format!("Not saved. {why}"), Some((label, Do::Again)));
    }
    let waits = s.live.is_some() && s.queued > 0;
    if s.offline && (waits || s.wiki_unsaved()) {
        return ("Saved here until you are online".into(), None);
    }
    if waits || s.wiki_unsaved() {
        return ("Saving…".into(), None);
    }
    (format!("Edited by {}", p.editor), None)
}

/// A page on its way through the tree.
#[derive(Clone)]
struct Moved(String);

fn tree(s: &State) -> El {
    let t = &s.t;
    fn below<'a>(
        s: &'a State,
        parent: Option<&str>,
        depth: usize,
        out: &mut Vec<(&'a Page, usize)>,
    ) {
        for p in s.db.pages.iter().filter(|p| p.parent.as_deref() == parent) {
            out.push((p, depth));
            if depth < 32 {
                below(s, Some(&p.id), depth + 1, out);
            }
        }
    }
    let mut pages = vec![];
    below(s, None, 0, &mut pages);
    let list = pages.into_iter().map(|(p, depth)| {
        let cur = p.id == s.page;
        let over = s.wiki.nest.as_ref() == Some(&p.id);
        let mut e = row()
            .h(30.0)
            .mb(1.0)
            .pl(8.0 + 18.0 * depth.min(6) as f32)
            .pr(2.0)
            .gap(9.0)
            .items_center()
            .radius(6.0)
            .hover_group();
        e = if cur || over {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover)
        };
        if over {
            e = e.outline(1.0, 0.0, t.accent.mark);
        }
        let c = if cur { t.ink } else { t.ink2 };
        let e = e
            .child(ic(&icons::PAGE, 14.0, if cur { t.ink } else { t.ink3 }))
            .child(cut(name(s, p), BODY, c).grow(1.0));
        let id = p.remote.as_ref().map(|r| &r.id);
        let e = if id.is_some_and(|id| s.wiki.kept.contains_key(id)) {
            e.child(dot(6.0, t.needs.glyph).role("image").label("Not saved"))
        } else {
            e
        };
        let menu = icon_button(
            t,
            &icons::MORE,
            &format!("Actions for {}", p.name),
            act(Do::Menu(p.id.clone())),
        );
        let e = e.child(
            menu.group_opacity(if cur { 1.0 } else { 0.0 }, 1.0)
                .group_focus_within(format!("page-{}", p.id)),
        );
        let e = e
            .key(format!("page-{}", p.id))
            .role("treeitem")
            .label(name(s, p))
            .checked(cur);
        let (to, id, menu) = (p.id.clone(), p.id.clone(), p.id.clone());
        let e = e
            .on_press(on(Act::OpenPage(p.id.clone())))
            .on_secondary_press(move |s: &mut State, _, tx| {
                s.pointer = true;
                s.run(act(Do::Menu(menu.clone())), tx);
            })
            .drag_payload(Moved(p.id.clone()))
            .on_payload_hover(move |s: &mut State, h, _| {
                if h.downcast_ref::<Moved>().is_none() {
                    return;
                }
                if !h.left() {
                    s.wiki.nest = Some(id.clone());
                } else if s.wiki.nest.as_ref() == Some(&id) {
                    s.wiki.nest = None;
                }
            })
            .on_payload_drop_as::<State, Moved>(move |s, m, _, tx| {
                s.wiki.nest = None;
                s.pointer = true;
                s.run(act(Do::Move(m.0.clone(), Some(to.clone()))), tx);
            });
        focusable(e, t)
    });
    let new = row()
        .h(30.0)
        .px(8.0)
        .gap(9.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(ic(&icons::PLUS, 14.0, t.ink3))
        .child(txt("New page", BODY, t.ink3))
        .key("new-page")
        .role("button")
        .label("New page")
        .on_press(on(act(Do::New(None))));
    // What is dropped below the list goes to the top level.
    let top = s.wiki.nest.as_deref() == Some("");
    let mut rest = col().grow(1.0).min_h(40.0).key("tree-top");
    if top {
        rest = rest.child(el().h(2.0).w_full().fill(t.accent.mark));
    }
    let rest = rest
        .on_payload_hover(|s: &mut State, h, _| {
            if h.downcast_ref::<Moved>().is_none() {
                return;
            }
            if !h.left() {
                s.wiki.nest = Some(String::new());
            } else if s.wiki.nest.as_deref() == Some("") {
                s.wiki.nest = None;
            }
        })
        .on_payload_drop_as::<State, Moved>(|s, m, _, tx| {
            s.wiki.nest = None;
            s.pointer = true;
            s.run(act(Do::Move(m.0.clone(), None)), tx);
        });
    pane("tree")
        .w(220.0)
        .padding(8.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .role("tree")
        .label("Pages")
        .children(list)
        .child(focusable(new, t))
        .child(rest)
}

/// The reading column. Rows are as wide as the window, so a drag finds them beside the text too.
fn column(e: El) -> El {
    row().w_full().justify_center().child(
        col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .max_w(680.0)
            .px(32.0)
            .child(e),
    )
}

fn page(s: &State, p: &Page) -> El {
    let n = s.wiki.ed.doc.blocks.len();
    let rows =
        col()
            .growth(GrowthSpec::default())
            .w_full()
            .virtual_rows(n + 2, 37.0, page_key, page_row);
    col()
        .key(format!("doc-{}", s.wiki.opened))
        .min_h(0.0)
        .role("document")
        .label(name(s, p))
        .scroll(ScrollSpec::default())
        .child(rows)
}

fn page_key(s: &State, i: usize) -> Cow<'_, str> {
    match i.checked_sub(1).map(|i| s.wiki.ed.doc.blocks.get(i)) {
        None => "doc-head".into(),
        Some(None) => "doc-end".into(),
        Some(Some(b)) => row_key(b.id).into(),
    }
}
fn page_row(s: &State, i: usize) -> El {
    match i.checked_sub(1).map(|i| s.wiki.ed.doc.blocks.get(i)) {
        None => title(s),
        Some(Some(b)) => block::row(s, b, i - 1),
        Some(None) => end(s),
    }
}

fn title(s: &State) -> El {
    let t = &s.t;
    let input = text_input(&s.wiki.title, PAGE)
        .key(TITLE)
        .label("Page title")
        .color(t.ink)
        .placeholder("Untitled", t.ink3)
        .wrap()
        .on_edit(|s: &mut State| &mut s.wiki.title)
        .on_input_change(|s: &mut State, tx| s.wiki_titled(tx));
    let mut e = col().pt(36.0).pb(20.0).child(input.w_full());
    if let Some(theirs) = &s.wiki.their_title {
        let pick = |p| act(Do::SettleTitle(p));
        let who = s.db.page(&s.page).map(|p| p.editor.clone());
        let text = format!("{} named it", who.unwrap_or_default());
        e = e.child(block::choice(
            s,
            &text,
            para(theirs, LEAD, t.ink),
            pick,
            false,
        ));
    }
    let facts = s.db.page(&s.page).map_or(&[][..], |p| &p.facts);
    let valid = facts.iter().filter(|f| f.superseded.is_none()).count();
    let one = if valid == 1 { "fact" } else { "facts" };
    let note = if facts.is_empty() {
        txt("No facts recorded yet", META, t.ink3)
    } else {
        let words = format!("Based on {valid} current {one} · Linked to timeline");
        txt(words, META, t.ink3)
            .cursor(rune::Cursor::Pointer)
            .on_press(on(Act::Jump("facts")))
    };
    column(e.child(row().mt(4.0).child(note)))
}

/// Below the last block: room to go on writing, then facts and backlinks.
fn end(s: &State) -> El {
    let t = &s.t;
    let Some(p) = s.db.page(&s.page) else {
        return el();
    };
    let n = s.wiki.ed.doc.blocks.len();
    let room = el()
        .key("doc-room")
        .h(48.0)
        .w_full()
        .cursor(rune::Cursor::Text)
        .on_press(on(act(Do::End)));
    let mut e = col().pb(80.0);
    if s.wiki.gap == Some(n) {
        e = e.child(block::mark(t));
    }
    let mut e = e
        .children(block::dispute(s, None))
        .child(block::target(room, n));
    let mut facts: Vec<&Fact> = p.facts.iter().collect();
    facts.sort_by_key(|f| std::cmp::Reverse(date_key(&f.date)));
    let old = facts.iter().filter(|f| f.superseded.is_some()).count();
    let valid = facts.len() - old;
    if !facts.is_empty() {
        let mut head = row()
            .py(8.0)
            .min_h(36.0)
            .gap(10.0)
            .items_center()
            .border_sides([1.0, 0.0, 0.0, 0.0], t.line2)
            .child(ic(
                if s.facts { &icons::DOWN } else { &icons::CHEV },
                14.0,
                t.ink3,
            ))
            .child(txt("Timeline and facts", MEDIUM, t.ink2));
        let count = if old > 0 {
            format!("{valid} current, {old} superseded")
        } else {
            format!("{valid} current")
        };
        head = head.child(txt(&count, num(BODY), t.ink3));
        let head = head
            .role("button")
            .label(format!("Timeline and facts, {count}"))
            .expanded(s.facts);
        let mut all = col()
            .key("facts")
            .mt(36.0)
            .child(focusable(head.on_press(on(Act::Facts)), t));
        if s.facts {
            all = all.children(facts.into_iter().map(|f| fact(s, f)));
        }
        e = e.child(all);
    }
    if !p.back.is_empty() {
        let list = p.back.iter().filter_map(|b| s.db.page(b)).map(|b| {
            let x = row()
                .h(32.0)
                .mx(-8.0)
                .px(8.0)
                .gap(8.0)
                .items_center()
                .radius(6.0)
                .hover_fill(t.hover);
            let x = x
                .child(ic(&icons::PAGE, 14.0, t.ink3))
                .child(cut(&b.name, BODY, t.ink));
            focusable(
                x.role("button")
                    .label(&*b.name)
                    .on_press(on(Act::OpenPage(b.id.clone()))),
                t,
            )
        });
        e = e.child(
            col()
                .key("back")
                .mt(20.0)
                .pt(16.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .child(txt("Linked from", BOLD, t.ink).mb(8.0).role("heading"))
                .children(list),
        );
    }
    column(e)
}

fn fact(s: &State, f: &Fact) -> El {
    let t = &s.t;
    let old = f.superseded.is_some();
    let mut words = para(&f.text, BODY, if old { t.ink3 } else { t.ink });
    if old {
        words = words.strike(0, f.text.len(), None);
    }
    let mut middle = row().grow(1.0).w(0.0).min_w(0.0).gap(6.0).child(words);
    if let Some(d) = &f.superseded {
        middle = middle.child(txt(format!("· Superseded {d}"), META.lh(20.0), t.ink2));
    }
    row()
        .py(9.0)
        .gap(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(txt(&f.date, num(BODY), t.ink3).w(56.0))
        .child(middle)
        .child(txt(&f.source, META.lh(20.0), t.ink3))
}

fn history(s: &State, h: &History) -> El {
    let t = &s.t;
    let last = h.list.len();
    let list = h.list.iter().enumerate().map(|(n, v)| {
        let cur = h.shown.as_ref().is_some_and(|x| x.0 == n);
        let mut e = col().px(10.0).py(8.0).radius(6.0).mb(1.0);
        e = if cur {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover)
        };
        let head = row()
            .gap(8.0)
            .items_center()
            .child(cut(&v.who, MEDIUM, t.ink).grow(1.0))
            .child(txt(&v.at, num(META), t.ink3));
        let what = if n == 0 {
            format!("Now · {}", v.what)
        } else {
            v.what.clone()
        };
        let what = what.trim_end_matches(" · ").to_string();
        let show = Do::Version((!cur).then_some(n));
        let e = e
            .child(head)
            .child(cut(&what, META, t.ink3))
            .key(format!("version-{}", v.rev))
            .role("option")
            .checked(cur)
            .label(format!("{}, {}, {what}", v.who, v.at))
            .on_press(on(act(show)));
        focusable(e, t)
    });
    let foot = if let Some(e) = &h.problem {
        Some(para(e, META, t.ink3).px(10.0).py(8.0))
    } else if h.waiting {
        Some(txt("Loading…", META, t.ink3).px(10.0).py(8.0))
    } else if h.cursor.is_some() {
        Some(ghost(t, "Show older versions", t.ink2, act(Do::More)))
    } else if last == 0 {
        Some(txt("No versions yet", META, t.ink3).px(10.0).py(8.0))
    } else {
        None
    };
    pane("history")
        .w(248.0)
        .padding(8.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.line)
        .role("listbox")
        .label("Versions")
        .child(
            row()
                .h(30.0)
                .px(10.0)
                .items_center()
                .child(txt("Versions", BOLD, t.ink).grow(1.0))
                .child(icon_button(t, &icons::X, "Close history", act(Do::History))),
        )
        .children(list)
        .children(foot)
}

/// One earlier version to read. What it brought is marked.
fn version_page(s: &State) -> El {
    let t = &s.t;
    let shown = s
        .wiki
        .history
        .as_ref()
        .and_then(|h| Some((h, h.shown.as_ref()?)));
    let Some((h, (n, doc, _))) = shown else {
        return el();
    };
    let Some(v) = h.list.get(*n) else { return el() };
    let mut bar = row()
        .h(44.0)
        .px(16.0)
        .gap(8.0)
        .items_center()
        .fill(t.plate)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(cut(format!("{} · {}", v.who, v.at), MEDIUM, t.ink2).grow(1.0))
        .child(ghost(t, "Back to the page", t.ink2, act(Do::Version(None))));
    if *n > 0 {
        let a = act(Do::Restore(*n));
        bar = bar.child(button(
            t,
            Kind::Secondary,
            None,
            "Restore this version",
            "",
            a,
        ));
    }
    let count = doc.blocks.len() + 1;
    let build = |s: &State, i: usize| {
        let shown = s
            .wiki
            .history
            .as_ref()
            .and_then(|h| Some((h, h.shown.as_ref()?)));
        let Some((h, (n, doc, new))) = shown else {
            return el();
        };
        match i.checked_sub(1) {
            None => {
                let title = h.list.get(*n).map(|v| v.title.clone()).unwrap_or_default();
                column(col().pt(36.0).pb(20.0).child(para(title, PAGE, s.t.ink)))
            }
            Some(i) => doc.blocks.get(i).map_or_else(el, |b| {
                let prev = i.checked_sub(1).and_then(|i| doc.blocks.get(i));
                block::still(s, b, prev, new.contains(&i))
            }),
        }
    };
    let rows = col()
        .growth(GrowthSpec::default())
        .w_full()
        .virtual_rows::<State>(count, 37.0, |_, i| format!("old-{i}").into(), build);
    let list = col()
        .key(format!("version-page-{}", v.rev))
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows)
        .child(el().h(80.0));
    col().min_h(0.0).child(bar).child(list)
}

/// The menu at the caret for `/` and `[[`.
fn popup(s: &State, cx: &mut Cx<State>) -> Option<El> {
    let t = &s.t;
    let p = s.wiki.popup.as_ref()?;
    let at = cx.caret(&field_key(p.spot))?;
    let rows = s
        .wiki_choices()
        .into_iter()
        .enumerate()
        .map(|(n, (text, hint, c))| {
            let mut e = row().h(32.0).px(10.0).gap(10.0).items_center().radius(6.0);
            e = if n == p.sel {
                e.fill(t.selected)
            } else {
                e.hover_fill(t.hover)
            };
            match &c {
                Choice::Page(_) => e = e.child(ic(&icons::PAGE, 14.0, t.ink3)),
                Choice::Create(_) => e = e.child(ic(&icons::PLUS, 14.0, t.ink3)),
                Choice::Issue(id) => {
                    if let Some(i) = s.db.issue(id) {
                        e = e.child(issue_ring(t, i));
                    }
                }
                _ => {}
            }
            let hint = match p.kind {
                Pop::Block => txt(hint, MONO, t.ink3),
                Pop::Link => cut(hint, num(META), t.ink3).max_w(110.0),
            };
            e.child(cut(&text, BODY, t.ink).grow(1.0))
                .child(hint)
                .key(format!("choice-{n}"))
                .role("option")
                .label(text)
                .checked(n == p.sel)
                .preserve_focus_on_press(true)
                .on_press(on(act(Do::Pop(n))))
        });
    let list = pane("choices")
        .max_h(300.0)
        .padding(6.0)
        .role("listbox")
        .label(match p.kind {
            Pop::Block => "Insert",
            Pop::Link => "Link to",
        })
        .children(rows);
    Some(
        overlay(t, col().w(300.0).child(list))
            .key("caret-menu")
            .anchored_rect(at, Side::Bottom, rune::Align::Start, 6.0)
            .paint_order(30),
    )
}
