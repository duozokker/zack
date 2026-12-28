//! One block of a wiki page: a field you type into, dressed as what it is.
use super::super::widgets::*;
use super::{act, flow};
use crate::document::edit::{Pick, Spot};
use crate::document::inline::{self, Style};
use crate::document::{Block, Kind as Part};
use crate::state::wiki::{Do, field_key, row_key};
use crate::state::{Act, State};
use crate::theme::Tokens;
use rune::{El, Span, TextEdit, TextStyle, col, el, row as line, text_input};
use rune_highlights::{Highlighter, Lang};
use rune_mermaid::{DiagramStyle, FlowchartGeometry, Hover};
use std::cell::RefCell;

/// A block on its way to another place.
#[derive(Clone)]
struct Moved(u64);

const HEAD2: TextStyle = SECTION;
const HEAD3: TextStyle = LEAD.lh(25.0);
const CODE: TextStyle = MONO.lh(20.0);

fn heading(level: u8) -> TextStyle {
    match level {
        1 => PAGE,
        2 => HEAD2,
        _ => HEAD3,
    }
}

/// Where the dragged block would land.
pub fn mark(t: &Tokens) -> El {
    el().h(2.0).w_full().radius(1.0).fill(t.accent.mark)
}
/// Let blocks be dropped on this element: above it in its upper half, below it in its lower one.
pub fn target(e: El, n: usize) -> El {
    e.on_payload_hover(move |s: &mut State, h, _| {
        if h.downcast_ref::<Moved>().is_none() {
            return;
        }
        let last = s.wiki.ed.doc.blocks.len();
        let half = |p: rune::PointerEvent| p.y > p.h / 2.0;
        let gap = if h.point().is_some_and(half) {
            n + 1
        } else {
            n
        };
        if !h.left() {
            s.wiki.gap = Some(gap.min(last));
        } else if s.wiki.gap.is_some_and(|g| g == n || g == n + 1) {
            s.wiki.gap = None;
        }
    })
    .on_payload_drop_as::<State, Moved>(|s, m, _, tx| {
        s.wiki_grab(m.0);
        s.pointer = true;
        s.wiki_drop(tx);
    })
}

/// Marks of a text as they look: bold is bold, and its stars only show while the caret is there.
fn dress(s: &State, e: El, text: &str, style: TextStyle, at: Option<(usize, usize)>) -> El {
    let t = &s.t;
    let (mut spans, mut hidden, mut swapped) = (vec![], vec![], vec![]);
    let mut struck = vec![];
    for m in inline::marks(text) {
        let near = at
            .is_some_and(|(a, b)| a < m.all.end && m.all.start < b.max(a + 1) && a != m.all.start);
        let (a, b) = (m.inner.start, m.inner.end);
        let mut hide = !near;
        match &m.style {
            Style::Strong => spans.push(Span::new(a, b).weight(650.0)),
            Style::Emph => spans.push(Span::new(a, b).italic()),
            Style::Strike => {
                spans.push(Span::new(a, b).color(t.ink3));
                struck.push(a..b);
            }
            Style::Code => {
                let size = (style.size - 2.0).max(11.0);
                spans.push(Span::new(a, b).mono().size(size).bg(t.plate, 1.5));
            }
            Style::Link(_) => spans.push(Span::new(a, b).color(t.accent.ink).underline(t.line2)),
            Style::Page(slug) => {
                let page = s.db.page(slug);
                let ink = if page.is_some() { t.accent.ink } else { t.ink3 };
                spans.push(Span::new(m.all.start, m.all.end).weight(500.0).color(ink));
                if hide && m.inner.is_empty() {
                    let name = page.map_or(slug.clone(), |p| p.name.clone());
                    swapped.push((m.all.clone(), name));
                    hide = false;
                }
            }
            Style::Issue(id) => {
                let issue = s.db.issue(id);
                let ink = if issue.is_some() {
                    t.accent.ink
                } else {
                    t.ink2
                };
                spans.push(Span::new(m.all.start, m.all.end).weight(500.0).color(ink));
                if hide && let Some(i) = issue.filter(|_| m.all != m.inner) {
                    swapped.push((m.all.clone(), format!("{id} {}", i.title)));
                    hide = false;
                }
            }
            Style::Entity(c) => {
                if hide {
                    swapped.push((m.all.clone(), c.clone()));
                }
                hide = false;
            }
            Style::Escape => {}
        }
        if hide {
            hidden.extend([m.all.start..a, b..m.all.end]);
        } else if near {
            for r in [m.all.start..a, b..m.all.end] {
                if !r.is_empty() && a < b {
                    spans.push(Span::new(r.start, r.end).color(t.ink3));
                }
            }
        }
    }
    hidden.retain(|r| !r.is_empty());
    let mut e = e.spans(spans);
    for r in struck {
        e = e.strike(r.start, r.end, None);
    }
    if !hidden.is_empty() {
        e = e.conceal(hidden);
    }
    if !swapped.is_empty() {
        e = e.replace_ranges(swapped);
    }
    e
}

/// Colours of code. Only the accent and shades of ink: every other colour means a state here.
fn code(t: &Tokens, lang: &str, text: &str) -> Vec<Span> {
    thread_local!(static LEXER: RefCell<Highlighter> = RefCell::new(Highlighter::new()));
    let Some(lang) = Lang::from_name(lang).filter(|_| text.len() < 100_000) else {
        return vec![];
    };
    let tokens = LEXER.with_borrow_mut(|h| h.highlight(lang, text));
    tokens
        .into_iter()
        .filter_map(|(r, token)| {
            let name = token.name();
            let ink = match name.split('.').next().unwrap_or(name) {
                "keyword" | "tag" | "operator" => t.accent.ink,
                "comment" => t.ink3,
                "string" | "number" | "boolean" | "constant" => t.ink2,
                _ => return None,
            };
            Some(Span::new(r.start, r.end).color(ink))
        })
        .collect()
}

/// A field for a block or a cell. Until somebody clicks it, it holds no state of its own.
fn input(s: &State, spot: Spot, text: String, style: TextStyle, label: &str) -> El {
    let t = &s.t;
    let made;
    let field = match s.wiki.ed.fields.get(&spot) {
        Some(f) => f,
        None => {
            made = TextEdit::new(text);
            &made
        }
    };
    let focused = s.wiki.ed.focus == Some(spot);
    let b = s.wiki.ed.block(spot.block);
    // One name for each kind of field: "Heading 2" and "Row 1, column 3" are kinds too.
    let kind = label.split(' ').next().unwrap_or_default().to_lowercase();
    let e = text_input(field, style)
        .key(field_key(spot))
        .test_id(format!("block-{kind}"))
        .label(label)
        .color(t.ink)
        .wrap_anywhere()
        .w_full()
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut State| s.wiki.ed.field(spot))
        .on_input_change(move |s: &mut State, tx| s.wiki_typed(spot, tx))
        .on_input_selection(move |s: &mut State, _| s.wiki_moved(spot))
        .on_input_press(move |s: &mut State, p, tx| s.wiki_press(spot, p, tx))
        .on_input_paste(|s: &mut State, c, tx| s.wiki_paste(c, tx))
        .on_focus_change(move |s: &mut State, on, tx| s.wiki_focused(spot, on, tx));
    match b.map(|b| &b.kind) {
        Some(Part::Code(lang)) => e.spans(code(t, lang, &field.text)),
        Some(Part::Raw) => e,
        _ => {
            let at = focused.then(|| {
                let (a, b) = (field.anchor, field.focus);
                (a.min(b), a.max(b))
            });
            dress(s, e, &field.text, style, at)
        }
    }
}

/// Two versions of the same place, and the three ways out.
pub fn choice(s: &State, who: &str, theirs: El, pick: impl Fn(Pick) -> Act, both: bool) -> El {
    let t = &s.t;
    let mut buttons = line()
        .gap(6.0)
        .mt(10.0)
        .child(
            button(t, Kind::Secondary, None, "Keep mine", "", pick(Pick::Mine))
                .test_id("keep-mine"),
        )
        .child(
            button(
                t,
                Kind::Secondary,
                None,
                "Take theirs",
                "",
                pick(Pick::Theirs),
            )
            .test_id("take-theirs"),
        );
    if both {
        buttons = buttons.child(
            button(t, Kind::Quiet, None, "Keep both", "", pick(Pick::Both)).test_id("keep-both"),
        );
    }
    col()
        .my(8.0)
        .px(14.0)
        .py(12.0)
        .radius(8.0)
        .border(1.0, t.line2)
        .fill(t.plate)
        .role("group")
        .label("Two versions")
        .child(txt(who, META_M, t.ink2).mb(6.0).test_id("dispute-who"))
        .child(theirs)
        .child(buttons)
}
/// The question in front of block `at`, or at the end of the page. It stands where the first block of
/// mine is, and where the last one was when none is left.
pub fn dispute(s: &State, at: Option<u64>) -> Vec<El> {
    let ed = &s.wiki.ed;
    let list = ed.disputes.iter().enumerate();
    let list = list.map(|(n, d)| (n, d, ed.disputed(d)));
    let here = list.filter(|(_, d, mine)| match (mine.first(), at) {
        (Some(first), Some(at)) => *first == at,
        (Some(_), None) => false,
        (None, at) => d.before.filter(|b| ed.index(*b).is_some()) == at,
    });
    here.map(|(n, d, mine)| {
        let theirs = if d.theirs.trim().is_empty() {
            txt("Deleted there", BODY, s.t.ink3)
        } else {
            flow(d.theirs.trim_end(), READ, s.t.ink)
        };
        let theirs = theirs.test_id("dispute-theirs");
        let who = if mine.is_empty() {
            "You deleted this, and it was changed meanwhile"
        } else {
            "The part below was changed by someone else too. Their version:"
        };
        let pick = move |p| act(Do::Settle(n, p));
        choice(s, who, theirs, pick, !mine.is_empty())
    })
    .collect()
}

/// Space above and below what the block shows.
fn space(b: &Block, prev: Option<&Block>) -> (f32, f32) {
    let (above, below): (f32, f32) = match b.kind {
        Part::Heading(_) => (if prev.is_none() { 0.0 } else { 16.0 }, 6.0),
        ref k if k.is_item() => (1.0, 1.0),
        Part::Quote => (0.0, 12.0),
        _ if b.kind.is_verbatim() => (2.0, 14.0),
        _ => (0.0, 12.0),
    };
    // Items stand close together, what follows the list does not.
    let list = prev.is_some_and(|p| p.kind.is_item() && p.depth >= b.depth);
    let kind = |b: &Block| std::mem::discriminant(&b.kind);
    let after = list && prev.is_some_and(|p| p.depth == b.depth && kind(p) != kind(b));
    let apart = match b.kind {
        ref k if !k.is_item() && list => 11.0,
        _ if after => 8.0,
        _ => 0.0,
    };
    (above.max(apart), below)
}

/// The marker in front of the text.
fn marker(s: &State, b: &Block, live: bool) -> Option<El> {
    let t = &s.t;
    let e = match b.kind {
        Part::Bullet => dot(5.0, t.ink3).ml(5.0),
        Part::Number => txt(format!("{}.", b.ordinal), num(READ), t.ink3).test_id(".number"),
        Part::Check(done) => {
            let e = checkbox(t, done);
            if !live {
                e
            } else {
                let label = if b.text.is_empty() {
                    "To-do"
                } else {
                    b.text.as_str()
                };
                let e = e
                    .key(format!("tick-{}", b.id))
                    .role("checkbox")
                    .label(label)
                    .checked(done)
                    .on_press(on(act(Do::Tick(b.id))))
                    .test_id("todo");
                focusable(e, t)
            }
        }
        Part::Quote => {
            return Some(
                el().key("marker")
                    .w(2.0)
                    .mr(14.0)
                    .self_stretch()
                    .radius(1.0)
                    .fill(t.line2),
            );
        }
        _ => return None,
    };
    Some(
        line()
            .key("marker")
            .w(24.0)
            .min_h(25.0)
            .items_center()
            .child(e),
    )
}

/// `column` is the width of the text.
pub fn row(s: &State, b: &Block, n: usize, column: f32) -> El {
    let t = &s.t;
    let id = b.id;
    let spot = Spot::from(id);
    let here = s.wiki.ed.focus.is_some_and(|f| f.block == id);
    let deep = 24.0 * b.depth as f32;
    let field = |style, label: &str| input(s, spot, b.plain(), style, label);
    let body = match &b.kind {
        _ if b.is_mermaid() => figure(s, b, column - deep),
        Part::Heading(l) => boxed(id, line(), field(heading(*l), &format!("Heading {l}"))),
        Part::Rule => rule(s, id),
        Part::Code(lang) => {
            let name = if lang.is_empty() { "Plain text" } else { lang };
            let menu = ghost(t, name, t.ink3, act(Do::Language(id)))
                .key(format!("lang-{id}"))
                .test_id("code-language");
            boxed(id, plate(t), field(CODE, "Code")).child(menu.mt(-4.0).mr(-6.0))
        }
        Part::Raw => boxed(id, plate(t), field(CODE, "Source")),
        Part::Table => table(s, b, here),
        _ if !here && b.issues().is_some() => {
            let chips = b
                .issues()
                .into_iter()
                .flatten()
                .map(|x| issue_chip(s, x, true));
            col()
                .gap(6.0)
                .py(2.0)
                .items_start()
                .cursor(rune::Cursor::Text)
                .test_id("issue-links")
                .key(format!("chips-{id}"))
                .role("button")
                .label("Edit issue links")
                .on_press(on(act(Do::Write(id))))
                .children(chips)
        }
        _ => match inline::image(&b.text).filter(|_| !here) {
            Some((url, alt)) => image(s, b, &url, &alt),
            None => {
                let e = field(READ, "Text");
                let only = s.wiki.ed.doc.blocks.len() == 1;
                let e = if b.text.is_empty() && (here || only) {
                    e.placeholder("Write, or press / for more", t.ink3)
                } else {
                    e
                };
                boxed(id, line(), e)
            }
        },
    };
    let done = matches!(b.kind, Part::Check(true));
    let body = if done { body.opacity(0.6) } else { body };
    let prev = n.checked_sub(1).and_then(|n| s.wiki.ed.doc.blocks.get(n));
    let (above, below) = space(b, prev);
    let picked = s.wiki.ed.picked.is_some() && s.wiki.ed.range().is_some_and(|r| r.contains(&n));
    let mut words = line().key(format!("words-{id}")).w_full().radius(4.0);
    if picked {
        words = words.fill(t.selected).outline(1.0, 3.0, t.selected);
    }
    let words = words
        .children(marker(s, b, true))
        .child(body.grow(1.0).w(0.0).min_w(0.0));
    let dots = || {
        col().gap(3.0).children((0..3).map(|_| {
            line()
                .gap(3.0)
                .child(dot(2.0, t.ink3))
                .child(dot(2.0, t.ink3))
        }))
    };
    let grip = line()
        .size(20.0, 24.0)
        .items_center()
        .justify_center()
        .radius(4.0)
        .hover_fill(t.hover)
        .cursor(rune::Cursor::Grab)
        .key(format!("handle-{id}"))
        .test_id("block-handle")
        .role("button")
        .label("Move or change this block")
        .child(dots())
        .group_opacity(if picked { 1.0 } else { 0.0 }, 1.0)
        .preserve_focus_on_press(true)
        .on_press(on(act(Do::BlockMenu(id))))
        .drag_payload(Moved(id))
        .drag_preview(move |s: &State| {
            let text = s.wiki.ed.block(id).map(|b| b.plain()).unwrap_or_default();
            let text = text.lines().next().unwrap_or_default().to_string();
            overlay(&s.t, line().px(12.0).h(32.0).items_center().max_w(320.0)).child(cut(
                if text.is_empty() {
                    "Block".into()
                } else {
                    text
                },
                BODY,
                s.t.ink,
            ))
        });
    let high = match b.kind {
        Part::Heading(1) => 32.0,
        _ => 25.0,
    };
    let mut e = col()
        .key(format!("body-{id}"))
        .pl(deep)
        .pt(above)
        .pb(below)
        .children(dispute(s, Some(id)))
        .child(words)
        .child(grip.absolute(deep - 26.0, above + (high - 24.0) / 2.0));
    if s.wiki.gap == Some(n) {
        e = e.child(mark(t).pin(Some(0.0), Some(0.0), Some(0.0), None).inert());
    }
    if s.wiki.press.is_some() {
        e = e.on_pointer_move_local(move |s: &mut State, p, tx| {
            s.wiki_dragged(id, p.pressing, tx);
        });
    }
    // The handle stands beside the text, so the whole row shows it.
    target(super::column(e).hover_group(), n).key(row_key(id))
}

/// A block of an earlier version. `new` when that version brought it.
pub fn still(s: &State, b: &Block, prev: Option<&Block>, new: bool) -> El {
    let mut e = words(s, b, prev);
    if new {
        let bar = el().w(2.0).radius(1.0).fill(s.t.done.glyph);
        e = e.child(bar.pin(Some(-14.0), Some(0.0), None, Some(0.0)));
    }
    super::column(e)
}
/// A block to read.
pub fn words(s: &State, b: &Block, prev: Option<&Block>) -> El {
    let t = &s.t;
    let text = b.plain();
    let words = |style: TextStyle| {
        let e = flow(&text, style, t.ink).test_id("version-text");
        dress(s, e, &text, style, None)
    };
    let body = match &b.kind {
        Part::Heading(l) => words(heading(*l)),
        Part::Rule => line().h(25.0).items_center().child(hair(t.line2)),
        k if k.is_verbatim() => {
            let code = flow(&text, CODE, t.ink).test_id("version-code");
            plate(t).child(code.grow(1.0).w(0.0).min_w(0.0))
        }
        _ => words(READ),
    };
    let (above, below) = space(b, prev);
    let e = line()
        .ml(24.0 * b.depth as f32)
        .children(marker(s, b, false))
        .child(body.grow(1.0).w(0.0).min_w(0.0));
    col().pt(above).pb(below).child(e)
}

fn plate(t: &Tokens) -> El {
    line().px(14.0).py(10.0).gap(8.0).radius(8.0).fill(t.plate)
}
/// The same box around every kind of text, so a paragraph that becomes code keeps its caret.
fn boxed(id: u64, e: El, input: El) -> El {
    e.key(format!("box-{id}"))
        .child(input.grow(1.0).w(0.0).min_w(0.0))
}
fn rule(s: &State, id: u64) -> El {
    let e = line().h(25.0).items_center().child(hair(s.t.line2));
    e.key(format!("rule-{id}"))
        .role("separator")
        .label("Divider")
        .on_press(on(act(Do::Pick(id))))
}

/// Images are only named: loading one tells its server who reads this page and when.
fn image(s: &State, b: &Block, url: &str, alt: &str) -> El {
    let t = &s.t;
    let id = b.id;
    let name = if alt.is_empty() { "Image" } else { alt };
    let place = url.split_once("://").map_or(url, |x| x.1);
    let place = place.split('/').next().unwrap_or(place);
    let mut e = line()
        .h(44.0)
        .px(12.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .border(1.0, t.line)
        .key(format!("image-{id}"))
        .test_id("wiki-image")
        .role("button")
        .label(format!("Edit image, {name}"))
        .cursor(rune::Cursor::Text)
        .on_press(on(act(Do::Write(id))))
        .child(ic(&crate::icons::PAGE, 14.0, t.ink3))
        .child(cut(name, MEDIUM, t.ink).test_id(".name"))
        .child(cut(place, META, t.ink3).grow(1.0).test_id(".place"));
    if url.starts_with("https://") || url.starts_with("http://") {
        e = e.child(ghost(t, "Open", t.ink2, Act::OpenUrl(url.into())).test_id("image-open"));
    }
    e
}

fn table(s: &State, b: &Block, here: bool) -> El {
    let t = &s.t;
    let cells = b.cells();
    let aligns = b.aligns();
    let wide = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
    // Columns share the width by how much stands in them, within reason.
    let share: Vec<f32> = (0..wide)
        .map(|c| {
            let longest = cells
                .iter()
                .filter_map(|r| r.get(c))
                .map(|x| x.chars().count());
            (longest.max().unwrap_or(0) as f32).clamp(6.0, 40.0)
        })
        .collect();
    let rows = cells.iter().enumerate().map(|(r, list)| {
        let mut e = line().role("row");
        if r > 0 {
            e = e.border_sides([1.0, 0.0, 0.0, 0.0], t.line);
        }
        if r == 0 {
            e = e.fill(t.plate);
        }
        e.children((0..wide).map(|c| {
            let text = list.get(c).cloned().unwrap_or_default();
            let spot = Spot {
                block: b.id,
                cell: Some((r, c)),
            };
            let style = if r == 0 { MEDIUM } else { BODY };
            let label = format!("Row {}, column {}", r + 1, c + 1);
            let x = input(s, spot, text, style, &label);
            let x = match aligns.get(c) {
                Some(0) => x.align(rune::Align::Center),
                Some(1) => x.align(rune::Align::End),
                _ => x,
            };
            let mut e = col()
                .role("cell")
                .px(10.0)
                .py(6.0)
                .w(0.0)
                .min_w(0.0)
                .grow(share[c]);
            if c > 0 {
                e = e.border_sides([0.0, 0.0, 0.0, 1.0], t.line);
            }
            e.child(x)
        }))
    });
    let grid = col()
        .role("table")
        .radius(8.0)
        .border(1.0, t.line)
        .clip_rounded(8.0)
        .children(rows);
    // The grid stands in the same box with and without a caret in it. In a new one the cell somebody
    // just clicked would be another cell, and the click would go nowhere.
    let whole = col().child(grid);
    let Some(spot) = s.wiki.ed.focus.filter(|_| here) else {
        return whole;
    };
    let tool = |label: &str, a: Do| {
        let name = label.to_lowercase().replace(' ', "-");
        let e = ghost(t, label, t.ink3, act(a)).preserve_focus_on_press(true);
        e.test_id(name)
    };
    let mut tools = line()
        .mt(4.0)
        .child(tool("Add row", Do::Row(spot, true)))
        .child(tool("Add column", Do::Column(spot, true)));
    if spot.cell.is_some_and(|c| c.0 > 0) {
        tools = tools.child(tool("Delete row", Do::Row(spot, false)));
    }
    if wide > 1 {
        tools = tools.child(tool("Delete column", Do::Column(spot, false)));
    }
    whole.child(tools)
}

fn figure(s: &State, b: &Block, width: f32) -> El {
    let t = &s.t;
    let id = b.id;
    // Source that becomes a diagram stays source for whoever is writing it.
    let here = s.wiki.ed.focus.is_some_and(|f| f.block == id);
    let raw = here || s.wiki.source.contains(&id);
    let part = |v: bool, l: &str| (None, l.to_string(), raw == v, act(Do::Source(id, v)));
    let tabs = segment(
        t,
        "Diagram view",
        vec![part(false, "Diagram"), part(true, "Source")],
    );
    let source = || input(s, id.into(), b.plain(), CODE, "Diagram source");
    let mut words = None;
    let tabs = tabs.test_id("diagram-view");
    let body = if raw {
        source().mx(16.0).mt(4.0).mb(14.0)
    } else {
        let mut style = DiagramStyle::neutral(t.theme.is_dark());
        style.text = t.ink;
        style.muted = t.ink3;
        style.surface = t.clear;
        style.surface_border = t.clear;
        style.node_fill = t.elevated_solid;
        style.node_border = t.line2;
        style.line = t.ink3;
        style.cluster_fill = t.plate;
        style.note_fill = t.plate;
        style.note_border = t.line2;
        style.font = MEDIUM;
        // Without the border.
        style.max_width = width - 2.0;
        // Tight ranks, so the words keep their full size inside the reading column.
        let style = style.flowchart_geometry(
            FlowchartGeometry::default()
                .rect_min_size([48.0, 34.0])
                .rect_padding([10.0, 7.0])
                .rect_radius(6.0)
                .node_spacing(22.0)
                .rank_spacing(23.0),
        );
        let ink = t.ink;
        // It shrinks to three quarters and no further. What is wider than that scrolls from its start.
        match rune_mermaid::try_render_drawing(&b.plain(), &style, Hover::Edges, ink) {
            Ok(d) => line()
                .key(format!("diagram-{id}"))
                .scroll_x()
                .child(gap())
                .child(
                    d.el.pt(6.0)
                        .pb(16.0)
                        .role("image")
                        .label("Flow diagram")
                        .test_id("diagram"),
                )
                .child(gap()),
            // Never pretend: say that this is not the diagram, and why.
            Err(e) => {
                words = Some(format!("Not a diagram yet: {e}"));
                source().mx(16.0).mt(4.0).mb(14.0)
            }
        }
    };
    let mut head = line()
        .pl(16.0)
        .pr(8.0)
        .pt(8.0)
        .gap(8.0)
        .items_center()
        .raise();
    head = match words {
        Some(w) => {
            let why = cut(w, META, t.ink2).role("status").grow(1.0);
            head.child(why.test_id("diagram-problem"))
        }
        None => head.child(gap()),
    };
    col()
        .key(format!("figure-{id}"))
        .radius(8.0)
        .border(1.0, t.line)
        .clip_rounded(8.0)
        .child(head.child(tabs))
        .child(body)
}
