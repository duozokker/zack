//! Wiki & Memory: page tree, the page you write in, its facts and backlinks, its versions.
use super::widgets::*;
use crate::document;
use crate::icons;
use crate::model::*;
use crate::state::wiki::{Choice, Do, History, Pop, TITLE, field_key, row_key};
use crate::state::{Act, State};
use crate::sync::{Kept, Text};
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
/// Text of a page. A word longer than its line goes on in the next one.
fn flow(s: impl Into<String>, style: rune::TextStyle, c: rune::Color) -> El {
    para(s, style, c).wrap_anywhere()
}

/// What stands side by side in the room there is. When it gets narrow one thing goes after the other:
/// first the page tree, then the list of versions.
#[derive(Clone, Copy)]
struct Fit {
    /// Width of the page tree, 0 without one.
    tree: f32,
    /// The list of versions has the panel for itself, and a version too.
    one: bool,
    /// Room for what is only convenient.
    wide: bool,
}
const TREE: f32 = 220.0;
const VERSIONS: f32 = 248.0;
/// Below this a page is no longer good to read.
const PAGE_MIN: f32 = 420.0;
impl Fit {
    fn new(s: &State, width: f32) -> Self {
        let history = s.wiki.history.is_some();
        let tree = match width {
            w if history && w < TREE + PAGE_MIN + VERSIONS => 0.0,
            w if w < TREE + PAGE_MIN => 150.0,
            _ => TREE,
        };
        Self {
            tree,
            one: history && width < PAGE_MIN + VERSIONS,
            wide: width >= TREE + PAGE_MIN,
        }
    }
}

/// `width` is what the panel has.
pub fn view(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let t = &s.t;
    let fit = Fit::new(s, width);
    if let Some(k) = s.lost() {
        let title = cut(&k.mine.title, BOLD, t.ink).role("heading");
        let top = head(t)
            .child(txt("Wiki", BODY, t.ink3).test_id("wiki-crumb"))
            .child(txt("/", BODY, t.ink3).test_id("crumb-slash"))
            .child(title.test_id("wiki-name"));
        let body = row()
            .grow(1.0)
            .min_h(0.0)
            .child(tree(s, fit.tree))
            .child(lost(s, k).grow(1.0).min_w(0.0));
        return col().grow(1.0).min_h(0.0).child(top).child(body);
    }
    let Some(p) = s.db.page(&s.page) else {
        let new = button(
            t,
            Kind::Secondary,
            Some(&icons::PLUS),
            "New page",
            "",
            act(Do::New(None)),
        );
        let new = new.test_id("wiki-first");
        let none = empty(
            t,
            "No pages yet",
            "Decisions and facts your agents write down appear here.",
            Some(new),
        );
        let mut body = row().grow(1.0).min_h(0.0);
        if !s.wiki.kept.is_empty() {
            body = body.child(tree(s, fit.tree));
        }
        return col()
            .grow(1.0)
            .child(header(t, "Wiki", vec![], vec![]))
            .child(body.child(none.grow(1.0).w(0.0).min_w(0.0)));
    };
    let mut top = head(t);
    if fit.wide {
        top = top
            .child(txt("Wiki", BODY, t.ink3).test_id("wiki-crumb"))
            .child(txt("/", BODY, t.ink3).test_id("crumb-slash"));
        if let Some(q) = p.parent.as_ref().and_then(|q| s.db.page(q)) {
            let parent = link(t, &q.name, t.ink2, Act::OpenPage(q.id.clone()));
            top = top
                .child(parent.test_id("wiki-parent"))
                .child(txt("/", BODY, t.ink3).test_id("crumb-slash"));
        }
    }
    let (words, more) = status(s, p);
    top = top
        .child(
            cut(name(s, p), BOLD, t.ink)
                .role("heading")
                .test_id("wiki-name"),
        )
        .child(gap())
        .child(
            cut(words, BODY, t.ink3)
                .role("status")
                .mr(6.0)
                .test_id("wiki-status"),
        );
    if let Some((label, a)) = more {
        top = top.child(ghost(t, label, t.ink, act(a)).test_id("wiki-action"));
    }
    let open = s.wiki.history.is_some();
    let ink = if open { t.ink } else { t.ink2 };
    top = top.child(ghost(t, "History", ink, act(Do::History)).test_id("wiki-history"));
    let n = p.back.len();
    if n > 0 && fit.wide {
        let l = if n == 1 {
            "1 backlink".into()
        } else {
            format!("{n} backlinks")
        };
        top = top.child(ghost(t, &l, t.ink2, Act::Jump("back")).test_id("wiki-backlinks"));
    }
    let version = s.wiki.history.as_ref().and_then(|h| h.shown.as_ref());
    let beside = s.wiki.history.is_some() && !fit.one;
    let room = width - fit.tree - if beside { VERSIONS } else { 0.0 };
    let mut body = row().grow(1.0).min_h(0.0);
    if fit.tree > 0.0 {
        body = body.child(tree(s, fit.tree));
    }
    if version.is_some() || !fit.one {
        let page = match version {
            Some(_) => version_page(s, fit),
            None => match s.changed_page() {
                Some(seen) => changed(s, p, seen),
                None => page(s, p, room),
            },
        };
        body = body.child(page.grow(1.0).min_w(0.0));
    }
    if let Some(h) = &s.wiki.history
        && (version.is_none() || !fit.one)
    {
        body = body.child(history(s, h, fit));
    }
    let mut e = col().grow(1.0).min_h(0.0).child(top).child(body);
    if let Some(menu) = popup(s, cx) {
        e = e.child(menu);
    }
    e
}

/// Own words whose page is gone, and what can be done with them.
fn lost(s: &State, k: &Kept) -> El {
    let t = &s.t;
    let blocks = |md: &str| document::Doc::parse(md).blocks;
    let own = document::added(&blocks(&k.base.md), &blocks(&k.mine.md));
    let renamed = k.base.title != k.mine.title;
    let why = k.why.as_deref().unwrap_or("This page is no longer there");
    let why = why.trim_end_matches('.');
    let mut say = format!("Not saved. {why}. ");
    say += if k.saving {
        "Your version is on its way as a new page."
    } else if own.is_empty() && !renamed {
        "You only took text out of it."
    } else {
        "This is what you wrote in it. Nobody else has it."
    };
    let mut keys = row().flex_wrap().gap(6.0).mt(16.0);
    let page = k.page.clone();
    if !k.saving {
        // An agent has to say what supports a page, and there is no field for it here.
        if !s.needs_proof() {
            let save = act(Do::SaveLost(page.clone()));
            keys = keys.child(
                button(t, Kind::Primary, None, "Save as a new page", "", save).test_id("lost-save"),
            );
        }
        let copy = act(Do::CopyLost(page.clone()));
        let copy = button(t, Kind::Secondary, None, "Copy", "", copy);
        keys = keys.child(copy.test_id("lost-copy"));
        let drop = act(Do::DropLost(page));
        let drop = button(t, Kind::Quiet, None, "Discard", "", drop);
        keys = keys.child(drop.test_id("lost-discard"));
    }
    let mut e = col()
        .pt(36.0)
        .pb(80.0)
        .child(flow(&k.mine.title, PAGE, t.ink).test_id("lost-title"))
        .child(
            para(say, BODY, t.ink2)
                .mt(8.0)
                .role("status")
                .test_id("lost-say"),
        )
        .child(keys);
    if renamed {
        e = e.child(titles(s, &k.base.title, &k.mine.title));
    }
    if !own.is_empty() {
        e = e.child(passage(s, &own).key("lost-words").mt(24.0));
    }
    pane("lost")
        .role("document")
        .label("Not saved")
        .child(column(e))
}
/// Blocks one below the other, to read.
fn passage(s: &State, blocks: &[document::Block]) -> El {
    col().children(blocks.iter().enumerate().map(|(n, b)| {
        let prev = n.checked_sub(1).and_then(|n| blocks.get(n));
        block::words(s, b, prev)
    }))
}
fn titles(s: &State, old: &str, new: &str) -> El {
    let t = &s.t;
    para(
        format!("The title was {old}, now it is {new}."),
        BODY,
        t.ink2,
    )
    .key("titles")
    .mt(24.0)
    .test_id("titles")
}

/// A page that was to be archived, when somebody had changed it: what is new in it, and what is gone.
fn changed(s: &State, p: &Page, seen: &Text) -> El {
    let t = &s.t;
    let blocks = |md: &str| document::Doc::parse(md).blocks;
    let (old, now) = (blocks(&seen.md), blocks(&p.md));
    let key = p.key().to_string();
    let anyway = act(Do::ArchiveAnyway(key.clone()));
    let keep = act(Do::KeepPage(key));
    let keys = row()
        .flex_wrap()
        .gap(6.0)
        .mt(16.0)
        .child(
            button(t, Kind::Primary, None, "Archive anyway", "", anyway).test_id("changed-anyway"),
        )
        .child(button(t, Kind::Secondary, None, "Keep the page", "", keep).test_id("changed-keep"));
    let say = "Somebody changed this page since you opened it. Archive anyway?";
    let mut e = col()
        .pt(36.0)
        .pb(80.0)
        .child(flow(&p.name, PAGE, t.ink).test_id("changed-title"))
        .child(
            para(say, BODY, t.ink2)
                .mt(8.0)
                .role("status")
                .test_id("changed-say"),
        )
        .child(keys);
    if seen.title != p.name {
        e = e.child(titles(s, &seen.title, &p.name));
    }
    let parts = [
        ("New in it", document::added(&old, &now)),
        ("No longer in it", document::added(&now, &old)),
    ];
    for (name, blocks) in parts.iter().filter(|x| !x.1.is_empty()) {
        let head = txt(*name, META_M, t.ink3).role("heading").mt(24.0).mb(4.0);
        let head = head.test_id("changed-part");
        e = e.child(head).child(passage(s, blocks));
    }
    pane("changed")
        .role("document")
        .label("Archive this page?")
        .child(column(e))
}

/// The title as it is being written.
fn name(s: &State, p: &Page) -> String {
    let open = s.wiki.page == p.key();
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

fn tree(s: &State, width: f32) -> El {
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
        let cur = p.id == s.page && s.lost().is_none();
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
            .child(cut(name(s, p), BODY, c).grow(1.0).test_id(".name"));
        let e = if s.wiki.kept.contains_key(p.key()) {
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
                .group_focus_within(format!("page-{}", p.id))
                .test_id(".menu"),
        );
        let e = e
            .key(format!("page-{}", p.id))
            .test_id("tree-page")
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
        .child(txt("New page", BODY, t.ink3).test_id(".label"))
        .test_id("tree-new")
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
    let waiting = s.not_saved();
    let waiting = (!waiting.is_empty()).then(|| {
        let rows = waiting.into_iter().map(|k| {
            let cur = s.lost().is_some_and(|l| l.page == k.page);
            let c = if cur { t.ink } else { t.ink2 };
            let mut e = row()
                .h(30.0)
                .mb(1.0)
                .px(8.0)
                .gap(9.0)
                .items_center()
                .radius(6.0);
            e = if cur {
                e.fill(t.selected)
            } else {
                e.hover_fill(t.hover)
            };
            let e = e
                .child(dot(6.0, t.needs.glyph).mx(4.0))
                .child(cut(&k.mine.title, BODY, c).grow(1.0).test_id(".name"))
                .test_id("not-saved-page")
                .key(format!("not-saved-{}", k.page))
                .role("button")
                .label(format!("{}, not saved", k.mine.title))
                .on_press(on(act(Do::Lost(k.page.clone()))));
            focusable(e, t)
        });
        col()
            .key("not-saved")
            .mb(12.0)
            .child(
                txt("Not saved", META_M, t.ink3)
                    .role("heading")
                    .px(8.0)
                    .mb(4.0)
                    .test_id("not-saved-head"),
            )
            .children(rows)
    });
    pane("tree")
        .w(width)
        .children(waiting)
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

/// `width` is what the page has beside the tree and the list of versions.
fn page(s: &State, p: &Page, width: f32) -> El {
    let column = width.min(680.0) - 64.0;
    let n = s.wiki.ed.doc.blocks.len();
    let rows = col().growth(GrowthSpec::default()).w_full().virtual_rows(
        n + 2,
        37.0,
        page_key,
        move |s, i| page_row(s, i, column),
    );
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
fn page_row(s: &State, i: usize, column: f32) -> El {
    match i.checked_sub(1).map(|i| s.wiki.ed.doc.blocks.get(i)) {
        None => title(s),
        Some(Some(b)) => block::row(s, b, i - 1, column),
        Some(None) => end(s),
    }
}

fn title(s: &State) -> El {
    let t = &s.t;
    let input = text_input(&s.wiki.title, PAGE)
        .key(TITLE)
        .test_id("wiki-title")
        .label("Page title")
        .color(t.ink)
        .placeholder("Untitled", t.ink3)
        .wrap_anywhere()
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
            flow(theirs, LEAD, t.ink),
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
    column(e.child(row().mt(4.0).child(note.test_id("page-note"))))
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
        .on_press(on(act(Do::End)))
        .test_id("doc-room");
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
            .child(txt("Timeline and facts", MEDIUM, t.ink2).test_id(".name"));
        let count = if old > 0 {
            format!("{valid} current, {old} superseded")
        } else {
            format!("{valid} current")
        };
        head = head.child(txt(&count, num(BODY), t.ink3).test_id(".count"));
        let head = head
            .role("button")
            .label(format!("Timeline and facts, {count}"))
            .expanded(s.facts)
            .test_id("facts-head");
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
                .child(cut(&b.name, BODY, t.ink))
                .test_id("backlink");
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
                .child(
                    txt("Linked from", BOLD, t.ink)
                        .mb(8.0)
                        .role("heading")
                        .test_id("linked-from"),
                )
                .children(list),
        );
    }
    column(e)
}

fn fact(s: &State, f: &Fact) -> El {
    let t = &s.t;
    let old = f.superseded.is_some();
    let mut words = flow(&f.text, BODY, if old { t.ink3 } else { t.ink });
    if old {
        words = words.strike(0, f.text.len(), None);
    }
    let words = words.test_id(".text");
    let mut middle = row().grow(1.0).w(0.0).min_w(0.0).gap(6.0).child(words);
    if let Some(d) = &f.superseded {
        let since = txt(format!("· Superseded {d}"), META.lh(20.0), t.ink2);
        middle = middle.child(since.test_id(".superseded"));
    }
    row()
        .py(9.0)
        .gap(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(txt(&f.date, num(BODY), t.ink3).w(56.0).test_id(".date"))
        .child(middle)
        .child(txt(&f.source, META.lh(20.0), t.ink3).test_id(".source"))
        .test_id("fact")
}

fn history(s: &State, h: &History, fit: Fit) -> El {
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
            .child(cut(&v.who, MEDIUM, t.ink).grow(1.0).test_id(".who"))
            .child(txt(&v.at, num(META), t.ink3).test_id(".at"));
        let what = if n == 0 {
            format!("Now · {}", v.what)
        } else {
            v.what.clone()
        };
        let what = what.trim_end_matches(" · ").to_string();
        let show = Do::Version((!cur).then_some(n));
        let e = e
            .child(head)
            .child(cut(&what, META, t.ink3).test_id(".what"))
            .test_id("version")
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
    let e = if fit.one {
        pane("history").grow(1.0)
    } else {
        let edge = [0.0, 0.0, 0.0, 1.0];
        pane("history").w(VERSIONS).border_sides(edge, t.line)
    };
    let foot = foot.map(|e| e.test_id("history-foot"));
    e.padding(8.0)
        .role("listbox")
        .label("Versions")
        .child(
            row()
                .h(30.0)
                .px(10.0)
                .items_center()
                .child(
                    txt("Versions", BOLD, t.ink)
                        .grow(1.0)
                        .test_id("history-title"),
                )
                .child(
                    icon_button(t, &icons::X, "Close history", act(Do::History))
                        .test_id("history-close"),
                ),
        )
        .children(list)
        .children(foot)
}

/// One earlier version to read. What it brought is marked.
fn version_page(s: &State, fit: Fit) -> El {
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
        .child(
            cut(format!("{} · {}", v.who, v.at), MEDIUM, t.ink2)
                .grow(1.0)
                .test_id("version-name"),
        )
        .child(
            ghost(
                t,
                // The list is what stood here before.
                if fit.one {
                    "All versions"
                } else {
                    "Back to the page"
                },
                t.ink2,
                act(Do::Version(None)),
            )
            .test_id("version-back"),
        );
    if *n > 0 {
        let a = act(Do::Restore(*n));
        bar = bar.child(
            button(t, Kind::Secondary, None, "Restore this version", "", a)
                .test_id("version-restore"),
        );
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
                let title = flow(title, PAGE, s.t.ink).test_id("version-title");
                column(col().pt(36.0).pb(20.0).child(title))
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
        .pb(80.0);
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
            e.child(cut(&text, BODY, t.ink).grow(1.0).test_id(".text"))
                .child(hint.test_id(".hint"))
                .test_id("choice")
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
