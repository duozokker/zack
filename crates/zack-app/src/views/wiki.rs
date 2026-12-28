//! Wiki & Memory: page tree, the compiled page, its facts and backlinks.
use super::Room;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, State};
use rune::{
    El, InlineAlign, InlineBox, Link, LinkPaint, Span, TextStyle, col, el, row, text_input,
};
use rune_mermaid::{DiagramStyle, FlowchartGeometry};

const TITLE_EDIT: usize = usize::MAX;

/// The tree gives way before the page does.
fn tree_width(room: Room) -> f32 {
    if room.width < 640.0 { 150.0 } else { 220.0 }
}

pub fn view(s: &State, room: Room) -> El {
    let t = &s.t;
    let Some(p) = s.db.page(&s.page) else {
        let new = button(
            t,
            Kind::Secondary,
            Some(&icons::PLUS),
            "New page",
            "",
            Act::NewPage,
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
    let slash = || txt("/", BODY, t.ink3).test_id("crumb-slash");
    let mut top = head(t)
        .child(txt("Wiki", BODY, t.ink3).test_id("wiki-crumb"))
        .child(slash());
    if let Some(q) = p.parent.as_ref().and_then(|q| s.db.page(q)) {
        top = top
            .child(link(t, &q.name, t.ink2, Act::OpenPage(q.id.clone())).test_id("wiki-parent"))
            .child(slash());
    }
    top = top
        .child(
            cut(&p.name, BOLD, t.ink)
                .role("heading")
                .test_id("wiki-name"),
        )
        .child(gap())
        .child(
            txt(format!("Edited by {}", p.editor), BODY, t.ink3)
                .mr(6.0)
                .test_id("wiki-editor"),
        )
        .child(ghost(t, "History", t.ink2, Act::Jump("facts")).test_id("wiki-history"));
    let n = p.back.len();
    if n > 0 {
        let l = if n == 1 {
            "1 backlink".into()
        } else {
            format!("{n} backlinks")
        };
        top = top.child(ghost(t, &l, t.ink2, Act::Jump("back")).test_id("wiki-backlinks"));
    }
    col().grow(1.0).min_h(0.0).child(top).child(
        row()
            .grow(1.0)
            .min_h(0.0)
            .child(tree(s, tree_width(room)))
            .child(scroll(&format!("doc-{}", p.id)).items_center().child(doc(
                s,
                p,
                room.width - tree_width(room),
            ))),
    )
}

fn tree(s: &State, width: f32) -> El {
    let t = &s.t;
    let entry = |p: &Page, deep: bool| {
        let cur = p.id == s.page;
        let mut e = row()
            .h(30.0)
            .mb(1.0)
            .pl(if deep { 26.0 } else { 8.0 })
            .pr(8.0)
            .gap(9.0)
            .items_center()
            .radius(6.0);
        e = if cur {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover)
        };
        let c = if cur { t.ink } else { t.ink2 };
        let e = e
            .child(ic(&icons::PAGE, 14.0, if cur { t.ink } else { t.ink3 }))
            .child(cut(&p.name, BODY, c).grow(1.0));
        let e = e
            .test_id("tree-page")
            .key(format!("page-{}", p.id))
            .role("treeitem")
            .label(&*p.name)
            .checked(cur);
        focusable(e.on_press(on(Act::OpenPage(p.id.clone()))), t)
    };
    let mut list = vec![];
    for p in s.db.pages.iter().filter(|p| p.parent.is_none()) {
        list.push(entry(p, false));
        list.extend(
            s.db.pages
                .iter()
                .filter(|c| c.parent.as_ref() == Some(&p.id))
                .map(|c| entry(c, true)),
        );
    }
    let new = row()
        .h(30.0)
        .px(8.0)
        .gap(9.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover);
    let new = new
        .child(ic(&icons::PLUS, 14.0, t.ink3))
        .child(txt("New page", BODY, t.ink3))
        .test_id("tree-new");
    pane("tree")
        .w(width)
        .padding(8.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .role("tree")
        .label("Pages")
        .children(list)
        .child(focusable(
            new.role("button")
                .label("New page")
                .on_press(on(Act::NewPage)),
            t,
        ))
}

/// Text of a page line with its styles, links and issue chips resolved.
fn inline(s: &State, src: &str, style: TextStyle, base: rune::Color) -> El {
    let t = &s.t;
    let (mut out, mut spans, mut links, mut chips) = (String::new(), vec![], vec![], vec![]);
    let mut rest = src;
    while !rest.is_empty() {
        let next = ["**", "`", "[[", "{Z-"]
            .iter()
            .filter_map(|m| rest.find(m).map(|at| (at, *m)))
            .min();
        let Some((at, mark)) = next else { break };
        out.push_str(&rest[..at]);
        let body = &rest[at + mark.len()..];
        let close = match mark {
            "[[" => "]]",
            "{Z-" => "}",
            m => m,
        };
        let Some(end) = body.find(close) else {
            // An opening mark without its end is plain text.
            out.push_str(mark);
            rest = body;
            continue;
        };
        let (inner, start) = (&body[..end], out.len());
        match mark {
            "**" => {
                out.push_str(inner);
                spans.push(Span::new(start, out.len()).weight(600.0));
            }
            "`" => {
                out.push_str(inner);
                spans.push(
                    Span::new(start, out.len())
                        .mono()
                        .size(13.0)
                        .bg(t.plate, 3.0),
                );
            }
            "[[" => {
                out.push_str(s.db.page(inner).map_or(inner, |p| &p.name));
                spans.push(
                    Span::new(start, out.len())
                        .weight(500.0)
                        .color(t.accent.ink),
                );
                links.push((start..out.len(), inner.to_string()));
            }
            _ => chips.push((start, format!("Z-{inner}"))),
        }
        rest = &body[end + close.len()..];
    }
    out.push_str(rest);
    let mut e = rune::rich(out, spans).font(style).color(base).wrap();
    for (r, id) in links {
        let hover = LinkPaint::new().color(t.accent.ink).underline(t.accent.ink);
        let name = s.db.page(&id).map_or(id.clone(), |p| p.name.clone());
        e = e.link(Link::new(r, id).label(name).hover(hover));
    }
    for (at, id) in chips {
        let Some(i) = s.db.issue(&id) else { continue };
        let words = rune::text::measure(&i.id, &[], num(MEDIUM), None).0
            + rune::text::measure(&i.title, &[], MEDIUM, None).0;
        let slot = InlineBox::new((words + 14.0 + 12.0 + 16.0).min(560.0).ceil(), 24.0)
            .align(InlineAlign::TextCenter);
        e = e.inline(at, slot, issue_chip(s, &id, true));
    }
    e.on_link(|s: &mut State, id: &str, tx| {
        s.pointer = true;
        s.run(Act::OpenPage(id.into()), tx);
    })
}

fn editor(s: &State, style: TextStyle, multi: bool, label: &str) -> El {
    let t = &s.t;
    text_input(&s.block_edit, style)
        .key("block-edit")
        .test_id("block-edit")
        .label(label)
        .color(t.ink)
        .placeholder("Write something, or type [[ to link a page", t.ink3)
        .wrap()
        .return_inserts_newline(multi)
        .on_edit(|s: &mut State| &mut s.block_edit)
        .on_submit(|s: &mut State, tx| {
            s.run(Act::EndEdit, tx);
            tx.blur();
        })
}
/// Press a block to edit its source in place.
fn editable(s: &State, e: El, n: usize, label: &str) -> El {
    e.cursor(rune::Cursor::Text)
        .radius(4.0)
        .role("button")
        .test_id(format!("block-{}", label.replace(' ', "-")))
        .label(format!("Edit {label}"))
        .key(format!("block-{}-{n}", s.page))
        .on_press(on(Act::Edit(n)))
}

fn doc(s: &State, p: &Page, width: f32) -> El {
    let t = &s.t;
    let mut facts: Vec<&Fact> = p.facts.iter().collect();
    facts.sort_by_key(|f| std::cmp::Reverse(date_key(&f.date)));
    let old = facts.iter().filter(|f| f.superseded.is_some()).count();
    let valid = facts.len() - old;
    let title = if s.editing == Some(TITLE_EDIT) {
        editor(s, PAGE, false, "Page title")
    } else {
        editable(s, para(&p.name, PAGE, t.ink), TITLE_EDIT, "title")
    };
    let one = if valid == 1 { "fact" } else { "facts" };
    // How to link is only worth saying to somebody who is writing.
    let note = if s.editing.is_some() {
        txt("Type [[ to link a page", META, t.ink3)
    } else if facts.is_empty() {
        txt("No facts recorded yet", META, t.ink3)
    } else {
        txt(
            format!("Based on {valid} current {one} · Linked to timeline"),
            META,
            t.ink3,
        )
        .cursor(rune::Cursor::Pointer)
        .on_press(on(Act::Jump("facts")))
    };
    let note = note.test_id("page-note");
    let mut e = col()
        .w_full()
        .max_w(680.0)
        .px(32.0)
        .pt(36.0)
        .pb(80.0)
        .child(title.mb(4.0))
        .child(row().mb(20.0).child(note));
    let mut above = 20.0;
    for (n, b) in p.body.iter().enumerate() {
        // Headings stand 28 below whatever precedes them, its own margin included.
        let x = block(s, b, n, width.min(680.0) - 64.0);
        e = e.child(if matches!(b, Block::H(_)) {
            x.mt(28.0 - above)
        } else {
            x
        });
        above = match b {
            Block::H(_) => 6.0,
            Block::Issues(_) => 14.0,
            Block::Mermaid(_) => 16.0,
            _ => 12.0,
        };
    }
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
            .child(txt("Timeline and facts", MEDIUM, t.ink2).test_id(".name"))
            .test_id("facts-head");
        let count = if old > 0 {
            format!("{valid} current, {old} superseded")
        } else {
            format!("{valid} current")
        };
        head = head.child(txt(&count, num(BODY), t.ink3).test_id(".count"));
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
    e
}

fn fact(s: &State, f: &Fact) -> El {
    let t = &s.t;
    let old = f.superseded.is_some();
    let mut words = para(&f.text, BODY, if old { t.ink3 } else { t.ink });
    if old {
        words = words.strike(0, f.text.len(), None);
    }
    let mut middle = row()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(6.0)
        .child(words.test_id(".text"));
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

fn block(s: &State, b: &Block, n: usize, width: f32) -> El {
    let t = &s.t;
    if s.editing == Some(n) {
        let e = match b {
            Block::H(_) => editor(s, SECTION, false, "Heading").mb(6.0),
            Block::Mermaid(_) => editor(s, MONO.lh(20.0), true, "Diagram source").mb(14.0),
            _ => editor(s, READ, !matches!(b, Block::P(_)), "Text").mb(12.0),
        };
        return e.outline(1.0, 6.0, t.accent.mark).radius(4.0);
    }
    match b {
        Block::P(x) if x.is_empty() => editable(
            s,
            para("Write something, or type [[ to link a page", READ, t.ink3),
            n,
            "text",
        )
        .mb(12.0),
        Block::P(x) => editable(s, inline(s, x, READ, t.ink), n, "text").mb(12.0),
        Block::H(x) => editable(s, para(x, SECTION, t.ink), n, "heading").mb(6.0),
        Block::Ul(l) => {
            let line = |x: &String| {
                row()
                    .child(
                        row()
                            .w(20.0)
                            .h(25.0)
                            .items_center()
                            .child(dot(5.0, t.ink3).ml(5.0)),
                    )
                    .child(
                        inline(s, x, READ, t.ink)
                            .grow(1.0)
                            .w(0.0)
                            .min_w(0.0)
                            .test_id("list-item"),
                    )
            };
            editable(s, col().children(l.iter().map(line)), n, "list").mb(12.0)
        }
        Block::Issues(l) => col()
            .gap(6.0)
            .mt(2.0)
            .mb(14.0)
            .items_start()
            .children(l.iter().map(|x| issue_chip(s, x, true))),
        Block::Mermaid(x) => figure(s, x, n, width),
    }
}

fn figure(s: &State, src: &str, n: usize, width: f32) -> El {
    let t = &s.t;
    let part = |v: bool, l: &str| (None, l.to_string(), s.source == v, Act::Source(v));
    let views = vec![part(false, "Diagram"), part(true, "Source")];
    let tabs = row()
        .px(8.0)
        .pt(8.0)
        .justify_end()
        .raise()
        .child(segment(t, "Diagram view", views).test_id("diagram-view"));
    let source = || {
        editable(s, para(src, MONO.lh(20.0), t.ink2), n, "diagram source")
            .px(16.0)
            .py(14.0)
    };
    let body = if s.source {
        source()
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
        // The column, without the border.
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
        // A diagram that does not parse shows its source, it never breaks the page.
        rune_mermaid::render(src, &style)
            .map(|d| {
                // It shrinks to three quarters and no further. What is wider than that scrolls.
                row()
                    .key(format!("figure-{n}"))
                    .mt(-6.0)
                    .scroll_x()
                    .child(gap())
                    .child(d.role("image").label("Flow diagram").test_id("diagram"))
                    .child(gap())
            })
            .unwrap_or_else(source)
    };
    col()
        .mt(4.0)
        .mb(16.0)
        .radius(8.0)
        .border(1.0, t.line)
        .clip_rounded(8.0)
        .child(tabs)
        .child(body)
        .child(el())
}
