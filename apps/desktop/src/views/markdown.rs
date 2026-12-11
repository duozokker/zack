//! A native rendering of wiki pages as the web editor writes them: headings, paragraphs,
//! nested bullet, numbered and check lists, tables, code, quotes, links between pages, images
//! and attachments from Zack's file store, and Mermaid diagrams. HTML artifacts stay a card that
//! opens the browser (the one wiki block that needs it).

use crate::i18n::messages;
use super::*;
use rune::{Span, TextStyle};

const H1: TextStyle = TextStyle::new(30.0, 650.0).lh(36.0).tracking(-0.8);
const H2: TextStyle = TextStyle::new(22.5, 650.0).lh(28.0).tracking(-0.5);
const H3: TextStyle = TextStyle::new(17.0, 650.0).lh(23.0);
const CODE: TextStyle = TextStyle::new(13.0, 450.0).lh(20.0).mono();
const FILES: &str = "/api/v1/files/";

#[derive(Debug, PartialEq)]
enum Item {
    Bullet,
    Check(bool),
    Number(String),
}

#[derive(Debug, PartialEq)]
enum Block {
    Heading(usize, String),
    Paragraph(String),
    /// A list item: nesting depth, kind, text and the source line (for checking boxes).
    Item(usize, Item, String, usize),
    Quote(Vec<Block>),
    Callout(crate::wiki::doc::CalloutKind, String),
    Toggle(String, String),
    Code(String, String),
    Table(Vec<Vec<String>>),
    Rule,
    Image(String, String, Option<u32>),
    File(String, String),
}

/// `- `, `* `, `+ `, `1. ` or `1) `: the marker's kind and where the content starts.
fn list_item(line: &str) -> Option<(usize, Item, &str)> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    if let Some(item) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")).or_else(|| rest.strip_prefix("+ ")) {
        let (kind, text) = if let Some(text) = item.strip_prefix("[ ] ") {
            (Item::Check(false), text)
        } else if let Some(text) = item.strip_prefix("[x] ").or_else(|| item.strip_prefix("[X] ")) {
            (Item::Check(true), text)
        } else if matches!(item, "[ ]") {
            (Item::Check(false), "")
        } else if matches!(item, "[x]" | "[X]") {
            (Item::Check(true), "")
        } else {
            (Item::Bullet, item)
        };
        return Some((indent, kind, text));
    }
    if matches!(rest, "-" | "*" | "+") {
        return Some((indent, Item::Bullet, ""));
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &rest[digits..];
        if let Some(text) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return Some((indent, Item::Number(rest[..digits].to_string()), text));
        }
        if after == "." || after == ")" {
            return Some((indent, Item::Number(rest[..digits].to_string()), ""));
        }
    }
    None
}

fn heading(trimmed: &str) -> Option<(usize, &str)> {
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && (trimmed.len() == hashes || trimmed[hashes..].starts_with(' ')) {
        return Some((hashes, trimmed[hashes..].trim()));
    }
    None
}

fn is_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && ["-", "*", "_"].iter().any(|m| compact.chars().all(|c| c.to_string() == *m))
}

/// Where a paragraph ends: a line that starts another block.
fn starts_block(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || heading(trimmed).is_some()
        || crate::wiki::model::fence_marker(line).is_some()
        || trimmed.starts_with('|')
        || trimmed.starts_with('>')
        || trimmed.starts_with("<details")
        || is_rule(trimmed)
        || list_item(line).is_some()
}

/// Table cells: `\|` is a pipe inside a cell, `<br>` a line break.
fn cells(line: &str) -> Vec<String> {
    let inner = line.trim();
    let inner = inner.strip_prefix('|').unwrap_or(inner);
    let inner = if inner.ends_with('|') && !inner.ends_with("\\|") { &inner[..inner.len() - 1] } else { inner };
    let mut out = vec![String::new()];
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                out.last_mut().unwrap_or(&mut String::new()).push_str("\\|");
                chars.next();
            }
            '|' => out.push(String::new()),
            c => {
                if let Some(cell) = out.last_mut() {
                    cell.push(c);
                }
            }
        }
    }
    out.into_iter()
        .map(|cell| {
            let cell = cell.trim().replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n"); // i18n-ignore: Markdown line break syntax
            cell
        })
        .collect()
}

/// `![alt](src)` (optional `"=480"` width) items separated by spaces, if that is all the paragraph holds.
fn images_only(text: &str) -> Option<Vec<(String, String, Option<u32>)>> {
    if let Some((alt, src, width)) = crate::wiki::doc::parse_image_only(text) {
        return Some(vec![(alt, src, width)]);
    }
    let mut rest = text.trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let body = rest.strip_prefix("![")?;
        let mid = body.find("](")?;
        let close = body[mid + 2..].find(')')?;
        let inner = &body[mid + 2..mid + 2 + close];
        let target = inner.split_whitespace().next().unwrap_or_default();
        out.push((unescape(&body[..mid]), target.to_string(), None));
        rest = body[mid + 2 + close + 1..].trim_start();
    }
    (!out.is_empty()).then_some(out)
}

/// `[name](/api/v1/files/<id>)` alone in a paragraph: an attachment.
fn file_only(text: &str) -> Option<(String, String)> {
    let body = text.trim().strip_prefix('[')?;
    let mid = body.rfind("](")?;
    let target = body[mid + 2..].strip_suffix(')')?;
    (target.starts_with(FILES) && !target.contains(' ') && !body[..mid].contains("](")).then(|| (unescape(&body[..mid]), target.to_string()))
}

/// Backslash escapes as Markdown writes them (`\*`, `\[`, `\\` …).
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|n| n.is_ascii_punctuation()) {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn blocks(source: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let lines: Vec<&str> = source.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    // The indents of the open lists, outermost first.
    let mut levels: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if let Some((indent, kind, text)) = list_item(line) {
            while levels.last().is_some_and(|l| *l > indent) {
                levels.pop();
            }
            if levels.last().is_none_or(|l| *l < indent) {
                levels.push(indent);
            }
            let depth = levels.len().saturating_sub(1);
            let mut text = text.to_string();
            let line_index = i;
            i += 1;
            // Continuation lines belong to the item.
            while i < lines.len() && !lines[i].trim().is_empty() && list_item(lines[i]).is_none() && !starts_block(lines[i]) {
                join(&mut text, lines[i]);
                i += 1;
            }
            out.push(Block::Item(depth, kind, text, line_index));
            continue;
        }
        if !line.starts_with(' ') || levels.is_empty() {
            levels.clear();
        }
        if let Some(open) = crate::wiki::model::fence_marker(line) {
            let info = line.trim_start()[open.len()..].trim().to_string();
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let close = crate::wiki::model::fence_marker(lines[i]);
                if close.as_ref().is_some_and(|c| c.starts_with(&open[..1]) && c.len() >= open.len()) && lines[i].trim().len() == close.as_ref().map_or(0, String::len) {
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            i += 1;
            out.push(Block::Code(info, code.join("\n")));
            continue;
        }
        if let Some((level, text)) = heading(trimmed) {
            out.push(Block::Heading(level, text.to_string()));
            i += 1;
            continue;
        }
        if is_rule(trimmed) {
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if trimmed.starts_with('|') {
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                let row = cells(lines[i]);
                let divider = row.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')));
                if !divider {
                    rows.push(row);
                }
                i += 1;
            }
            out.push(Block::Table(rows));
            continue;
        }
        if trimmed.starts_with("<details") {
            let mut raw = Vec::new();
            let mut closed = false;
            while i < lines.len() {
                raw.push(lines[i]);
                if lines[i].trim().ends_with("</details>") {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if closed {
                let joined = raw.join("\n");
                if let (Some(so), Some(sc)) = (joined.find("<summary>"), joined.find("</summary>")) {
                    if sc >= so + 9 {
                        let summary = joined[so + 9..sc].trim().to_string();
                        let end = joined.rfind("</details>").unwrap_or(joined.len());
                        let body = joined[sc + 10..end].trim().to_string();
                        out.push(Block::Toggle(summary, body));
                        continue;
                    }
                }
            }
            out.push(Block::Paragraph(raw.join("\n")));
            continue;
        }
        if trimmed.starts_with('>') {
            let mut quote = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let inner = lines[i].trim_start()[1..].strip_prefix(' ').unwrap_or(&lines[i].trim_start()[1..]);
                quote.push(inner);
                i += 1;
            }
            if let Some(first) = quote.first() {
                if let Some(tag) = first.trim().strip_prefix("[!").and_then(|s| s.strip_suffix(']')) {
                    if let Some(kind) = crate::wiki::doc::CalloutKind::from_token(tag) {
                        out.push(Block::Callout(kind, quote[1..].join("\n").trim().to_string()));
                        continue;
                    }
                }
            }
            out.push(Block::Quote(blocks(&quote.join("\n"))));
            continue;
        }
        let mut paragraph = trimmed.to_string();
        let mut hard = line.ends_with("  ") || line.ends_with('\\');
        i += 1;
        while i < lines.len() && !starts_block(lines[i]) {
            if hard {
                if paragraph.ends_with('\\') {
                    paragraph.pop();
                }
                paragraph = paragraph.trim_end().to_string();
                paragraph.push('\n');
                paragraph.push_str(lines[i].trim());
            } else {
                join(&mut paragraph, lines[i]);
            }
            hard = lines[i].ends_with("  ") || lines[i].ends_with('\\');
            i += 1;
        }
        if let Some(images) = images_only(&paragraph) {
            out.extend(images.into_iter().map(|(alt, src, width)| Block::Image(alt, src, width)));
        } else if let Some((name, src)) = file_only(&paragraph) {
            out.push(Block::File(name, src));
        } else {
            out.push(Block::Paragraph(paragraph));
        }
    }
    out
}

fn join(text: &mut String, line: &str) {
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(line.trim());
}

/// Inline marks: **bold**, *italic*, ~~strike~~, `code`, [links](target) and escapes.
pub(super) fn inline(source: &str) -> (String, Vec<Span>, Vec<(std::ops::Range<usize>, String)>, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut links = Vec::new();
    let mut strikes = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('\\') {
            if let Some(next) = after.chars().next().filter(char::is_ascii_punctuation) {
                text.push(next);
                rest = &after[next.len_utf8()..];
                continue;
            }
        }
        if let Some(body) = rest.strip_prefix("**").or_else(|| rest.strip_prefix("__")) {
            let mark = &rest[..2];
            if let Some(end) = body.find(mark).filter(|e| *e > 0) {
                let start = text.len();
                let (inner, ..) = inline(&body[..end]);
                text.push_str(&inner);
                spans.push(Span::new(start, text.len()).weight(650.0).color(text_1()));
                rest = &body[end + 2..];
                continue;
            }
        }
        if let Some(body) = rest.strip_prefix("==") {
            if let Some(end) = body.find("==").filter(|e| *e > 0) {
                let start = text.len();
                text.push_str(&unescape(&body[..end]));
                spans.push(Span::new(start, text.len()).color(text_1()).bg(bernstein().alpha(0.24), 4.0));
                rest = &body[end + 2..];
                continue;
            }
        }
        if let Some(body) = rest.strip_prefix("~~") {
            if let Some(end) = body.find("~~").filter(|e| *e > 0) {
                let start = text.len();
                text.push_str(&unescape(&body[..end]));
                strikes.push((start, text.len()));
                rest = &body[end + 2..];
                continue;
            }
        }
        if let Some(body) = rest.strip_prefix('`') {
            if let Some(end) = body.find('`') {
                let start = text.len();
                text.push_str(&body[..end]);
                spans.push(Span::new(start, text.len()).mono().color(text_1()).bg(contrast().alpha(0.08), 3.0));
                rest = &body[end + 1..];
                continue;
            }
        }
        let image = rest.starts_with("![");
        if let Some(body) = rest.strip_prefix("![").or_else(|| rest.strip_prefix('[')) {
            if let Some((label_end, target)) = body.find("](").and_then(|mid| body[mid + 2..].find(')').map(|close| (mid, &body[mid + 2..mid + 2 + close]))) {
                let start = text.len();
                let (inner, ..) = inline(&body[..label_end]);
                text.push_str(if inner.is_empty() { target } else { &inner });
                spans.push(Span::new(start, text.len()).color(strom()).underline(strom().alpha(0.5)));
                let target = target.split_whitespace().next().unwrap_or_default().to_string();
                links.push((start..text.len(), target));
                rest = &body[label_end + 2 + body[label_end + 2..].find(')').unwrap_or(0) + 1..];
                let _ = image;
                continue;
            }
        }
        if let Some(body) = rest.strip_prefix('*').or_else(|| rest.strip_prefix('_')) {
            let mark = &rest[..1];
            let word_inside = mark == "_" && text.chars().last().is_some_and(char::is_alphanumeric);
            if let Some(end) = body.find(mark).filter(|e| *e > 0 && !word_inside) {
                let start = text.len();
                text.push_str(&unescape(&body[..end]));
                spans.push(Span::new(start, text.len()).italic());
                rest = &body[end + 1..];
                continue;
            }
        }
        // Step past the first scalar, not the first byte: German text starts with Ü or Ä.
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let next = rest[first..].find(['*', '`', '[', '_', '~', '=', '!', '\\']).map_or(rest.len(), |i| i + first);
        text.push_str(&rest[..next]);
        rest = &rest[next..];
    }
    (text, spans, links, strikes)
}

/// A table cell's text as it reads: links, code and emphasis shown, not their Markdown. Not
/// selectable, so a press on the cell (not on a link) starts editing it.
pub(super) fn cell(source: &str, font: TextStyle, color: Color) -> El {
    let (content, spans, links, strikes) = inline(source);
    let mut el = rune::rich(content, spans).font(font).color(color).w_full().wrap();
    if !strikes.is_empty() {
        el = el.strikes(strikes.into_iter().map(|(a, b)| (a, b, Some(text_3()))));
    }
    for (range, target) in links {
        el = el.link(rune::Link::new(range, target));
    }
    el.on_link(follow)
}

fn rich(source: &str, font: TextStyle, color: Color) -> El {
    let (content, spans, links, strikes) = inline(source);
    let mut el = rune::rich(content, spans).font(font).color(color).w_full().wrap().selectable(true);
    if !strikes.is_empty() {
        el = el.strikes(strikes.into_iter().map(|(a, b)| (a, b, Some(text_3()))));
    }
    for (range, target) in links {
        el = el.link(rune::Link::new(range, target));
    }
    el.on_link(follow)
}

fn follow(state: &mut State, target: &str, tx: &mut Tx) {
    state.wiki_follow_link(target, true, None, tx);
}

fn marker(content: El, body: El, depth: usize) -> El {
    row()
        .w_full()
        .pl(depth as f32 * 24.0)
        .gap(10.0)
        .items_start()
        .child(el().min_w(18.0).h(24.0).center().child(content))
        .child(col().grow(1.0).min_w(0.0).child(body))
}

/// The web's Mermaid colours (`apps/web/src/wiki/editor/mermaid.ts`).
fn diagram_style() -> rune_mermaid::DiagramStyle {
    theme::diagram_style(700.0)
}

fn code_card(code: &str, note: Option<String>) -> El {
    let mut card = col().w_full().padding(14.0).gap(10.0).radius(14.0);
    if let Some(note) = note {
        card = card.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(bead(bernstein(), 7.0))
                .child(label(note, META, text_2()).wrap().grow(1.0).min_w(0.0)),
        );
    }
    well(card.child(label(code, CODE, text_1()).w_full().wrap_anywhere().selectable(true)))
}

fn mermaid(code: &str) -> El {
    match rune_mermaid::try_render(code, &diagram_style()) {
        Ok(diagram) => col().key("wiki-mermaid").w_full().items_center().child(diagram),
        Err(rune_mermaid::MermaidError::UnsupportedDiagram { header }) => {
            code_card(code, Some(messages::desktop_markdown_unsupported_diagram(header)))
                .key("wiki-mermaid-source")
        }
        Err(error) => code_card(code, Some(messages::desktop_markdown_diagram_error(error))).key("wiki-mermaid-source"),
    }
}

fn artifact() -> El {
    tile(row().key("wiki-artifact").w_full().padding(16.0).gap(14.0).center_y().radius(18.0))
        .child(
            el().size(40.0, 40.0)
                .radius(12.0)
                .center()
                .conic_gradient([0.5, 0.5], 210f32.to_radians(), schimmer_stops())
                .child(el().size(37.0, 37.0).radius(11.0).fill(ink()).center().child(icon(&icons::BOARD, 18.0, text_1()))),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(label(messages::desktop_markdown_artifact(), STRONG, text_1()))
                .child(label(messages::desktop_markdown_interactive(), META, text_3()).wrap()),
        )
        .child(ghost("doc-open-browser", messages::desktop_markdown_open_browser(), Some(&icons::EXTERNAL), State::open_in_browser))
}

fn image(state: &State, alt: &str, src: &str, width: Option<u32>) -> El {
    let Some(id) = crate::wiki::doc::file_id(src) else {
        // An image from elsewhere does not load by itself (as on the web): a link to it.
        let _ = alt;
        return super::wiki_editor::external_image(src, crate::wiki::doc::hash_key(src));
    };
    let open = id.to_string();
    match state.wiki.image(id) {
        Some(crate::wiki::Image::Ready(picture)) if picture.is_ready() => {
            let [w, h] = picture.size().unwrap_or([1, 1]);
            let ratio = w.max(1) as f32 / h.max(1) as f32;
            let cap_w = width.map_or(w as f32, |cap| (cap as f32).min(w as f32));
            col().w_full().items_start().gap(6.0).child(
                el().key(format!("wiki-image-{id}"))
                    .role("button")
                    .label(if alt.is_empty() { messages::desktop_markdown_open_image() } else { alt })
                    .help(messages::desktop_markdown_open())
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .max_w(cap_w)
                    .aspect_ratio(ratio)
                    .radius(14.0)
                    .clip_rounded(14.0)
                    .pixels_fit(picture.pixels(), rune::SurfaceFit::Fit)
                    .focus_ring(2.0, 2.0, strom().alpha(0.7))
                    .on_press_tx(move |s: &mut State, tx| s.wiki_open_file(&open, tx)),
            ).children((!alt.is_empty()).then(|| label(alt, META, text_3())))
        }
        Some(crate::wiki::Image::Ready(picture)) if picture.error().is_some() => file_card(alt, src, Some(messages::desktop_markdown_unsupported_image())),
        Some(crate::wiki::Image::Failed(message)) => file_card(alt, src, Some(message)),
        _ => tile(
            row()
                .key(format!("wiki-image-{id}"))
                .w_full()
                .h(120.0)
                .radius(14.0)
                .center(),
        )
        .child(label(messages::desktop_markdown_loading_image(), META, text_3())),
    }
}

fn file_card(name: &str, src: &str, note: Option<&str>) -> El {
    let id = crate::wiki::doc::file_id(src).unwrap_or_default().to_string();
    let name = if name.is_empty() { messages::desktop_markdown_file().to_string() } else { name.to_string() };
    let (open, save, keep) = (id.clone(), id.clone(), name.clone());
    tile(row().key(format!("wiki-file-{id}")).w_full().min_h(56.0).px(14.0).py(10.0).gap(12.0).center_y().radius(16.0))
        .child(icon(&icons::LINK, 16.0, text_2()))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(label(&name, STRONG, text_1()).truncate())
                .children(note.map(|n| label(n, META, text_3()).wrap())),
        )
        .child(ghost(&format!("wiki-file-open-{id}"), messages::desktop_markdown_open(), None, move |s: &mut State, tx| s.wiki_open_file(&open, tx)))
        .child(ghost(&format!("wiki-file-save-{id}"), messages::desktop_markdown_save_more(), None, move |s: &mut State, tx| s.wiki_save_file(&save, &keep, tx)))
}

fn check_box(done: bool, line: usize, interactive: bool) -> El {
    let mut box_ = if done {
        el().size(16.0, 16.0)
            .radius(5.0)
            .center()
            .apply(|e| theme::chrome_drop(e, "#b3bdd0", 8.0, 0.5))
            .child(icon(&icons::CHECK, 11.0, on_chrome()))
    } else {
        el().size(16.0, 16.0).radius(5.0).border(1.4, contrast().alpha(0.45))
    };
    if interactive {
        box_ = box_
            .key(format!("wiki-check-{line}"))
            .role("checkbox")
            .label(if done { messages::labels_status_done() } else { messages::desktop_markdown_unresolved() })
            .checked(done)
            .focusable(true)
            .press_on_return()
            .hover_border(line_strong())
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            .press_scale(0.9)
            .on_press_tx(move |s: &mut State, tx| s.wiki_check(line, tx));
    }
    box_
}

fn table(rows: &[Vec<String>]) -> El {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut table = col().w_full().radius(14.0).border(1.0, line_strong()).clip_rounded(14.0);
    for (index, cells) in rows.iter().enumerate() {
        let mut line_ = row()
            .w_full()
            .min_h(40.0)
            .items_stretch()
            .fill(if index == 0 { contrast().alpha(0.07) } else { Color::TRANSPARENT });
        if index > 0 {
            line_ = line_.border_sides([1.0, 0.0, 0.0, 0.0], line());
        }
        for column in 0..columns {
            let text = cells.get(column).map_or("", String::as_str);
            let mut cell = col().grow(1.0).w(0.0).min_w(0.0).px(12.0).py(9.0).justify_center();
            if column > 0 {
                cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], line());
            }
            line_ = line_.child(cell.child(rich(text, if index == 0 { META_STRONG } else { BODY }, if index == 0 { text_1() } else { text_2() })));
        }
        table = table.child(line_);
    }
    table
}

fn render_blocks(state: &State, parsed: Vec<Block>, interactive: bool) -> Vec<El> {
    parsed
        .into_iter()
        .map(|block| match block {
            Block::Heading(level, text) => {
                let font = match level {
                    1 => H1,
                    2 => H2,
                    _ => H3,
                };
                rich(&text, font, text_1()).pt(if level <= 2 { 14.0 } else { 6.0 })
            }
            Block::Paragraph(text) => rich(&text, LEDE, text_2()),
            Block::Item(depth, Item::Bullet, text, _) => {
                let dot = if depth % 2 == 0 { el().size(5.0, 5.0).radius(3.0).fill(text_2()) } else { el().size(6.0, 6.0).radius(3.0).border(1.2, text_2()) };
                marker(dot, rich(&text, LEDE, text_2()), depth)
            }
            Block::Item(depth, Item::Check(done), text, line) => {
                let body = if done {
                    let (content, ..) = inline(&text);
                    rune::text(&content).font(LEDE).color(text_3()).strike(0, content.len(), Some(text_3())).w_full().wrap()
                } else {
                    rich(&text, LEDE, text_1())
                };
                marker(check_box(done, line, interactive), body, depth)
            }
            Block::Item(depth, Item::Number(number), text, _) => marker(label(format!("{number}."), META_STRONG, text_3()), rich(&text, LEDE, text_2()), depth),
            Block::Quote(inner) => col()
                .w_full()
                .gap(10.0)
                .pl(16.0)
                .border_sides([0.0, 0.0, 0.0, 2.0], strom())
                .children(render_blocks(state, inner, false)),
            Block::Callout(kind, body) => {
                let accent = super::wiki_editor::callout_color(kind);
                col()
                    .w_full()
                    .px(14.0)
                    .py(12.0)
                    .gap(6.0)
                    .radius(12.0)
                    .fill(accent.alpha(0.08))
                    .border(1.0, accent.alpha(0.28))
                    .border_sides([0.0, 0.0, 0.0, 3.0], accent)
                    .child(label(kind.label(), META_STRONG, accent))
                    .child(rich(&body, BODY, text_1()))
            }
            Block::Toggle(summary, body) => tile(col().w_full().px(14.0).py(10.0).gap(6.0).radius(12.0))
                .child(label(summary, STRONG, text_1()))
                .child(rich(&body, BODY, text_2())),
            Block::Rule => el().w_full().h(1.0).my(6.0).fill(line()),
            Block::Code(info, code) if info.split_whitespace().next() == Some("mermaid") => mermaid(&code),
            Block::Code(info, _) if info.split_whitespace().any(|w| w == "artifact") => artifact(),
            Block::Code(_, code) => code_card(&code, None),
            Block::Table(rows) => table(&rows),
            Block::Image(alt, src, width) => image(state, &alt, &src, width),
            Block::File(name, src) => file_card(&name, &src, None),
        })
        .collect()
}

/// An embedded block of a read-only page (a version preview), drawn like the blocks above.
pub fn embed(state: &State, embed: &crate::wiki::doc::Embed) -> El {
    use crate::wiki::doc::Embed;
    match embed {
        Embed::Table { rows, .. } => table(rows),
        Embed::Image { alt, src, width } => image(state, alt, src, *width),
        Embed::File { name, src } => file_card(name, src, None),
        Embed::Callout { kind, body } => render_blocks(state, vec![Block::Callout(*kind, body.clone())], false).remove(0),
        Embed::Toggle { summary, body, .. } => render_blocks(state, vec![Block::Toggle(summary.clone(), body.clone())], false).remove(0),
        Embed::Mermaid { code } => mermaid(code),
        Embed::Artifact { .. } => artifact(),
        Embed::Raw { markdown } => code_card(markdown, None),
    }
}

/// A page body. `interactive` makes checklist boxes toggle (and save) the open page.
pub fn render(state: &State, source: &str, interactive: bool) -> El {
    col().key("doc").w_full().gap(14.0).children(render_blocks(state, blocks(source), interactive))
}

/// A read-only document under its title; a first `# Title` that repeats it is not shown twice.
pub fn render_titled(state: &State, source: &str, title: &str) -> El {
    let mut parsed = blocks(source);
    if let Some(index) = parsed.iter().position(|block| matches!(block, Block::Heading(1, text) if text == title)) {
        parsed.remove(index);
    }
    col()
        .key("doc")
        .w_full()
        .gap(14.0)
        .pt(6.0)
        .child(label(title, H1, text_1()).w_full().wrap().pb(6.0))
        .children(render_blocks(state, parsed, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_blocks_the_wiki_uses() {
        let source = "# Titel\n\nEin **fetter** Satz mit [Link](/wiki/a).\n\n- [x] fertig\n- offen\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```mermaid\ngraph LR\n```\n\n```html artifact\n<p>x</p>\n```\n";
        let parsed = blocks(source);
        assert_eq!(parsed[0], Block::Heading(1, "Titel".into()));
        assert_eq!(parsed[2], Block::Item(0, Item::Check(true), "fertig".into(), 4));
        assert!(matches!(&parsed[4], Block::Table(rows) if rows.len() == 2));
        assert!(matches!(&parsed[5], Block::Code(info, _) if info == "mermaid"));
        assert!(matches!(&parsed[6], Block::Code(info, _) if info == "html artifact"));
        let (text, spans, links, _) = inline("Ein **fetter** Satz mit [Link](/wiki/a).");
        assert_eq!(text, "Ein fetter Satz mit Link.");
        assert_eq!(spans.len(), 2);
        assert_eq!(links[0].1, "/wiki/a");
        // German text: segments that start with a multibyte character.
        let (text, spans, ..) = inline("Überblick: **Fett**–weiter, *kursiv*ä und `Code`ß");
        assert_eq!(text, "Überblick: Fett–weiter, kursivä und Codeß");
        assert_eq!(spans.len(), 3);
        assert!(blocks("Überblick\n\n- Ärzte").len() == 2);
    }

    #[test]
    fn nests_lists_as_the_web_writes_them() {
        // Bullets nest by two spaces, numbered lists by three.
        let parsed = blocks("1. Eins\n   - innen\n     weiter\n2. Zwei\n   1. tief\n- [ ] a\n  - [x] b");
        assert_eq!(parsed[0], Block::Item(0, Item::Number("1".into()), "Eins".into(), 0));
        assert_eq!(parsed[1], Block::Item(1, Item::Bullet, "innen weiter".into(), 1));
        assert_eq!(parsed[2], Block::Item(0, Item::Number("2".into()), "Zwei".into(), 3));
        assert_eq!(parsed[3], Block::Item(1, Item::Number("1".into()), "tief".into(), 4));
        assert_eq!(parsed[4], Block::Item(0, Item::Check(false), "a".into(), 5));
        assert_eq!(parsed[5], Block::Item(1, Item::Check(true), "b".into(), 6));
    }

    #[test]
    fn reads_tables_fences_images_and_files() {
        let parsed = blocks("| Zack   | alle | Aufgaben \\| Wiki |\n| --- | --- | --- |\n| a<br>b | | x |\n\n````md\n```\ninnen\n```\n````\n\n![Skizze](/api/v1/files/f1)\n\n[Plan \\[v2\\].pdf](/api/v1/files/f2)\n\n> Zitat mit [Link](/wiki/a)\n> - Punkt");
        assert_eq!(parsed[0], Block::Table(vec![vec!["Zack".into(), "alle".into(), "Aufgaben \\| Wiki".into()], vec!["a\nb".into(), "".into(), "x".into()]]));
        assert_eq!(parsed[1], Block::Code("md".into(), "```\ninnen\n```".into()));
        assert_eq!(parsed[2], Block::Image("Skizze".into(), "/api/v1/files/f1".into(), None));
        assert_eq!(parsed[3], Block::File("Plan [v2].pdf".into(), "/api/v1/files/f2".into()));
        assert!(matches!(&parsed[4], Block::Quote(inner) if inner.len() == 2));
        let (text, ..) = inline("Aufgaben \\| Wiki, ~~alt~~ und 2 \\* 3");
        assert_eq!(text, "Aufgaben | Wiki, alt und 2 * 3");
        let (text, ..) = inline("snake_case_name");
        assert_eq!(text, "snake_case_name");
    }
}
