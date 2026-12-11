//! The wiki shell: responsive 1200 px layout, hideable Seitenbaum with instant + full-text
//! search and hover-only actions, Wiki Start (`/wiki`), unified live-editable page with
//! breadcrumbs, "Auf dieser Seite" TOC rail / "Inhalt" popover, Unterseiten, Verlinkt von,
//! Move Picker, and Versions sheet.

use crate::i18n::messages;
use super::wiki_editor;
use super::*;
use crate::wiki::doc::HeadingItem;
use crate::wiki::{Drop, Dragged, Page, Status, Zone, model};
use rune::{Align, DragPayload, KeyEvent, ScrollSpec, Side, TextStyle};

/// Below 1140 px window width the Seitenbaum becomes a left drawer (adapted from the web's
/// 1200 px breakpoint so Zack Desktop's 1180 px default window opens with the tree visible).
const WIDE: f32 = 1140.0;
const TREE: f32 = 264.0;
const TOC_W: f32 = 216.0;
const READING_W: f32 = 680.0;
const ROW: f32 = 32.0;

static MORE: Icon = Icon { name: "zack-more", view: 16.0, body: r#"<g fill="currentColor"><circle cx="3.6" cy="8" r="1.2"/><circle cx="8" cy="8" r="1.2"/><circle cx="12.4" cy="8" r="1.2"/></g>"# }; // i18n-ignore: SVG artwork
static LIST_TOC: Icon = Icon { name: "zack-toc", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.6 4h10.8M4.6 8h8.8M4.6 12h6.8"/></g>"# }; // i18n-ignore: SVG artwork
static DOWNLOAD: Icon = Icon { name: "zack-download", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.6v7.6M5.2 7.4 8 10.2l2.8-2.8M2.8 12.8h10.4"/></g>"# }; // i18n-ignore: SVG artwork
static COPY: Icon = Icon { name: "zack-copy-doc", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="5.4" y="5.4" width="8.2" height="8.2" rx="1.6"/><path d="M10.6 5.4V3.8A1.4 1.4 0 0 0 9.2 2.4H3.8A1.4 1.4 0 0 0 2.4 3.8v5.4a1.4 1.4 0 0 0 1.4 1.4h1.6"/></g>"# }; // i18n-ignore: SVG artwork

fn wide(cx: &Cx<State>) -> bool {
    cx.window_size().0 >= WIDE
}

/// Computes `(rail_w, tree_w, page_area_w)` from the current window geometry.
fn layout_metrics(state: &State, cx: &Cx<State>) -> (f32, f32, f32) {
    let win_w = cx.window_size().0;
    let rail_w = if state.shell.compact { 64.0 } else { super::RAIL };
    let tree_w = if wide(cx) && !state.wiki.tree_hidden { TREE } else { 0.0 };
    let page_area_w = (win_w - rail_w - tree_w).max(0.0);
    (rail_w, tree_w, page_area_w)
}

fn title_edit(s: &mut State) -> &mut TextEdit {
    match &mut s.wiki.page {
        Some(page) => &mut page.title,
        None => &mut s.wiki.spare,
    }
}

pub fn view(state: &State, look: Look, cx: &Cx<State>) -> El {
    let is_wide = wide(cx);
    let show_tree = is_wide && !state.wiki.tree_hidden;
    let content = if let Some(page) = &state.wiki.page {
        page_view(state, page, look, cx)
    } else if state.wiki.opening.is_some() {
        column("wiki-opening", READING_W + 56.0, col().pt(80.0).items_center().child(label(messages::desktop_wiki_loading(), LEDE, text_3())))
    } else if let Some(slug) = &state.wiki.missing {
        missing(slug, is_wide, show_tree)
    } else if let Some(view) = state.wiki.views.open {
        column(
            "wiki-memory-view",
            READING_W + 56.0,
            col().w_full().children((!show_tree).then(|| row().pt(12.0).child(tree_toggle_button(is_wide)))).child(super::wiki_memory::view(state, view)),
        )
    } else {
        home(state, look, is_wide, show_tree)
    };
    let mut frame = row().key("wiki").w_full().grow(1.0).min_h(0.0);
    if show_tree {
        frame = frame.child(
            col()
                .key("wiki-aside")
                .w(TREE)
                .min_w(TREE)
                .h_full()
                .pt(8.0)
                .border_sides([0.0, 1.0, 0.0, 0.0], line())
                .child(tree(state, look, true)),
        );
    }
    frame.child(content)
}

/// A scrolling column centered at `max` wide (`max` includes 28 px padding on each side).
fn column(key: &str, max: f32, content: El) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .items_center()
        .child(col().w_full().max_w(max).px(28.0).pb(120.0).child(content))
}

fn missing(slug: &str, is_wide: bool, show_tree: bool) -> El {
    column(
        "wiki-missing",
        READING_W + 56.0,
        col()
            .w_full()
            .pt(12.0)
            .gap(14.0)
            .children((!show_tree).then(|| tree_toggle_button(is_wide)))
            .child(label(messages::desktop_wiki_page_missing(), CARD, text_1()).wrap())
            .child(label(messages::desktop_wiki_page_missing_detail(slug), LEDE, text_2()).wrap())
            .child(row().child(ghost("wiki-home", messages::desktop_wiki_go_wiki_home(), Some(&icons::WIKI), |s: &mut State, tx| s.wiki_show(tx)))),
    )
}

fn tree_toggle_button(is_wide: bool) -> El {
    if is_wide {
        round("wiki-tree-show", messages::desktop_wiki_show_page_tree(), &icons::SIDEBAR, |s: &mut State, _| {
            s.wiki.tree_hidden = false;
        })
    } else {
        round("wiki-drawer", messages::desktop_wiki_page_tree(), &icons::SIDEBAR, |s: &mut State, tx| {
            s.wiki.drawer = true;
            if let Some(slug) = s.wiki.current().map(str::to_string) {
                tx.focus(format!("doc-{slug}"), false);
            }
        })
    }
}

// ── Wiki Start (/wiki) ───────────────────────────────────────────────────────────────────────

fn new_button() -> El {
    row()
        .key("wiki-new")
        .role("button")
        .label(messages::desktop_wiki_new_page())
        .help(messages::desktop_wiki_new_page_shortcut(crate::keys::hint("wiki.new")))
        .focusable(true)
        .press_on_return()
        .h(36.0)
        .pl(12.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .radius(999.0)
        .fill(fill_1())
        .border(1.0, line())
        .hover_fill(fill_2())
        .hover_border(line_strong())
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(|s: &mut State, tx| s.wiki_new(tx))
        .child(icon(&icons::PLUS, 14.0, text_2()))
        .child(label(messages::desktop_wiki_new_page(), META_STRONG, text_1()))
        .child(keycap("N"))
}

fn home(state: &State, _look: Look, is_wide: bool, show_tree: bool) -> El {
    let docs = state.wiki.list();
    let count = messages::desktop_wiki_page_count(docs.len() as i64);
    let right_controls = row()
        .gap(8.0)
        .center_y()
        .children((!show_tree).then(|| tree_toggle_button(is_wide)))
        // An empty wiki offers "Erste Seite anlegen" instead (as on the web).
        .children((!docs.is_empty()).then(new_button));

    let mut page = col()
        .w_full()
        .gap(16.0)
        .child(header(messages::nav_wiki(), Some(count), Some(right_controls)).px(0.0));

    match &state.wiki.docs {
        None => return column("wiki-home", 840.0, page.child(label(messages::desktop_wiki_loading(), LEDE, text_3()).pt(16.0))),
        Some(Err(error)) => {
            return column(
                "wiki-home",
                840.0,
                page.child(
                    col()
                        .key("wiki-error")
                        .pt(16.0)
                        .gap(12.0)
                        .child(label(error.one_line(), LEDE, text_2()).wrap())
                        .child(row().child(ghost("wiki-retry", messages::desktop_wiki_try_again(), None, |s: &mut State, tx| s.wiki_load_docs(tx)))),
                ),
            );
        }
        Some(Ok(_)) => {}
    }

    if docs.is_empty() {
        page = page.child(
            col()
                .key("wiki-empty")
                .w_full()
                .py(56.0)
                .gap(16.0)
                .items_center()
                .child(label(messages::desktop_wiki_wiki_empty_hint(), LEDE, text_2()).wrap().max_w(460.0))
                .child(primary(state, "wiki-first", messages::desktop_wiki_first_page(), 210.0, |s: &mut State, tx| s.wiki_new(tx))),
        );
        return column("wiki-home", 840.0, page);
    }

    // Inline search box on Home whenever the Seitenbaum isn't docked beside it (`wiki-design.md:17`).
    if !show_tree {
        page = page.child(home_search(state));
    }

    let data = state.model.data.as_ref();

    // 1. Angeheftet (shown when any pages are pinned).
    let pinned = state.wiki.pinned_docs();
    if !pinned.is_empty() {
        let mut grid = col().key("wiki-home-pinned").w_full().gap(10.0);
        let cols = if is_wide { 2 } else { 1 };
        for chunk in pinned.chunks(cols) {
            let mut r = row().w_full().gap(12.0);
            for doc in chunk {
                r = r.child(recent_tile(state, doc, data));
            }
            if cols == 2 && chunk.len() == 1 {
                r = r.child(el().grow(1.0).w(0.0));
            }
            grid = grid.child(r);
        }
        page = page.child(
            col()
                .w_full()
                .gap(8.0)
                .child(label(messages::desktop_wiki_pinned(), EYEBROW, text_2()))
                .child(grid),
        );
    }

    // 2. Zuletzt bearbeitet (up to 8 cards, with who and when per `wiki-design.md:17`).
    let mut recent: Vec<&model::DocItem> = docs.iter().collect();
    recent.sort_by_key(|d| std::cmp::Reverse(model::parse_time(&d.updated_at)));
    recent.truncate(8);
    let mut grid = col().key("wiki-recent").w_full().gap(10.0);
    let cols = if is_wide { 2 } else { 1 };
    for chunk in recent.chunks(cols) {
        let mut r = row().w_full().gap(12.0);
        for doc in chunk {
            r = r.child(recent_tile(state, doc, data));
        }
        if cols == 2 && chunk.len() == 1 {
            r = r.child(el().grow(1.0).w(0.0));
        }
        grid = grid.child(r);
    }
    page = page.child(
        col()
            .w_full()
            .gap(8.0)
            .child(label(messages::desktop_wiki_recently_edited(), EYEBROW, text_2()))
            .child(grid),
    );

    // 3. Projekte (each section with its top pages per `wiki-design.md:17`).
    let sections = state.wiki.sections(data);
    if !sections.is_empty() {
        let mut proj_grid = col().key("wiki-home-projects").w_full().gap(10.0);
        for chunk in sections.chunks(cols) {
            let mut r = row().w_full().gap(12.0).items_stretch();
            for sec in chunk {
                r = r.child(project_card(sec, data));
            }
            if cols == 2 && chunk.len() == 1 {
                r = r.child(el().grow(1.0).w(0.0));
            }
            proj_grid = proj_grid.child(r);
        }
        page = page.child(
            col()
                .w_full()
                .gap(8.0)
                .pt(4.0)
                .child(label(messages::nav_projects(), EYEBROW, text_2()))
                .child(proj_grid),
        );
    }

    column("wiki-home", 840.0, page)
}

fn home_search(state: &State) -> El {
    let mut box_ = col().w_full().gap(8.0).child(
        well(row().h(38.0).w_full().px(12.0).gap(8.0).center_y().radius(999.0))
            .child(icon(&icons::SEARCH, 14.0, text_2()))
            .child(
                text_input(&state.wiki.search, META)
                    .key("wiki-search")
                    .label(messages::desktop_wiki_search_pages())
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(text_1())
                    .placeholder(messages::desktop_wiki_search_pages(), text_3())
                    .on_edit(|s: &mut State| &mut s.wiki.search),
            )
            .child(keycap("/")),
    );
    if !state.wiki.search.text.trim().is_empty() {
        let (title_hits, text_hits) = state.wiki.search_results();
        let mut results = tile(col().key("wiki-home-hits").w_full().padding(8.0).gap(2.0).radius(14.0));
        let mut idx = 0usize;
        if !title_hits.is_empty() {
            results = results.child(label(messages::desktop_wiki_pages(), EYEBROW, text_3()).px(8.0).pb(2.0));
            for (slug, title) in title_hits {
                results = results.child(search_hit_row(state, &slug, &title, None, idx));
                idx += 1;
            }
        }
        if !text_hits.is_empty() {
            results = results.child(label(messages::desktop_wiki_in_body(), EYEBROW, text_3()).px(8.0).pt(6.0).pb(2.0));
            for hit in text_hits {
                results = results.child(search_hit_row(state, &hit.slug, &hit.title, hit.snippet.as_deref(), idx));
                idx += 1;
            }
        }
        if idx == 0 {
            results = results.child(
                label(messages::desktop_wiki_search_empty(state.wiki.search.text.trim()), META, text_3())
                    .px(8.0)
                    .py(4.0),
            );
        }
        box_ = box_.child(results);
    }
    box_
}

fn project_card(section: &model::Section, data: Option<&crate::api::Snapshot>) -> El {
    let project = section
        .project
        .as_ref()
        .and_then(|slug| data.and_then(|d| d.projects.iter().find(|p| &p.slug == slug)));
    let hue = project.map_or(silber(), |p| project_hue(data, p));
    let total_pages: usize = section.nodes.iter().map(|n| model::subtree(n).len()).sum();
    let count_text = messages::desktop_wiki_page_count(total_pages as i64);
    let new_scope = section.project.clone();
    let key_id = section.project.as_deref().unwrap_or("__general");

    let mut card = tile(
        col()
            .key(format!("wiki-home-sec-{key_id}"))
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .px(16.0)
            .py(14.0)
            .gap(8.0)
            .radius(16.0),
    )
    .child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(bead(hue, 8.0))
            .child(label(&section.label, TITLE, text_1()).truncate().grow(1.0).min_w(0.0))
            .child(label(count_text, KEY, text_3()))
            .child(
                el().key(format!("wiki-home-sec-new-{key_id}"))
                    .role("button")
                    .label(messages::desktop_wiki_new_page_in_section(&section.label))
                    .help(messages::desktop_wiki_new_page())
                    .size(24.0, 24.0)
                    .center()
                    .radius(7.0)
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, tx| s.wiki_new_in_project(new_scope.clone(), tx))
                    .child(icon(&icons::PLUS, 13.0, text_3())),
            ),
    );

    let mut pages_list = col().w_full().gap(2.0);
    for node in section.nodes.iter().take(4) {
        let slug = node.doc.slug.clone();
        let sub_count = model::subtree(node).len().saturating_sub(1);
        pages_list = pages_list.child(
            row()
                .key(format!("wiki-home-p-{}", node.doc.slug))
                .role("link")
                .label(&node.doc.title)
                .focusable(true)
                .press_on_return()
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(7.0)
                .center_y()
                .radius(8.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| s.wiki_open(&slug, tx))
                .child(icon(&icons::WIKI, 12.0, text_3()))
                .child(label(&node.doc.title, META, text_2()).truncate().grow(1.0).min_w(0.0))
                .children((sub_count > 0).then(|| label(format!("+{sub_count}"), KEY, text_3()))),
        );
    }
    card = card.child(pages_list);
    card
}

fn recent_tile(state: &State, doc: &model::DocItem, data: Option<&crate::api::Snapshot>) -> El {
    let project = doc.project.as_ref().and_then(|slug| data.and_then(|d| d.projects.iter().find(|p| &p.slug == slug)));
    let hue = project.map_or(silber(), |p| project_hue(data, p));
    let slug = doc.slug.clone();
    let who = doc
        .editor
        .as_deref()
        .and_then(|handle| actor_name(state, Some(handle), Some(handle)).or_else(|| Some(format!("@{handle}"))));
    let when = ago(Some(&doc.updated_at)).unwrap_or_else(|| model::edited_at(&doc.updated_at));
    let meta_right = match who {
        Some(name) if !when.is_empty() => format!("{name} · {when}"),
        Some(name) => name,
        None => when,
    };
    let card = tile(
        col()
            .key(format!("wiki-recent-{}", doc.slug))
            .role("link")
            .label(&doc.title)
            .focusable(true)
            .press_on_return()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .min_h(88.0)
            .px(16.0)
            .py(14.0)
            .gap(10.0)
            .justify_between()
            .radius(16.0)
            .hover_fill(fill_1())
            .press_scale(0.985)
            .motion(rune::tok::motion::SNAPPY)
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            .on_press_tx(move |s: &mut State, tx| s.wiki_open(&slug, tx)),
    )
    .child(label(&doc.title, TITLE, text_1()).w_full().wrap().max_lines(2))
    .children((doc.kind.as_deref() == Some("playbook") || doc.stale).then(|| {
        // The web's chips beside a recent page: a playbook, and one past its review period.
        row()
            .gap(6.0)
            .children((doc.kind.as_deref() == Some("playbook")).then(|| chip_small(messages::desktop_wiki_playbook(), fill_1(), line(), text_2())))
            .children(doc.stale.then(|| chip_small(messages::desktop_wiki_review(), bernstein().alpha(0.14), bernstein().alpha(0.42), text_1())))
    }))
    .child(
        row()
            .w_full()
            .gap(7.0)
            .center_y()
            .child(bead(hue, 7.0))
            .child(label(project.map_or(messages::desktop_wiki_general(), |p| p.name.as_str()), META, text_2()).truncate().shrink().min_w(0.0))
            .child(el().grow(1.0))
            .children((!meta_right.is_empty()).then(|| label(meta_right, META, text_3()).truncate())),
    );
    document_menu(card, &doc.id, &doc.slug, None)
}

fn chip_small(text: &str, fill: Color, border: Color, color: Color) -> El {
    row().h(22.0).px(8.0).center_y().radius(999.0).fill(fill).border(1.0, border).child(label(text, META, color))
}

// ── Seitenbaum (Tree) ────────────────────────────────────────────────────────────────────────

pub fn tree(state: &State, _look: Look, docked: bool) -> El {
    let search_bar = row()
        .w_full()
        .px(10.0)
        .pb(8.0)
        .gap(6.0)
        .center_y()
        .child(
            well(row().h(34.0).grow(1.0).min_w(0.0).px(10.0).gap(7.0).center_y().radius(999.0))
                .child(icon(&icons::SEARCH, 13.0, text_2()))
                .child(
                    text_input(&state.wiki.search, META)
                        .key("wiki-search")
                        .label(messages::desktop_wiki_search_pages())
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .color(text_1())
                        .placeholder(messages::desktop_wiki_search_pages(), text_3())
                        .on_edit(|s: &mut State| &mut s.wiki.search),
                )
                .children(state.wiki.search.text.is_empty().then(|| keycap("/"))),
        )
        .children(docked.then(|| {
            el().key("wiki-tree-hide")
                .role("button")
                .label(messages::desktop_wiki_hide_page_tree())
                .help(messages::desktop_wiki_hide_page_tree())
                .size(30.0, 30.0)
                .center()
                .radius(8.0)
                .hover_fill(fill_1())
                .on_press_tx(|s: &mut State, _| s.wiki.tree_hidden = true)
                .child(icon(&icons::SIDEBAR, 14.0, text_3()))
        }));

    let new_row = row()
        .w_full()
        .px(10.0)
        .pb(10.0)
        .child(
            row()
                .key("wiki-tree-new")
                .role("button")
                .label(messages::desktop_wiki_new_page())
                .help(messages::desktop_wiki_new_page_shortcut(crate::keys::hint("wiki.new")))
                .focusable(true)
                .press_on_return()
                .w_full()
                .h(32.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .fill(fill_1())
                .border(1.0, line())
                .hover_fill(fill_2())
                .on_press_tx(|s: &mut State, tx| s.wiki_new(tx))
                .child(icon(&icons::PLUS, 13.0, text_2()))
                .child(label(messages::desktop_wiki_new_page(), META_STRONG, text_1()).grow(1.0))
                .child(keycap("N")),
        );

    let body = if state.wiki.search.text.trim().is_empty() {
        rows(state)
    } else {
        hits(state)
    };
    col().key("wiki-tree").w_full().grow(1.0).min_h(0.0).child(search_bar).child(new_row).child(body)
}

fn search_hit_row(state: &State, slug: &str, title: &str, snippet: Option<&str>, index: usize) -> El {
    let active = state.wiki.current() == Some(slug);
    let selected = state.wiki.search_selected == index;
    let open = slug.to_string();
    let has_snippet = snippet.is_some_and(|s| !s.trim().is_empty());
    let mut item = row()
        .key(format!("hit-{slug}"))
        .role("link")
        .label(title)
        .focusable(true)
        .press_on_return()
        .w_full()
        .min_h(ROW)
        .px(10.0)
        .py(if has_snippet { 6.0 } else { 0.0 })
        .gap(8.0)
        .center_y()
        .radius(10.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 0.0, strom().alpha(0.7))
        .on_press_tx(move |s: &mut State, tx| {
            s.wiki.search.clear();
            s.wiki.hits = None;
            s.wiki.search_selected = 0;
            s.wiki_open(&open, tx);
        })
        .child(icon(&icons::WIKI, 13.0, text_3()))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label(title, META, if active || selected { text_1() } else { text_2() }).truncate())
                .children(snippet.filter(|s| !s.trim().is_empty()).map(|s| {
                    label(s, KEY, text_3()).w_full().wrap().max_lines(2)
                })),
        );
    if active || selected {
        item = lit(item);
    }
    item
}

fn hits(state: &State) -> El {
    let mut list = col()
        .key("wiki-hits")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(10.0)
        .pb(24.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    let query = state.wiki.search.text.trim();
    let (title_hits, text_hits) = state.wiki.search_results();
    let mut idx = 0usize;
    if !title_hits.is_empty() {
        list = list.child(label(messages::desktop_wiki_pages(), EYEBROW, text_3()).pl(10.0).pb(3.0));
        for (slug, title) in &title_hits {
            list = list.child(search_hit_row(state, slug, title, None, idx));
            idx += 1;
        }
    }
    if !text_hits.is_empty() {
        list = list.child(label(messages::desktop_wiki_in_body(), EYEBROW, text_3()).pl(10.0).pt(8.0).pb(3.0));
        for hit in &text_hits {
            list = list.child(search_hit_row(state, &hit.slug, &hit.title, hit.snippet.as_deref(), idx));
            idx += 1;
        }
    }
    match &state.wiki.hits {
        Some((_, Err(error))) => list.child(label(error.one_line(), META, text_3()).wrap().px(10.0).pt(6.0)),
        Some((q, Ok(_))) if q == query && idx == 0 => {
            list.child(label(messages::desktop_wiki_search_empty(query), META, text_3()).wrap().px(10.0).pt(6.0))
        }
        _ if idx == 0 => list.child(label(messages::desktop_wiki_searching(), META, text_3()).px(10.0).pt(6.0)),
        _ => list,
    }
}

fn rows(state: &State) -> El {
    let sections = state.wiki.sections(state.model.data.as_ref());
    let collapsed = &state.wiki.collapsed;
    let visible = model::visible_rows(&sections, collapsed);
    let current = state.wiki.current();
    let focused = state.wiki.focused.as_deref().or(current).or(visible.first().map(|r| r.node.doc.slug.as_str()));
    let mut list = col()
        .key("wiki-rows")
        .role("tree")
        .label(messages::desktop_wiki_page_tree())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(10.0)
        .pb(24.0)
        .gap(14.0)
        .scroll(ScrollSpec { stick_bottom: false });
    if state.wiki.docs.is_none() {
        return list.child(label(messages::desktop_wiki_loading(), META, text_3()).pl(10.0));
    }

    // Angeheftet section at top of Seitenbaum (when any pages are pinned).
    let pinned = state.wiki.pinned_docs();
    if !pinned.is_empty() {
        let mut pin_block = col().key("wiki-pinned-section").w_full().gap(1.0)
            .child(label(messages::desktop_wiki_pinned(), EYEBROW, text_3()).pl(10.0).pb(3.0));
        for doc in pinned {
            let open = doc.slug.clone();
            let active = current == Some(doc.slug.as_str());
            let mut r = row()
                .key(format!("doc-pin-{}", doc.slug))
                .role("link")
                .label(&doc.title)
                .w_full()
                .h(ROW)
                .px(10.0)
                .gap(7.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| s.wiki_open(&open, tx))
                .child(icon(&icons::PIN, 12.0, strom()))
                .child(label(&doc.title, if active { META_STRONG } else { META }, if active { text_1() } else { text_2() }).truncate().grow(1.0).min_w(0.0));
            if active {
                r = lit(r);
            }
            pin_block = pin_block.child(r);
        }
        list = list.child(pin_block);
    }

    for (index, section) in sections.iter().enumerate() {
        let project = section.project.clone();
        let section_key = project.clone().unwrap_or_else(|| "__general".into());
        let dropping = state.wiki.drop == Some(Drop::Section(project.clone()));
        let (hover_project, drop_project, new_project) = (project.clone(), project.clone(), project.clone());
        let mut head = row()
            .key(format!("wiki-section-{section_key}"))
            .w_full()
            .h(28.0)
            .pl(10.0)
            .pr(4.0)
            .center_y()
            .radius(9.0)
            .hover_group()
            .on_payload_hover(move |s: &mut State, hover: &rune::PayloadHover, _: &mut Tx| {
                s.wiki.drop = if hover.left() { None } else { Some(Drop::Section(hover_project.clone())) };
            })
            .on_payload_drop_as(move |s: &mut State, dragged: &Dragged, _, tx: &mut Tx| {
                s.wiki.drop = None;
                s.wiki_move(&dragged.0, model::Target::Section(drop_project.clone()), tx);
            })
            .child(label(&section.label, EYEBROW, text_3()).truncate().grow(1.0).min_w(0.0))
            .child(
                el().key(format!("wiki-section-new-{section_key}"))
                    .role("button")
                    .label(messages::desktop_wiki_new_page_in_section(&section.label))
                    .help(messages::desktop_wiki_new_page_in_section(&section.label))
                    .size(22.0, 22.0)
                    .center()
                    .radius(7.0)
                    .hover_fill(contrast().alpha(0.08))
                    .group_opacity(0.0, 1.0)
                    .on_press_tx(move |s: &mut State, tx| s.wiki_new_in_project(new_project.clone(), tx))
                    .child(icon(&icons::PLUS, 13.0, text_3())),
            );
        if dropping {
            head = head.fill(strom().alpha(0.15));
        }
        let head = collection_menu(head.focusable(true).label(&section.label), state, project);
        let mut block = col()
            .key(format!("wiki-block-{section_key}"))
            .w_full()
            .gap(1.0)
            .child(head);
        for row_ in visible.iter().filter(|r| r.section == index) {
            block = block.child(tree_row(state, row_, current, focused, collapsed));
        }
        list = list.child(block);
    }
    if sections.is_empty() {
        list = list.child(label(messages::desktop_wiki_no_pages(), META, text_3()).pl(10.0).pt(8.0));
    }
    // "Archiv (n)" at the end of the tree, opening the list (as on the web).
    let archived = model::archived_tops(&state.wiki.archived).len();
    if archived > 0 {
        list = list.child(
            row().w_full().pt(12.0).pl(4.0).child(
                row()
                    .key("wiki-archive")
                    .role("button")
                    .label(&messages::desktop_wiki_archive_count(archived))
                    .focusable(true)
                    .press_on_return()
                    .h(32.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(999.0)
                    .hover_fill(fill_2())
                    .focus_ring(2.0, 2.0, strom().alpha(0.7))
                    .on_press_tx(|s: &mut State, _| s.wiki.archive_open = true)
                    .child(icon(&icons::FOLDER, 14.0, text_3()))
                    .child(label(messages::desktop_wiki_archive_count(archived), META_STRONG, text_3())),
            ),
        );
    }
    // "Ruhend & Verblasst" and "Import-Prüfung" as quiet links at the foot (as on the web).
    list.child(super::wiki_memory::links(state))
}

fn tree_row(state: &State, row_: &model::Row<'_>, current: Option<&str>, focused: Option<&str>, collapsed: &std::collections::HashSet<String>) -> El {
    let node = row_.node;
    let doc = &node.doc;
    let slug = doc.slug.clone();
    let active = current == Some(doc.slug.as_str());
    let kids = !node.children.is_empty();
    let expanded = kids && !collapsed.contains(&doc.id);
    let zone = match &state.wiki.drop {
        Some(Drop::Row(s, zone)) if *s == doc.slug => Some(*zone),
        _ => None,
    };
    let indent = row_.depth as f32 * 14.0;
    let parent = row_.parent.map(|p| p.doc.slug.clone());
    let (open, hover_slug, drop_slug, drag_slug, add_slug, menu_slug, toggle_id) =
        (slug.clone(), slug.clone(), slug.clone(), slug.clone(), slug.clone(), slug.clone(), doc.id.clone());

    let mut item = row()
        .key(format!("doc-{slug}"))
        .role("treeitem")
        .label(&doc.title)
        .a11y_selected(active)
        .focusable(focused == Some(doc.slug.as_str()))
        .press_on_return()
        .w_full()
        .h(ROW)
        .pl(4.0 + indent)
        .pr(6.0)
        .gap(2.0)
        .center_y()
        .radius(10.0)
        .hover_fill(fill_1())
        .hover_group()
        .focus_ring(2.0, 0.0, strom().alpha(0.7))
        .on_press_tx(move |s: &mut State, tx| s.wiki_open(&open, tx))
        .draggable(move |_: &State| Some(DragPayload::new(Dragged(drag_slug.clone()))))
        .on_payload_hover(move |s: &mut State, hover: &rune::PayloadHover, _: &mut Tx| {
            s.wiki.drop = match hover.point() {
                Some(point) if !hover.left() => {
                    let zone = if point.y < point.h * 0.25 {
                        Zone::Before
                    } else if point.y > point.h * 0.75 {
                        Zone::After
                    } else {
                        Zone::Inside
                    };
                    Some(Drop::Row(hover_slug.clone(), zone))
                }
                _ => None,
            };
        })
        .on_payload_drop_as(move |s: &mut State, dragged: &Dragged, point: rune::PointerEvent, tx: &mut Tx| {
            s.wiki.drop = None;
            let target = if point.y < point.h * 0.25 {
                model::Target::Before { sibling: drop_slug.clone(), parent: parent.clone() }
            } else if point.y > point.h * 0.75 {
                model::Target::After { sibling: drop_slug.clone(), parent: parent.clone() }
            } else {
                model::Target::Inside(drop_slug.clone())
            };
            if dragged.0 != drop_slug {
                s.wiki_move(&dragged.0, target, tx);
            }
        });

    let chevron = if kids {
        el().key(format!("doc-toggle-{slug}"))
            .role("button")
            .label(if expanded { messages::desktop_wiki_collapse() } else { messages::desktop_wiki_expand() })
            .size(20.0, 20.0)
            .center()
            .radius(6.0)
            .hover_fill(contrast().alpha(0.08))
            .on_press_tx(move |s: &mut State, _| s.wiki_toggle(&toggle_id, None))
            .child(icon(&icons::CHEVRON, 12.0, text_3()).rotate(if expanded { std::f32::consts::FRAC_PI_2 } else { 0.0 }))
    } else {
        el().size(18.0, 20.0)
    };

    // Hover-only row actions pinned over the right edge so unhovered titles use 100% of row width!
    let menu_open = state.wiki.menu.as_deref() == Some(doc.slug.as_str());
    let actions_overlay = row()
        .pin(None, Some(3.0), Some(3.0), Some(3.0))
        .px(2.0)
        .gap(1.0)
        .center_y()
        .radius(8.0)
        .fill(sheet_fill().alpha(0.92))
        .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
        .child(
            el().key(format!("doc-add-{slug}"))
                .role("button")
                .label(messages::desktop_wiki_add_subpage_for(&doc.title))
                .help(messages::desktop_wiki_new_subpage())
                .size(24.0, 24.0)
                .center()
                .radius(7.0)
                .hover_fill(contrast().alpha(0.1))
                .on_press_tx(move |s: &mut State, tx| s.wiki_new_subpage(add_slug.clone(), tx))
                .child(icon(&icons::PLUS, 13.0, text_2())),
        )
        .child(
            el().key(format!("doc-menu-{slug}"))
                .role("button")
                .label(messages::desktop_wiki_page_actions(&doc.title))
                .help(messages::desktop_wiki_more())
                .size(24.0, 24.0)
                .center()
                .radius(7.0)
                .hover_fill(contrast().alpha(0.1))
                .on_press_tx(move |s: &mut State, _| {
                    s.wiki.menu = if s.wiki.menu.as_deref() == Some(menu_slug.as_str()) { None } else { Some(menu_slug.clone()) };
                })
                .child(icon(&MORE, 13.0, text_2())),
        );

    item = item
        .child(chevron)
        .child(
            label(&doc.title, if active { META_STRONG } else { META }, if active { text_1() } else { text_2() })
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pl(2.0),
        )
        .child(actions_overlay);

    if kids {
        item = item.expanded(expanded);
    }
    if active {
        item = lit(item);
    }
    let item = match zone {
        Some(Zone::Inside) => item.fill(strom().alpha(0.15)).border(1.5, strom().alpha(0.6)),
        Some(zone) => {
            let bar = el().h(2.0).radius(1.0).fill(strom()).pin(
                Some(10.0 + indent),
                if zone == Zone::Before { Some(-1.0) } else { None },
                Some(4.0),
                if zone == Zone::After { Some(-1.0) } else { None },
            );
            item.child(bar)
        }
        None => item,
    };
    document_menu(item, &doc.id, &doc.slug, kids.then_some(expanded))
}

fn document_menu(element: El, id: &str, slug: &str, expanded: Option<bool>) -> El {
    use super::context::{Item, references, with_checked_menu};
    let (id, slug) = (id.to_owned(), slug.to_owned());
    let (live_id, live_slug) = (id.clone(), slug.clone());
    with_checked_menu(
        element,
        move |s| s.wiki.list().iter().any(|doc| doc.id == live_id && doc.slug == live_slug),
        move |state| {
            let opened = slug.clone();
            let mut items = vec![Item::new(messages::desktop_wiki_open_page(), move |s, tx| s.wiki_open(&opened, tx))];
            if let Some(expanded) = expanded {
                let id = id.clone();
                items.push(Item::new(
                    if expanded { messages::desktop_wiki_collapse_subpages() } else { messages::desktop_wiki_expand_subpages() },
                    move |s, _| s.wiki_toggle(&id, None),
                ));
            }
            if !state.wiki.locked {
                let parent = slug.clone();
                items.push(Item::new(messages::desktop_wiki_new_subpage(), move |s, tx| s.wiki_new_subpage(parent.clone(), tx)));
                let pinned = state.wiki.list().iter().find(|d| d.slug == slug).is_some_and(model::DocItem::is_pinned);
                let pin_slug = slug.clone();
                items.push(Item::new(
                    if pinned { messages::desktop_wiki_unpin() } else { messages::desktop_wiki_pin() },
                    move |s, tx| s.wiki_toggle_pin(&pin_slug, tx),
                ));
                let move_slug = slug.clone();
                items.push(Item::new(messages::desktop_wiki_move(), move |s, tx| s.wiki_open_move(&move_slug, tx)));
                if state.wiki.current() == Some(slug.as_str()) {
                    let current = slug.clone();
                    items.push(Item::new(messages::desktop_wiki_versions(), move |s, tx| {
                        if s.wiki.current() == Some(current.as_str()) {
                            s.wiki_history(tx);
                        }
                    }));
                }
            }
            items.extend(references(id.clone(), format!("/wiki/{slug}")));
            if !state.wiki.locked {
                let archived = slug.clone();
                items.push(
                    Item::new(messages::desktop_wiki_archive(), move |s, tx| s.wiki_archive(&archived, tx)).danger(),
                );
            }
            items
        },
    )
}

fn collection_menu(head: El, state: &State, project: Option<String>) -> El {
    use super::context::{Item, link_items, references, with_checked_menu};
    let id = project.as_ref().and_then(|slug| {
        state.model.data.as_ref()?.projects.iter().find(|p| &p.slug == slug).map(|p| p.id.clone())
    });
    let live_project = project.clone().zip(id.clone());
    with_checked_menu(
        head,
        move |s| {
            live_project.as_ref().is_none_or(|(slug, id)| {
                s.model.data.as_ref().is_some_and(|data| {
                    data.projects.iter().any(|p| &p.slug == slug && &p.id == id)
                })
            })
        },
        move |state| {
            let mut items = Vec::new();
            if !state.wiki.locked {
                let scope = project.clone();
                items.push(Item::new(messages::desktop_wiki_new_page(), move |s, tx| s.wiki_new_in_project(scope.clone(), tx)));
            }
            if let Some(id) = &id {
                items.extend(references(id.clone(), "/wiki".into()));
            } else {
                items.extend(link_items("/wiki".into()));
            }
            items
        },
    )
}

// ── Page View ────────────────────────────────────────────────────────────────────────────────

fn status(page: &Page) -> El {
    if page.uploads > 0 {
        return label(messages::desktop_wiki_uploading(), META, text_3()).key("wiki-status");
    }
    match page.status {
        Status::Error => row()
            .key("wiki-status")
            .gap(6.0)
            .center_y()
            .child(label(messages::desktop_wiki_unsaved(), META, glut()))
            .child(
                label(messages::desktop_wiki_try_again(), META_STRONG, text_1())
                    .key("wiki-retry-save")
                    .role("button")
                    .label(messages::desktop_wiki_save_again())
                    .focusable(true)
                    .press_on_return()
                    .px(6.0)
                    .radius(6.0)
                    .hover_fill(fill_2())
                    .on_press_tx(|s: &mut State, tx| {
                        if let Some(page) = &mut s.wiki.page {
                            page.status = Status::Dirty;
                        }
                        s.wiki_save(tx);
                    }),
            ),
        Status::Refused(why) => label(why.message(), META, glut()).wrap().max_w(520.0).key("wiki-status"),
        Status::Saving | Status::Dirty => label(messages::settings_saving(), META, text_2()).key("wiki-status"),
        Status::Saved => label(messages::desktop_wiki_saved(), META, text_2()).key("wiki-status"),
        Status::Idle | Status::Conflict => el(),
    }
}

fn top_bar(state: &State, page: &Page, is_wide: bool, show_tree: bool, show_toc_button: bool) -> El {
    let data = state.model.data.as_ref();
    let project = page.doc.project_id.as_ref().and_then(|id| data.and_then(|d| d.projects.iter().find(|p| &p.id == id)));
    let project_name = project.map_or(messages::desktop_wiki_general(), |p| p.name.as_str());

    // Protect project pill with `min_w` so deep ancestors never crush it to a single letter!
    let mut trail = row()
        .key("wiki-trail")
        .role("navigation")
        .label(messages::desktop_wiki_path())
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .center_y()
        .child(
            row()
                .key("wiki-project")
                .role("button")
                .label(messages::desktop_wiki_select_project())
                .help(messages::desktop_wiki_switch_project())
                .focusable(true)
                .press_on_return()
                .h(30.0)
                .px(9.0)
                .gap(6.0)
                .min_w(72.0)
                .max_w(180.0)
                .center_y()
                .radius(999.0)
                .hover_fill(fill_2())
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .on_press_tx(|s: &mut State, _| {
                    s.wiki.project_menu = !s.wiki.project_menu;
                    s.wiki.page_menu = false;
                })
                .child(icon(&icons::FOLDER, 13.0, text_2()))
                .child(label(project_name, META_STRONG, text_2()).truncate().min_w(0.0)),
        );

    let ancestors = model::ancestors(state.wiki.list(), page.doc.parent_id.as_deref());
    let display_ancestors: Vec<&model::DocItem> = if ancestors.len() > 2 {
        trail = trail
            .child(label("›", META, text_3()))
            .child(label("…", META, text_3()).px(2.0));
        ancestors[ancestors.len() - 2..].to_vec()
    } else {
        ancestors
    };
    for parent in display_ancestors {
        let slug = parent.slug.clone();
        let crumb = row()
            .key(format!("wiki-crumb-{}", parent.slug))
            .role("link")
            .label(&parent.title)
            .focusable(true)
            .press_on_return()
            .h(30.0)
            .center_y()
            .shrink()
            .min_w(44.0)
            .max_w(180.0)
            .radius(5.0)
            .px(4.0)
            .hover_fill(fill_2())
            .child(label(&parent.title, META_STRONG, text_2()).truncate().min_w(0.0))
            .on_press_tx(move |s: &mut State, tx| s.wiki_open(&slug, tx));
        trail = trail
            .child(label("›", META, text_3()))
            .child(document_menu(crumb, &parent.id, &parent.slug, None));
    }

    let current_slug = page.slug().to_string();
    let pin_slug = current_slug.clone();
    let copy_slug = current_slug.clone();
    let is_pinned = page.doc.is_pinned();
    let pin_btn = el()
        .key("wiki-pin")
        .role("button")
        .label(if is_pinned { messages::desktop_wiki_unpin() } else { messages::desktop_wiki_pin() })
        .help(if is_pinned { messages::desktop_wiki_unpin_from_pinned() } else { messages::desktop_wiki_pin() })
        .focusable(true)
        .press_on_return()
        .size(34.0, 34.0)
        .center()
        .radius(999.0)
        .fill(if is_pinned { strom().alpha(0.16) } else { Color::TRANSPARENT })
        .hover_fill(if is_pinned { strom().alpha(0.24) } else { fill_1() })
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(move |s: &mut State, tx| s.wiki_toggle_pin(&pin_slug, tx))
        .child(icon(&icons::PIN, 15.0, if is_pinned { strom() } else { text_2() }));

    let page_actions = row()
        .gap(4.0)
        .center_y()
        .children(show_toc_button.then(|| {
            ghost("wiki-toc-btn", messages::desktop_wiki_contents(), Some(&LIST_TOC), |s: &mut State, _| {
                if let Some(p) = &mut s.wiki.page {
                    p.toc_menu = !p.toc_menu;
                }
            })
        }))
        .child(pin_btn)
        .child(round(
            "wiki-copy-link",
            messages::desktop_wiki_copy_link(),
            &icons::LINK,
            move |s: &mut State, tx| s.wiki_copy_link(&copy_slug, tx),
        ))
        .child(round("wiki-versions-open", messages::desktop_wiki_versions(), &icons::HISTORY, |s: &mut State, tx| s.wiki_history(tx)))
        .child(round("wiki-more", messages::desktop_wiki_page_info(), &MORE, |s: &mut State, _| {
            s.wiki.page_menu = !s.wiki.page_menu;
            s.wiki.project_menu = false;
        }));

    row()
        .key("wiki-bar")
        .w_full()
        .h(52.0)
        .pt(4.0)
        .gap(6.0)
        .center_y()
        .children((!show_tree).then(|| tree_toggle_button(is_wide)))
        .child(trail)
        .child(document_menu(page_actions, &page.doc.id, page.slug(), None))
}

fn banner(key: &str, text: El, actions: El, warn: bool) -> El {
    let base = row()
        .key(key)
        .role(if warn { "alert" } else { "status" })
        .w_full()
        .mt(8.0)
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .radius(14.0);
    let base = if warn { base.fill(bernstein().alpha(0.1)).border(1.0, bernstein().alpha(0.38)) } else { tile(base) };
    base.child(text.grow(1.0).min_w(220.0).shrink()).child(row().gap(6.0).child(actions))
}

fn actor_name(state: &State, id: Option<&str>, handle: Option<&str>) -> Option<String> {
    let data = state.model.data.as_ref()?;
    data.actor(id, handle).map(|a| a.name.clone())
}

fn toc_rail(headings: &[HeadingItem], active_line: Option<usize>) -> El {
    let mut items = col().w_full().gap(2.0);
    for (idx, h) in headings.iter().enumerate() {
        let on = active_line == Some(h.line);
        let indent = (h.level.saturating_sub(1).min(2) as f32) * 12.0;
        let offset = h.offset;
        let mut btn = row()
            .key(format!("wiki-toc-{idx}"))
            .role("link")
            .label(&h.text)
            .w_full()
            .min_h(26.0)
            .pl(8.0 + indent)
            .pr(6.0)
            .py(3.0)
            .center_y()
            .radius(7.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| s.wiki_jump_heading(offset, tx))
            .child(
                label(&h.text, if on { META_STRONG } else { META }, if on { text_1() } else { text_3() })
                    .truncate()
                    .w_full(),
            );
        if on {
            btn = btn.fill(fill_1()).border_sides([0.0, 0.0, 0.0, 2.0], strom());
        }
        items = items.child(btn);
    }
    col()
        .key("wiki-toc-rail")
        .w(TOC_W)
        .min_w(TOC_W)
        .h_full()
        .pt(68.0)
        .px(14.0)
        .pb(32.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], line())
        .scroll(ScrollSpec { stick_bottom: false })
        .child(label(messages::desktop_wiki_on_this_page(), EYEBROW, text_3()).pl(8.0))
        .child(items)
}

fn subpages_section(state: &State, page: &Page) -> Option<El> {
    let children = state.wiki.children_of(&page.doc.id);
    if children.is_empty() {
        return None;
    }
    let parent_slug = page.slug().to_string();
    let mut list = col().w_full().gap(6.0);
    for child in children {
        let slug = child.slug.clone();
        let when = ago(Some(&child.updated_at)).unwrap_or_else(|| model::edited_at(&child.updated_at));
        list = list.child(
            tile(
                row()
                    .key(format!("wiki-subpage-{}", child.slug))
                    .role("link")
                    .label(&child.title)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .h(42.0)
                    .px(14.0)
                    .gap(10.0)
                    .center_y()
                    .radius(12.0)
                    .hover_fill(fill_1())
                    .on_press_tx(move |s: &mut State, tx| s.wiki_open(&slug, tx)),
            )
            .child(icon(&icons::WIKI, 14.0, text_2()))
            .child(label(&child.title, STRONG, text_1()).truncate().grow(1.0).min_w(0.0))
            .children((!when.is_empty()).then(|| label(when, KEY, text_3()))),
        );
    }
    Some(
        col()
            .key("wiki-subpages")
            .w_full()
            .pt(28.0)
            .mt(16.0)
            .gap(10.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], line())
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(label(messages::desktop_wiki_subpages(), EYEBROW, text_2()).grow(1.0))
                    .child(ghost("wiki-subpages-add", messages::desktop_wiki_new_subpage(), Some(&icons::PLUS), move |s: &mut State, tx| {
                        s.wiki_new_subpage(parent_slug.clone(), tx);
                    })),
            )
            .child(list),
    )
}

fn backlinks_section(state: &State, page: &Page) -> Option<El> {
    let links = page.backlinks.as_ref().filter(|v| !v.is_empty())?;
    let data = state.model.data.as_ref();
    let mut list = col().w_full().gap(4.0);
    for link in links {
        let open = link.slug.clone();
        let project = link
            .project
            .as_ref()
            .and_then(|s| data.and_then(|d| d.projects.iter().find(|p| &p.slug == s)));
        let hue = project.map_or(silber(), |p| project_hue(data, p));
        let proj_name = project.map_or(messages::desktop_wiki_general(), |p| p.name.as_str());
        list = list.child(
            row()
                .key(format!("wiki-backlink-{}", link.slug))
                .role("link")
                .label(&link.title)
                .w_full()
                .h(34.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| s.wiki_open(&open, tx))
                .child(icon(&icons::LINK, 13.0, text_3()))
                .child(label(&link.title, META, text_1()).truncate().grow(1.0).min_w(0.0))
                .child(bead(hue, 6.0))
                .child(label(proj_name, KEY, text_3())),
        );
    }
    Some(
        col()
            .key("wiki-backlinks")
            .w_full()
            .pt(24.0)
            .mt(12.0)
            .gap(8.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], line())
            .child(label(messages::desktop_wiki_backlinks(), EYEBROW, text_2()))
            .child(list),
    )
}

fn page_view(state: &State, page: &Page, look: Look, cx: &Cx<State>) -> El {
    let is_wide = wide(cx);
    let show_tree = is_wide && !state.wiki.tree_hidden;
    let (_, _, page_area_w) = layout_metrics(state, cx);
    let headings = page.doc_editor.headings();
    let show_toc_rail = page.preview.is_none() && page_area_w >= 1000.0 && headings.len() >= 2;
    let show_toc_button = page.preview.is_none() && !show_toc_rail && headings.len() >= 2;
    let text_area_w = if show_toc_rail { (page_area_w - TOC_W).max(0.0) } else { page_area_w };
    state.wiki.reading_w.set((text_area_w.min(READING_W + 56.0) - 56.0).max(200.0));

    let mut content = col()
        .key("wiki-article")
        .w_full()
        .child(top_bar(state, page, is_wide, show_tree, show_toc_button));

    if let Some(theirs) = &page.conflict {
        let who = actor_name(state, theirs.updated_by.as_deref(), None).unwrap_or_else(|| messages::desktop_wiki_someone().into());
        content = content.child(banner(
            "wiki-conflict",
            label(messages::desktop_wiki_edit_conflict(who), META, text_1()).wrap(),
            row()
                .gap(6.0)
                .child(ghost("wiki-take-theirs", messages::desktop_wiki_load_new_version(), None, |s: &mut State, tx| s.wiki_take_theirs(tx)))
                .child(ghost("wiki-keep-mine", messages::desktop_wiki_keep_mine(), None, |s: &mut State, tx| s.wiki_keep_mine(tx))),
            true,
        ));
    }
    if let Some(at) = &page.draft {
        content = content.child(banner(
            "wiki-draft",
            label(messages::desktop_wiki_recover_draft(model::edited_at(at)), META, text_1()).wrap(),
            row()
                .gap(6.0)
                .child(ghost("wiki-keep-draft", messages::desktop_wiki_save_draft(), None, |s: &mut State, tx| s.wiki_keep_draft(tx)))
                .child(ghost("wiki-discard-draft", messages::desktop_wiki_discard(), None, |s: &mut State, _| s.wiki_discard_draft())),
            true,
        ));
    }

    if let Some((version, _)) = &page.preview {
        let who = actor_name(state, None, Some(&version.actor));
        let when = model::edited_at(&version.at);
        let text = if let Some(who) = who {
            messages::desktop_wiki_named_version(when, who)
        } else {
            messages::desktop_wiki_version(when)
        };
        let restore = version.id.clone();
        let busy = page.restoring;
        content = content
            .child(banner(
                "wiki-preview",
                label(text, META, text_1()).wrap(),
                row()
                    .gap(6.0)
                    .child(ghost("wiki-restore", if busy { messages::desktop_wiki_restoring() } else { messages::desktop_wiki_restore_version() }, None, move |s: &mut State, tx| {
                        if !s.wiki.page.as_ref().is_some_and(|p| p.restoring) {
                            s.wiki_restore(restore.clone(), tx);
                        }
                    }))
                    .child(ghost("wiki-preview-back", messages::desktop_wiki_back(), None, |s: &mut State, _| {
                        if let Some(page) = s.wiki.page.as_mut().filter(|p| !p.restoring) {
                            page.preview = None;
                        }
                    })),
                false,
            ))
            .child(label(if version.title.is_empty() { messages::desktop_wiki_untitled() } else { &version.title }, PAGE, text_1()).w_full().wrap().pt(20.0).pb(20.0))
            .child(super::wiki_editor::preview_body(state, &page.preview_parts));
        return column("wiki-page", READING_W + 56.0, content);
    }

    // Title + meta line (`"Geändert von <name> · vor 3 Min."` per `wiki-design.md:16`).
    let author = actor_name(state, page.doc.updated_by.as_deref(), page.doc.editor.as_deref().or(page.doc.updated_by.as_deref()));
    let rel = ago(Some(&page.doc.updated_at)).unwrap_or_else(|| model::edited_at(&page.doc.updated_at));
    let mut meta = match author {
        Some(who) => messages::desktop_wiki_edited_by(who),
        None => messages::desktop_wiki_edited().to_string(),
    };
    if !rel.is_empty() {
        meta.push_str(&format!(" · {rel}"));
    }

    content = content.child(
        col()
            .w_full()
            .pt(18.0)
            .pb(18.0)
            .gap(8.0)
            .child(if state.wiki.locked {
                label(if page.title.text.is_empty() { messages::desktop_wiki_untitled() } else { &page.title.text }, PAGE, text_1()).key("wiki-title").wrap().w_full()
            } else {
                text_input(&page.title, PAGE)
                    .key("wiki-title")
                    .label(messages::errors_field_timeline_title())
                    .w_full()
                    .color(text_1())
                    .placeholder(messages::desktop_wiki_untitled(), text_3())
                    .on_edit(title_edit)
                    .on_input_change(|s: &mut State, tx: &mut Tx| s.wiki_title_changed(tx))
                    .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                        if matches!(event.key, rune::Key::Enter | rune::Key::Down) && !event.mods.shift {
                            if let Some(page) = &mut s.wiki.page {
                                page.doc_editor.edit.set_caret(0);
                            }
                            tx.focus("wiki-body", true);
                            return true;
                        }
                        false
                    })
                    .on_focus_change(|s: &mut State, focused: bool, tx: &mut Tx| {
                        if !focused {
                            s.wiki_flush(tx);
                        }
                    })
            })
            // The save state sits beside who changed the page, so the top bar stays one line (as on the web).
            .child(
                row()
                    .key("wiki-meta")
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(meta, META, text_3()).help(model::edited_at(&page.doc.updated_at)).truncate().shrink().min_w(0.0))
                    .child(status(page)),
            ),
    );

    // Direct live-editable rich body (or read-only when sign-out locks the wiki).
    let body_el = if state.wiki_editing() {
        wiki_editor::body(state, page, look)
            .on_drop_files(|s: &mut State, paths: &[std::path::PathBuf], tx: &mut Tx| {
                s.wiki_drop_files(paths, tx);
            })
            .on_drop_hover(|s: &mut State, over: bool, _: &mut Tx| s.wiki.file_hover = over)
    } else {
        super::markdown::render(state, &page.markdown(), false).min_h(240.0)
    };

    content = content
        .child(super::wiki_memory::top(state, page))
        .child(body_el)
        .child(super::wiki_memory::bottom(state, page))
        .children(subpages_section(state, page))
        .children(backlinks_section(state, page));

    let mut page_col = column("wiki-page", READING_W + 56.0, content);
    if state.wiki.file_hover && state.wiki_editing() {
        page_col = page_col.child(
            el().key("wiki-drop-overlay")
                .pin(Some(12.0), Some(12.0), Some(12.0), Some(12.0))
                .radius(22.0)
                .border(1.5, strom().alpha(0.6))
                .fill(strom().alpha(0.06))
                .center()
                .child(float(row().px(16.0).py(10.0).radius(999.0), look.blur).child(label(messages::desktop_wiki_drop_to_insert(), META_STRONG, text_1()))),
        );
    }

    if show_toc_rail {
        row()
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(page_col)
            .child(toc_rail(&headings, page.doc_editor.active_heading_line()))
    } else {
        page_col
    }
}

// ── Overlays ─────────────────────────────────────────────────────────────────────────────────

fn menu_item(key: String, caption: &str, glyph: Option<&'static Icon>, danger: bool, enabled: bool, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let color = if !enabled {
        text_3()
    } else if danger {
        glut()
    } else {
        text_1()
    };
    let mut item = row()
        .key(key)
        .role("menuitem")
        .label(caption)
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(10.0)
        .children(glyph.map(|g| icon(g, 14.0, if danger { glut() } else { text_2() })))
        .child(label(caption, META, color).truncate().grow(1.0).min_w(0.0));
    if enabled {
        item = item.focusable(true).press_on_return().hover_fill(fill_2()).focus_ring(2.0, 0.0, strom().alpha(0.7)).on_press_tx(press);
    }
    item
}

fn separator() -> El {
    el().w_full().h(1.0).my(4.0).fill(line())
}

fn menu(key: &str, anchor: String, items: Vec<El>) -> El {
    floating_overlay(
        col()
            .key(key)
            .role("menu")
            .w(248.0)
            .padding(6.0)
            .gap(1.0)
            .radius(14.0)
            .anchored(anchor, Side::Bottom, Align::End, 6.0),
    )
    .children(items)
}

fn dismiss() -> El {
    el().key("wiki-menu-dismiss").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_press_tx(|s: &mut State, _| {
        s.wiki.menu = None;
        s.wiki.page_menu = false;
        s.wiki.project_menu = false;
        if let Some(p) = &mut s.wiki.page {
            p.toc_menu = false;
        }
    })
}

fn move_picker_modal(state: &State, look: Look) -> Option<El> {
    let picker = state.wiki.moving.as_ref()?;
    let options = state.wiki_move_options(&picker.slug, &picker.query.text);
    let list_h = (options.len().max(1) as f32 * 38.0).clamp(44.0, 300.0);
    let mut list = col()
        .w_full()
        .h(list_h)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    if options.is_empty() {
        list = list.child(label(messages::desktop_wiki_move_target_missing(), META, text_3()).padding(10.0));
    } else {
        for (idx, opt) in options.iter().enumerate() {
            let selected = idx == picker.selected.min(options.len().saturating_sub(1));
            let target = opt.target.clone();
            let mut row_el = row()
                .key(format!("wiki-move-opt-{idx}"))
                .role("option")
                .label(&opt.label)
                .a11y_selected(selected)
                .w_full()
                .h(36.0)
                .pl(10.0 + (opt.depth.min(4) as f32) * 12.0)
                .pr(10.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| s.wiki_submit_move(target.clone(), tx))
                .child(icon(if opt.depth == 0 { &icons::FOLDER } else { &icons::WIKI }, 13.0, text_2()))
                .child(label(&opt.label, META, text_1()).truncate().grow(1.0).min_w(0.0))
                .child(label(&opt.subtitle, KEY, text_3()).truncate());
            if selected {
                row_el = lit(row_el);
            }
            list = list.child(row_el);
        }
    }

    let dialog = theme::sheet(
        col()
            .key("wiki-move-dialog")
            .role("dialog")
            .label(messages::desktop_wiki_move_page())
            .w(460.0)
            .padding(16.0)
            .gap(12.0)
            .radius(20.0),
        look.blur,
    )
    .child(
        row()
            .w_full()
            .center_y()
            .child(label(messages::desktop_wiki_move_to(&picker.title), TITLE, text_1()).truncate().grow(1.0).min_w(0.0))
            .child(round("wiki-move-close", messages::common_close(), &icons::CLOSE, |s: &mut State, tx| {
                s.wiki.moving = None;
                tx.blur();
            })),
    )
    .child(
        well(row().w_full().h(36.0).px(12.0).gap(8.0).center_y().radius(10.0))
            .child(icon(&icons::SEARCH, 14.0, text_2()))
            .child(
                text_input(&picker.query, META)
                    .key("wiki-move-query")
                    .label(messages::desktop_wiki_filter_destination())
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(text_1())
                    .placeholder(messages::desktop_wiki_search_destination(), text_3())
                    .on_edit(|s: &mut State| match &mut s.wiki.moving {
                        Some(m) => &mut m.query,
                        None => &mut s.wiki.spare,
                    })
                    .on_input_change(|s: &mut State, _| {
                        if let Some(m) = &mut s.wiki.moving {
                            m.selected = 0;
                        }
                    }),
            ),
    )
    .child(list);

    Some(
        super::file_drop::Place::Refuse.target(
            el().key("wiki-move-overlay")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center().modal_trap()
        )
            .on_escape(State::dismiss_wiki_move)
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(shade(0.55))
                .on_press_tx(State::dismiss_wiki_move))
            .child(dialog),
    )
}

fn versions(state: &State, page: &Page, look: Look, cx: &Cx<State>) -> El {
    let Some(history) = &page.history else { return el() };
    let mut list = col()
        .key("wiki-versions")
        .role("listbox")
        .label(messages::desktop_wiki_versions())
        .focusable(true)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(12.0)
        .py(12.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    match &history.versions {
        None => list = list.child(label(messages::desktop_wiki_loading(), META, text_3()).padding(12.0)),
        Some(Err(error)) => list = list.child(label(error.one_line(), META, text_2()).wrap().padding(12.0)),
        Some(Ok(versions)) if versions.is_empty() => {
            list = list.child(row().w_full().justify_center().py(32.0).child(label(messages::desktop_wiki_no_versions(), META, text_3())));
        }
        Some(Ok(versions)) => {
            for (index, version) in versions.iter().enumerate() {
                let current = index == 0;
                let who = actor_name(state, None, Some(&version.actor)).unwrap_or_else(|| format!("@{}", version.actor));
                let mut second = who;
                if !version.title.is_empty() {
                    second.push_str(&format!(" · {}", version.title));
                }
                let when = ago(Some(&version.at)).unwrap_or_else(|| model::edited_at(&version.at));
                let caption = if current { messages::desktop_wiki_current_version(&when) } else { when.clone() };
                let spans = if current {
                    caption.find(&when).into_iter().map(|start| {
                        rune::Span::new(start, start + when.len()).color(text_1())
                    }).collect()
                } else {
                    vec![]
                };
                let mut first = rune::rich(caption, spans)
                .font(TextStyle::new(14.5, 550.0).lh(20.0))
                .color(if current { text_3() } else { text_1() })
                .truncate();
                first = first.help(model::edited_at(&version.at));
                let dot = if current {
                    el().size(10.0, 10.0).radius(5.0).fill(strom()).shadow(0.0, 10.0, strom().alpha(0.8))
                } else {
                    el().size(10.0, 10.0).radius(5.0).border(1.0, contrast().alpha(0.35))
                };
                let mut item = row()
                    .key(format!("wiki-version-{index}"))
                    .role("option")
                    .label(&version.at)
                    .a11y_selected(history.selected == index)
                    .w_full()
                    .min_h(56.0)
                    .px(12.0)
                    .py(8.0)
                    .gap(12.0)
                    .center_y()
                    .radius(14.0)
                    .child(dot)
                    .child(col().grow(1.0).min_w(0.0).child(first).child(label(second, TextStyle::new(12.5, 450.0).lh(17.0), text_2()).truncate()))
                    .children((history.loading.as_deref() == Some(version.id.as_str())).then(|| label(messages::desktop_wiki_loading_short(), TextStyle::new(12.0, 450.0).lh(16.0), text_3())));
                if current {
                    item = lit(item);
                } else {
                    item = item.hover_fill(fill_1()).on_press_tx(move |s: &mut State, tx| s.wiki_preview(index, tx));
                    if history.selected == index {
                        item = item.fill(fill_1()).border(1.0, line_strong());
                    }
                }
                list = list.child(item);
            }
        }
    }
    let top = cx.chrome_insets();
    let top = if top.trailing > 0.0 { top.height + 6.0 } else { 10.0 };
    let mut sheet = theme::overlay_sheet(
        col()
            .key("wiki-versions-sheet")
            .role("dialog")
            .label(messages::desktop_wiki_versions())
            .pin(None, Some(top), Some(10.0), Some(10.0))
            .w(400.0)
            .radius(22.0)
            .pt(10.0)
            .pb(6.0),
    )
    .child(
        row()
            .w_full()
            .h(50.0)
            .px(20.0)
            .center_y()
            .child(label(messages::desktop_wiki_versions(), PANEL, text_1()).grow(1.0))
            .child(round("wiki-versions-close", messages::common_close(), &icons::CLOSE, |s: &mut State, tx| {
                if let Some(page) = &mut s.wiki.page {
                    page.history = None;
                }
                tx.blur();
            })),
    )
    .child(list);
    sheet = super::sheets::overlay_motion(sheet, look, Transition::offset(36.0, 0.0));
    super::file_drop::Place::Refuse.target(overlay_fade(el().key("wiki-versions-overlay")).modal_trap())
        .on_escape(State::dismiss_wiki_versions)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(shade(0.3))
            .on_press_tx(State::dismiss_wiki_versions))
        .child(sheet)
}

/// The archive list: archived pages, each with the subpages archived with it, newest first;
/// "Wiederherstellen" brings them back (the web's `ArchiveLink`).
fn archive_sheet(state: &State, look: Look, cx: &Cx<State>) -> El {
    let data = state.model.data.as_ref();
    let busy = state.wiki.unarchiving.as_deref();
    let deleting = state.wiki.deleting.as_deref();
    let mut list = col().w_full().px(12.0).pb(12.0).gap(2.0).scroll(ScrollSpec { stick_bottom: false });
    for (doc, children) in model::archived_tops(&state.wiki.archived) {
        let project = doc
            .project
            .as_ref()
            .and_then(|slug| data.and_then(|d| d.projects.iter().find(|p| &p.slug == slug)))
            .map_or(messages::desktop_wiki_general().to_string(), |p| p.name.clone());
        let mut meta = project;
        if children > 0 {
            meta.push_str(&messages::desktop_wiki_archived_children(children as i64));
        }
        meta.push_str(&messages::desktop_wiki_archived_at(
            ago(doc.archived_at.as_deref()).unwrap_or_default(),
        ));
        let slug = doc.slug.clone();
        let caption = if busy == Some(doc.slug.as_str()) { messages::desktop_wiki_restoring() } else { messages::desktop_wiki_restore() };
        let restore = ghost(&format!("wiki-archive-restore-{}", doc.slug), caption, None, move |s: &mut State, tx| {
            s.wiki_unarchive(&slug, tx)
        });
        let slug = doc.slug.clone();
        let armed = state.wiki.delete_armed.as_deref() == Some(doc.slug.as_str());
        let caption = if deleting == Some(doc.slug.as_str()) {
            messages::desktop_wiki_deleting()
        } else if armed {
            messages::desktop_wiki_delete_for_good()
        } else {
            messages::desktop_wiki_delete()
        };
        let delete = row()
            .key(format!("wiki-archive-delete-{}", doc.slug))
            .role("button")
            .label(caption)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 3.0, strom().alpha(0.8))
            .h(32.0)
            .px(12.0)
            .center_y()
            .radius(999.0)
            .press_scale(0.965)
            .on_press_tx(move |s: &mut State, tx| s.wiki_delete(&slug, tx));
        let delete = if armed {
            delete.fill(glut().alpha(0.18)).hover_fill(glut().alpha(0.26)).border(1.0, glut().alpha(0.7))
                .child(label(caption, META_STRONG, glut()))
        } else {
            delete.hover_fill(fill_1()).child(label(caption, META_STRONG, text_2()))
        };
        list = list.child(
            row()
                .key(format!("wiki-archived-{}", doc.slug))
                .w_full()
                .min_h(56.0)
                .px(12.0)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .radius(14.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(label(if doc.title.is_empty() { messages::desktop_wiki_untitled() } else { doc.title.as_str() }, META_STRONG, text_1()).truncate())
                        .child(label(meta, KEY, text_3()).truncate()),
                )
                .child(delete)
                .child(restore),
        );
    }
    let (w, h) = cx.window_size();
    let sheet_w = 460.0f32.min(w - 24.0);
    let mut sheet = theme::overlay_sheet(
        col()
            .key("wiki-archive-sheet")
            .role("dialog")
            .label(messages::desktop_wiki_archive_title())
            .pin(Some((w - sheet_w) * 0.5), Some(h * 0.14), None, None)
            .w(sheet_w)
            .max_h(h * 0.72)
            .radius(22.0)
            .pt(8.0),
    )
    .child(
        row()
            .w_full()
            .h(50.0)
            .px(20.0)
            .center_y()
            .child(label(messages::desktop_wiki_archive_title(), PANEL, text_1()).grow(1.0))
            .child(round("wiki-archive-close", messages::common_close(), &icons::CLOSE, |s: &mut State, tx| {
                s.dismiss_wiki_archive(tx);
            })),
    )
    .child(label(messages::desktop_wiki_archive_delete_hint(), META, text_3()).wrap().px(24.0).pb(10.0))
    .child(list);
    sheet = super::sheets::overlay_motion(sheet, look, Transition::offset(0.0, 16.0));
    super::file_drop::Place::Refuse.target(overlay_fade(el().key("wiki-archive-overlay")).modal_trap())
        .on_escape(State::dismiss_wiki_archive)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(shade(0.3)).on_press_tx(State::dismiss_wiki_archive))
        .child(sheet)
}

pub fn overlays(state: &State, look: Look, cx: &Cx<State>) -> Vec<El> {
    let mut out = Vec::new();
    if state.wiki.archive_open && !state.wiki.archived.is_empty() {
        out.push(archive_sheet(state, look, cx));
    }
    let (rail_w, tree_w, page_area_w) = layout_metrics(state, cx);

    // Narrow-window Seitenbaum drawer (< 1200 px).
    if !wide(cx) && state.wiki.drawer {
        let mut drawer = theme::overlay_sheet(
            col()
                .key("wiki-drawer-sheet")
                .role("dialog")
                .label(messages::desktop_wiki_page_tree())
                .pin(Some(8.0), Some(8.0), None, Some(8.0))
                .w(310.0)
                .radius(24.0)
                .pt(14.0),
        )
        .child(tree(state, look, false));
        if !look.reduced {
            drawer = super::sheets::overlay_motion(drawer, look, Transition::offset(-36.0, 0.0));
        }
        out.push(
            super::file_drop::Place::Refuse.target(overlay_fade(el().key("wiki-drawer-overlay")).modal_trap())
                .on_escape(State::dismiss_wiki_drawer)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(scrim(0.6)).on_press_tx(State::dismiss_wiki_drawer))
                .child(drawer),
        );
    }

    // Tree row `⋯` menu (`wiki-design.md:22`).
    if let Some(slug) = &state.wiki.menu {
        let sections = state.wiki.sections(state.model.data.as_ref());
        if let Some(node) = model::find(&sections, slug) {
            let pinned = node.doc.is_pinned();
            let (add, pin_s, copy_s, move_s, archive) = (slug.clone(), slug.clone(), slug.clone(), slug.clone(), slug.clone());
            out.push(dismiss());
            out.push(menu(
                "wiki-row-menu",
                format!("doc-menu-{slug}"),
                vec![
                    menu_item("wiki-row-add".into(), messages::desktop_wiki_new_subpage(), Some(&icons::PLUS), false, true, move |s: &mut State, tx| s.wiki_new_subpage(add.clone(), tx)),
                    menu_item("wiki-row-pin".into(), if pinned { messages::desktop_wiki_unpin() } else { messages::desktop_wiki_pin() }, Some(&icons::PIN), false, true, move |s: &mut State, tx| s.wiki_toggle_pin(&pin_s, tx)),
                    menu_item("wiki-row-copy".into(), messages::desktop_wiki_copy_link(), Some(&icons::LINK), false, true, move |s: &mut State, tx| s.wiki_copy_link(&copy_s, tx)),
                    menu_item("wiki-row-move".into(), messages::desktop_wiki_move(), Some(&icons::FORWARD), false, true, move |s: &mut State, tx| s.wiki_open_move(&move_s, tx)),
                    separator(),
                    menu_item("wiki-row-archive".into(), messages::desktop_wiki_archive(), Some(&icons::TRASH), true, true, move |s: &mut State, tx| s.wiki_archive(&archive, tx)),
                ],
            ));
        }
    }

    if let Some(page) = &state.wiki.page {
        let headings = page.doc_editor.headings();
        let show_toc_rail = page.preview.is_none() && page_area_w >= 1000.0 && headings.len() >= 2;
        let scroll_w = if show_toc_rail { (page_area_w - TOC_W).max(0.0) } else { page_area_w };
        let col_w = scroll_w.min(READING_W + 56.0);
        let reading_left_x = rail_w + tree_w + (scroll_w - col_w) * 0.5 + 28.0;

        // Editor floating overlays (Formatleiste, gutter handle, Slash menu, Link picker, Link bar, Lang picker).
        out.extend(wiki_editor::overlays(state, page, look, cx, reading_left_x));

        // Narrow-window "Inhalt" TOC popover (`wiki-design.md:12`).
        if page.toc_menu && !headings.is_empty() {
            let active_line = page.doc_editor.active_heading_line();
            let mut items = Vec::new();
            for (idx, h) in headings.iter().enumerate() {
                let offset = h.offset;
                let on = active_line == Some(h.line);
                let indent = (h.level.saturating_sub(1).min(2) as f32) * 12.0;
                items.push(
                    row()
                        .key(format!("wiki-toc-pop-{idx}"))
                        .role("menuitem")
                        .label(&h.text)
                        .w_full()
                        .h(30.0)
                        .pl(10.0 + indent)
                        .pr(8.0)
                        .center_y()
                        .radius(8.0)
                        .hover_fill(fill_2())
                        .on_press_tx(move |s: &mut State, tx| s.wiki_jump_heading(offset, tx))
                        .child(label(&h.text, if on { META_STRONG } else { META }, if on { strom() } else { text_1() }).truncate().w_full()),
                );
            }
            out.push(dismiss());
            out.push(
                float(
                    col()
                        .key("wiki-toc-popover")
                        .role("menu")
                        .label(messages::desktop_wiki_on_this_page())
                        .w(260.0)
                        .max_h(360.0)
                        .padding(6.0)
                        .gap(1.0)
                        .radius(14.0)
                        .scroll(ScrollSpec { stick_bottom: false })
                        .anchored("wiki-toc-btn", Side::Bottom, Align::End, 6.0),
                    look.blur,
                )
                .child(label(messages::desktop_wiki_on_this_page(), EYEBROW, text_3()).px(10.0).py(4.0))
                .children(items),
            );
        }

        // Page `⋯` menu (`wiki-design.md:43`).
        if state.wiki.page_menu {
            let slug = page.slug().to_string();
            let pinned = page.doc.is_pinned();
            let (child, pin_s, copy_s, move_s, archive) = (slug.clone(), slug.clone(), slug.clone(), slug.clone(), slug);
            out.push(dismiss());
            out.push(menu(
                "wiki-page-menu",
                "wiki-more".into(),
                vec![
                    menu_item("wiki-page-child".into(), messages::desktop_wiki_new_subpage(), Some(&icons::PLUS), false, true, move |s: &mut State, tx| {
                        s.wiki_new_subpage(child.clone(), tx);
                    }),
                    menu_item("wiki-page-pin".into(), if pinned { messages::desktop_wiki_unpin() } else { messages::desktop_wiki_pin() }, Some(&icons::PIN), false, true, move |s: &mut State, tx| {
                        s.wiki_toggle_pin(&pin_s, tx);
                    }),
                    menu_item("wiki-page-copy-link".into(), messages::desktop_wiki_copy_link(), Some(&icons::LINK), false, true, move |s: &mut State, tx| {
                        s.wiki_copy_link(&copy_s, tx);
                    }),
                    menu_item("wiki-page-move".into(), messages::desktop_wiki_move(), Some(&icons::FORWARD), false, true, move |s: &mut State, tx| {
                        s.wiki_open_move(&move_s, tx);
                    }),
                    menu_item("wiki-page-versions".into(), messages::desktop_wiki_versions(), Some(&icons::HISTORY), false, true, |s: &mut State, tx| s.wiki_history(tx)),
                    separator(),
                    menu_item("wiki-page-dl-md".into(), messages::desktop_wiki_download_markdown(), Some(&DOWNLOAD), false, true, |s: &mut State, tx| s.wiki_download_markdown(tx)),
                    menu_item("wiki-page-copy-md".into(), messages::desktop_wiki_copy_markdown(), Some(&COPY), false, true, |s: &mut State, tx| s.wiki_copy_markdown(tx)),
                    menu_item("wiki-page-browser".into(), messages::desktop_wiki_open_browser(), Some(&icons::EXTERNAL), false, true, |s: &mut State, tx| {
                        s.wiki.page_menu = false;
                        s.open_in_browser(tx);
                    }),
                    separator(),
                    menu_item("wiki-page-archive".into(), messages::desktop_wiki_archive(), Some(&icons::TRASH), true, true, move |s: &mut State, tx| {
                        s.wiki_flush(tx);
                        s.wiki_archive(&archive, tx);
                    }),
                ],
            ));
        }

        // Project picker menu.
        if state.wiki.project_menu {
            let none = page.doc.project_id.is_none();
            let mut items = vec![
                menu_item("wiki-project-none".into(), messages::desktop_wiki_no_project(), None, false, !none, |s: &mut State, tx| s.wiki_set_project(None, tx)),
                separator(),
            ];
            if let Some(data) = &state.model.data {
                for project in &data.projects {
                    let slug = project.slug.clone();
                    let on = page.doc.project_id.as_deref() == Some(project.id.as_str());
                    items.push(
                        menu_item(format!("wiki-project-{}", project.slug), &project.name, None, false, !on, move |s: &mut State, tx| s.wiki_set_project(Some(slug.clone()), tx))
                            .child(bead(project_hue(Some(data), project), 7.0)),
                    );
                }
            }
            out.push(dismiss());
            out.push(
                floating_overlay(
                    col()
                        .key("wiki-project-menu")
                        .role("menu")
                        .label(messages::desktop_wiki_select_project())
                        .w(260.0)
                        .max_h(360.0)
                        .padding(6.0)
                        .gap(1.0)
                        .radius(14.0)
                        .scroll(ScrollSpec { stick_bottom: false })
                        .anchored("wiki-project", Side::Bottom, Align::Start, 6.0),
                )
                .children(items),
            );
        }

        if page.history.is_some() {
            out.push(versions(state, page, look, cx));
        }
    }

    if let Some(modal) = move_picker_modal(state, look) {
        out.push(modal);
    }

    out
}

/// The demo scenes for headless screenshots and smoke tests.
pub mod scenes {
    use super::*;

    fn open(state: &mut State, slug: &str) {
        let mut tx = Tx::default();
        state.show(Screen::Wiki, &mut tx);
        state.wiki_open(slug, &mut tx);
    }

    pub fn page(state: &mut State) {
        open(state, "architektur");
    }

    /// A page as people write them: tables with links in their cells, a large diagram between
    /// paragraphs, callouts, lists and code (`mock-wiki-formatting.md`).
    pub fn formatting(state: &mut State) {
        open(state, "architektur");
        if let Some(page) = &mut state.wiki.page {
            let mut doc = page.doc.clone();
            doc.body_md = include_str!("mock-wiki-formatting.md").to_string();
            page.apply_server(doc);
        }
    }

    pub fn editing(state: &mut State) {
        open(state, "architektur");
        if let Some(page) = &mut state.wiki.page {
            if let Some(start) = page.doc_editor.edit.text.find("Farnquadrat") { // i18n-ignore: fictional project name
                page.doc_editor.edit.focused = true;
                page.doc_editor.edit.set_selection(start, start + "Farnquadrat".len()); // i18n-ignore: fictional project name
            }
        }
    }

    pub fn slash(state: &mut State) {
        open(state, "architektur");
        let mut tx = Tx::default();
        state.wiki_open_plus_menu(Some(1), &mut tx);
    }

    pub fn versions(state: &mut State) {
        open(state, "onboarding");
        let mut tx = Tx::default();
        if let Some(page) = &mut state.wiki.page {
            let end = page.doc_editor.edit.text.len();
            page.doc_editor.edit.set_caret(end);
            page.doc_editor.edit.insert(messages::desktop_wiki_mock_conflict_edit());
            page.doc_editor.mark_dirty();
        }
        state.wiki_save(&mut tx);
        state.wiki_history(&mut tx);
    }

    pub fn conflict(state: &mut State) {
        open(state, "onboarding");
        let mut tx = Tx::default();
        state.wiki_conflict_demo(&mut tx);
    }

    pub fn empty(state: &mut State) {
        let mut tx = Tx::default();
        state.wiki.clear_demo();
        state.show(Screen::Wiki, &mut tx);
    }

    /// A knowledge page with Stand, agent notes, an agent's suggestion and the Verlauf.
    pub fn memory(state: &mut State) {
        open(state, "farnquadrat-handbuch");
        if let Some(page) = &mut state.wiki.page {
            page.mem.notes_open = true;
        }
    }

    /// An agent's suggestion whose reason runs longer than a line.
    pub fn memory_long(state: &mut State) {
        memory(state);
        if let Some(sug) = state.wiki.page.as_mut().and_then(|p| p.mem.data.suggestions.as_mut()).and_then(|s| s.first_mut()) {
            sug.reason = Some(
                "Stand aus neueren Einträgen zu Staffelpreis, Buchungsfenster, Lichtpartitur und Tournee-Regeln zusammengefasst; der alte Stand nannte noch den Probebetrieb".into(), // i18n-ignore: demo content
            );
        }
    }

    /// A playbook past its review period.
    pub fn playbook(state: &mut State) {
        open(state, "release-prozess");
    }

    /// An agent's draft waiting for a person.
    pub fn agent_draft(state: &mut State) {
        open(state, "bereitschaft");
    }

    pub fn archive(state: &mut State) {
        let mut tx = Tx::default();
        state.show(Screen::Wiki, &mut tx);
        state.memory_show(crate::wiki::memory::View::Archive, &mut tx);
    }

    /// "Archiv (n)" opened, its second page asking "Endgültig löschen".
    pub fn archived(state: &mut State) {
        let mut tx = Tx::default();
        state.show(Screen::Wiki, &mut tx);
        let mut pages: Vec<_> = state.wiki.list().iter().filter(|d| d.parent_id.is_none()).take(3).cloned().collect();
        for page in &mut pages {
            page.archived_at = Some("2026-12-01 09:00:00+00".into());
        }
        if let Some(armed) = pages.get(1) {
            state.wiki.delete_armed = Some(armed.slug.clone());
        }
        state.wiki.archived = pages;
        state.wiki.archive_open = true;
    }

    pub fn import(state: &mut State) {
        let mut tx = Tx::default();
        state.show(Screen::Wiki, &mut tx);
        state.memory_show(crate::wiki::memory::View::Import, &mut tx);
    }
}
