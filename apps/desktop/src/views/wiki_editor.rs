//! Unified native rich document editor for wiki pages: direct WYSIWYG editing built on
//! Rune's rich `text_input`, interactive embedded widgets via `line_widget`, floating
//! selection Formatleiste, grouped `/` and `+` block menu, `[[` / `@` link picker,
//! floating link bar, and left-gutter block handle.

use crate::i18n::messages;
use super::*;
use crate::wiki::doc::{self, CalloutKind, Embed, HIGHLIGHT_HEX, RichDoc};
use crate::wiki::{LinkCandidateKind, Page, edit};
use rune::{
    Block as RichBlock, CodeBlockStyle, Color, El, Icon, Key, KeyEvent, LineLayout, Mark,
    PillStyle, RichStyle, ScrollSpec, Span, TextEdit, TextStyle, Tx, edit_access,
};

/// Reading-column body font inside the unified live editor.
pub const DOC_BODY: TextStyle = TextStyle::new(16.0, 450.0).lh(24.0);
const CODE_EDIT: TextStyle = TextStyle::new(13.0, 450.0).lh(20.0).mono();
const CELL_BODY: TextStyle = TextStyle::new(14.0, 450.0).lh(20.0);
const CELL_HEAD: TextStyle = TextStyle::new(13.5, 600.0).lh(20.0);

static BOLD: Icon = Icon { name: "zack-wiki-bold", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4.6 2.8h3.9a2.5 2.5 0 0 1 0 5H4.6zM4.6 7.8h4.6a2.7 2.7 0 0 1 0 5.4H4.6z"/></g>"# }; // i18n-ignore: SVG artwork
static ITALIC: Icon = Icon { name: "zack-wiki-italic", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2.8H7.2M8.8 13.2H4M9.8 2.8 6.2 13.2"/></g>"# }; // i18n-ignore: SVG artwork
static STRIKE: Icon = Icon { name: "zack-wiki-strike", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.4 8h11.2M10.6 4.8c0-1.2-1.2-2-2.7-2s-2.6.8-2.6 1.9c0 1 .9 1.6 2.4 2M5.2 11.2c.2 1.2 1.4 2 2.9 2 1.6 0 2.7-.8 2.7-2 0-.6-.3-1.1-.9-1.4"/></g>"# }; // i18n-ignore: SVG artwork
static HIGHLIGHT: Icon = Icon { name: "zack-wiki-highlight", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="m9.6 2.4 4 4-6.4 6.4H3.2V8.8zM2.4 13.6h11.2"/></g>"# }; // i18n-ignore: SVG artwork
static TEXT: Icon = Icon { name: "zack-wiki-text", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3.2 4.2V3h9.6v1.2M8 3v10M6 13h4"/></g>"# }; // i18n-ignore: SVG artwork
static H1: Icon = Icon { name: "zack-wiki-h1", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.2 3.4v9.2M7.8 3.4v9.2M2.2 8h5.6M10.6 7.4l2-1.4v6.6"/></g>"# }; // i18n-ignore: SVG artwork
static H2: Icon = Icon { name: "zack-wiki-h2", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.2 3.4v9.2M7.8 3.4v9.2M2.2 8h5.6M10.4 7.2a1.6 1.6 0 0 1 3.1.6c0 1.6-3.1 2.6-3.1 4.8h3.2"/></g>"# }; // i18n-ignore: SVG artwork
static H3: Icon = Icon { name: "zack-wiki-h3", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.2 3.4v9.2M7.8 3.4v9.2M2.2 8h5.6M10.4 6.6a1.5 1.5 0 0 1 2.9.6c0 .8-.7 1.5-1.6 1.5 1 0 1.8.7 1.8 1.7a1.6 1.6 0 0 1-3.2.5"/></g>"# }; // i18n-ignore: SVG artwork
static NUMBERS: Icon = Icon { name: "zack-wiki-numbers", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M6.8 4h7.2M6.8 8h7.2M6.8 12h7.2M2.4 2.8l1-.6v3.6M2.4 9.8a1 1 0 0 1 1.9.4c0 .8-1.9 1.3-1.9 2.4h2"/></g>"# }; // i18n-ignore: SVG artwork
static CHECKS: Icon = Icon { name: "zack-wiki-checks", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="m2 4.6 1.3 1.3L6 3.2M2 11l1.3 1.3L6 9.6M8.6 4.4h5.4M8.6 10.8h5.4"/></g>"# }; // i18n-ignore: SVG artwork
static TABLE: Icon = Icon { name: "zack-wiki-table", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.8"/><path d="M2.2 6.4h11.6M2.2 9.8h11.6M8 6.4v6.8"/></g>"# }; // i18n-ignore: SVG artwork
static CODE: Icon = Icon { name: "zack-wiki-code", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="m5.4 4.4-3.6 3.6 3.6 3.6M10.6 4.4l3.6 3.6-3.6 3.6"/></g>"# }; // i18n-ignore: SVG artwork
static QUOTE: Icon = Icon { name: "zack-wiki-quote", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.6 3v10M5.6 4.4h7.8M5.6 8h7.8M5.6 11.6h5"/></g>"# }; // i18n-ignore: SVG artwork
static RULE: Icon = Icon { name: "zack-wiki-rule", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8h12M5.4 4.4 8 2.4l2.6 2M5.4 11.6 8 13.6l2.6-2"/></g>"# }; // i18n-ignore: SVG artwork
static ATTACH: Icon = Icon { name: "zack-wiki-attach", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="m13.6 7.6-5.5 5.5a3.6 3.6 0 0 1-5.1-5.1l5.6-5.6a2.4 2.4 0 0 1 3.4 3.4l-5.6 5.6a1.2 1.2 0 0 1-1.7-1.7l5.1-5.1"/></g>"# }; // i18n-ignore: SVG artwork
static DIAGRAM: Icon = Icon { name: "zack-wiki-diagram", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2" width="5.2" height="5.2" rx="1.3"/><rect x="8.8" y="8.8" width="5.2" height="5.2" rx="1.3"/><path d="M4.6 7.2v2.6a1.6 1.6 0 0 0 1.6 1.6h2.6"/></g>"# }; // i18n-ignore: SVG artwork
static WIDGET: Icon = Icon { name: "zack-wiki-widget", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="1.8" y="2.6" width="12.4" height="10.8" rx="1.8"/><path d="M1.8 5.6h12.4M6.6 8.2 5 9.8l1.6 1.6M9.4 8.2 11 9.8l-1.6 1.6"/></g>"# }; // i18n-ignore: SVG artwork
static CALLOUT_INFO: Icon = Icon { name: "zack-wiki-info", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="5.8"/><path d="M8 7.2v3.6M8 4.9h.01"/></g>"# }; // i18n-ignore: SVG artwork
static CALLOUT_WARN: Icon = Icon { name: "zack-wiki-warn", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.4 14 13H2zM8 6.4v3M8 11.2h.01"/></g>"# }; // i18n-ignore: SVG artwork
static TOGGLE_ICON: Icon = Icon { name: "zack-wiki-toggle", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="m5 4.4 4.4 3.6L5 11.6z"/></g>"# }; // i18n-ignore: SVG artwork
static GRIP: Icon = Icon { name: "zack-wiki-grip", view: 16.0, body: r#"<g fill="currentColor"><circle cx="5.6" cy="4" r="1.1"/><circle cx="10.4" cy="4" r="1.1"/><circle cx="5.6" cy="8" r="1.1"/><circle cx="10.4" cy="8" r="1.1"/><circle cx="5.6" cy="12" r="1.1"/><circle cx="10.4" cy="12" r="1.1"/></g>"# }; // i18n-ignore: SVG artwork
static COPY_ICON: Icon = Icon { name: "zack-wiki-copy", view: 16.0, body: r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="5.4" y="5.4" width="8.2" height="8.2" rx="1.6"/><path d="M10.6 5.4V3.8A1.4 1.4 0 0 0 9.2 2.4H3.8A1.4 1.4 0 0 0 2.4 3.8v5.4a1.4 1.4 0 0 0 1.4 1.4h1.6"/></g>"# }; // i18n-ignore: SVG artwork

fn languages() -> [(&'static str, &'static str); 13] {
    [
    ("", messages::desktop_wiki_editor_plain_text()),
    ("rust", "Rust"), // i18n-ignore: programming language name
    ("ts", "TypeScript"), // i18n-ignore: programming language name
    ("js", "JavaScript"), // i18n-ignore: programming language name
    ("sql", "SQL"), // i18n-ignore: programming language name
    ("bash", "Bash"), // i18n-ignore: programming language name
    ("json", "JSON"), // i18n-ignore: programming language name
    ("yaml", "YAML"), // i18n-ignore: programming language name
    ("html", "HTML"), // i18n-ignore: programming language name
    ("css", "CSS"), // i18n-ignore: programming language name
    ("python", "Python"), // i18n-ignore: programming language name
    ("go", "Go"), // i18n-ignore: programming language name
    ("md", "Markdown"), // i18n-ignore: programming language name
    ]
}

pub fn block_icon(block: edit::Block) -> &'static Icon {
    match block {
        edit::Block::Text => &TEXT,
        edit::Block::Heading(1) => &H1,
        edit::Block::Heading(2) => &H2,
        edit::Block::Heading(_) => &H3,
        edit::Block::Bullets => &crate::icons::ALL,
        edit::Block::Numbers => &NUMBERS,
        edit::Block::Checklist => &CHECKS,
        edit::Block::Quote => &QUOTE,
        edit::Block::Rule => &RULE,
        edit::Block::Callout(CalloutKind::Warning | CalloutKind::Caution) => &CALLOUT_WARN,
        edit::Block::Callout(_) => &CALLOUT_INFO,
        edit::Block::Toggle => &TOGGLE_ICON,
        edit::Block::Table => &TABLE,
        edit::Block::Upload => &ATTACH,
        edit::Block::Code => &CODE,
        edit::Block::Mermaid => &DIAGRAM,
        edit::Block::Artifact => &WIDGET,
        edit::Block::LinkPage => &crate::icons::LINK,
        edit::Block::NewSubpage => &crate::icons::WIKI,
    }
}

pub fn callout_color(kind: CalloutKind) -> Color {
    match kind {
        CalloutKind::Note => strom(),
        CalloutKind::Tip => minze(),
        CalloutKind::Important => hex("#a78bfa"),
        CalloutKind::Warning => bernstein(),
        CalloutKind::Caution => glut(),
    }
}

fn body_edit(s: &mut State) -> &mut TextEdit {
    match &mut s.wiki.page {
        Some(page) => &mut page.doc_editor.edit,
        None => &mut s.wiki.spare,
    }
}

fn active_block_short_label(doc: &RichDoc) -> &'static str {
    let line = doc.line_of_offset(doc.edit.range().0);
    if doc.checklist_on_line(line).is_some() {
        return messages::desktop_wiki_editor_checklist();
    }
    match doc.edit.active_block() {
        RichBlock::Heading(1) => "H1",
        RichBlock::Heading(2) => "H2",
        RichBlock::Heading(_) => "H3",
        RichBlock::Bullet(_) => messages::desktop_wiki_editor_list(),
        RichBlock::Numbered(_) => messages::desktop_wiki_editor_numbered_list_short(),
        RichBlock::Quote => messages::desktop_wiki_editor_quote(),
        RichBlock::Code => messages::desktop_wiki_editor_code(),
        _ => messages::desktop_wiki_editor_text(),
    }
}

fn block_label(block: edit::Block) -> &'static str {
    match block {
        edit::Block::Text => messages::desktop_wiki_editor_text(),
        edit::Block::Heading(1) => messages::desktop_wiki_editor_heading_one(),
        edit::Block::Heading(2) => messages::desktop_wiki_editor_heading_two(),
        edit::Block::Heading(_) => messages::desktop_wiki_editor_heading_three(),
        edit::Block::Bullets => messages::desktop_wiki_editor_list(),
        edit::Block::Numbers => messages::desktop_wiki_editor_numbered_list(),
        edit::Block::Checklist => messages::desktop_wiki_editor_checklist(),
        edit::Block::Quote => messages::desktop_wiki_editor_quote(),
        edit::Block::Code => messages::desktop_wiki_editor_code_block(),
        _ => messages::desktop_wiki_editor_block(),
    }
}

/// The block's key from the shortcut table (`text.*`), as the web's `blocks.ts` names it.
fn block_shortcut(block: edit::Block) -> String {
    use crate::keys::{hint, hint_at};
    match block {
        edit::Block::Text => hint("text.paragraph"),
        edit::Block::Heading(level) => hint_at("text.heading", usize::from(level.clamp(1, 3)) - 1),
        edit::Block::Bullets => hint("text.bullet"),
        edit::Block::Numbers => hint("text.numbered"),
        edit::Block::Checklist => hint("text.checklist"),
        edit::Block::Quote => hint("text.quote"),
        edit::Block::Code => hint("text.codeBlock"),
        _ => String::new(),
    }
}

fn diagram_style() -> rune_mermaid::DiagramStyle {
    theme::diagram_style(640.0)
}

/// A version shown read-only: the same parsed text, blocks and marks as the live page in the
/// same rich field, without any edit handler (typing changes nothing), links still open;
/// embedded blocks drawn read-only between the stretches.
pub fn preview_body(state: &State, parts: &[doc::Shown]) -> El {
    let mut out = col().key("wiki-preview-body").w_full().gap(14.0);
    for (n, part) in parts.iter().enumerate() {
        out = out.child(match part {
            doc::Shown::Text(edit) => read_only_text(edit, n),
            doc::Shown::Embed(embed) => super::markdown::embed(state, embed),
        });
    }
    out
}

fn read_only_text(edit: &TextEdit, n: usize) -> El {
    let paras = edit.paragraphs();
    let mut decorations: Vec<Span> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    for p in &paras {
        if matches!(p.block, RichBlock::Heading(_)) && p.range.end > p.range.start {
            decorations.push(Span::new(p.range.start, p.range.end).color(text_1()));
        }
    }
    for m in edit.marks() {
        match &m.mark {
            Mark::Bold if m.end > m.start => decorations.push(Span::new(m.start, m.end).color(text_1())),
            Mark::Color(hex_code) if m.end > m.start && hex_code.eq_ignore_ascii_case(HIGHLIGHT_HEX) => {
                decorations.push(Span::new(m.start, m.end).color(text_1()).bg(bernstein().alpha(0.24), 4.0));
            }
            Mark::Pill(id) => {
                if let Some(chk) = doc::parse_check_pill(id) {
                    let end = paras.iter().find(|p| p.range.start == m.start).map_or(m.end, |p| p.range.end);
                    if chk.checked && end > m.end {
                        decorations.push(Span::new(m.end, end).color(text_3()));
                        strikes.push((m.end, end, Some(text_3())));
                    }
                }
            }
            _ => {}
        }
    }
    let rich_style = RichStyle {
        code_fg: Some(text_1()),
        code_bg: contrast().alpha(0.08),
        code_block_bg: theme::pick(shade(0.42), Color::WHITE.alpha(0.05), contrast().alpha(0.045)),
        link: strom(),
        quote_bar: text_3(),
        marker: Some(text_3()),
    };
    let mut field = text_input(edit, DOC_BODY)
        .key(format!("wiki-preview-text-{n}"))
        .label(messages::desktop_wiki_editor_read_only_version())
        .w_full()
        .color(text_2())
        .rich_style(rich_style)
        .code_block_style(CodeBlockStyle::new().padding(14.0, 12.0).spacing(8.0))
        .decorations(decorations)
        .pill_style(|id| match doc::parse_check_pill(id) {
            Some(chk) => PillStyle::new()
                .bg(if chk.checked { checked_fill() } else { Color::TRANSPARENT })
                .fg(if chk.checked { on_chrome() } else { Color::TRANSPARENT })
                .icon(&icons::CHECK)
                .ring(if chk.checked { Color::TRANSPARENT } else { contrast().alpha(0.48) }, 1.4)
                .radius(5.0)
                .pad_x(2.0)
                .margin_x(4.0),
            None => PillStyle::new().bg(Color::TRANSPARENT).fg(Color::TRANSPARENT).pad_x(0.0).margin_x(0.0),
        })
        .on_input_press(move |s: &mut State, press, tx: &mut Tx| {
            let Some(off) = press.glyph_offset() else { return false };
            let target = s.wiki.page.as_ref().and_then(|page| match page.preview_parts.get(n) {
                Some(doc::Shown::Text(edit)) => edit.marks().iter().find_map(|m| match &m.mark {
                    Mark::Link(url) if off >= m.start && off < m.end => Some(url.clone()),
                    _ => None,
                }),
                _ => None,
            });
            match target {
                Some(url) => {
                    s.wiki_follow_link(&url, true, None, tx);
                    true
                }
                None => false,
            }
        });
    if !strikes.is_empty() {
        field = field.strikes(strikes);
    }
    field
}

/// Builds the unified live-editable rich document surface for `page`.
pub fn body(state: &State, page: &Page, look: Look) -> El {
    let _ = look;
    let doc = &page.doc_editor;
    let paras = doc.edit.paragraphs();

    // 1. Collect rich visual decorations (Heading/Bold brightness, Amber highlight, checked strike, @mentions).
    let mut decorations: Vec<Span> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();

    for (idx, p) in paras.iter().enumerate() {
        let s = p.range.start;
        let e = p.range.end;
        if matches!(p.block, RichBlock::Heading(_)) && e > s {
            decorations.push(Span::new(s, e).color(text_1()));
        }
        if let Some((pill_range, chk)) = doc.checklist_on_line(idx) {
            let content_s = pill_range.end.min(e);
            if e > content_s {
                if chk.checked {
                    decorations.push(Span::new(content_s, e).color(text_3()));
                    strikes.push((content_s, e, Some(text_3())));
                } else {
                    decorations.push(Span::new(content_s, e).color(text_1()));
                }
            }
        }
        // Highlight @handle mentions gently in prose.
        if !matches!(p.block, RichBlock::Code) && e > s {
            let line_str = &doc.edit.text[s..e];
            let mut offset = 0;
            while let Some(at) = line_str[offset..].find('@') {
                let abs = offset + at;
                let before_ok = abs == 0
                    || line_str[..abs]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | ',' | ';' | ':'));
                let tail = &line_str[abs + 1..];
                let handle_len = tail
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
                    .count();
                if before_ok && handle_len >= 2 {
                    decorations.push(
                        Span::new(s + abs, s + abs + 1 + handle_len)
                            .color(strom())
                            .bg(strom().alpha(0.12), 4.0),
                    );
                }
                offset = abs + 1 + handle_len;
            }
        }
    }
    for m in doc.edit.marks() {
        if m.end <= m.start {
            continue;
        }
        match &m.mark {
            Mark::Bold => decorations.push(Span::new(m.start, m.end).color(text_1())),
            Mark::Color(hex_code) if hex_code.eq_ignore_ascii_case(HIGHLIGHT_HEX) => {
                decorations.push(
                    Span::new(m.start, m.end)
                        .color(text_1())
                        .bg(bernstein().alpha(0.24), 4.0),
                );
            }
            _ => {}
        }
    }

    // 2. Hanging indents for checklists (`LineLayout`).
    let mut has_checklists = false;
    let mut layouts: Vec<LineLayout> = Vec::with_capacity(paras.len());
    for (idx, _) in paras.iter().enumerate() {
        if let Some((_, chk)) = doc.checklist_on_line(idx) {
            has_checklists = true;
            let base = chk.depth as f32 * 22.0;
            layouts.push(LineLayout { first_line_x: base, wrap_x: base + 24.0, nowrap: false });
        } else {
            layouts.push(LineLayout::default());
        }
    }

    // 3. Configure the rich `text_input`.
    let rich_style = RichStyle {
        code_fg: Some(text_1()),
        code_bg: contrast().alpha(0.08),
        code_block_bg: theme::pick(shade(0.42), Color::WHITE.alpha(0.05), contrast().alpha(0.045)),
        link: strom(),
        quote_bar: text_3(),
        marker: Some(text_3()),
    };
    let code_style = CodeBlockStyle::new().padding(14.0, 12.0).spacing(8.0);

    let mut field = text_input(&doc.edit, DOC_BODY)
        .key("wiki-body")
        .label(messages::desktop_wiki_editor_page_body())
        .return_inserts_newline(true)
        .w_full()
        .min_h(280.0)
        .color(text_2())
        .caret(strom(), strom().alpha(0.28))
        .placeholder(messages::desktop_wiki_editor_start_writing(), text_3())
        .rich_style(rich_style)
        .code_block_style(code_style)
        .decorations(decorations)
        .pill_style(|id| {
            if let Some(chk) = doc::parse_check_pill(id) {
                if chk.checked {
                    PillStyle::new()
                        .bg(checked_fill())
                        .fg(on_chrome())
                        .icon(&icons::CHECK)
                        .radius(5.0)
                        .pad_x(2.0)
                        .margin_x(4.0)
                } else {
                    PillStyle::new()
                        .bg(Color::TRANSPARENT)
                        .fg(Color::TRANSPARENT)
                        .icon(&icons::CHECK)
                        .ring(contrast().alpha(0.48), 1.4)
                        .radius(5.0)
                        .pad_x(2.0)
                        .margin_x(4.0)
                }
            } else {
                // Embed anchor pills are invisible sentinels; their rich widgets render below via `line_widget`.
                PillStyle::new()
                    .bg(Color::TRANSPARENT)
                    .fg(Color::TRANSPARENT)
                    .pad_x(0.0)
                    .margin_x(0.0)
            }
        })
        .on_edit(body_edit)
        .on_input_change(|s: &mut State, tx: &mut Tx| s.wiki_changed(tx))
        .on_input_selection(|s: &mut State, tx: &mut Tx| s.wiki_selection(tx))
        .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| s.wiki_body_key(event, tx))
        .on_input_paste(|s: &mut State, content: &rune::ClipboardContent, tx: &mut Tx| s.wiki_paste(content, tx))
        .on_input_copy(|s: &mut State, _cut: bool, _: &mut Tx| s.wiki_copy())
        .on_pill_press(|s: &mut State, id: &str, _press, tx: &mut Tx| {
            if id.starts_with("chk:") {
                s.wiki_toggle_check_pill(id, tx);
                return true;
            }
            if let Some(eid) = doc::parse_embed_pill(id) {
                if let Some(page) = &mut s.wiki.page {
                    page.doc_editor.active_embed = Some(eid);
                }
                return true;
            }
            false
        })
        .on_input_press(|s: &mut State, press, tx: &mut Tx| {
            // Clear transient popovers & active table focus when clicking prose.
            let link_hit = s.wiki.page.as_mut().and_then(|page| {
                page.format_convert = false;
                page.block_menu = None;
                page.lang_picker = None;
                page.doc_editor.active_cell = None;
                let off = press.glyph_offset()?;
                page.doc_editor.edit.marks().iter().find_map(|m| {
                    if let Mark::Link(url) = &m.mark {
                        if off >= m.start && off < m.end {
                            return Some((url.clone(), (m.start, m.end)));
                        }
                    }
                    None
                })
            });
            if let Some((url, range)) = link_hit {
                let force = press.mods().ctrl || press.mods().cmd || press.mods().logo;
                s.wiki_follow_link(&url, force, Some(range), tx);
                return true;
            }
            false
        })
        .on_focus_change(|s: &mut State, focused: bool, tx: &mut Tx| {
            if !focused {
                if let Some(page) = &mut s.wiki.page {
                    if page.link_bar.as_ref().is_none_or(|b| !b.editing) {
                        page.slash = None;
                        page.link_picker = None;
                    }
                }
                s.wiki_flush(tx);
            }
        });

    if !strikes.is_empty() {
        field = field.strikes(strikes);
    }
    if has_checklists {
        field = field.line_layouts(layouts);
    }

    // 4. Attach interactive `line_widget`s for embedded blocks, code-block corner bars, and paragraph spacing.
    let add_gaps = paras.len() <= 450;
    let mut code_run_idx = 0usize;
    let mut i = 0usize;
    while i < paras.len() {
        let p = &paras[i];

        // Code block run: attach language picker + "Kopieren" bar on the last line of the run.
        if p.block == RichBlock::Code {
            let run_start = i;
            let mut run_end = i;
            while run_end + 1 < paras.len() && paras[run_end + 1].block == RichBlock::Code {
                run_end += 1;
            }
            let lang = doc.code_langs.get(code_run_idx).cloned().unwrap_or_default();
            let code_text = doc.edit.text[paras[run_start].range.start..paras[run_end].range.end].to_string();
            let bar = code_block_bar(code_run_idx, &lang, code_text);
            // Anchored at the end of the run's last line, so a wrapped line keeps the bar below it.
            field = field.line_widget(paras[run_end].range.end, 34.0, bar);
            code_run_idx += 1;
            i = run_end + 1;
            continue;
        }

        // Embedded interactive block (`emb:<id>`).
        if let Some((_, eid)) = doc.embed_on_line(i) {
            if let Some(embed) = doc.embeds.get(&eid) {
                let (h, widget) = render_embed(state, page, eid, embed);
                field = field.line_widget(p.range.start, h, widget);
            }
            i += 1;
            continue;
        }

        // Gentle vertical breathing space between paragraphs & headings so prose reads like a real document.
        if add_gaps && i + 1 < paras.len() {
            let next = &paras[i + 1];
            let next_is_embed = doc.embed_on_line(i + 1).is_some();
            let same_list = matches!(
                (p.block, next.block),
                (RichBlock::Bullet(_), RichBlock::Bullet(_)) | (RichBlock::Numbered(_), RichBlock::Numbered(_))
            ) || (doc.checklist_on_line(i).is_some() && doc.checklist_on_line(i + 1).is_some());
            if !next.soft_break && !same_list && !next_is_embed {
                let gap = if matches!(next.block, RichBlock::Heading(1 | 2)) {
                    20.0
                } else if matches!(next.block, RichBlock::Heading(_)) {
                    15.0
                } else {
                    match p.block {
                        RichBlock::Heading(1 | 2) => 8.0,
                        RichBlock::Heading(_) => 5.0,
                        RichBlock::Quote if next.block == RichBlock::Quote => 0.0,
                        _ if p.range.is_empty() => 0.0,
                        _ => 11.0,
                    }
                };
                if gap > 0.0 {
                    // After the paragraph's last visual line, not its first: a wrapped paragraph
                    // keeps even leading and the gap lands above the next block.
                    field = field.line_widget(p.range.end, gap, el().key(format!("wiki-gap-{i}")));
                }
            }
        }
        i += 1;
    }

    col().key("wiki-editor").w_full().child(field)
}

fn code_block_bar(run_idx: usize, lang: &str, code_text: String) -> El {
    let lang_label = languages()
        .into_iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(lang))
        .map_or(if lang.is_empty() { messages::desktop_wiki_editor_plain_text() } else { lang }, |(_, name)| name);
    row()
        .key(format!("wiki-code-bar-{run_idx}"))
        .w_full()
        .h(34.0)
        .pt(4.0)
        .pb(6.0)
        .px(4.0)
        .gap(6.0)
        .center_y()
        .justify_end()
        .child(
            row()
                .key(format!("wiki-code-lang-{run_idx}"))
                .role("button")
                .label(messages::desktop_wiki_editor_language_name(lang_label))
                .help(messages::desktop_wiki_editor_choose_language())
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .center_y()
                .radius(7.0)
                .fill(fill_1())
                .hover_fill(fill_2())
                .on_press_tx(move |s: &mut State, _| {
                    if let Some(page) = &mut s.wiki.page {
                        page.lang_picker = if page.lang_picker == Some(run_idx) { None } else { Some(run_idx) };
                    }
                })
                .child(label(lang_label, KEY, text_2()))
                .child(icon(&icons::CHEVRON, 10.0, text_3()).rotate(std::f32::consts::FRAC_PI_2)),
        )
        .child(
            row()
                .key(format!("wiki-code-copy-{run_idx}"))
                .role("button")
                .label(messages::desktop_wiki_editor_copy())
                .help(messages::desktop_wiki_editor_copy_code())
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .center_y()
                .radius(7.0)
                .fill(fill_1())
                .hover_fill(fill_2())
                .on_press_tx(move |s: &mut State, tx| {
                    tx.copy(code_text.clone());
                    s.notice(messages::desktop_wiki_editor_code_copied(), false);
                })
                .child(icon(&COPY_ICON, 12.0, text_2()))
                .child(label(messages::desktop_wiki_editor_copy(), KEY, text_2())),
        )
}

// ── Interactive Embed Widgets ────────────────────────────────────────────────────────────────

fn embed_delete_btn(eid: u64) -> El {
    el().key(format!("wiki-emb-del-{eid}"))
        .role("button")
        .label(messages::desktop_wiki_editor_delete_block())
        .help(messages::desktop_wiki_editor_delete_block())
        .size(24.0, 24.0)
        .center()
        .radius(7.0)
        .hover_fill(glut().alpha(0.16))
        .on_press_tx(move |s: &mut State, tx| {
            if let Some(page) = &mut s.wiki.page {
                if page.doc_editor.delete_embed(eid) {
                    s.wiki_schedule_save(tx);
                }
            }
        })
        .child(icon(&icons::CLOSE, 12.0, text_3()))
}

fn mini_btn(key: String, caption: &str, active: bool, danger: bool, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let fg = if danger {
        glut()
    } else if active {
        text_1()
    } else {
        text_2()
    };
    let mut btn = row()
        .key(key)
        .role("button")
        .label(caption)
        .h(24.0)
        .px(8.0)
        .center_y()
        .radius(7.0)
        .hover_fill(if danger { glut().alpha(0.15) } else { fill_2() })
        .on_press_tx(press)
        .child(label(caption, KEY, fg));
    if active {
        btn = btn.fill(fill_2()).border(1.0, line_strong());
    }
    btn
}

/// A table-bar button: a short caption, the full action as its name and tooltip (as on the web).
fn tbar_btn(key: String, caption: &str, name: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    mini_btn(key, caption, false, false, press).label(name).help(name)
}

fn tbar_flag(key: String, caption: &str, name: &str, on: bool, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    mini_btn(key, caption, on, false, press).label(name).help(name)
}

fn tbar_icon(key: String, name: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(name)
        .help(name)
        .size(26.0, 24.0)
        .center()
        .radius(7.0)
        .hover_fill(glut().alpha(0.15))
        .on_press_tx(press)
        .child(icon(&icons::TRASH, 14.0, glut()))
}

fn render_embed(state: &State, page: &Page, eid: u64, embed: &Embed) -> (f32, El) {
    let (h, widget) = match embed {
        Embed::Table { rows, has_header, .. } => render_table(page, eid, rows, *has_header, state.wiki.reading_w.get()),
        Embed::Image { alt, src, width } => render_image(state, page, eid, alt, src, *width),
        Embed::File { name, src } => render_file(eid, name, src),
        Embed::Callout { kind, body } => render_callout(page, eid, *kind, body),
        Embed::Toggle { summary, body, open } => render_toggle(page, eid, summary, body, *open),
        Embed::Mermaid { code } => render_mermaid(page, eid, code),
        Embed::Artifact { code } => render_artifact(page, eid, code),
        Embed::Raw { markdown } => render_raw(page, eid, markdown),
    };
    (h, col().key(format!("wiki-emb-slot-{eid}")).w_full().child(widget))
}

/// A cell's inner padding: Notion's 8 × 10, text from the top.
const CELL_PAD: (f32, f32) = (10.0, 8.0);

fn render_table(page: &Page, eid: u64, rows: &[Vec<String>], has_header: bool, reading_w: f32) -> (f32, El) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let active = match page.doc_editor.active_cell {
        Some((id, r, c)) if id == eid => Some((r, c)),
        _ => None,
    };

    // Rows are as tall as their tallest cell, measured as the cell will set it: the open cell
    // in its Markdown, the others as they read. The slot in the page must match exactly, or
    // the table runs into the text below it.
    let grid_w = (reading_w - 30.0).max(120.0);
    let text_w = (grid_w / cols as f32 - CELL_PAD.0 * 2.0 - 1.0).max(24.0);
    let row_heights: Vec<f32> = rows
        .iter()
        .enumerate()
        .map(|(r_idx, cells)| {
            let font = if has_header && r_idx == 0 { CELL_HEAD } else { CELL_BODY };
            let tallest = (0..cols)
                .map(|c_idx| {
                    let raw = cells.get(c_idx).map(String::as_str).unwrap_or("");
                    let raw = page.doc_editor.cell_edits.get(&(eid, r_idx, c_idx)).map_or(raw, |e| e.text.as_str());
                    if raw.is_empty() {
                        return font.line_height;
                    }
                    let h = if active == Some((r_idx, c_idx)) {
                        rune::text::measure(raw, &[], font, Some(text_w)).1
                    } else {
                        let (shown, spans, ..) = super::markdown::inline(raw);
                        rune::text::measure(&shown, &spans, font, Some(text_w)).1
                    };
                    h.max(font.line_height)
                })
                .fold(0.0f32, f32::max);
            (tallest + CELL_PAD.1 * 2.0).ceil().max(36.0)
        })
        .collect();
    let grid_h: f32 = row_heights.iter().sum::<f32>() + 2.0;
    let bar_h = if active.is_some() { 38.0 } else { 0.0 };
    // "+ Zeile" and "+" for a column only while the table is being edited, as in Notion.
    let foot_h = if active.is_some() { 30.0 } else { 0.0 };
    let total_h = bar_h + grid_h + foot_h + 12.0;

    let mut wrap = col().key(format!("wiki-table-{eid}")).w_full().py(6.0).gap(6.0);

    // Active table toolbar (`wiki-design.md:35`).
    if let Some((ar, ac)) = active {
        let bar = tile(
            row()
                .key(format!("wiki-table-bar-{eid}"))
                .w_full()
                .h(32.0)
                .px(6.0)
                .gap(2.0)
                .center_y()
                .radius(10.0),
        )
        .child(label(messages::desktop_wiki_editor_row(), KEY, text_3()).px(4.0))
        .child(tbar_btn(format!("wt-ra-{eid}"), messages::desktop_wiki_editor_add_above(), messages::desktop_wiki_editor_add_row_above(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    let c = rows.first().map_or(1, Vec::len);
                    rows.insert(ar.min(rows.len()), vec![String::new(); c]);
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(tbar_btn(format!("wt-rb-{eid}"), messages::desktop_wiki_editor_add_below(), messages::desktop_wiki_editor_add_row_below(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    let c = rows.first().map_or(1, Vec::len);
                    rows.insert((ar + 1).min(rows.len()), vec![String::new(); c]);
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(tbar_btn(format!("wt-dr-{eid}"), messages::desktop_wiki_editor_delete_lower(), messages::desktop_wiki_editor_delete_row(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    if rows.len() > 1 && ar < rows.len() {
                        rows.remove(ar);
                    }
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(el().w(1.0).h(18.0).mx(4.0).fill(line_strong()))
        .child(label(messages::desktop_wiki_editor_column(), KEY, text_3()).px(4.0))
        .child(tbar_btn(format!("wt-cl-{eid}"), messages::desktop_wiki_editor_add_left(), messages::desktop_wiki_editor_add_column_left(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    for r in rows.iter_mut() {
                        r.insert(ac.min(r.len()), String::new());
                    }
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(tbar_btn(format!("wt-cr-{eid}"), messages::desktop_wiki_editor_add_right(), messages::desktop_wiki_editor_add_column_right(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    for r in rows.iter_mut() {
                        r.insert((ac + 1).min(r.len()), String::new());
                    }
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(tbar_btn(format!("wt-dc-{eid}"), messages::desktop_wiki_editor_delete_lower(), messages::desktop_wiki_editor_delete_column(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    if rows.first().is_some_and(|r| r.len() > 1) {
                        for r in rows.iter_mut() {
                            if ac < r.len() {
                                r.remove(ac);
                            }
                        }
                    }
                });
                s.wiki_schedule_save(tx);
            }
        }))
        .child(el().w(1.0).h(18.0).mx(4.0).fill(line_strong()))
        .child(tbar_flag(format!("wt-hd-{eid}"), messages::desktop_wiki_editor_header_row(), messages::desktop_wiki_editor_toggle_header_row(), has_header, move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |_, hdr| *hdr = !*hdr);
                s.wiki_schedule_save(tx);
            }
        }))
        .child(el().grow(1.0))
        .child(tbar_icon(format!("wt-del-{eid}"), messages::desktop_wiki_editor_delete_table(), move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                if p.doc_editor.delete_embed(eid) {
                    s.wiki_schedule_save(tx);
                }
            }
        }));
        wrap = wrap.child(bar);
    }

    let mut grid = col().grow(1.0).min_w(0.0).radius(8.0).border(1.0, line_strong()).clip_rounded(8.0);
    let total_rows = rows.len();
    for (r_idx, cells) in rows.iter().enumerate() {
        let is_head = has_header && r_idx == 0;
        let rh = row_heights[r_idx];
        let mut r_el = row()
            .w_full()
            .h(rh)
            .items_stretch()
            .fill(if is_head { contrast().alpha(0.04) } else { Color::TRANSPARENT });
        if r_idx > 0 {
            r_el = r_el.border_sides([1.0, 0.0, 0.0, 0.0], line());
        }
        for c_idx in 0..cols {
            let text_val = cells.get(c_idx).map(String::as_str).unwrap_or("");
            let fallback = TextEdit::new(text_val);
            let edit_ref = page.doc_editor.cell_edits.get(&(eid, r_idx, c_idx)).unwrap_or(&fallback);
            let is_focused = active == Some((r_idx, c_idx));
            let mut cell = col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .px(CELL_PAD.0)
                .py(CELL_PAD.1);
            if c_idx > 0 {
                cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], line());
            }
            if is_focused {
                cell = cell.fill(strom().alpha(0.08));
            }
            if !is_focused {
                // Read as text; a press opens the cell's Markdown for editing.
                let font = if is_head { CELL_HEAD } else { CELL_BODY };
                let color = if is_head { text_1() } else { text_2() };
                let shown = col()
                    .key(format!("wiki-cell-{eid}-{r_idx}-{c_idx}"))
                    .role("button")
                    .label(messages::desktop_wiki_editor_table_cell(c_idx + 1, r_idx + 1))
                    .focusable(true)
                    .w_full()
                    .grow(1.0)
                    .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                        if let Some(page) = &mut s.wiki.page {
                            page.doc_editor.active_cell = Some((eid, r_idx, c_idx));
                            page.doc_editor.cell_edit_mut(eid, r_idx, c_idx);
                            tx.focus_when_shown(format!("wiki-cell-{eid}-{r_idx}-{c_idx}"), true);
                        }
                    })
                    .child(super::markdown::cell(&edit_ref.text, font, color));
                r_el = r_el.child(cell.child(shown));
                continue;
            }
            let input = text_input(edit_ref, if is_head { CELL_HEAD } else { CELL_BODY })
                .key(format!("wiki-cell-{eid}-{r_idx}-{c_idx}"))
                .label(messages::desktop_wiki_editor_table_cell(c_idx + 1, r_idx + 1))
                .return_inserts_newline(true)
                .w_full()
                .color(if is_head { text_1() } else { text_2() })
                .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                    Some(page) => page.doc_editor.cell_edit_mut(eid, r_idx, c_idx),
                    None => &mut s.wiki.spare,
                }))
                .on_focus_change(move |s: &mut State, focused: bool, tx: &mut Tx| {
                    if focused {
                        if let Some(page) = &mut s.wiki.page {
                            page.doc_editor.active_cell = Some((eid, r_idx, c_idx));
                            page.doc_editor.cell_edit_mut(eid, r_idx, c_idx);
                        }
                    } else {
                        s.wiki_flush(tx);
                    }
                })
                .on_input_change(move |s: &mut State, tx: &mut Tx| {
                    if let Some(page) = &mut s.wiki.page {
                        page.doc_editor.sync_cell(eid, r_idx, c_idx);
                        s.wiki_schedule_save(tx);
                    }
                })
                .on_input_key(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                    if event.key == Key::Tab && !event.mods.ctrl && !event.mods.cmd && !event.mods.alt {
                        let Some(page) = &mut s.wiki.page else { return false };
                        if event.mods.shift {
                            let (nr, nc) = if c_idx > 0 {
                                (r_idx, c_idx - 1)
                            } else if r_idx > 0 {
                                (r_idx - 1, cols - 1)
                            } else {
                                return true;
                            };
                            page.doc_editor.active_cell = Some((eid, nr, nc));
                            page.doc_editor.cell_edit_mut(eid, nr, nc);
                            tx.focus_when_shown(format!("wiki-cell-{eid}-{nr}-{nc}"), true);
                            return true;
                        } else {
                            let (nr, nc) = if c_idx + 1 < cols {
                                (r_idx, c_idx + 1)
                            } else if r_idx + 1 < total_rows {
                                (r_idx + 1, 0)
                            } else {
                                // Tab on the very last cell appends a new row (`wiki-design.md:35`)!
                                if let Some(new_id) = page.doc_editor.mutate_table(eid, |rows, _| {
                                    let c = rows.first().map_or(1, Vec::len);
                                    rows.push(vec![String::new(); c]);
                                }) {
                                    let nr = total_rows;
                                    page.doc_editor.active_cell = Some((new_id, nr, 0));
                                    page.doc_editor.cell_edit_mut(new_id, nr, 0);
                                    s.wiki_schedule_save(tx);
                                    tx.focus_when_shown(format!("wiki-cell-{new_id}-{nr}-0"), true);
                                }
                                return true;
                            };
                            page.doc_editor.active_cell = Some((eid, nr, nc));
                            page.doc_editor.cell_edit_mut(eid, nr, nc);
                            tx.focus_when_shown(format!("wiki-cell-{eid}-{nr}-{nc}"), true);
                            return true;
                        }
                    }
                    false
                });
            r_el = r_el.child(cell.child(input));
        }
        grid = grid.child(r_el);
    }

    // Right edge `+` column button alongside the grid; its room stays, so columns keep their width.
    if active.is_none() {
        wrap = wrap.child(row().w_full().gap(6.0).items_stretch().child(grid).child(el().w(24.0).h(grid_h)));
        return (total_h, wrap);
    }
    let add_col = el()
        .key(format!("wiki-table-add-col-{eid}"))
        .role("button")
        .label(messages::desktop_wiki_editor_add_column())
        .help(messages::desktop_wiki_editor_add_column())
        .w(24.0)
        .h(grid_h)
        .radius(8.0)
        .center()
        .fill(fill_1())
        .hover_fill(fill_2())
        .on_press_tx(move |s: &mut State, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    for r in rows.iter_mut() {
                        r.push(String::new());
                    }
                });
                s.wiki_schedule_save(tx);
            }
        })
        .child(icon(&icons::PLUS, 12.0, text_3()));

    let add_row = row()
        .key(format!("wiki-table-add-row-{eid}"))
        .role("button")
        .label(messages::desktop_wiki_editor_add_row())
        .help(messages::desktop_wiki_editor_add_row())
        .w_full()
        .h(24.0)
        .radius(8.0)
        .center()
        .gap(5.0)
        .fill(fill_1())
        .hover_fill(fill_2())
        .on_press_tx(move |s: &mut State, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.mutate_table(eid, |rows, _| {
                    let c = rows.first().map_or(1, Vec::len);
                    rows.push(vec![String::new(); c]);
                });
                s.wiki_schedule_save(tx);
            }
        })
        .child(icon(&icons::PLUS, 11.0, text_3()))
        .child(label(messages::desktop_wiki_editor_row(), KEY, text_3()));

    wrap = wrap
        .child(row().w_full().gap(6.0).items_stretch().child(grid).child(add_col))
        .child(add_row);
    (total_h, wrap)
}

fn render_image(state: &State, page: &Page, eid: u64, alt: &str, src: &str, width: Option<u32>) -> (f32, El) {
    // Never wider than the page column (inside the card's padding), however wide the picture is.
    let avail = (state.wiki.reading_w.get() - 24.0).max(160.0);
    let max_w = width.map_or(660.0, |w| (w as f32).clamp(180.0, 660.0)).min(avail);
    let id = doc::attachment_src(src).then(|| doc::file_id(src)).flatten();
    let (pic_h, media) = match id.and_then(|id| state.wiki.image(id).map(|img| (id, img))) {
        // An image from elsewhere does not load by itself (as on the web): a link to it.
        _ if id.is_none() => (36.0, external_image(src, eid)),
        Some((id, crate::wiki::Image::Ready(picture))) if picture.is_ready() => {
            let [w, h] = picture.size().unwrap_or([640, 360]);
            let shown_w = (w as f32).min(max_w).max(120.0f32.min(max_w));
            let ratio = w.max(1) as f32 / h.max(1) as f32;
            let shown_h = (shown_w / ratio).clamp(80.0, 520.0);
            let open = id.to_string();
            let img_el = el()
                .key(format!("wiki-image-{id}"))
                .role("button")
                .label(if alt.is_empty() { messages::desktop_wiki_editor_open_image() } else { alt })
                .help(messages::desktop_wiki_editor_open())
                .w(shown_w)
                .h(shown_h)
                .radius(12.0)
                .clip_rounded(12.0)
                .pixels_fit(picture.pixels(), rune::SurfaceFit::Fit)
                .on_press_tx(move |s: &mut State, tx| s.wiki_open_file(&open, tx));
            (shown_h, img_el)
        }
        Some((id, crate::wiki::Image::Ready(picture))) if picture.error().is_some() => (
            68.0,
            tile(row().key(format!("wiki-image-{id}")).w_full().h(64.0).px(14.0).radius(12.0).center_y())
                .child(label(messages::desktop_wiki_editor_unsupported_image(), META, text_3())),
        ),
        Some((id, crate::wiki::Image::Failed(msg))) => (
            68.0,
            tile(row().key(format!("wiki-image-{id}")).w_full().h(64.0).px(14.0).radius(12.0).center_y())
                .child(label(msg, META, text_3())),
        ),
        _ => (
            110.0,
            tile(
                row()
                    .key(format!("wiki-image-{}", id.unwrap_or("external")))
                    .w_full()
                    .h(106.0)
                    .radius(12.0)
                    .center(),
            )
            .child(label(messages::desktop_wiki_editor_image_loading(), META, text_3())),
        ),
    };

    let size_btn = |caption: &str, target: Option<u32>| {
        let on = width == target;
        let alt_s = alt.to_string();
        let src_s = src.to_string();
        mini_btn(
            format!("wiki-img-w-{eid}-{}", target.unwrap_or(0)),
            caption,
            on,
            false,
            move |s: &mut State, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.doc_editor.replace_embed(
                        eid,
                        Embed::Image { alt: alt_s.clone(), src: src_s.clone(), width: target },
                    );
                    s.wiki_schedule_save(tx);
                }
            },
        )
    };

    let controls = row()
        .w_full()
        .h(26.0)
        .gap(4.0)
        .center_y()
        .child(label(messages::desktop_wiki_editor_image(), KEY, text_3()))
        .child(el().grow(1.0))
        .child(size_btn("320", Some(320)))
        .child(size_btn("480", Some(480)))
        .child(size_btn(messages::desktop_wiki_editor_full_width(), None))
        .child(embed_delete_btn(eid));

    let fallback = TextEdit::new(alt);
    let cap_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&fallback);
    let caption = text_input(cap_ref, META)
        .key(format!("wiki-field-{eid}-0"))
        .label(messages::desktop_wiki_editor_image_caption())
        .single_line()
        .w_full()
        .h(26.0)
        .color(text_3())
        .placeholder(messages::desktop_wiki_editor_image_caption_placeholder(), text_3().alpha(0.55))
        .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
            Some(page) => page.doc_editor.field_edit_mut(eid, 0, true),
            None => &mut s.wiki.spare,
        }))
        .on_input_change(move |s: &mut State, tx: &mut Tx| {
            if let Some(page) = &mut s.wiki.page {
                page.doc_editor.sync_field(eid, 0);
                s.wiki_schedule_save(tx);
            }
        });

    let total_h = 26.0 + pic_h + 26.0 + 36.0;
    let card = tile(col().key(format!("wiki-emb-img-{eid}")).w_full().padding(10.0).gap(8.0).radius(14.0))
        .child(controls)
        .child(media)
        .child(caption);
    (total_h, col().w_full().py(4.0).child(card))
}

/// The line shown instead of an image from elsewhere: "Externes Bild: …", opening only when the
/// link may open at all.
pub fn external_image(src: &str, eid: u64) -> El {
    let target = src.to_string();
    let open = doc::allowed_href(src);
    row()
        .key(format!("wiki-image-external-{eid}"))
        .role("link")
        .label(&messages::desktop_wiki_editor_external_image(src))
        .w_full()
        .h(32.0)
        .px(4.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .hover_fill(fill_1())
        .on_press_tx(move |s: &mut State, tx| {
            if open {
                s.wiki_follow_link(&target, true, None, tx);
            }
        })
        .child(icon(&icons::LINK, 12.0, text_3()))
        .child(label(&messages::desktop_wiki_editor_external_image(src), META, text_2()).truncate().grow(1.0).min_w(0.0))
}

fn render_file(eid: u64, name: &str, src: &str) -> (f32, El) {
    let id = doc::file_id(src).unwrap_or_default().to_string();
    let shown = if name.is_empty() { messages::desktop_wiki_editor_file().to_string() } else { name.to_string() };
    let (open, save, keep) = (id.clone(), id.clone(), shown.clone());
    let card = tile(
        row()
            .key(format!("wiki-file-{id}"))
            .w_full()
            .h(56.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .radius(14.0),
    )
    .child(icon(&icons::LINK, 16.0, text_2()))
    .child(label(&shown, STRONG, text_1()).truncate().grow(1.0).min_w(0.0))
    .child(ghost(&format!("wiki-file-open-{id}"), messages::desktop_wiki_editor_open(), None, move |s: &mut State, tx| s.wiki_open_file(&open, tx)))
    .child(ghost(&format!("wiki-file-save-{id}"), messages::desktop_wiki_editor_save_file(), None, move |s: &mut State, tx| s.wiki_save_file(&save, &keep, tx)))
    .child(embed_delete_btn(eid));
    (68.0, col().w_full().py(6.0).child(card))
}

fn render_callout(page: &Page, eid: u64, kind: CalloutKind, body: &str) -> (f32, El) {
    let accent = callout_color(kind);
    let glyph = if matches!(kind, CalloutKind::Warning | CalloutKind::Caution) {
        &CALLOUT_WARN
    } else {
        &CALLOUT_INFO
    };
    let lines = body.split('\n').map(|l| (l.chars().count() / 62) + 1).sum::<usize>().max(1);
    let body_h = (lines as f32 * 22.0 + 10.0).max(34.0);
    let total_h = 30.0 + body_h + 32.0;

    let body_clone = body.to_string();
    let kind_btn = row()
        .key(format!("wiki-callout-kind-{eid}"))
        .role("button")
        .label(messages::desktop_wiki_editor_callout_kind(kind.label()))
        .help(messages::desktop_wiki_editor_change_callout_type())
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .fill(accent.alpha(0.16))
        .hover_fill(accent.alpha(0.26))
        .on_press_tx(move |s: &mut State, tx| {
            if let Some(p) = &mut s.wiki.page {
                p.doc_editor.replace_embed(eid, Embed::Callout { kind: kind.next(), body: body_clone.clone() });
                s.wiki_schedule_save(tx);
            }
        })
        .child(icon(glyph, 13.0, accent))
        .child(label(kind.label(), META_STRONG, accent));

    let fallback = TextEdit::new(body);
    let ed_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&fallback);
    let body_field = text_input(ed_ref, BODY)
        .key(format!("wiki-field-{eid}-0"))
        .label(messages::desktop_wiki_editor_callout_text())
        .return_inserts_newline(true)
        .w_full()
        .min_h(body_h)
        .color(text_1())
        .placeholder(messages::desktop_wiki_editor_callout_placeholder(), text_3())
        .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
            Some(page) => page.doc_editor.field_edit_mut(eid, 0, false),
            None => &mut s.wiki.spare,
        }))
        .on_input_change(move |s: &mut State, tx: &mut Tx| {
            if let Some(page) = &mut s.wiki.page {
                page.doc_editor.sync_field(eid, 0);
                s.wiki_schedule_save(tx);
            }
        });

    let card = col()
        .key(format!("wiki-callout-{eid}"))
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(8.0)
        .radius(12.0)
        .fill(accent.alpha(0.08))
        .border(1.0, accent.alpha(0.28))
        .border_sides([0.0, 0.0, 0.0, 3.0], accent)
        .child(row().w_full().center_y().child(kind_btn).child(el().grow(1.0)).child(embed_delete_btn(eid)))
        .child(body_field);
    (total_h, col().w_full().py(5.0).child(card))
}

fn render_toggle(page: &Page, eid: u64, summary: &str, body: &str, open: bool) -> (f32, El) {
    let lines = body.split('\n').map(|l| (l.chars().count() / 62) + 1).sum::<usize>().max(1);
    let body_h = if open { (lines as f32 * 22.0 + 14.0).max(40.0) } else { 0.0 };
    let total_h = 44.0 + body_h + if open { 22.0 } else { 12.0 };

    let sum_fallback = TextEdit::new(summary);
    let sum_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&sum_fallback);
    let sum_clone = summary.to_string();
    let body_clone = body.to_string();

    let header_row = row()
        .w_full()
        .h(32.0)
        .gap(6.0)
        .center_y()
        .child(
            el().key(format!("wiki-toggle-btn-{eid}"))
                .role("button")
                .label(if open { messages::desktop_wiki_editor_collapse() } else { messages::desktop_wiki_editor_expand() })
                .size(24.0, 24.0)
                .center()
                .radius(6.0)
                .hover_fill(fill_2())
                .on_press_tx(move |s: &mut State, _| {
                    if let Some(p) = &mut s.wiki.page {
                        if let Some(Embed::Toggle { open: flag, .. }) = p.doc_editor.embeds.get_mut(&eid) {
                            *flag = !*flag;
                        } else {
                            p.doc_editor.replace_embed(
                                eid,
                                Embed::Toggle { summary: sum_clone.clone(), body: body_clone.clone(), open: !open },
                            );
                        }
                    }
                })
                .child(icon(&icons::CHEVRON, 12.0, text_2()).rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0.0 })),
        )
        .child(
            text_input(sum_ref, STRONG)
                .key(format!("wiki-field-{eid}-0"))
                .label(messages::desktop_wiki_editor_collapsible_heading())
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(text_1())
                .placeholder(messages::desktop_wiki_editor_type_title(), text_3())
                .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                    Some(page) => page.doc_editor.field_edit_mut(eid, 0, true),
                    None => &mut s.wiki.spare,
                }))
                .on_input_change(move |s: &mut State, tx: &mut Tx| {
                    if let Some(page) = &mut s.wiki.page {
                        page.doc_editor.sync_field(eid, 0);
                        s.wiki_schedule_save(tx);
                    }
                }),
        )
        .child(embed_delete_btn(eid));

    let mut card = tile(col().key(format!("wiki-toggle-{eid}")).w_full().px(12.0).py(6.0).gap(6.0).radius(12.0))
        .child(header_row);
    if open {
        let body_fallback = TextEdit::new(body);
        let body_ref = page.doc_editor.field_edits.get(&(eid, 1)).unwrap_or(&body_fallback);
        card = card.child(
            col().w_full().pl(28.0).pb(6.0).child(
                text_input(body_ref, BODY)
                    .key(format!("wiki-field-{eid}-1"))
                    .label(messages::desktop_wiki_editor_content())
                    .return_inserts_newline(true)
                    .w_full()
                    .min_h(body_h)
                    .color(text_2())
                    .placeholder(messages::desktop_wiki_editor_write_content(), text_3())
                    .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                        Some(page) => page.doc_editor.field_edit_mut(eid, 1, false),
                        None => &mut s.wiki.spare,
                    }))
                    .on_input_change(move |s: &mut State, tx: &mut Tx| {
                        if let Some(page) = &mut s.wiki.page {
                            page.doc_editor.sync_field(eid, 1);
                            s.wiki_schedule_save(tx);
                        }
                    }),
            ),
        );
    }
    (total_h, col().w_full().py(4.0).child(card))
}

fn render_mermaid(page: &Page, eid: u64, code: &str) -> (f32, El) {
    let show_src = page.doc_editor.editing_source == Some(eid);
    let copy_code = code.to_string();
    let header = row()
        .w_full()
        .h(28.0)
        .gap(6.0)
        .center_y()
        .child(icon(&DIAGRAM, 14.0, text_2()))
        .child(label(messages::desktop_wiki_editor_diagram(), META_STRONG, text_2()))
        .child(el().grow(1.0))
        .child(mini_btn(format!("wiki-mmd-src-{eid}"), messages::desktop_wiki_editor_source_code(), show_src, false, move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                if p.doc_editor.editing_source == Some(eid) {
                    p.doc_editor.editing_source = None;
                } else {
                    p.doc_editor.editing_source = Some(eid);
                    p.doc_editor.field_edit_mut(eid, 0, false);
                    tx.focus_when_shown(format!("wiki-field-{eid}-0"), true);
                }
            }
        }))
        .child(mini_btn(format!("wiki-mmd-copy-{eid}"), messages::desktop_wiki_editor_copy(), false, false, move |s, tx| {
            tx.copy(copy_code.clone());
            s.notice(messages::desktop_wiki_editor_diagram_copied(), false);
        }))
        .child(embed_delete_btn(eid));

    let (body_h, content) = if show_src {
        let lines = code.split('\n').count().clamp(4, 18);
        let h = lines as f32 * 20.0 + 24.0;
        let fallback = TextEdit::new(code);
        let ed_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&fallback);
        let editor_box = well(
            text_input(ed_ref, CODE_EDIT)
                .key(format!("wiki-field-{eid}-0"))
                .label(messages::desktop_wiki_editor_mermaid_source())
                .return_inserts_newline(true)
                .w_full()
                .min_h(h - 8.0)
                .padding(10.0)
                .radius(10.0)
                .color(text_1())
                .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                    Some(page) => page.doc_editor.field_edit_mut(eid, 0, false),
                    None => &mut s.wiki.spare,
                }))
                .on_input_change(move |s: &mut State, tx: &mut Tx| {
                    if let Some(page) = &mut s.wiki.page {
                        page.doc_editor.sync_field(eid, 0);
                        s.wiki_schedule_save(tx);
                    }
                }),
        );
        (h, editor_box)
    } else {
        match rune_mermaid::try_prepare_drawing(code, &diagram_style(), rune_mermaid::Hover::Off, strom()) {
            Ok(model) => {
                // As tall as it draws: a cut-off height lets a big diagram run over the text below.
                let drawing = model.draw(|_| Vec::new());
                let dh = drawing.size[1].ceil().max(40.0);
                (
                    dh + 8.0,
                    col().key("wiki-mermaid").w_full().h(dh + 8.0).items_center().py(4.0).clip_rounded(4.0).child(drawing.el),
                )
            }
            Err(error) => {
                let lines = code.split('\n').count().clamp(2, 12);
                let h = 36.0 + lines as f32 * 20.0 + 24.0;
                (
                    h,
                    well(
                        col()
                            .key("wiki-mermaid-source")
                            .w_full()
                            .padding(12.0)
                            .gap(8.0)
                            .radius(10.0)
                            .child(label(messages::desktop_wiki_editor_diagram_error(error), META, bernstein()).wrap())
                            .child(label(code, CODE_EDIT, text_1()).w_full().wrap_anywhere()),
                    ),
                )
            }
        }
    };

    // Header, gap, body, the card's padding and the slot's own: exactly what is drawn.
    let total_h = 28.0 + 8.0 + body_h + 12.0 * 2.0 + 5.0 * 2.0;
    let card = tile(col().key(format!("wiki-emb-mmd-{eid}")).w_full().padding(12.0).gap(8.0).radius(14.0))
        .child(header)
        .child(content);
    (total_h, col().w_full().py(5.0).child(card))
}

fn render_artifact(page: &Page, eid: u64, code: &str) -> (f32, El) {
    let show_src = page.doc_editor.editing_source == Some(eid);
    let top = row()
        .w_full()
        .h(44.0)
        .gap(12.0)
        .center_y()
        .child(
            el().size(36.0, 36.0)
                .radius(10.0)
                .center()
                .conic_gradient([0.5, 0.5], 210f32.to_radians(), schimmer_stops())
                .child(el().size(33.0, 33.0).radius(9.0).fill(ink()).center().child(icon(&icons::BOARD, 16.0, text_1()))),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(label(messages::desktop_wiki_editor_html_artifact(), STRONG, text_1()))
                .child(label(messages::desktop_wiki_editor_preview_in_browser(), META, text_3()).truncate()),
        )
        .child(mini_btn(format!("wiki-art-src-{eid}"), messages::desktop_wiki_editor_source_code(), show_src, false, move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                if p.doc_editor.editing_source == Some(eid) {
                    p.doc_editor.editing_source = None;
                } else {
                    p.doc_editor.editing_source = Some(eid);
                    p.doc_editor.field_edit_mut(eid, 0, false);
                    tx.focus_when_shown(format!("wiki-field-{eid}-0"), true);
                }
            }
        }))
        .child(ghost("doc-open-browser", messages::desktop_wiki_editor_open_browser(), Some(&icons::EXTERNAL), State::open_in_browser))
        .child(embed_delete_btn(eid));

    let mut card = tile(col().key("wiki-artifact").w_full().padding(12.0).gap(10.0).radius(14.0)).child(top);
    let extra_h = if show_src {
        let lines = code.split('\n').count().clamp(4, 16);
        let h = lines as f32 * 20.0 + 24.0;
        let fallback = TextEdit::new(code);
        let ed_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&fallback);
        card = card.child(well(
            text_input(ed_ref, CODE_EDIT)
                .key(format!("wiki-field-{eid}-0"))
                .label(messages::desktop_wiki_editor_html_source())
                .return_inserts_newline(true)
                .w_full()
                .min_h(h - 8.0)
                .padding(10.0)
                .radius(10.0)
                .color(text_1())
                .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                    Some(page) => page.doc_editor.field_edit_mut(eid, 0, false),
                    None => &mut s.wiki.spare,
                }))
                .on_input_change(move |s: &mut State, tx: &mut Tx| {
                    if let Some(page) = &mut s.wiki.page {
                        page.doc_editor.sync_field(eid, 0);
                        s.wiki_schedule_save(tx);
                    }
                }),
        ));
        h + 10.0
    } else {
        0.0
    };
    (44.0 + extra_h + 36.0, col().w_full().py(5.0).child(card))
}

fn render_raw(page: &Page, eid: u64, markdown: &str) -> (f32, El) {
    let show_src = page.doc_editor.editing_source == Some(eid);
    let preview_line = markdown.lines().next().unwrap_or(messages::desktop_wiki_editor_raw_block()).trim();
    let header = row()
        .w_full()
        .h(28.0)
        .gap(8.0)
        .center_y()
        .child(icon(&CODE, 13.0, text_3()))
        .child(label(messages::desktop_wiki_editor_raw_preview(preview_line), KEY, text_3()).truncate().grow(1.0).min_w(0.0))
        .child(mini_btn(format!("wiki-raw-src-{eid}"), messages::desktop_wiki_editor_source_code(), show_src, false, move |s, tx| {
            if let Some(p) = &mut s.wiki.page {
                if p.doc_editor.editing_source == Some(eid) {
                    p.doc_editor.editing_source = None;
                } else {
                    p.doc_editor.editing_source = Some(eid);
                    p.doc_editor.field_edit_mut(eid, 0, false);
                    tx.focus_when_shown(format!("wiki-field-{eid}-0"), true);
                }
            }
        }))
        .child(embed_delete_btn(eid));
    let mut card = col()
        .key(format!("wiki-raw-{eid}"))
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .radius(10.0)
        .fill(shade(0.24))
        .border(1.0, line())
        .child(header);
    let extra_h = if show_src {
        let lines = markdown.split('\n').count().clamp(2, 12);
        let h = lines as f32 * 20.0 + 22.0;
        let fallback = TextEdit::new(markdown);
        let ed_ref = page.doc_editor.field_edits.get(&(eid, 0)).unwrap_or(&fallback);
        card = card.child(well(
            text_input(ed_ref, CODE_EDIT)
                .key(format!("wiki-field-{eid}-0"))
                .label(messages::desktop_wiki_editor_raw_markdown())
                .return_inserts_newline(true)
                .w_full()
                .min_h(h - 6.0)
                .padding(8.0)
                .radius(8.0)
                .color(text_1())
                .on_edit(edit_access(move |s: &mut State| match &mut s.wiki.page {
                    Some(page) => page.doc_editor.field_edit_mut(eid, 0, false),
                    None => &mut s.wiki.spare,
                }))
                .on_input_change(move |s: &mut State, tx: &mut Tx| {
                    if let Some(page) = &mut s.wiki.page {
                        page.doc_editor.sync_field(eid, 0);
                        s.wiki_schedule_save(tx);
                    }
                }),
        ));
        h + 8.0
    } else {
        0.0
    };
    (28.0 + extra_h + 26.0, col().w_full().py(4.0).child(card))
}

// ── Floating Overlays for the Editor ─────────────────────────────────────────────────────────

/// Floating editor overlays: Formatleiste on selection, grouped `/` menu, `[[`/`@` link picker,
/// link bar/editor, left-gutter `+` / `⠿` handle & block menu, and code-language picker.
pub fn overlays(state: &State, page: &Page, look: Look, cx: &Cx<State>, reading_left_x: f32) -> Vec<El> {
    let mut out = Vec::new();
    if !state.wiki_editing() {
        return out;
    }

    // 1. Floating Formatleiste on non-empty text selection (`wiki-design.md:28, 54`).
    if page.link_bar.is_none() && page.slash.is_none() && page.link_picker.is_none() {
        if let Some(bar) = format_bar(page, look, cx) {
            out.push(bar);
        }
    }

    // 2. Left-gutter block handle (`+` & `⠿`) and empty-line hint (`wiki-design.md:29-30`).
    if page.slash.is_none() && page.link_picker.is_none() && page.link_bar.is_none() {
        out.extend(gutter_handle(page, look, cx, reading_left_x));
    }

    // 3. Grouped `/` or `+` block menu (`wiki-design.md:31, 59-62`).
    if let Some(menu) = slash_menu(page, look, cx, reading_left_x) {
        out.push(menu);
    }

    // 4. `[[` / `@` Link Picker (`wiki-design.md:32`).
    if let Some(picker) = link_picker(state, page, look, cx, reading_left_x) {
        out.push(picker);
    }

    // 5. Floating Link Bar / Link Editor (`wiki-design.md:33`).
    if let Some(bar) = link_bar(state, page, look, cx, reading_left_x) {
        out.push(bar);
    }

    // 6. Code-block language picker dropdown.
    if let Some(picker) = lang_picker(page, look) {
        out.push(picker);
    }

    out
}

fn format_bar(page: &Page, look: Look, cx: &Cx<State>) -> Option<El> {
    let (a, b) = page.doc_editor.edit.range();
    if a == b {
        return None;
    }
    let rects = cx.field_selection_rects("wiki-body");
    let first = *rects.first()?;
    let (win_w, _win_h) = cx.window_size();
    let bar_w = 342.0;
    let bar_h = 40.0;
    let center_x = first[0] + first[2] * 0.5;
    let x = (center_x - bar_w * 0.5).clamp(12.0, (win_w - bar_w - 12.0).max(12.0));
    let y = if first[1] >= bar_h + 16.0 {
        first[1] - bar_h - 8.0
    } else {
        first[1] + first[3] + 8.0
    };

    let bold_on = page.doc_editor.edit.has_mark(&Mark::Bold);
    let italic_on = page.doc_editor.edit.has_mark(&Mark::Italic);
    let strike_on = page.doc_editor.edit.has_mark(&Mark::Strike);
    let code_on = page.doc_editor.edit.has_mark(&Mark::Code);
    let hi_on = page.doc_editor.has_highlight();
    let link_on = page
        .doc_editor
        .edit
        .marks()
        .iter()
        .any(|m| matches!(m.mark, Mark::Link(_)) && m.start < b && m.end > a);

    let fmt_btn = |key: &str, caption: &str, shortcut: String, glyph: &'static Icon, on: bool, mark: &'static str| {
        let mut btn = el()
            .key(format!("wiki-fmt-{key}"))
            .role("button")
            .label(caption)
            .help(format!("{caption} · {shortcut}"))
            .keeps_text_selection()
            .size(30.0, 30.0)
            .center()
            .radius(8.0)
            .hover_fill(fill_2())
            .on_press_tx(move |s: &mut State, tx| s.wiki_mark(mark, tx))
            .child(icon(glyph, 15.0, if on { strom() } else { text_1() }));
        if on {
            btn = btn.fill(strom().alpha(0.18));
        }
        btn
    };

    let block_btn = row()
        .key("wiki-fmt-block")
        .role("button")
        .label(messages::desktop_wiki_editor_convert_block())
        .help(messages::desktop_wiki_editor_convert_to())
        .keeps_text_selection()
        .h(30.0)
        .px(9.0)
        .gap(5.0)
        .center_y()
        .radius(8.0)
        .hover_fill(fill_2())
        .on_press_tx(|s: &mut State, _| {
            if let Some(p) = &mut s.wiki.page {
                p.format_convert = !p.format_convert;
            }
        })
        .child(label(active_block_short_label(&page.doc_editor), META_STRONG, text_1()))
        .child(icon(&icons::CHEVRON, 11.0, text_3()).rotate(std::f32::consts::FRAC_PI_2));

    let pill = float(
        row()
            .key("wiki-format-bar")
            .role("toolbar")
            .label(messages::desktop_wiki_editor_format_bar())
            .keeps_text_selection()
            .h(bar_h)
            .px(6.0)
            .gap(2.0)
            .center_y()
            .radius(12.0),
        look.blur,
    )
    .child(block_btn)
    .child(el().w(1.0).h(18.0).mx(3.0).fill(line()))
    .child(fmt_btn("bold", messages::desktop_wiki_editor_bold(), crate::keys::hint("text.bold"), &BOLD, bold_on, "bold"))
    .child(fmt_btn("italic", messages::desktop_wiki_editor_italic(), crate::keys::hint("text.italic"), &ITALIC, italic_on, "italic"))
    .child(fmt_btn("strike", messages::desktop_wiki_editor_strikethrough(), crate::keys::hint("text.strike"), &STRIKE, strike_on, "strike"))
    .child(fmt_btn("code", messages::desktop_wiki_editor_code(), crate::keys::hint("text.code"), &CODE, code_on, "code"))
    .child(fmt_btn("highlight", messages::desktop_wiki_editor_highlight(), crate::keys::hint("text.highlight"), &HIGHLIGHT, hi_on, "highlight"))
    .child(fmt_btn("link", messages::desktop_wiki_editor_link(), crate::keys::hint("text.link"), &icons::LINK, link_on, "link"));

    let mut stack = col().pin(Some(x), Some(y), None, None).gap(6.0).child(pill);

    if page.format_convert {
        let mut menu = col().gap(1.0);
        for &blk in edit::CONVERT_BLOCKS {
            let sc = block_shortcut(blk);
            menu = menu.child(
                row()
                    .key(format!("wiki-conv-{:?}", blk))
                    .role("menuitem")
                    .label(block_label(blk))
                    .keeps_text_selection()
                    .w_full()
                    .h(32.0)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(8.0)
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, tx| s.wiki_block(blk, tx))
                    .child(icon(block_icon(blk), 14.0, text_2()))
                    .child(label(block_label(blk), META, text_1()).grow(1.0))
                    .children((!sc.is_empty()).then(|| label(sc, KEY, text_3()))),
            );
        }
        stack = stack.child(
            float(
                col()
                    .key("wiki-format-convert")
                    .role("menu")
                    .keeps_text_selection()
                    .w(240.0)
                    .padding(6.0)
                    .radius(12.0),
                look.blur,
            )
            .child(menu),
        );
    }

    Some(stack)
}

fn gutter_handle(page: &Page, look: Look, cx: &Cx<State>, reading_left_x: f32) -> Vec<El> {
    let Some(caret) = cx.caret("wiki-body") else { return Vec::new() };
    // While a table cell is being edited, the body caret is not where the person writes:
    // no handle, no "Tippe /" hint.
    if page.doc_editor.active_cell.is_some() {
        return Vec::new();
    }
    let (a, b) = page.doc_editor.edit.range();
    if a != b {
        return Vec::new();
    }
    let line_idx = page.doc_editor.line_of_offset(a);
    let paras = page.doc_editor.edit.paragraphs();
    let Some(p) = paras.get(line_idx) else { return Vec::new() };
    if page.doc_editor.embed_on_line(line_idx).is_some() {
        return Vec::new();
    }
    let is_empty_para = p.block == RichBlock::Paragraph
        && p.range.is_empty()
        && page.doc_editor.checklist_on_line(line_idx).is_none()
        && !page.doc_editor.is_empty();

    let mut out = Vec::new();
    let handle_y = caret[1] + (caret[3] - 24.0) * 0.5;
    let handle_x = (reading_left_x - 54.0).max(8.0);
    if handle_y > 68.0 {
        let handles = row()
            .key("wiki-block-handle")
            .pin(Some(handle_x), Some(handle_y), None, None)
            .gap(2.0)
            .center_y()
            .child(
                el().key("wiki-handle-plus")
                    .role("button")
                    .label(messages::desktop_wiki_editor_insert_block())
                    .help(messages::desktop_wiki_editor_insert_block_hint())
                    .size(22.0, 22.0)
                    .center()
                    .radius(6.0)
                    .fill(if is_empty_para { fill_1() } else { Color::TRANSPARENT })
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, tx| s.wiki_open_plus_menu(Some(line_idx), tx))
                    .child(icon(&icons::PLUS, 13.0, if is_empty_para { text_2() } else { text_3() })),
            )
            .child(
                el().key("wiki-handle-menu")
                    .role("button")
                    .label(messages::desktop_wiki_editor_block_actions())
                    .help(messages::desktop_wiki_editor_block_actions_hint())
                    .size(22.0, 22.0)
                    .center()
                    .radius(6.0)
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, _| {
                        if let Some(p) = &mut s.wiki.page {
                            p.block_menu = if p.block_menu == Some(line_idx) { None } else { Some(line_idx) };
                        }
                    })
                    .child(icon(&GRIP, 13.0, text_3())),
            );
        out.push(handles);

        // Empty-line inline hint (`wiki-design.md:30`).
        if is_empty_para {
            out.push(
                el().key("wiki-empty-line-hint")
                    .pin(Some(caret[0] + 6.0), Some(caret[1] + 2.0), None, None)
                    .child(label(messages::desktop_wiki_editor_slash_hint(), META, text_3().alpha(0.5))),
            );
        }

        // Open `⠿` block-action menu (`wiki-design.md:29`).
        if page.block_menu == Some(line_idx) {
            let menu = float(
                col()
                    .key("wiki-block-menu")
                    .role("menu")
                    .label(messages::desktop_wiki_editor_block_actions())
                    .pin(Some(handle_x), Some(handle_y + 28.0), None, None)
                    .w(210.0)
                    .padding(6.0)
                    .gap(1.0)
                    .radius(12.0),
                look.blur,
            )
            .child(block_action("wiki-bm-up", messages::desktop_wiki_editor_move_up(), &icons::ARROW_UP, false, |s, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.block_menu = None;
                    if p.doc_editor.move_current_block(-1) {
                        s.wiki_schedule_save(tx);
                    }
                }
            }))
            .child(block_action("wiki-bm-down", messages::desktop_wiki_editor_move_down(), &icons::CHEVRON, false, |s, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.block_menu = None;
                    if p.doc_editor.move_current_block(1) {
                        s.wiki_schedule_save(tx);
                    }
                }
            }))
            .child(block_action("wiki-bm-dup", messages::desktop_wiki_editor_duplicate(), &COPY_ICON, false, |s, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.block_menu = None;
                    p.doc_editor.duplicate_current_block();
                    s.wiki_schedule_save(tx);
                }
            }))
            .child(el().w_full().h(1.0).my(4.0).fill(line()))
            .child(block_action("wiki-bm-h2", messages::desktop_wiki_editor_convert_heading_two(), &H2, false, |s, tx| {
                s.wiki_block(edit::Block::Heading(2), tx);
            }))
            .child(block_action("wiki-bm-list", messages::desktop_wiki_editor_convert_to_list(), &icons::ALL, false, |s, tx| {
                s.wiki_block(edit::Block::Bullets, tx);
            }))
            .child(block_action("wiki-bm-chk", messages::desktop_wiki_editor_convert_to_checklist(), &CHECKS, false, |s, tx| {
                s.wiki_block(edit::Block::Checklist, tx);
            }))
            .child(el().w_full().h(1.0).my(4.0).fill(line()))
            .child(block_action("wiki-bm-del", messages::desktop_wiki_editor_delete(), &icons::TRASH, true, |s, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.block_menu = None;
                    p.doc_editor.delete_current_block();
                    s.wiki_schedule_save(tx);
                }
            }));
            out.push(menu);
        }
    }
    out
}

fn block_action(key: &str, caption: &str, glyph: &'static Icon, danger: bool, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("menuitem")
        .label(caption)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .hover_fill(if danger { glut().alpha(0.14) } else { fill_2() })
        .on_press_tx(press)
        .child(icon(glyph, 13.0, if danger { glut() } else { text_2() }))
        .child(label(caption, META, if danger { glut() } else { text_1() }))
}

fn slash_menu(page: &Page, look: Look, cx: &Cx<State>, reading_left_x: f32) -> Option<El> {
    let slash = page.slash.as_ref()?;
    let caret = cx.caret("wiki-body").unwrap_or([reading_left_x, 260.0, 2.0, 24.0]);
    let items = edit::filter(&slash.query);
    if items.is_empty() {
        return None;
    }
    let (win_w, win_h) = cx.window_size();
    let height = (items.len() as f32 * 36.0 + 96.0).min(380.0);
    let x = caret[0].min(win_w - 310.0).max(12.0);
    let below = caret[1] + caret[3] + 6.0;
    let y = if below + height > win_h - 12.0 {
        (caret[1] - height - 6.0).max(12.0)
    } else {
        below
    };

    let mut list = col().gap(1.0);
    let mut last_group: Option<edit::SlashGroup> = None;
    for (index, item) in items.iter().enumerate() {
        if last_group != Some(item.group) {
            let mut hdr = label(item.group.label(), EYEBROW, text_3()).pl(8.0).pb(3.0);
            if last_group.is_some() {
                hdr = hdr.pt(8.0);
            } else {
                hdr = hdr.pt(2.0);
            }
            list = list.child(hdr);
            last_group = Some(item.group);
        }
        let block = item.block;
        let mut entry = row()
            .key(format!("wiki-slash-{index}"))
            .role("option")
            .label((item.title)())
            .a11y_selected(index == slash.selected)
            .w_full()
            .h(34.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .radius(9.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| s.wiki_block(block, tx))
            .child(el().size(24.0, 24.0).radius(7.0).center().fill(fill_2()).child(icon(block_icon(block), 14.0, text_1())))
            .child(label((item.title)(), META, text_1()).grow(1.0).truncate().min_w(0.0))
            .children((!item.hint.is_empty()).then(|| label(item.hint, KEY, text_3())));
        if index == slash.selected {
            entry = lit(entry);
        }
        list = list.child(entry);
    }

    Some(
        float(
            col()
                .key("wiki-slash")
                .role("listbox")
                .label(messages::desktop_wiki_editor_blocks())
                .pin(Some(x), Some(y), None, None)
                .w(296.0)
                .max_h(380.0)
                .padding(6.0)
                .radius(14.0)
                .scroll(ScrollSpec { stick_bottom: false }),
            look.blur,
        )
        .child(list),
    )
}

fn link_picker(state: &State, page: &Page, look: Look, cx: &Cx<State>, reading_left_x: f32) -> Option<El> {
    let picker = page.link_picker.as_ref()?;
    let caret = cx.caret("wiki-body").unwrap_or([reading_left_x, 260.0, 2.0, 24.0]);
    let candidates = state.wiki_link_candidates(picker.trigger, &picker.query);
    let (win_w, win_h) = cx.window_size();
    let height = (candidates.len().max(1) as f32 * 40.0 + 36.0).min(340.0);
    let x = caret[0].min(win_w - 320.0).max(12.0);
    let below = caret[1] + caret[3] + 6.0;
    let y = if below + height > win_h - 12.0 {
        (caret[1] - height - 6.0).max(12.0)
    } else {
        below
    };

    let mut list = col().gap(1.0);
    list = list.child(
        label(
            match picker.trigger {
                edit::LinkTrigger::Bracket => messages::desktop_wiki_editor_insert_link(),
                edit::LinkTrigger::Mention => messages::desktop_wiki_editor_insert_link(),
            },
            EYEBROW,
            text_3(),
        )
        .pl(8.0)
        .pb(4.0),
    );
    if candidates.is_empty() {
        list = list.child(label(messages::desktop_wiki_editor_link_search_empty(), META, text_3()).px(8.0).py(6.0));
    } else {
        for (index, item) in candidates.iter().enumerate() {
            let glyph = match item.kind {
                LinkCandidateKind::Page => &icons::WIKI,
                LinkCandidateKind::Task => &icons::CHECK,
                LinkCandidateKind::Project => &icons::FOLDER,
                LinkCandidateKind::Person => &icons::USER,
            };
            let mut row_el = row()
                .key(format!("wiki-link-pick-{index}"))
                .role("option")
                .label(&item.title)
                .a11y_selected(index == picker.selected)
                .w_full()
                .h(36.0)
                .px(8.0)
                .gap(9.0)
                .center_y()
                .radius(9.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| s.wiki_pick_link(index, tx))
                .child(el().size(22.0, 22.0).radius(6.0).center().fill(fill_2()).child(icon(glyph, 13.0, text_2())))
                .child(label(&item.title, META, text_1()).truncate().grow(1.0).min_w(0.0))
                .child(label(&item.subtitle, KEY, text_3()).truncate());
            if index == picker.selected {
                row_el = lit(row_el);
            }
            list = list.child(row_el);
        }
    }

    Some(
        float(
            col()
                .key("wiki-link-picker")
                .role("listbox")
                .label(messages::desktop_wiki_editor_insert_link())
                .pin(Some(x), Some(y), None, None)
                .w(310.0)
                .max_h(340.0)
                .padding(6.0)
                .radius(14.0)
                .scroll(ScrollSpec { stick_bottom: false }),
            look.blur,
        )
        .child(list),
    )
}

fn link_bar(state: &State, page: &Page, look: Look, cx: &Cx<State>, reading_left_x: f32) -> Option<El> {
    let bar = page.link_bar.as_ref()?;
    let anchor = cx
        .field_selection_rects("wiki-body")
        .first()
        .copied()
        .or_else(|| cx.caret("wiki-body"))
        .unwrap_or([reading_left_x, 260.0, 2.0, 24.0]);
    let (win_w, win_h) = cx.window_size();
    let w = if bar.editing { 340.0 } else { 320.0 };
    let h = if bar.editing { 132.0 } else { 42.0 };
    let x = anchor[0].min(win_w - w - 12.0).max(12.0);
    let below = anchor[1] + anchor[3] + 8.0;
    let y = if below + h > win_h - 12.0 {
        (anchor[1] - h - 8.0).max(12.0)
    } else {
        below
    };

    if !bar.editing {
        let target = bar.url.text.clone();
        return Some(
            float(
                row()
                    .key("wiki-link-bar")
                    .pin(Some(x), Some(y), None, None)
                    .w(w)
                    .h(42.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(12.0),
                look.blur,
            )
            .child(icon(&icons::LINK, 13.0, strom()))
            .child(label(&bar.url.text, KEY, text_2()).truncate().grow(1.0).min_w(0.0))
            .child(mini_btn("wiki-link-open".into(), messages::desktop_wiki_editor_open(), false, false, move |s, tx| {
                s.wiki_follow_link(&target, true, None, tx);
            }))
            .child(mini_btn("wiki-link-edit".into(), messages::desktop_wiki_editor_edit(), false, false, |s, tx| {
                if let Some(p) = &mut s.wiki.page {
                    if let Some(b) = &mut p.link_bar {
                        b.editing = true;
                        let len = b.url.text.len();
                        b.url.set_selection(0, len);
                    }
                }
                tx.focus_when_shown("wiki-link-url", true);
            }))
            .child(mini_btn("wiki-link-remove".into(), messages::desktop_wiki_editor_remove(), false, true, |s, tx| {
                s.wiki_remove_link_bar(tx);
            })),
        );
    }

    let is_existing = bar.is_existing;
    Some(
        float(
            col()
                .key("wiki-link-editor")
                .pin(Some(x), Some(y), None, None)
                .w(w)
                .padding(10.0)
                .gap(8.0)
                .radius(14.0),
            look.blur,
        )
        .child(
            well(row().w_full().h(34.0).px(10.0).center_y().radius(9.0)).child(
                text_input(&bar.url, META)
                    .key("wiki-link-url")
                    .label(messages::desktop_wiki_editor_link_target())
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(text_1())
                    .placeholder(messages::desktop_wiki_editor_link_target_placeholder(), text_3())
                    .on_edit(|s: &mut State| match s.wiki.page.as_mut().and_then(|p| p.link_bar.as_mut()) {
                        Some(bar) => &mut bar.url,
                        None => &mut s.wiki.spare,
                    })
                    .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| match event.key {
                        Key::Enter => {
                            s.wiki_apply_link_bar(tx);
                            true
                        }
                        _ => false,
                    }),
            ),
        )
        .children({
            // Pages matching what was typed (as on the web): Enter takes the first.
            let pages = state.wiki.link_pages(&bar.url.text);
            (!pages.is_empty()).then(|| {
                let mut list = col().key("wiki-link-pages").role("listbox").label(messages::desktop_wiki_editor_pages()).w_full().gap(1.0);
                for (index, (slug, title)) in pages.into_iter().enumerate() {
                    let target = format!("/wiki/{slug}");
                    let name = title.clone();
                    let mut item = row()
                        .key(format!("wiki-link-page-{slug}"))
                        .role("option")
                        .label(&title)
                        .a11y_selected(index == 0)
                        .w_full()
                        .h(32.0)
                        .px(10.0)
                        .center_y()
                        .radius(8.0)
                        .hover_fill(fill_2())
                        .on_press_tx(move |s: &mut State, tx| {
                            if let Some(bar) = s.wiki.page.as_mut().and_then(|p| p.link_bar.as_mut()) {
                                bar.url.replace_text(target.clone());
                                if bar.text.text.trim().is_empty() {
                                    bar.text.replace_text(name.clone());
                                }
                            }
                            s.wiki_apply_link_bar(tx);
                        })
                        .child(label(&title, META, text_2()).truncate().min_w(0.0));
                    if index == 0 {
                        item = item.fill(fill_2());
                    }
                    list = list.child(item);
                }
                list
            })
        })
        .child(
            well(row().w_full().h(34.0).px(10.0).center_y().radius(9.0)).child(
                text_input(&bar.text, META)
                    .key("wiki-link-text")
                    .label(messages::desktop_wiki_editor_link_text())
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(text_1())
                    .placeholder(messages::desktop_wiki_editor_displayed_text(), text_3())
                    .on_edit(|s: &mut State| match s.wiki.page.as_mut().and_then(|p| p.link_bar.as_mut()) {
                        Some(bar) => &mut bar.text,
                        None => &mut s.wiki.spare,
                    })
                    .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| match event.key {
                        Key::Enter => {
                            s.wiki_apply_link_bar(tx);
                            true
                        }
                        _ => false,
                    }),
            ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .children(is_existing.then(|| {
                    mini_btn("wiki-link-rm".into(), messages::desktop_wiki_editor_remove(), false, true, |s, tx| s.wiki_remove_link_bar(tx))
                }))
                .child(el().grow(1.0))
                .child(mini_btn("wiki-link-cancel".into(), messages::desktop_wiki_editor_cancel(), false, false, |s, tx| {
                    if let Some(p) = &mut s.wiki.page {
                        p.link_bar = None;
                    }
                    tx.focus("wiki-body", true);
                }))
                .child(mini_btn("wiki-link-save".into(), messages::desktop_wiki_editor_apply(), true, false, |s, tx| {
                    s.wiki_apply_link_bar(tx);
                })),
        ),
    )
}

fn lang_picker(page: &Page, look: Look) -> Option<El> {
    let run_idx = page.lang_picker?;
    let current = page.doc_editor.code_langs.get(run_idx).map(String::as_str).unwrap_or("");
    let mut list = col().gap(1.0);
    for (id, caption) in languages() {
        let active = current.eq_ignore_ascii_case(id);
        let next = id.to_string();
        let mut item = row()
            .key(format!("wiki-lang-{id}"))
            .role("option")
            .label(caption)
            .w_full()
            .h(28.0)
            .px(8.0)
            .center_y()
            .radius(7.0)
            .hover_fill(fill_2())
            .on_press_tx(move |s: &mut State, tx| {
                if let Some(p) = &mut s.wiki.page {
                    p.doc_editor.set_code_lang(run_idx, next.clone());
                    p.lang_picker = None;
                    s.wiki_schedule_save(tx);
                }
            })
            .child(label(caption, META, if active { strom() } else { text_1() }));
        if active {
            item = item.fill(strom().alpha(0.14));
        }
        list = list.child(item);
    }
    Some(
        float(
            col()
                .key("wiki-lang-menu")
                .role("listbox")
                .label(messages::settings_language())
                .w(150.0)
                .max_h(260.0)
                .padding(5.0)
                .radius(12.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .anchored(format!("wiki-code-lang-{run_idx}"), rune::Side::Bottom, rune::Align::End, 4.0),
            look.blur,
        )
        .child(list),
    )
}
