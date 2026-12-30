//! Wiki & Memory: page tree, the page you write in, its facts and backlinks, its versions.
use super::adding;
use super::voice::mic;
use super::widgets::*;
use crate::actions::{self, On};
use crate::document;
use crate::icons;
use crate::model::*;
use crate::state::voice::Place;
use crate::state::wiki::{Choice, Do, History, Pop, TITLE, field_key, row_key};
use crate::state::{Act, State};
use crate::sync::{Kept, Text};
use crate::theme::Tokens;
use rune::{Cx, El, GrowthSpec, ScrollSpec, Side, col, el, row, text_input};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use zack_i18n::worded;

#[path = "wiki_block.rs"]
mod block;
#[path = "house.rs"]
mod house;

/// What the shortcut list says about writing.
pub const KEYS: [(&str, &[(&str, &str)]); 2] = [
    (
        "Writing",
        &[
            ("Insert a block", "/"),
            ("Link a page or issue", "[["),
            ("Bold", "cmd B"),
            ("Italic", "cmd I"),
            ("Code", "cmd E"),
            ("Undo", "cmd Z"),
        ],
    ),
    (
        "Block",
        &[
            ("Nest, unnest", "Tab"),
            ("Tick a to-do", "cmd ret"),
            ("Select the block", "Esc"),
            ("Select more blocks", "Shift ↑ ↓"),
            ("Move up or down", "Alt ↑ ↓"),
            ("Duplicate", "cmd D"),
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
/// Words somebody wrote elsewhere, with their marks as they look on a page.
pub(super) fn written(s: &State, text: &str) -> El {
    use crate::document::inline::{self, Style};
    let mut e = block::dress(s, flow(text, BODY, s.t.ink), None, text, BODY, None);
    let mut links = vec![];
    for m in inline::marks(text) {
        if matches!(m.style, Style::Link(_) | Style::Page(_) | Style::Issue(_)) {
            let words = if m.inner.is_empty() { m.all } else { m.inner };
            e = e.link(rune::Link::new(words, links.len().to_string()));
            links.push(m.style);
        }
    }
    if links.is_empty() {
        return e;
    }
    e.on_link(move |s: &mut State, n, tx| {
        s.pointer = true;
        if let Some(to) = n.parse().ok().and_then(|n: usize| links.get(n)) {
            s.open_link(to.clone(), tx);
        }
    })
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

/// `width` is what the panel has. Documents can be dropped anywhere on it.
pub fn view(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    adding::target(s, screen(s, cx, width), None)
}
fn screen(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let t = &s.t;
    let fit = Fit::new(s, width);
    if zack_proto::House::reserved(&s.page) && s.lost().is_none() {
        let top = head(t)
            .child(txt(t!("wiki.wiki"), BODY, t.ink3))
            .child(txt("/", BODY, t.ink3))
            .child(cut(t!("house.how_we_work"), BOLD, t.ink).role("heading"));
        let mut body = row().grow(1.0).min_h(0.0);
        if fit.tree > 0.0 {
            body = body.child(tree(s, fit.tree));
        }
        let body = body.child(house::page(s).grow(1.0).min_w(0.0));
        return col().grow(1.0).min_h(0.0).child(top).child(body);
    }
    if let Some(k) = s.lost() {
        let top = head(t)
            .child(txt(t!("wiki.wiki"), BODY, t.ink3))
            .child(txt("/", BODY, t.ink3))
            .child(cut(&k.mine.title, BOLD, t.ink).role("heading"));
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
            t!("wiki.new_page_2"),
            "",
            act(Do::New(None, false)),
        );
        let none = empty(
            t,
            t!("wiki.no_pages_yet"),
            t!("wiki.decisions_and_facts_your_agents"),
            Some(new),
        );
        let body = row().grow(1.0).min_h(0.0).child(tree(s, fit.tree));
        return col()
            .grow(1.0)
            .child(header(t, t!("wiki.wiki"), vec![], vec![]))
            .child(body.child(none.grow(1.0).w(0.0).min_w(0.0)));
    };
    let mut top = head(t);
    if fit.wide {
        top = top
            .child(txt(t!("wiki.wiki"), BODY, t.ink3))
            .child(txt("/", BODY, t.ink3));
        if let Some(q) = p.parent.as_ref().and_then(|q| s.db.page(q)) {
            top = top
                .child(link(t, &q.name, t.ink2, Act::OpenPage(q.id.clone())))
                .child(txt("/", BODY, t.ink3));
        }
    }
    let (words, more) = status(s, p);
    top = top
        .child(cut(name(s, p), BOLD, t.ink).role("heading"))
        .child(gap())
        .child(cut(words, BODY, t.ink3).role("status").mr(6.0));
    if let Some((label, a)) = more {
        top = top.child(button(t, Kind::Quiet, None, label, "", act(a)));
    }
    // It writes where the caret is.
    let writes = s.wiki.ed.focus.is_some() || s.speech.at() == Some(Place::Page);
    if writes && s.wiki.history.is_none() && s.changed_page().is_none() {
        top = top.children(mic(s, Place::Page));
    }
    let e = button(
        t,
        Kind::Quiet,
        Some(&icons::CLOCK),
        t!("wiki.history"),
        "",
        act(Do::History),
    );
    top = top.child(match s.wiki.history {
        Some(_) => e.fill(t.selected),
        None => e,
    });
    let n = p.back.len();
    if n > 0 && fit.wide {
        let l = tn!("wiki.backlinks", n);
        top = top.child(button(
            t,
            Kind::Quiet,
            Some(&icons::LINK),
            &l,
            "",
            Act::Jump("back"),
        ));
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
    if let Some(menu) = popup(s, cx).or_else(|| marks(s, cx)) {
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
    let why = k
        .why
        .as_deref()
        .unwrap_or(t!("wiki.this_page_is_no_longer"));
    let why = worded(why.trim_end_matches('.'));
    let mut say = t!("wiki.not_saved_4", why = why);
    say += if k.saving {
        t!("wiki.your_version_is_on_its")
    } else if own.is_empty() && !renamed {
        t!("wiki.you_only_took_text_out")
    } else {
        t!("wiki.this_is_what_you_wrote")
    };
    let mut keys = row().flex_wrap().gap(6.0).mt(16.0);
    let page = k.page.clone();
    if !k.saving {
        // An agent has to say what supports a page, and there is no field for it here.
        if !s.needs_proof() {
            let save = act(Do::SaveLost(page.clone()));
            keys = keys.child(button(
                t,
                Kind::Primary,
                None,
                t!("wiki.save_as_a_new_page"),
                "",
                save,
            ));
        }
        let copy = act(Do::CopyLost(page.clone()));
        keys = keys.child(button(t, Kind::Secondary, None, t!("inbox.copy"), "", copy));
        let drop = act(Do::DropLost(page));
        keys = keys.child(button(
            t,
            Kind::Quiet,
            None,
            t!("inspector.discard"),
            "",
            drop,
        ));
    }
    let mut e = col()
        .pt(36.0)
        .pb(80.0)
        .child(flow(&k.mine.title, PAGE, t.ink))
        .child(para(say, BODY, t.ink2).mt(8.0).role("status"))
        .child(keys);
    if renamed {
        e = e.child(titles(s, &k.base.title, &k.mine.title));
    }
    if !own.is_empty() {
        e = e.child(passage(s, &own).key("lost-words").mt(24.0));
    }
    if let Some([note, source]) = &k.proof {
        let words = t!("wiki.evidence_from", source = source, note = note);
        e = e.child(para(words, BODY, t.ink2).key("lost-proof").mt(24.0));
    }
    pane("lost")
        .role("document")
        .label(t!("wiki.not_saved"))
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
        t!("wiki.the_title_was_now_it", old = old, new = new),
        BODY,
        t.ink2,
    )
    .key("titles")
    .mt(24.0)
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
        .child(button(
            t,
            Kind::Primary,
            None,
            t!("wiki.archive_anyway"),
            "",
            anyway,
        ))
        .child(button(
            t,
            Kind::Secondary,
            None,
            t!("wiki.keep_the_page"),
            "",
            keep,
        ));
    let say = t!("wiki.somebody_changed_this_page_since");
    let mut e = col()
        .pt(36.0)
        .pb(80.0)
        .child(flow(&p.name, PAGE, t.ink))
        .child(para(say, BODY, t.ink2).mt(8.0).role("status"))
        .child(keys);
    if seen.title != p.name {
        e = e.child(titles(s, &seen.title, &p.name));
    }
    let parts = [
        (t!("wiki.new_in_it"), document::added(&old, &now)),
        (t!("wiki.no_longer_in_it"), document::added(&now, &old)),
    ];
    for (name, blocks) in parts.iter().filter(|x| !x.1.is_empty()) {
        let head = txt(*name, META_M, t.ink3).role("heading").mt(24.0).mb(4.0);
        e = e.child(head).child(passage(s, blocks));
    }
    pane("changed")
        .role("document")
        .label(t!("wiki.archive_this_page"))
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
    // A page without a title is stored with this one.
    if title.is_empty() || title == "Untitled" {
        t!("wiki.untitled")
    } else {
        title
    }
    .into()
}

/// Where the text is right now, and what can be done about it.
fn status(s: &State, p: &Page) -> (String, Option<(&'static str, Do)>) {
    if s.disputed() {
        return (t!("wiki.two_versions_choose_one").into(), None);
    }
    if let Some(why) = s.kept().and_then(|k| k.why.as_ref()) {
        let why = worded(why.trim_end_matches('.'));
        let label = if s.needs_proof() {
            t!("overlays.add_evidence")
        } else {
            t!("mod.try_again")
        };
        return (t!("wiki.not_saved_3", why = why), Some((label, Do::Again)));
    }
    let waits = s.live.is_some() && s.queued > 0;
    if s.offline && (waits || s.wiki_unsaved()) {
        return (t!("wiki.saved_here_until_you_are").into(), None);
    }
    if waits || s.wiki_unsaved() {
        return (t!("wiki.saving").into(), None);
    }
    (t!("wiki.edited_by", editor = p.editor), None)
}

/// A page on its way through the tree.
#[derive(Clone)]
struct Moved(String);

/// The rows of the tree: a page, how deep it stands, and whether the pages below it are shown, `None`
/// without any. Parents come before their children.
fn shown(s: &State) -> Vec<(usize, usize, Option<bool>)> {
    let pages = &s.db.pages;
    let ids: HashSet<_> = pages.iter().map(|p| p.id.as_str()).collect();
    let parents: HashSet<_> = pages.iter().filter_map(|p| p.parent.as_deref()).collect();
    let mut below = HashMap::new();
    let mut out = vec![];
    // The house rules have their own row on top of the tree.
    for (i, p) in pages.iter().enumerate().filter(|(_, p)| !p.house()) {
        let depth = match p.parent.as_deref().filter(|q| ids.contains(q)) {
            Some(q) => match below.get(q) {
                Some(depth) => *depth,
                None => continue,
            },
            None => 0,
        };
        let open = parents.contains(&*p.id).then(|| s.tree.expanded(p));
        if open == Some(true) {
            below.insert(p.id.as_str(), depth + 1);
        }
        out.push((i, depth, open));
    }
    out
}

fn lock(t: &Tokens, private: bool) -> Option<El> {
    super::widgets::lock(t, private).map(|icon| icon.help(t!("wiki.private_page")))
}

fn tree_tools(s: &State) -> El {
    let t = &s.t;
    let show = icon_press(t, &icons::LOCATE, t!("wiki.show_open"), |s, tx| {
        tx.instant();
        s.tree.show(false);
        if zack_proto::House::reserved(&s.page) {
            tx.scroll_into_view("how-we-work");
        } else {
            tx.scroll_into_view(format!("page-{}", s.page));
        }
    });
    let fold = icon_press(t, &icons::FOLD, t!("wiki.fold_all"), |s, tx| {
        tx.instant();
        s.tree.all(&s.db, false);
    });
    let unfold = icon_press(t, &icons::UNFOLD, t!("wiki.unfold_all"), |s, tx| {
        tx.instant();
        s.tree.all(&s.db, true);
    });
    let switch = icon_press(t, &icons::FILTER, t!("wiki.fold_others"), |s, tx| {
        tx.instant();
        s.tree.switch();
    })
    .checked(s.tree.fold_others);
    let switch = if s.tree.fold_others {
        switch.fill(t.selected)
    } else {
        switch
    };
    row()
        .px(8.0)
        .pt(4.0)
        .gap(4.0)
        .child(show.key("tree-show"))
        .child(fold.key("tree-fold"))
        .child(unfold.key("tree-unfold"))
        .child(switch.key("tree-auto"))
}

fn tree(s: &State, width: f32) -> El {
    col()
        .min_h(0.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], s.t.line)
        .child(several_lists())
        .child(tree_tools(s))
        .child(tree_body(s, width - 1.0).grow(1.0))
}

fn tree_body(s: &State, width: f32) -> El {
    let t = &s.t;
    let rows = Rc::new(shown(s));
    let count = rows.len();
    let keys = rows.clone();
    let key = move |s: &State, i: usize| {
        s.db.pages
            .get(keys[i].0)
            .map(|p| format!("page-{}", p.id))
            .unwrap_or_default()
    };
    let build = move |s: &State, i: usize| {
        let t = &s.t;
        let (at, depth, open) = rows[i];
        let Some(p) = s.db.pages.get(at) else {
            return el();
        };
        let cur = p.id == s.page && s.lost().is_none();
        let over = s.wiki.nest.as_ref() == Some(&p.id);
        let mut e = row()
            .h(30.0)
            .mb(1.0)
            .pl(8.0 + 18.0 * depth.min(6) as f32)
            .pr(8.0)
            .gap(9.0)
            .items_center()
            .radius(6.0)
            .hover_group();
        e = if cur || over {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover).held(t.pressed)
        };
        if over {
            e = e.outline(1.0, 0.0, t.accent.mark);
        }
        let c = if cur { t.ink } else { t.ink2 };
        let icon = match open {
            None => &icons::PAGE,
            Some(false) => &icons::CHEV,
            Some(true) => &icons::DOWN,
        };
        let icon = ic(icon, 14.0, if cur { t.ink } else { t.ink3 });
        let icon = if let Some(open) = open {
            let key = p.key().to_owned();
            let arrow = el()
                .size(24.0, 24.0)
                .ml(-5.0)
                .mr(-5.0)
                .items_center()
                .justify_center()
                .radius(4.0)
                .hover_fill(t.hover)
                .child(icon)
                .key(format!("branch-{}", p.id))
                .role("button")
                .label(if open {
                    t!("wiki.fold_branch", name = name(s, p))
                } else {
                    t!("wiki.unfold_branch", name = name(s, p))
                })
                .expanded(open)
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    tx.instant();
                    s.tree.set(&key, !open);
                });
            focusable(arrow, t)
        } else {
            icon
        };
        let e = e
            .child(icon)
            .child(
                cut(name(s, p), BODY, c)
                    .grow(1.0)
                    .help_when_truncated(name(s, p)),
            )
            .children(lock(t, p.private));
        let e = if s.wiki.kept.contains_key(p.key()) {
            e.child(
                dot(6.0, t.needs.glyph)
                    .role("image")
                    .label(t!("wiki.not_saved")),
            )
        } else {
            e
        };
        let menu = icon_button(
            t,
            &icons::MORE,
            &t!("wiki.actions_for", name = p.name),
            act(Do::Menu(p.id.clone())),
        );
        // The title has the whole row, and the menu lies over its end while the pointer is here.
        let plate = el().radius(6.0).fill(t.panel_solid).child(menu);
        let e = e.child(
            plate
                .ml(-37.0)
                .group_opacity(0.0, 1.0)
                .group_focus_within(format!("page-{}", p.id)),
        );
        let e = e
            .key(format!("page-{}", p.id))
            .role("treeitem")
            .label(name(s, p))
            .checked(cur);
        let e = match open {
            Some(open) => {
                let key = p.key().to_owned();
                e.expanded(open)
                    .focusable(true)
                    .on_key(move |s: &mut State, event, tx| {
                        if event.mods != rune::Mods::default() {
                            return false;
                        }
                        let expand = match event.key {
                            rune::Key::Left => false,
                            rune::Key::Right => true,
                            _ => return false,
                        };
                        tx.instant();
                        s.tree.set(&key, expand);
                        true
                    })
            }
            None => e,
        };
        let (to, id) = (p.id.clone(), p.id.clone());
        let e = actions::menu(e, On::Page(p.id.clone()))
            .on_press(on(Act::OpenPage(p.id.clone())))
            .drag_payload(Moved(p.id.clone()))
            .on_payload_hover(move |s: &mut State, h, tx| {
                tx.instant();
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
                tx.instant();
                s.wiki.nest = None;
                s.pointer = true;
                s.run(act(Do::Move(m.0.clone(), Some(to.clone()))), tx);
            });
        focusable(e, t)
    };
    let list = col()
        .growth(GrowthSpec::default())
        .w_full()
        .virtual_rows(count, 31.0, move |s: &State, i| key(s, i).into(), build)
        .scroll_anchor_off_top();
    let new = row()
        .h(30.0)
        .px(8.0)
        .gap(9.0)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(ic(&icons::PLUS, 14.0, t.ink3))
        .child(cut(t!("wiki.new_page_2"), BODY, t.ink3))
        .key("page-new")
        .role("button")
        .label(t!("wiki.new_page_2"))
        .on_press(on(act(Do::New(None, false))));
    let other = icon_button(t, &icons::MORE, t!("calm.other_ways"), act(Do::NewMenu));
    let new = row()
        .items_center()
        .child(focusable(new, t))
        .child(other.key("page-new-more"));
    // What is dropped below the list goes to the top level.
    let top = s.wiki.nest.as_deref() == Some("");
    let mut rest = col().grow(1.0).min_h(40.0).key("tree-top");
    if top {
        rest = rest.child(el().h(2.0).w_full().fill(t.accent.mark));
    }
    let rest = rest
        .on_payload_hover(|s: &mut State, h, tx| {
            tx.instant();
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
            tx.instant();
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
                .child(cut(&k.mine.title, BODY, c).grow(1.0))
                .key(format!("not-saved-{}", k.page))
                .role("button")
                .label(t!("wiki.not_saved_2", title = k.mine.title))
                .on_press(on(act(Do::Lost(k.page.clone()))));
            focusable(e, t)
        });
        col()
            .key("not-saved")
            .mb(12.0)
            .child(
                txt(t!("wiki.not_saved"), META_M, t.ink3)
                    .role("heading")
                    .px(8.0)
                    .mb(4.0),
            )
            .children(rows)
    });
    let open = zack_proto::House::reserved(&s.page) && s.lost().is_none();
    let mut how = row()
        .h(30.0)
        .mb(8.0)
        .px(8.0)
        .gap(9.0)
        .items_center()
        .radius(6.0);
    how = if open {
        how.fill(t.selected)
    } else {
        how.hover_fill(t.hover).held(t.pressed)
    };
    let how = how
        .child(ic(&icons::USERS, 14.0, if open { t.ink } else { t.ink3 }))
        .child(
            cut(
                t!("house.how_we_work"),
                BODY,
                if open { t.ink } else { t.ink2 },
            )
            .grow(1.0),
        )
        .key("how-we-work")
        .role("treeitem")
        .label(t!("house.how_we_work"))
        .checked(open)
        .on_press(on(Act::OpenPage(zack_proto::HOUSE.into())));
    pane("tree")
        .w(width)
        .child(focusable(how, t))
        .children(waiting)
        .padding(8.0)
        .role("tree")
        .label(t!("state.pages"))
        .child(col().child(list))
        .child(new)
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
        .label(t!("wiki.page_title"))
        .color(t.ink)
        .placeholder(t!("wiki.untitled"), t.ink3)
        .wrap_anywhere()
        .on_edit(|s: &mut State| &mut s.wiki.title)
        .on_input_change(|s: &mut State, tx| s.wiki_titled(tx));
    let mut e = col().pt(36.0).pb(20.0).child(input.w_full());
    if let Some(theirs) = &s.wiki.their_title {
        let pick = |p| act(Do::SettleTitle(p));
        let who = s.db.page(&s.page).map(|p| p.editor.clone());
        let text = t!("wiki.named_it", who = who.unwrap_or_default());
        e = e.child(block::choice(
            s,
            &text,
            flow(theirs, LEAD, t.ink),
            pick,
            false,
        ));
    }
    let hidden = s.db.page(&s.page).is_some_and(|p| p.private);
    column(e.children(lock(t, hidden).map(|l| row().mt(4.0).child(l))))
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
            .child(txt(t!("wiki.timeline_and_facts_2"), MEDIUM, t.ink2));
        let count = if old > 0 {
            t!("wiki.current_superseded", valid = valid, old = old)
        } else {
            t!("wiki.current", valid = valid)
        };
        head = head.child(txt(&count, num(BODY), t.ink3));
        let head = head
            .role("button")
            .label(t!("wiki.timeline_and_facts", count = count))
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
                .child(
                    txt(t!("wiki.linked_from"), BOLD, t.ink)
                        .mb(8.0)
                        .role("heading"),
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
    // A long fact has the note that it is old below it, a short one beside it.
    let words = words.min_w(0.0);
    let below = old && f.text.chars().count() > 40;
    let middle = if below {
        col().child(words)
    } else {
        row().gap(6.0).child(words.shrink())
    };
    let mut middle = middle.grow(1.0).w(0.0).min_w(0.0);
    if let Some(d) = &f.superseded {
        let mark = if below { "" } else { "· " };
        let note = t!("wiki.superseded", mark = mark, d = worded(d));
        middle = middle.child(low20(txt(note, META.lh(20.0), t.ink2)));
    }
    row()
        .py(9.0)
        .gap(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(txt(worded(&f.date), num(BODY), t.ink3).w(56.0))
        .child(middle)
        .child(
            row()
                .max_w(160.0)
                .child(low20(cut(&f.source, META.lh(20.0), t.ink3))),
        )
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
            .child(cut(&v.who, MEDIUM, t.ink).grow(1.0))
            .child(txt(worded(&v.at), num(META), t.ink3));
        let what = if n == 0 {
            t!("wiki.now", what = v.what)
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
        Some(txt(t!("wiki.loading"), META, t.ink3).px(10.0).py(8.0))
    } else if h.cursor.is_some() {
        Some(ghost(
            t,
            t!("wiki.show_older_versions"),
            t.ink2,
            act(Do::More),
        ))
    } else if last == 0 {
        Some(
            txt(t!("wiki.no_versions_yet"), META, t.ink3)
                .px(10.0)
                .py(8.0),
        )
    } else {
        None
    };
    let e = if fit.one {
        pane("history").grow(1.0)
    } else {
        let edge = [0.0, 0.0, 0.0, 1.0];
        pane("history").w(VERSIONS).border_sides(edge, t.line)
    };
    e.padding(8.0)
        .role("listbox")
        .label(t!("wiki.versions"))
        .child(
            row()
                .h(30.0)
                .px(10.0)
                .items_center()
                .child(txt(t!("wiki.versions"), BOLD, t.ink).grow(1.0))
                .child(icon_button(
                    t,
                    &icons::X,
                    t!("wiki.close_history"),
                    act(Do::History),
                )),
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
        .child(cut(format!("{} · {}", v.who, worded(&v.at)), MEDIUM, t.ink2).grow(1.0))
        .child(ghost(
            t,
            // The list is what stood here before.
            if fit.one {
                t!("wiki.all_versions")
            } else {
                t!("wiki.back_to_the_page")
            },
            t.ink2,
            act(Do::Version(None)),
        ));
    if *n > 0 {
        let a = act(Do::Restore(*n));
        bar = bar.child(button(
            t,
            Kind::Secondary,
            None,
            t!("wiki.restore_this_version"),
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
                column(col().pt(36.0).pb(20.0).child(flow(title, PAGE, s.t.ink)))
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

/// What a mouse can do with the selected words, above them.
fn marks(s: &State, cx: &mut Cx<State>) -> Option<El> {
    let t = &s.t;
    let (spot, words) = s.wiki_selected()?;
    let at = cx.caret(&field_key(spot))?;
    let one = |key: &'static str, icon, name: &str, on_: bool, d: Do| {
        let e = icon_button(t, icon, name, act(d)).checked(on_);
        let e = if on_ { e.fill(t.selected) } else { e };
        e.key(key).preserve_focus_on_press(true)
    };
    let mark = |key, icon, name: &str, keys: &str, mark| {
        let on_ = s.wiki_marked(spot, &words, mark);
        one(key, icon, &format!("{name}, {keys}"), on_, Do::Mark(mark))
    };
    let mut bar = row()
        .key("marks")
        .padding(4.0)
        .gap(2.0)
        .role("toolbar")
        .label(t!("first-morning.selected_words"))
        .child(mark(
            "mark-bold",
            &icons::BOLD,
            t!("wiki.bold"),
            "cmd B",
            "**",
        ))
        .child(mark(
            "mark-italic",
            &icons::ITALIC,
            t!("wiki.italic"),
            "cmd I",
            "*",
        ))
        .child(mark(
            "mark-code",
            &icons::CODE,
            t!("wiki.code"),
            "cmd E",
            "`",
        ))
        .child(one(
            "mark-link",
            &icons::LINK,
            t!("first-morning.link"),
            false,
            Do::Link,
        ));
    if spot.cell.is_none() {
        let b = s.wiki.ed.block(spot.block)?;
        let head = matches!(b.kind, document::Kind::Heading(_));
        let to = if head {
            document::Kind::Text
        } else {
            document::Kind::Heading(2)
        };
        bar = bar.child(one(
            "mark-heading",
            &icons::HEADING,
            t!("first-morning.heading"),
            head,
            Do::Turn(to),
        ));
    }
    Some(
        overlay(t, bar)
            .anchored_rect(at, Side::Top, rune::Align::Center, 8.0)
            .paint_order(30),
    )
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
        // Nine rows and a half: a row that is cut says that there are more below.
        .max_h(6.0 + 9.5 * 32.0)
        .scroll_edge_fade(16.0)
        .padding(6.0)
        .role("listbox")
        .label(match p.kind {
            Pop::Block => t!("wiki.insert"),
            Pop::Link => t!("wiki.link_to"),
        })
        .children(rows);
    Some(
        overlay(t, col().w(300.0).child(list))
            .key("caret-menu")
            .anchored_rect(at, Side::Bottom, rune::Align::Start, 6.0)
            .paint_order(30),
    )
}
