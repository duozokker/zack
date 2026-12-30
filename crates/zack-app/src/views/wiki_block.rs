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
    e.on_payload_hover(move |s: &mut State, h, tx| {
        tx.instant();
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
        tx.instant();
        s.wiki_grab(m.0);
        s.pointer = true;
        s.wiki_drop(tx);
    })
}

/// Marks of a text as they look: bold is bold, and its stars only show while the caret is there.
pub(super) fn dress(
    s: &State,
    e: El,
    kind: Option<&Part>,
    text: &str,
    style: TextStyle,
    at: Option<(usize, usize)>,
) -> El {
    let t = &s.t;
    let (mut spans, mut hidden, mut swapped) = (vec![], vec![], vec![]);
    if let Some((end, word)) = inline::callout(text).filter(|_| kind == Some(&Part::Quote)) {
        spans.push(Span::new(0, end).weight(650.0).color(t.ink2));
        if at.is_none_or(|(a, _)| a > end) {
            swapped.push((0..end, word.to_string()));
        }
    }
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
                // A page can have moved, and the server still knows the address in a written link.
                let link = !text[m.all.clone()].starts_with("[[");
                let ink = if page.is_some() || link {
                    t.accent.ink
                } else {
                    t.ink3
                };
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
                if issue.is_none() && m.inner.is_empty() {
                    hide = false;
                }
                if hide && let Some(i) = issue.filter(|_| m.all != m.inner) {
                    swapped.push((m.all.clone(), format!("{} {}", i.number(), i.title)));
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
    let e = text_input(field, style)
        .key(field_key(spot))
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
            dress(s, e, b.map(|b| &b.kind), &field.text, style, at)
        }
    }
}

/// Two versions of the same place, and the three ways out.
pub fn choice(s: &State, who: &str, theirs: El, pick: impl Fn(Pick) -> Act, both: bool) -> El {
    let t = &s.t;
    let mut buttons = line()
        .gap(6.0)
        .mt(10.0)
        .child(button(
            t,
            Kind::Secondary,
            None,
            t!("wiki_block.keep_mine"),
            "",
            pick(Pick::Mine),
        ))
        .child(button(
            t,
            Kind::Secondary,
            None,
            t!("wiki_block.take_theirs"),
            "",
            pick(Pick::Theirs),
        ));
    if both {
        buttons = buttons.child(button(
            t,
            Kind::Quiet,
            None,
            t!("wiki_block.keep_both"),
            "",
            pick(Pick::Both),
        ));
    }
    col()
        .my(8.0)
        .px(14.0)
        .py(12.0)
        .radius(8.0)
        .border(1.0, t.line2)
        .fill(t.plate)
        .role("group")
        .label(t!("wiki_block.two_versions"))
        .child(txt(who, META_M, t.ink2).mb(6.0))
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
            txt(t!("wiki_block.deleted_there"), BODY, s.t.ink3)
        } else {
            flow(d.theirs.trim_end(), READ, s.t.ink)
        };
        let who = if mine.is_empty() {
            t!("wiki_block.you_deleted_this_and_it")
        } else {
            t!("wiki_block.the_part_below_was_changed")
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
        Part::Number => txt(format!("{}.", b.ordinal), num(READ), t.ink3),
        Part::Check(done) => {
            let e = checkbox(t, done);
            if !live {
                e
            } else {
                let label = if b.text.is_empty() {
                    t!("wiki_block.to_do")
                } else {
                    b.text.as_str()
                };
                let e = e
                    .key(format!("tick-{}", b.id))
                    .role("checkbox")
                    .label(label)
                    .checked(done)
                    .on_press(on(act(Do::Tick(b.id))));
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
            // As high as one line and at the top: it belongs to the first line of a long item.
            .h(25.0)
            .self_start()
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
        Part::Heading(l) => boxed(
            id,
            line(),
            field(heading(*l), &t!("wiki_block.heading", l = l)),
        ),
        Part::Rule => rule(s, id),
        Part::Code(lang) => {
            let name = if lang.is_empty() {
                t!("wiki.plain_text")
            } else {
                lang
            };
            let menu = ghost(t, name, t.ink3, act(Do::Language(id))).key(format!("lang-{id}"));
            boxed(id, plate(t), field(CODE, t!("wiki.code"))).child(menu.mt(-4.0).mr(-6.0))
        }
        Part::Raw => boxed(id, plate(t), field(CODE, t!("inspector.source"))),
        Part::Table => table(s, b, here),
        _ if !here
            && let Some(ids) = b.issues()
            && ids.iter().all(|id| s.db.issue(id).is_some()) =>
        {
            let chips = ids.into_iter().map(|x| issue_chip(s, x, true));
            col()
                .gap(6.0)
                .py(2.0)
                .items_start()
                .cursor(rune::Cursor::Text)
                .key(format!("chips-{id}"))
                .role("button")
                .label(t!("wiki_block.edit_issue_links"))
                .on_press(on(act(Do::Write(id))))
                .children(chips)
        }
        _ => match inline::image(&b.text).filter(|_| !here) {
            Some((url, alt)) => image(s, b, &url, &alt),
            None => {
                let e = field(READ, t!("wiki.text"));
                let only = s.wiki.ed.doc.blocks.len() == 1;
                let e = if b.text.is_empty() && (here || only) {
                    e.placeholder(t!("wiki_block.write_or_press_for_more"), t.ink3)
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
        .role("button")
        .label(t!("wiki_block.move_or_change_this_block"))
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
                    t!("wiki_block.block").into()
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
            tx.instant();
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
        let e = flow(&text, style, t.ink);
        dress(s, e, Some(&b.kind), &text, style, None)
    };
    let body = match &b.kind {
        Part::Heading(l) => words(heading(*l)),
        Part::Rule => line().h(25.0).items_center().child(hair(t.line2)),
        k if k.is_verbatim() => {
            let code = flow(&text, CODE, t.ink);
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
        .label(t!("wiki.divider"))
        .on_press(on(act(Do::Pick(id))))
}

/// Images are only named: loading one tells its server who reads this page and when.
fn image(s: &State, b: &Block, url: &str, alt: &str) -> El {
    let t = &s.t;
    let id = b.id;
    let name = if alt.is_empty() {
        t!("wiki.image")
    } else {
        alt
    };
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
        .role("button")
        .label(t!("wiki_block.edit_image", name = name))
        .cursor(rune::Cursor::Text)
        .on_press(on(act(Do::Write(id))))
        .child(ic(&crate::icons::PAGE, 14.0, t.ink3))
        .child(cut(name, MEDIUM, t.ink))
        .child(cut(place, META, t.ink3).grow(1.0));
    if url.starts_with("https://") || url.starts_with("http://") {
        e = e.child(ghost(
            t,
            t!("actions.open"),
            t.ink2,
            Act::OpenUrl(url.into()),
        ));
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
            let label = t!("wiki_block.row_column", r = r + 1, c = c + 1);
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
    let tool = |label: &str, a: Do| ghost(t, label, t.ink3, act(a)).preserve_focus_on_press(true);
    let mut tools = line()
        .mt(4.0)
        .child(tool(t!("wiki_block.add_row"), Do::Row(spot, true)))
        .child(tool(t!("wiki_block.add_column"), Do::Column(spot, true)));
    if spot.cell.is_some_and(|c| c.0 > 0) {
        tools = tools.child(tool(t!("wiki_block.delete_row"), Do::Row(spot, false)));
    }
    if wide > 1 {
        tools = tools.child(tool(
            t!("wiki_block.delete_column"),
            Do::Column(spot, false),
        ));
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
        t!("wiki_block.diagram_view"),
        vec![
            part(false, t!("wiki.diagram")),
            part(true, t!("inspector.source")),
        ],
    );
    let source = || {
        input(
            s,
            id.into(),
            b.plain(),
            CODE,
            t!("wiki_block.diagram_source"),
        )
    };
    let mut words = None;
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
                        .label(t!("wiki_block.flow_diagram")),
                )
                .child(gap()),
            // Never pretend: say that this is not the diagram, and why.
            Err(e) => {
                words = Some(t!("wiki_block.not_a_diagram_yet", e = e));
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
        Some(w) => head.child(cut(w, META, t.ink2).role("status").grow(1.0)),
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
