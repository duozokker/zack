//! Copy and paste with other apps: HTML from the web becomes Markdown, and Markdown goes out as HTML.
use super::edit::cell_source;
use super::{Block as Part, Kind};
use rune::{Block, HtmlPill, Mark, TextEdit};
use rune_markdown::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Attribute that says: the plain text beside this HTML is the Markdown it was made from.
const OWN: &str = "data-zack-markdown";
/// Stand for a ticked and an open checkbox while a page of the web is read.
const DONE: char = '\u{e001}';
const OPEN: char = '\u{e000}';

fn stamp(md: &str) -> String {
    let mut h = DefaultHasher::new();
    md.hash(&mut h);
    format!("{:x}", h.finish())
}
/// The HTML of a copy, with a mark by which Zack knows it again.
pub fn own_html(md: &str) -> String {
    format!("<div {OWN}=\"{}\">{}</div>", stamp(md), html(md))
}
/// The Markdown Zack itself copied, byte for byte. `None` when it comes from anywhere else.
pub fn own(html: &str, plain: &str) -> Option<String> {
    let at = html.find(OWN)? + OWN.len();
    let mark = html[at..].strip_prefix("=\"")?.split('"').next()?;
    let lines = plain.replace("\r\n", "\n");
    [plain, &lines]
        .into_iter()
        .find(|t| stamp(t) == mark)
        .map(Into::into)
}

/// The Markdown of a paste. `plain` is the same content without formatting.
pub fn markdown(html: &str, plain: &str) -> String {
    let web = Web::read(html);
    // Markdown somebody copied from an editor comes with coloured HTML around it.
    if !(web.formatted || plain.trim().is_empty()) || web.out.is_empty() {
        return plain.replace("\r\n", "\n");
    }
    let md = web.out.join("\n\n");
    // The blanks around a few words of a sentence are part of what was copied.
    if md.contains('\n') || plain.trim().contains('\n') {
        return md;
    }
    let blank = |c: char| c == ' ' || c == '\t' || c == '\u{a0}';
    let body = plain.trim_start_matches(blank);
    let before = &plain[..plain.len() - body.len()];
    let after = &body[body.trim_end_matches(blank).len()..];
    format!("{before}{md}{after}")
}

struct Element<'a> {
    name: String,
    attrs: &'a str,
    close: bool,
    start: usize,
    end: usize,
}
/// The next tag at or behind `from`. Comments are none.
fn element(html: &str, mut from: usize) -> Option<Element<'_>> {
    loop {
        let start = from + html.get(from..)?.find('<')?;
        let rest = &html[start + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            from = html.len() - r.len() + r.find("-->")? + 3;
            continue;
        }
        let close = rest.starts_with('/');
        let name = &rest[usize::from(close)..];
        let len = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let name = &name[..len.unwrap_or(name.len())];
        if name.is_empty() {
            from = start + 1;
            continue;
        }
        let body = start + 1 + usize::from(close) + name.len();
        let mut quote = None;
        let end = html[body..].char_indices().find(|(_, c)| {
            match quote {
                Some(q) if q == *c => quote = None,
                None if *c == '"' || *c == '\'' => quote = Some(*c),
                None => return *c == '>',
                Some(_) => {}
            }
            false
        });
        let end = body + end?.0;
        return Some(Element {
            name: name.to_ascii_lowercase(),
            attrs: &html[body..end],
            close,
            start,
            end: end + 1,
        });
    }
}
/// What stands between a tag that ends at `from` and the one that closes it, and where that ends.
fn inside<'a>(html: &'a str, from: usize, name: &str) -> (&'a str, usize) {
    let (mut at, mut deep) = (from, 1);
    while let Some(e) = element(html, at) {
        at = e.end;
        if e.name == name {
            deep = if e.close { deep - 1 } else { deep + 1 };
            if deep == 0 {
                return (&html[from..e.start], e.end);
            }
        }
    }
    (&html[from..], html.len())
}
fn attribute(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let len = rest.find(|c: char| c.is_whitespace() || c == '=')?;
        let (key, more) = if rest.is_empty() {
            return None;
        } else {
            rest.split_at(len)
        };
        let value;
        (value, rest) = match more.trim_start().strip_prefix('=').map(str::trim_start) {
            None => ("", more),
            Some(v) => match v.chars().next() {
                Some(q @ ('"' | '\'')) => v[1..].split_once(q).unwrap_or((&v[1..], "")),
                _ => v.split_at(v.find(char::is_whitespace).unwrap_or(v.len())),
            },
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(value.into());
        }
    }
}
/// `checked` may be the last word of a tag and has no value.
fn has(attrs: &str, name: &str) -> bool {
    attribute(&format!("{attrs} "), name).is_some()
}
/// The language a page names for its code, in the ways common on the web.
fn language(attrs: &str) -> Option<String> {
    if let Some(l) = ["data-lang", "data-language", "lang"]
        .iter()
        .find_map(|a| attribute(attrs, a))
    {
        return Some(l);
    }
    let class = attribute(attrs, "class")?;
    let word = class.split_whitespace().find_map(|w| {
        ["language-", "lang-", "highlight-source-"]
            .iter()
            .find_map(|p| w.strip_prefix(p))
    });
    word.map(Into::into)
}

/// Lines of a field with their marks, as Markdown.
fn field(html: &str) -> TextEdit {
    TextEdit::from_html_with_images(html, |src, alt| {
        let web = src.starts_with("https://") || src.starts_with("http://");
        let alt = alt.unwrap_or_default().trim();
        // Pictures inside the clipboard cannot be kept. Their description can.
        let name = if alt.is_empty() && web { "Image" } else { alt };
        (!name.is_empty()).then(|| HtmlPill::from_alt(if web { src } else { "" }, Some(name)))
    })
}
fn boxes(words: &str) -> String {
    words.replace(DONE, "\u{2611}").replace(OPEN, "\u{2610}")
}

#[derive(Default)]
struct Web {
    out: Vec<String>,
    /// There is more to it than its plain text.
    formatted: bool,
}
impl Web {
    fn read(html: &str) -> Self {
        let mut web = Self::default();
        web.blocks(html, 0);
        web
    }
    /// Cut out what a field cannot hold, code and tables, and read the rest between them.
    fn blocks(&mut self, html: &str, deep: usize) {
        let mut text = String::new();
        // Lists and quotes that are open here, and the language a box around code names.
        let mut open: Vec<String> = vec![];
        let mut lang = None;
        let mut at = 0;
        while let Some(e) = element(html, at) {
            text.push_str(&html[at..e.start]);
            let tag = &html[e.start..e.end];
            at = e.end;
            match (&*e.name, e.close) {
                ("script" | "style" | "title", false) => at = inside(html, at, &e.name).1,
                ("table" | "pre", false) => {
                    let (inner, end) = inside(html, at, &e.name);
                    at = end;
                    self.flush(&mut text);
                    let from = self.out.len();
                    if e.name == "pre" {
                        self.code(e.attrs, inner, lang.take());
                    } else {
                        self.table(inner, deep);
                    }
                    // It belongs to the item it stands in.
                    let lists = open.iter().filter(|o| *o != "blockquote").count();
                    if lists > 0 {
                        let last = open.iter().rfind(|o| *o != "blockquote");
                        let mark = if last.is_some_and(|l| l == "ol") {
                            3
                        } else {
                            2
                        };
                        let pad = " ".repeat(4 * (lists - 1) + mark);
                        for b in &mut self.out[from..] {
                            let lines = b.split('\n').map(|l| match l {
                                "" => String::new(),
                                l => format!("{pad}{l}"),
                            });
                            *b = lines.collect::<Vec<_>>().join("\n");
                        }
                    }
                    text.extend(open.iter().map(|o| format!("<{o}>")));
                }
                ("input", false) if attribute(e.attrs, "type").as_deref() == Some("checkbox") => {
                    text.push(if has(e.attrs, "checked") { DONE } else { OPEN });
                }
                ("li", false) if attribute(e.attrs, "role").as_deref() == Some("checkbox") => {
                    let done = attribute(e.attrs, "aria-checked").as_deref() == Some("true");
                    text.push_str(tag);
                    text.push(if done { DONE } else { OPEN });
                }
                (name @ ("ul" | "ol" | "blockquote"), close) => {
                    if !close {
                        open.push(name.into());
                    } else if let Some(n) = open.iter().rposition(|o| o == name) {
                        open.truncate(n);
                    }
                    text.push_str(tag);
                }
                ("div" | "figure", false) => {
                    lang = language(e.attrs).or(lang);
                    text.push_str(tag);
                }
                _ => text.push_str(tag),
            }
        }
        text.push_str(html.get(at..).unwrap_or_default());
        self.flush(&mut text);
    }
    fn code(&mut self, attrs: &str, inner: &str, around: Option<String>) {
        let own = element(inner, 0).filter(|e| e.name == "code" && !e.close);
        let lang = language(attrs)
            .or_else(|| language(own?.attrs))
            .or(around)
            .unwrap_or_default();
        let lang: String = lang
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '`')
            .collect();
        let text = TextEdit::from_html(&format!("<pre>{inner}</pre>"))
            .text
            .clone();
        self.formatted = true;
        let block = Part::new(Kind::Code(lang), text.trim_end_matches('\n'));
        self.out.push(block.source());
    }
    fn table(&mut self, inner: &str, deep: usize) {
        let mut rows: Vec<Vec<String>> = vec![];
        // Cells of rows above that reach down into a later row.
        let mut down: Vec<(usize, usize)> = vec![];
        let mut aligns: Vec<&str> = vec![];
        let mut parts: Vec<&str> = vec![];
        let mut nested = false;
        let mut at = 0;
        while let Some(e) = element(inner, at) {
            let from = at;
            at = e.end;
            if e.close {
                continue;
            }
            match &*e.name {
                "tr" => rows.push(vec![]),
                "td" | "th" => {
                    // Nobody has to close a cell, so it ends where the next one starts.
                    let mut end = inner.len();
                    let mut look = e.end;
                    while let Some(x) = element(inner, look) {
                        if x.name == "table" && !x.close {
                            nested = true;
                            look = inside(inner, x.end, "table").1;
                            continue;
                        }
                        if matches!(&*x.name, "td" | "th" | "tr" | "tbody" | "tfoot") {
                            end = x.start;
                            break;
                        }
                        look = x.end;
                    }
                    let html = &inner[e.end..end];
                    at = end;
                    // Numbers of lines beside code stand in a table as well.
                    nested |= html.contains("<pre");
                    parts.push(html);
                    if rows.is_empty() {
                        rows.push(vec![]);
                    }
                    let n = rows.len() - 1;
                    let row = &mut rows[n];
                    while down.iter().any(|(c, to)| *c == row.len() && *to > n) {
                        row.push(String::new());
                    }
                    let span = |name| {
                        let n = attribute(e.attrs, name).and_then(|v| v.trim().parse().ok());
                        n.unwrap_or(1_usize).clamp(1, 100)
                    };
                    let (wide, high) = (span("colspan"), span("rowspan"));
                    if n == 0 {
                        let style = e.attrs.to_ascii_lowercase().replace(' ', "");
                        let is = |a: &str| {
                            style.contains(&format!("text-align:{a}"))
                                || style.contains(&format!("align=\"{a}\""))
                        };
                        let mark = match () {
                            () if is("center") => ":-:",
                            () if is("right") => "--:",
                            () => "---",
                        };
                        aligns.resize(row.len(), "---");
                        aligns.extend(std::iter::repeat_n(mark, wide));
                    }
                    for c in 0..wide {
                        down.push((row.len(), n + high));
                        row.push(if c == 0 {
                            Self::cell(html)
                        } else {
                            String::new()
                        });
                    }
                }
                "caption" => {
                    let (words, end) = inside(inner, e.end, "caption");
                    at = end;
                    self.flush(&mut words.to_string());
                }
                "table" => {
                    // Only in broken pages. What stands in it is not lost.
                    nested = true;
                    let (html, end) = inside(inner, e.end, "table");
                    parts.push(html);
                    at = end;
                }
                _ => {}
            }
            debug_assert!(at > from);
        }
        rows.retain(|r| !r.is_empty());
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        // Mails and old pages use tables to place things. A single cell is no table either.
        if nested || rows.len() * wide <= 1 {
            for p in parts {
                if deep < 32 {
                    self.blocks(p, deep + 1);
                } else {
                    self.flush(&mut p.to_string());
                }
            }
            return;
        }
        self.formatted = true;
        aligns.resize(wide, "---");
        let mut out = String::new();
        for (n, mut r) in rows.into_iter().enumerate() {
            r.resize(wide, String::new());
            let _ = write!(
                out,
                "{}| {} |",
                if n > 0 { "\n" } else { "" },
                r.join(" | ")
            );
            if n == 0 {
                let _ = write!(out, "\n| {} |", aligns.join(" | "));
            }
        }
        self.out.push(out);
    }
    /// The words of a cell in one line, ready to stand between two bars.
    fn cell(html: &str) -> String {
        let mut marked = String::new();
        let mut at = 0;
        while let Some(e) = element(html, at) {
            marked.push_str(&html[at..e.start]);
            if e.name == "input" && attribute(e.attrs, "type").as_deref() == Some("checkbox") {
                marked.push(if has(e.attrs, "checked") { DONE } else { OPEN });
            } else {
                marked.push_str(&html[e.start..e.end]);
            }
            at = e.end;
        }
        marked.push_str(html.get(at..).unwrap_or_default());
        let t = field(&marked);
        let mut from = 0;
        let mut lines = vec![];
        for l in t.text.split('\n') {
            let words = inline(&t, from, l);
            from += l.len() + 1;
            if !words.trim().is_empty() {
                lines.push(words.trim().to_string());
            }
        }
        cell_source(&boxes(&lines.join("\n")))
    }
    /// Everything that is lines of text: paragraphs, headings, lists, quotes.
    fn flush(&mut self, html: &mut String) {
        let t = field(&std::mem::take(html));
        self.formatted |= !t.marks().is_empty()
            || t.blocks().iter().any(|b| *b != Block::Paragraph)
            || t.text.contains([DONE, OPEN]);
        let md = lines(&t);
        if !md.is_empty() {
            self.out.push(md);
        }
    }
}

fn lines(t: &TextEdit) -> String {
    let mut out = String::new();
    let mut at = 0;
    let mut above: Option<Block> = None;
    for (n, line) in t.text.split('\n').enumerate() {
        let mut block = t.blocks().get(n).copied().unwrap_or(Block::Paragraph);
        let mut words = if block == Block::Rule {
            "---".into()
        } else if block == Block::Code {
            line.to_string()
        } else {
            inline(t, at, line)
        };
        at += line.len() + 1;
        let mut tick = "";
        if block != Block::Code {
            let first = words.trim_start();
            let bullet = matches!(block, Block::Bullet(_));
            let mark = match first.chars().next() {
                Some(DONE) => "[x] ",
                Some('\u{2611}') if bullet => "[x] ",
                Some(OPEN) => "[ ] ",
                Some('\u{2610}') if bullet => "[ ] ",
                _ => "",
            };
            if !mark.is_empty() {
                let rest = first.chars().next().map_or(0, char::len_utf8);
                words = first[rest..].trim_start().to_string();
                tick = mark;
                if !matches!(block, Block::Bullet(_) | Block::Numbered(_)) {
                    block = Block::Bullet(0);
                }
            }
            words = boxes(&words);
        }
        let same = above.is_some_and(|a| {
            std::mem::discriminant(&a) == std::mem::discriminant(&block)
                && block != Block::Paragraph
        });
        let code = block == Block::Code;
        if above == Some(Block::Code) && !code {
            out.push_str("```\n\n");
        } else if above.is_some() && !same && !out.ends_with("\n\n") {
            out.push('\n');
        }
        if words.trim().is_empty() && !code && tick.is_empty() {
            above = None;
            continue;
        }
        if block == Block::Paragraph {
            // Words that only look like a heading or a list.
            let mut p = Part::new(Kind::Text, &words);
            p.guard();
            words = p.text;
        }
        let lead = match block {
            Block::Heading(l) => "#".repeat(l.into()) + " ",
            Block::Quote => "> ".into(),
            Block::Code if !same => "```\n".into(),
            Block::Bullet(l) => "    ".repeat(l.into()) + "- ",
            Block::Numbered(l) => "    ".repeat(l.into()) + "1. ",
            _ => String::new(),
        };
        out.push_str(&lead);
        out.push_str(tick);
        out.push_str(&words);
        out.push('\n');
        above = Some(block);
    }
    if above == Some(Block::Code) {
        out.push_str("```\n");
    }
    out.trim_matches('\n').into()
}

/// One line with its marks written out.
fn inline(t: &TextEdit, at: usize, line: &str) -> String {
    let end = at + line.len();
    let mut marks: Vec<(usize, usize, &Mark)> = vec![];
    for m in t.marks() {
        let (mut a, mut b) = (m.start.max(at), m.end.min(end));
        // Marks that touch a space do not count as marks in Markdown.
        while a < b && t.text[a..b].starts_with(char::is_whitespace) {
            a += t.text[a..].chars().next().map_or(1, char::len_utf8);
        }
        while a < b && t.text[a..b].ends_with(char::is_whitespace) {
            b -= t.text[..b].chars().next_back().map_or(1, char::len_utf8);
        }
        let kind = matches!(
            m.mark,
            Mark::Bold | Mark::Italic | Mark::Strike | Mark::Code | Mark::Link(_) | Mark::Pill(_)
        );
        if a < b && kind {
            marks.push((a, b, &m.mark));
        }
    }
    // A link goes around everything else, code goes inside.
    let rank = |m: &Mark| match m {
        Mark::Link(_) => 0,
        Mark::Code | Mark::Pill(_) => 2,
        _ => 1,
    };
    let mut cuts: Vec<usize> = marks.iter().flat_map(|m| [m.0, m.1]).collect();
    cuts.extend([at, end]);
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = String::new();
    let mut open: Vec<&Mark> = vec![];
    for w in cuts.windows(2) {
        let mut on: Vec<&Mark> = marks
            .iter()
            .filter(|m| m.0 <= w[0] && w[1] <= m.1)
            .map(|m| m.2)
            .collect();
        on.sort_by_key(|m| rank(m));
        let same = open.iter().zip(&on).take_while(|(a, b)| a == b).count();
        for m in open.drain(same..).rev() {
            out.push_str(&close(m));
        }
        for m in &on[same..] {
            out.push_str(match m {
                Mark::Link(_) => "[",
                Mark::Pill(u) if !u.is_empty() => "![",
                m => sign(m),
            });
        }
        let text = &t.text[w[0]..w[1]];
        if on.contains(&&Mark::Code) {
            out.push_str(text);
        } else {
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            let mut before = None;
            for (n, c) in text.char_indices() {
                let next = text[n + c.len_utf8()..].chars().next();
                let means = match c {
                    '*' | '`' | '[' | ']' | '\\' | '<' => true,
                    // `snake_case` is a word.
                    '_' => !(word(before) && word(next)),
                    '~' => next == Some('~') || before == Some('~'),
                    '&' => entity(&text[n..]),
                    _ => false,
                };
                if means {
                    out.push('\\');
                }
                out.push(c);
                before = Some(c);
            }
        }
        open = on;
    }
    for m in open.into_iter().rev() {
        out.push_str(&close(m));
    }
    out
}
/// `&amp;` as it was written, which Markdown would read as `&`.
fn entity(s: &str) -> bool {
    let name = s[1..].split(';').next().unwrap_or_default();
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '#';
    s.len() > name.len() + 1 && !name.is_empty() && name.len() < 32 && name.chars().all(fits)
}
fn sign(m: &Mark) -> &'static str {
    match m {
        Mark::Bold => "**",
        Mark::Italic => "*",
        Mark::Strike => "~~",
        Mark::Code => "`",
        _ => "",
    }
}
fn close(m: &Mark) -> String {
    match m {
        Mark::Pill(u) if u.is_empty() => String::new(),
        Mark::Link(u) | Mark::Pill(u) if u.contains([' ', '(', ')']) => format!("](<{u}>)"),
        Mark::Link(u) | Mark::Pill(u) => format!("]({u})"),
        m => sign(m).into(),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What other apps get beside the Markdown.
pub fn html(md: &str) -> String {
    let mut out = String::new();
    // Text of an image goes into its attribute.
    let mut image = 0;
    let mut head = false;
    for e in Parser::new_ext(md, super::options()) {
        let tag = |t: &str| format!("<{t}>");
        let s = match e {
            Event::End(TagEnd::Image) => {
                image -= 1;
                "\">".into()
            }
            Event::Text(t) => escape(&t),
            Event::Code(t) if image > 0 => escape(&t),
            Event::Code(t) => format!("<code>{}</code>", escape(&t)),
            _ if image > 0 => String::new(),
            Event::Start(Tag::Image { dest_url, .. }) => {
                image += 1;
                format!("<img src=\"{}\" alt=\"", escape(&dest_url))
            }
            Event::Start(Tag::Paragraph) => tag("p"),
            Event::End(TagEnd::Paragraph) => tag("/p"),
            Event::Start(Tag::Heading { level, .. }) => format!("<h{}>", level as u8),
            Event::End(TagEnd::Heading(level)) => format!("</h{}>", level as u8),
            Event::Start(Tag::BlockQuote(_)) => tag("blockquote"),
            Event::End(TagEnd::BlockQuote(_)) => tag("/blockquote"),
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(l))) if !l.trim().is_empty() => {
                let word = l.split_whitespace().next().unwrap_or_default();
                format!("<pre><code class=\"language-{}\">", escape(word))
            }
            Event::Start(Tag::CodeBlock(_)) => tag("pre") + "<code>",
            Event::End(TagEnd::CodeBlock) => "</code></pre>".into(),
            Event::Start(Tag::List(Some(n))) => format!("<ol start=\"{n}\">"),
            Event::Start(Tag::List(None)) => tag("ul"),
            Event::End(TagEnd::List(true)) => tag("/ol"),
            Event::End(TagEnd::List(false)) => tag("/ul"),
            Event::Start(Tag::Item) => tag("li"),
            Event::End(TagEnd::Item) => tag("/li"),
            Event::Start(Tag::Table(_)) => tag("table"),
            Event::End(TagEnd::Table) => tag("/table"),
            Event::Start(Tag::TableHead) => {
                head = true;
                tag("tr")
            }
            Event::End(TagEnd::TableHead) => {
                head = false;
                tag("/tr")
            }
            Event::Start(Tag::TableRow) => tag("tr"),
            Event::End(TagEnd::TableRow) => tag("/tr"),
            Event::Start(Tag::TableCell) => tag(if head { "th" } else { "td" }),
            Event::End(TagEnd::TableCell) => tag(if head { "/th" } else { "/td" }),
            Event::Start(Tag::Strong) => tag("strong"),
            Event::End(TagEnd::Strong) => tag("/strong"),
            Event::Start(Tag::Emphasis) => tag("em"),
            Event::End(TagEnd::Emphasis) => tag("/em"),
            Event::Start(Tag::Strikethrough) => tag("s"),
            Event::End(TagEnd::Strikethrough) => tag("/s"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                format!("<a href=\"{}\">", escape(&dest_url))
            }
            Event::End(TagEnd::Link) => tag("/a"),
            Event::Html(t) | Event::InlineHtml(t) => escape(&t),
            Event::SoftBreak => " ".into(),
            Event::HardBreak => tag("br"),
            Event::Rule => tag("hr"),
            Event::TaskListMarker(done) => if done { "\u{2611} " } else { "\u{2610} " }.into(),
            _ => String::new(),
        };
        let _ = write!(out, "{s}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_web_becomes_markdown() {
        let web = "<h2>Plan</h2><p>Ship <b>it</b> <a href=\"https://x.y/a\">today</a>, <code>a*b</code></p>\
                   <ul><li>one</li><li><i>two</i> 3*4</li></ul><pre><code>let a = 1;\nlet b;</code></pre>\
                   <blockquote>said</blockquote>";
        let md = markdown(web, "x");
        assert_eq!(
            md,
            "## Plan\n\nShip **it** [today](https://x.y/a), `a*b`\n\n- one\n- *two* 3\\*4\n\n\
             ```\nlet a = 1;\nlet b;\n```\n\n> said"
        );
    }
    #[test]
    fn tables_tasks_and_languages_come_along() {
        let case = |web: &str, want: &str| assert_eq!(markdown(web, "x"), want, "{web}");
        case(
            "<p><b>shipments</b></p><table><tr><th>Dock</th><th>Time</th></tr>\
             <tr><td>West</td><td>10:00</td></tr></table>",
            "**shipments**\n\n| Dock | Time |\n| --- | --- |\n| West | 10:00 |",
        );
        // A sheet: no head, a bar in a cell, two lines, joined cells, cells nobody closed.
        case(
            "<style>td{color:red}</style><table><tbody><tr><td>a|b<td align=\"right\">1<br>2\
             <tr><td colspan=2>x&amp;y<tr><td rowspan=\"2\">c<td>d<tr><td>e</table>",
            "| a\\|b | 1<br>2 |\n| --- | --: |\n| x&y |  |\n| c | d |\n|  | e |",
        );
        // Mails place things with tables. One cell is not a table either.
        case(
            "<table><tr><td><h1>Hi</h1><table><tr><td>a</td><td>b</td></tr></table></td></tr></table>",
            "# Hi\n\n| a | b |\n| --- | --- |",
        );
        case("<table><tr><td>10:00</td></tr></table>", "x");
        case(
            "<ul><li><input type=\"checkbox\" checked disabled> done</li>\
             <li><input type=checkbox> <a href=\"https://x.y\">open</a></li></ul>",
            "- [x] done\n- [ ] [open](https://x.y)",
        );
        case(
            "<ul><li role=\"checkbox\" aria-checked=\"true\">a</li><li>\u{2610} b</li></ul>",
            "- [x] a\n- [ ] b",
        );
        for web in [
            "<pre><code class=\"hljs language-sh\">ls\n  pwd\n</code></pre>",
            "<div class=\"highlight highlight-source-sh\"><pre>ls\n  pwd</pre></div>",
            "<pre lang=\"sh\"><span>ls</span>\n  pwd</pre>",
        ] {
            case(web, "```sh\nls\n  pwd\n```");
        }
        case(
            "<ol><li>one<pre>x\n\ny</pre></li><li>two</li></ol>",
            "1. one\n\n   ```\n   x\n\n   y\n   ```\n\n1. two",
        );
        case(
            "<p>See <img src=\"https://x.y/a.png\" alt=\"dock\"> <img src=\"data:x\" alt=\"own\"></p>",
            "See ![dock](https://x.y/a.png) own",
        );
    }
    #[test]
    fn words_of_the_web_stay_words() {
        let web = "<p># <b>1</b></p><p>- x</p><p>_a_ snake_case ~~b~~ &amp;lt; &amp; c</p>";
        assert_eq!(
            markdown(web, "x"),
            "\\# **1**\n\n\\- x\n\n\\_a\\_ snake_case \\~\\~b\\~\\~ \\&lt; & c"
        );
        // A selection in the middle of a sentence brings its blanks.
        assert_eq!(
            markdown("<b>two</b> words", " two words "),
            " **two** words "
        );
    }
    #[test]
    fn own_copies_are_known_again() {
        let md = "| a |\r\n|-|\r\n\r\n- [x] b\n";
        let web = own_html(md);
        assert_eq!(own(&web, md).as_deref(), Some(md));
        // Somebody else changed the words, or the clipboard the line ends.
        assert_eq!(own(&web, "| a |"), None);
        assert_eq!(own("<b>x</b>", "x"), None);
        let web = own_html("a\nb");
        assert_eq!(own(&web, "a\r\nb").as_deref(), Some("a\nb"));
    }
    #[test]
    fn plain_text_in_coloured_html_stays_as_it_is() {
        let web = "<div style=\"color:#fff\"><span># Not </span><span>a heading</span></div>";
        assert_eq!(markdown(web, "# Not a heading\r\nx"), "# Not a heading\nx");
    }
    #[test]
    fn copies_carry_html_that_hides_nothing() {
        let out = html("# A & B\n\n- [x] **done** <script>x</script>\n\n| a |\n|-|\n| `<b>` |\n");
        assert!(out.starts_with("<h1>A &amp; B</h1><ul><li>\u{2611} <strong>done</strong>"));
        assert!(!out.contains("<script"));
        assert!(out.contains("<td><code>&lt;b&gt;</code></td>"));
    }
}
