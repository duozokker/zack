//! A wiki page as blocks over its exact Markdown source.
//!
//! Every byte of the source belongs to exactly one block, as `lead + text + tail`, so putting the
//! blocks back together gives the source again whatever the parser made of it. An edit replaces the
//! strings of the blocks it touches and nothing else.
//!
//! `zack-core` compiles this file and `merge.rs` too, for the import of old suggestions. So they use
//! nothing of the app.
use rune_markdown::{CodeBlockKind, Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    Heading(u8),
    Bullet,
    Number,
    Check(bool),
    Quote,
    /// Language of a fenced block, empty for none and for indented code.
    Code(String),
    Table,
    Rule,
    /// Shown as it is written: HTML, footnotes, link definitions, front matter.
    Raw,
}
impl Kind {
    pub fn is_item(&self) -> bool {
        matches!(self, Kind::Bullet | Kind::Number | Kind::Check(_))
    }
    /// Line breaks and markers inside are content, not Markdown.
    pub fn is_verbatim(&self) -> bool {
        matches!(self, Kind::Code(_) | Kind::Raw | Kind::Table)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Stays the same while the page is open, whatever moves around it.
    pub id: u64,
    pub kind: Kind,
    /// How many list items it stands in.
    pub depth: usize,
    /// Columns that later lines are indented by, because the block stands in a list item.
    pub indent: usize,
    /// What a numbered item shows. The digits in the source may say something else.
    pub ordinal: u64,
    /// Everything before the text: indentation, marker, the opening fence.
    pub lead: String,
    pub text: String,
    /// Everything after it: closing marks, line ends, blank lines.
    pub tail: String,
    /// Written here, not read from a page.
    pub made: bool,
}
impl Block {
    pub fn source(&self) -> String {
        [&*self.lead, &self.text, &self.tail].concat()
    }
    pub fn is_mermaid(&self) -> bool {
        matches!(&self.kind, Kind::Code(l) if l == "mermaid")
    }
    /// The issues of a paragraph that is nothing but `{Z-42}` references.
    pub fn issues(&self) -> Option<Vec<&str>> {
        if self.kind != Kind::Text || self.text.is_empty() {
            return None;
        }
        self.text
            .lines()
            .map(|l| {
                let id = l.trim().strip_prefix('{')?.strip_suffix('}')?;
                zack_proto::Ref::is_issue_key(id).then_some(id)
            })
            .collect()
    }
    pub(super) fn fence(&self) -> Option<&str> {
        // The margin of the first line of code may stand behind the fence.
        let l = self.lead.trim_end().rsplit('\n').next()?;
        let at = l.find("```").or_else(|| l.find("~~~"))?;
        let run = l[at..].bytes().take_while(|b| *b == l.as_bytes()[at]);
        Some(&l[at..at + run.count()])
    }
    /// How many bytes at the start of a later line belong to the page, not to the text.
    fn margin(&self, line: &str) -> usize {
        let blank = |max: usize| {
            let (mut at, mut column) = (0, 0);
            for b in line.bytes() {
                match b {
                    b' ' if column < max => column += 1,
                    b'\t' if column < max => column += 4 - column % 4,
                    _ => break,
                }
                at += 1;
            }
            at
        };
        match &self.kind {
            Kind::Code(_) if self.fence().is_none() => blank(self.indent + 4),
            Kind::Code(_) | Kind::Raw | Kind::Table => blank(self.indent),
            Kind::Quote => {
                let at = blank(self.indent + 3);
                match line[at..].strip_prefix('>') {
                    Some(l) => at + 1 + usize::from(l.starts_with(' ')),
                    None => at,
                }
            }
            _ => blank(usize::MAX),
        }
    }
    /// What a new line of this block starts with.
    fn new_margin(&self, line: &str) -> String {
        let pad = " ".repeat(self.indent);
        match &self.kind {
            Kind::Quote if line.is_empty() => pad + ">",
            Kind::Quote => pad + "> ",
            _ if line.is_empty() => String::new(),
            Kind::Code(_) if self.fence().is_none() => pad + "    ",
            _ => pad,
        }
    }
    /// The lines of the text, and what joins each to the next: a line end and the margin.
    pub(super) fn lines(&self) -> (Vec<&str>, Vec<&str>) {
        let (mut lines, mut joints) = (vec![], vec![]);
        let mut rest = &*self.text;
        while let Some(at) = rest.find('\n') {
            let line = rest[..at].strip_suffix('\r').unwrap_or(&rest[..at]);
            let end = at + 1 + self.margin(&rest[at + 1..]);
            lines.push(line);
            joints.push(&rest[line.len()..end]);
            rest = &rest[end..];
        }
        lines.push(rest);
        (lines, joints)
    }
    /// The text as a person edits it, without indentation and quote marks of the lines.
    pub fn plain(&self) -> String {
        self.lines().0.join("\n")
    }
    /// Replace the text a person edited. Lines above and below the change keep their exact joints,
    /// and a fence stays around its code whatever is typed into it.
    pub fn set_plain(&mut self, text: &str) {
        if text == self.plain() {
            return;
        }
        // A heading is one line.
        let line = matches!(self.kind, Kind::Heading(_)).then(|| text.replace('\n', " "));
        let text = line.as_deref().unwrap_or(text);
        let new: Vec<&str> = text.split('\n').collect();
        let (old, joints) = self.lines();
        let same =
            |a: &mut dyn Iterator<Item = (&&str, &&str)>| a.take_while(|x| x.0 == x.1).count();
        let above = same(&mut old.iter().zip(&new));
        let below = same(&mut old.iter().rev().zip(new.iter().rev()));
        let below = below.min(old.len().min(new.len()) - above);
        let end = if joints.first().is_some_and(|j| j.starts_with('\r')) {
            "\r\n"
        } else {
            "\n"
        };
        let mut out = new[0].to_string();
        for n in 1..new.len() {
            // Joint `n - 1` stands before line `n`.
            let from_end = new.len() - n;
            if n < above {
                out += joints[n - 1];
            } else if from_end < below {
                out += joints[old.len() - from_end - 1];
            } else {
                out += end;
                out += &self.new_margin(new[n]);
            }
            out += new[n];
        }
        // `-` and `#` alone are a list item and a heading. With a word behind them they need a space.
        let bare = self.lead.ends_with(['-', '+', '*', '.', ')', '#', ']']);
        if bare
            && !text.is_empty()
            && (self.kind.is_item() || matches!(self.kind, Kind::Heading(_)))
        {
            self.lead.push(' ');
        }
        let margin = matches!(self.kind, Kind::Code(_)) && self.lead.ends_with('\n');
        if margin && !new[0].is_empty() {
            self.lead += &self.new_margin(new[0]);
        }
        self.text = out;
        self.made = true;
        self.keep_fence();
    }
    fn keep_fence(&mut self) {
        let Kind::Code(_) = self.kind else { return };
        let Some(fence) = self.fence().map(str::to_string) else {
            return;
        };
        let mark = &fence[..1];
        let run = |l: &str| l.len() - l.trim_start_matches(mark).len();
        let longest = self.text.lines().map(|l| run(l.trim_start())).max();
        let longest = longest.unwrap_or(0);
        let closed = self.tail.trim_start().starts_with(&fence);
        // The closing fence needs a line of its own, also after a block that was empty.
        if closed && !self.tail.starts_with(['\n', '\r']) && !self.text.is_empty() {
            self.tail.insert(0, '\n');
        }
        if longest >= fence.len() {
            let long = mark.repeat(longest + 1);
            self.lead = self.lead.replacen(&fence, &long, 1);
            if closed {
                self.tail = self.tail.replacen(&fence, &long, 1);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    pub blocks: Vec<Block>,
    pub(super) next: u64,
}
impl Default for Doc {
    fn default() -> Self {
        Self::parse("")
    }
}

pub(super) fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::NO_TABLE_CELL_PADDING
}

/// A block as the parser found it, in offsets of the source.
struct Leaf {
    start: usize,
    text: Range<usize>,
    /// Behind its closing marks. What follows up to the next leaf should be blank.
    close: usize,
    kind: Kind,
    depth: usize,
    indent: usize,
}

fn line_start(s: &str, at: usize) -> usize {
    s[..at].rfind('\n').map_or(0, |n| n + 1)
}
fn line_end(s: &str, at: usize) -> usize {
    s[at..].find('\n').map_or(s.len(), |n| at + n)
}
/// `r` without the white space around it.
fn trimmed(s: &str, r: Range<usize>) -> Range<usize> {
    let t = &s[r.clone()];
    let start = r.start + (t.len() - t.trim_start().len());
    start..start.max(r.start + t.trim_end().len())
}

/// Marker of the list item at `at`: its kind and where its text starts.
fn marker(s: &str, at: usize) -> Option<(Kind, usize)> {
    let line = &s[at..line_end(s, at)];
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (mut kind, len) = match line.as_bytes().get(digits)? {
        b'-' | b'+' | b'*' if digits == 0 => (Kind::Bullet, 1),
        b'.' | b')' if digits > 0 => (Kind::Number, digits + 1),
        _ => return None,
    };
    let rest = line[len..].trim_end();
    let mut text = len + (rest.len() - rest.trim_start_matches([' ', '\t']).len());
    // More than four spaces start indented code behind a marker with one space.
    if rest.starts_with("     ") {
        text = len + 1;
    }
    let task = &line[text..];
    let done = task.starts_with("[x]") || task.starts_with("[X]");
    if (done || task.starts_with("[ ]")) && task[3..].starts_with([' ', '\t']) {
        kind = Kind::Check(done);
        text += 4;
    }
    Some((kind, at + text))
}

fn heading(s: &str, r: Range<usize>, level: u8) -> Leaf {
    let all = trimmed(s, r.clone());
    // An underlined heading may start with `#` as well, but then no space follows.
    let marks = s[all.clone()].trim_start_matches('#');
    let marked = marks.len() + usize::from(level) == all.len()
        && (marks.is_empty() || marks.starts_with([' ', '\t', '\r', '\n']));
    let (text, close) = if marked {
        let end = line_end(s, all.start).min(all.end);
        let from = all.start + usize::from(level);
        let body = trimmed(s, from.min(end)..end);
        let words = &s[body.clone()];
        // Closing marks count only behind a space.
        let open = words.trim_end_matches('#');
        let cut = if open.is_empty() || open.ends_with([' ', '\t']) {
            open.trim_end().len()
        } else {
            words.len()
        };
        (body.start..body.start + cut, end)
    } else {
        let under = line_start(s, all.end).max(all.start);
        (trimmed(s, all.start..under), all.end)
    };
    Leaf {
        start: all.start,
        text,
        close,
        kind: Kind::Heading(level),
        depth: 0,
        indent: 0,
    }
}

fn code(s: &str, r: Range<usize>, lang: Option<&str>) -> Leaf {
    let end = r.start + s[r.clone()].trim_end().len();
    let (mut text, mut kind) = (r.start..end.max(r.start), Kind::Code(String::new()));
    if let Some(lang) = lang {
        let word = lang.split_whitespace().next().unwrap_or_default();
        kind = Kind::Code(word.to_string());
        let open = r.start + (s[r.clone()].len() - s[r.clone()].trim_start().len());
        let from = (line_end(s, open) + 1).min(s.len());
        let last = line_start(s, end);
        let (mark, fence) = (s.as_bytes().get(open), s[last..end].trim());
        let run = s[open..]
            .bytes()
            .take_while(|b| Some(b) == mark)
            .count()
            .max(3);
        let closed = last >= from && fence.len() >= run && fence.bytes().all(|b| Some(&b) == mark);
        let to = if closed {
            // The line break before the closing fence belongs to the fence.
            let body = &s[from..last.max(from)];
            let body = body.strip_suffix('\n').unwrap_or(body);
            from + body.strip_suffix('\r').unwrap_or(body).len()
        } else {
            end
        };
        text = from..to.max(from);
    }
    Leaf {
        start: r.start,
        close: end.max(text.end),
        text,
        kind,
        depth: 0,
        indent: 0,
    }
}

/// `---` lines around `key: value` lines at the very top. Markdown would see a heading there.
fn front_matter(s: &str) -> Option<usize> {
    let first = s.split_inclusive('\n').next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut at = first.len();
    for l in s[at..].split_inclusive('\n') {
        at += l.len();
        match l.trim_end() {
            "---" | "..." => return Some(at),
            "" => return None,
            _ => {}
        }
    }
    None
}

fn leaves(s: &str) -> Vec<Leaf> {
    let mut out: Vec<Leaf> = vec![];
    let ev: Vec<(Event, Range<usize>)> = Parser::new_ext(s, options()).into_offset_iter().collect();
    // Behind the end of whatever starts at `n`.
    let after = |n: usize| {
        let mut open = 0;
        for (i, (e, _)) in ev.iter().enumerate().skip(n) {
            match e {
                Event::Start(_) => open += 1,
                Event::End(_) => open -= 1,
                _ => {}
            }
            if open == 0 {
                return i + 1;
            }
        }
        ev.len()
    };
    let is_block = |e: &Event| {
        matches!(
            e,
            Event::Rule
                | Event::Start(
                    Tag::Paragraph
                        | Tag::Heading { .. }
                        | Tag::BlockQuote(_)
                        | Tag::CodeBlock(_)
                        | Tag::HtmlBlock
                        | Tag::List(_)
                        | Tag::FootnoteDefinition(_)
                        | Tag::Table(_)
                )
        )
    };
    // The column in which the text of each open item starts.
    let mut items: Vec<usize> = vec![];
    let mut n = 0;
    while let Some((e, r)) = ev.get(n) {
        let r = r.clone();
        let raw = |kind| {
            let mut text = trimmed(s, r.clone());
            if kind == Kind::Table {
                // A cell at the edge can end with a blank that is a letter to Markdown.
                let all = &s[r.clone()];
                let start = r.start + (all.len() - all.trim_ascii_start().len());
                text = start..start.max(r.start + all.trim_ascii_end().len());
            }
            Leaf {
                start: text.start,
                close: text.end,
                text,
                kind,
                depth: 0,
                indent: 0,
            }
        };
        let mut leaf = match e {
            Event::Start(Tag::Item) => {
                let (kind, from) = marker(s, r.start).unwrap_or((Kind::Bullet, r.start));
                let end = after(n);
                let mut next = n + 1;
                let mut to = r.end;
                if matches!(ev.get(next), Some((Event::Start(Tag::Paragraph), _))) {
                    to = ev[next].1.end;
                    next = after(next);
                } else {
                    while next + 1 < end {
                        if is_block(&ev[next].0) {
                            to = ev[next].1.start;
                            break;
                        }
                        next = after(next).max(next + 1);
                    }
                }
                let text = from..from.max(r.start + s[r.start..to.max(r.start)].trim_end().len());
                // An item without text may still have trailing white space behind its marker.
                let text = if s[text.clone()].trim().is_empty() {
                    from..from
                } else {
                    trimmed(s, text)
                };
                let column = |at: usize| s[line_start(s, at)..at].chars().count();
                let mark = marker(s, r.start).map_or(2, |(k, at)| {
                    let empty = !s[..at].ends_with([' ', '\t']);
                    at - r.start + usize::from(empty)
                        - if matches!(k, Kind::Check(_)) { 4 } else { 0 }
                });
                let depth = items.len();
                items.push(column(r.start) + mark);
                n = next;
                out.push(Leaf {
                    start: r.start,
                    close: text.end,
                    text,
                    kind,
                    depth,
                    indent: items[depth],
                });
                continue;
            }
            Event::End(rune_markdown::TagEnd::Item) => {
                items.pop();
                n += 1;
                continue;
            }
            Event::Start(Tag::Paragraph) => raw(Kind::Text),
            Event::Start(Tag::Heading { level, .. }) => heading(s, r.clone(), *level as u8),
            Event::Start(Tag::BlockQuote(_)) => {
                let mut l = raw(Kind::Quote);
                let mark = s[l.text.clone()].strip_prefix('>');
                if let Some(t) = mark {
                    l.text.start += 1 + usize::from(t.starts_with(' '));
                    l.text.end = l.text.end.max(l.text.start);
                }
                l
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => code(s, r.clone(), None),
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(l))) => code(s, r.clone(), Some(l)),
            Event::Start(Tag::Table(_)) => raw(Kind::Table),
            Event::Start(Tag::HtmlBlock | Tag::FootnoteDefinition(_)) => raw(Kind::Raw),
            Event::Rule => raw(Kind::Rule),
            _ => {
                n += 1;
                continue;
            }
        };
        leaf.depth = items.len();
        leaf.indent = items.last().copied().unwrap_or(0);
        if let Event::Start(Tag::CodeBlock(k)) = e {
            // The first line of code has a margin like every other.
            let deep = leaf.indent + 4 * usize::from(*k == CodeBlockKind::Indented);
            let deep = deep
                - s[line_start(s, leaf.text.start)..leaf.text.start]
                    .len()
                    .min(deep);
            let pad = s[leaf.text.clone()].bytes().take(deep);
            leaf.text.start += pad.take_while(|b| *b == b' ').count();
        }
        n = after(n);
        out.push(leaf);
    }
    out
}

/// Markup that a person turned into words. It no longer stands on its own.
fn became_words(b: &Block) -> bool {
    let plain = matches!(b.kind, Kind::Text | Kind::Raw);
    b.made && plain && Doc::parse(&format!("x\n{}", b.text)).blocks.len() == 1
}

impl Doc {
    pub fn parse(s: &str) -> Self {
        let mut doc = Self {
            blocks: vec![],
            next: 1,
        };
        let front = front_matter(s).unwrap_or(0);
        let mut list = vec![];
        if front > 0 {
            let text = trimmed(s, 0..front);
            list.push(Leaf {
                start: 0,
                close: text.end,
                text,
                kind: Kind::Raw,
                depth: 0,
                indent: 0,
            });
        }
        for mut l in leaves(&s[front..]) {
            l.start += front;
            l.close += front;
            l.text = l.text.start + front..l.text.end + front;
            list.push(l);
        }
        // Whatever the parser passes over in silence, such as link definitions, is content too.
        let mut all: Vec<Leaf> = vec![];
        let mut at = 0;
        // It stands as deep as what follows it, or that would lose its parent.
        let place = |l: &Leaf| {
            let column = s[line_start(s, l.start)..l.start].chars().count();
            let column = if l.kind.is_item() { column } else { l.indent };
            (l.start, l.depth, if l.depth == 0 { 0 } else { column })
        };
        let end = [(s.len(), 0, 0)];
        let starts: Vec<_> = list.iter().skip(1).map(place).chain(end).collect();
        let first = list.first().map_or(s.len(), |l| l.start);
        let gap = |from: usize, (to, depth, indent): (usize, usize, usize)| {
            let to = if to == s.len() {
                to
            } else {
                line_start(s, to).max(from)
            };
            let text = trimmed(s, from.min(to)..to);
            (!text.is_empty()).then_some(Leaf {
                start: text.start,
                close: text.end,
                text,
                kind: Kind::Raw,
                depth,
                indent,
            })
        };
        all.extend(gap(0, (first, 0, 0)));
        for (l, (next, depth, column)) in list.into_iter().zip(starts) {
            at = l.close.max(at);
            all.push(l);
            all.extend(gap(at, (next.max(at), depth, column)));
        }
        let mut from = 0;
        for n in 0..all.len() {
            let l = &all[n];
            let to = all.get(n + 1).map_or(s.len(), |x| {
                line_start(s, x.start).max(l.close.min(x.start))
            });
            let fits = from <= l.text.start && l.text.start <= l.text.end && l.text.end <= to;
            let parts = fits.then(|| {
                Some((
                    s.get(from..l.text.start)?,
                    s.get(l.text.clone())?,
                    s.get(l.text.end..to)?,
                ))
            });
            let Some(Some((lead, text, tail))) = parts else {
                // Never guess about bytes. A page we cannot cut up is shown as it is written.
                doc.blocks.clear();
                doc.push(Kind::Raw, "", s, "");
                return doc;
            };
            let (depth, indent) = (l.depth, l.indent);
            doc.push(l.kind.clone(), lead, text, tail);
            if let Some(b) = doc.blocks.last_mut() {
                (b.depth, b.indent) = (depth, indent);
            }
            from = to;
        }
        if doc.blocks.is_empty() {
            doc.push(Kind::Text, "", "", s);
        }
        doc.number();
        doc
    }
    pub(super) fn push(&mut self, kind: Kind, lead: &str, text: &str, tail: &str) {
        self.blocks.push(Block {
            id: self.next,
            kind,
            depth: 0,
            indent: 0,
            ordinal: 0,
            lead: lead.into(),
            text: text.into(),
            tail: tail.into(),
            made: false,
        });
        self.next += 1;
    }
    /// Count the numbered items. Only the first number of a list counts, as in every renderer.
    pub(super) fn number(&mut self) {
        let mut at: Vec<Option<u64>> = vec![];
        for b in &mut self.blocks {
            if !b.kind.is_item() {
                at.truncate(b.depth);
                continue;
            }
            at.resize(b.depth + 1, None);
            at[b.depth] = (b.kind == Kind::Number).then(|| match at[b.depth] {
                Some(n) => n + 1,
                None => {
                    let digits = b.lead.trim_start().split(['.', ')']).next();
                    digits.and_then(|d| d.parse().ok()).unwrap_or(1)
                }
            });
            b.ordinal = at[b.depth].unwrap_or(0);
        }
    }
    /// The page as Markdown. Blocks nobody touched come back byte for byte.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        let mut above: Option<&Block> = None;
        // Only a list that starts at 1 may begin right below text.
        let first = |b: &Block| {
            ["1.", "1)"]
                .iter()
                .any(|m| b.lead.trim_start().starts_with(m))
        };
        for (n, b) in self.blocks.iter().enumerate() {
            // An empty item right below the text it is nested in would underline or continue that
            // text.
            let runs_on = b.made
                && b.kind.is_item()
                && b.text.is_empty()
                && above.is_some_and(|a| {
                    a.depth < b.depth && !a.text.is_empty() && a.tail.matches('\n').count() == 1
                });
            // Nor may a block become part of the one above it, which only now ends in words.
            let joins = above.is_some_and(|a| {
                let open = matches!(a.kind, Kind::Text | Kind::Quote) || a.kind.is_item();
                let mark = b.lead.trim_start();
                let apart = match b.kind {
                    Kind::Heading(_) => mark.starts_with('#'),
                    Kind::Code(_) => b.fence().is_some(),
                    Kind::Quote => a.kind != Kind::Quote,
                    Kind::Rule => a.kind != Kind::Text,
                    Kind::Bullet | Kind::Check(_) | Kind::Number if a.kind.is_item() => true,
                    Kind::Number => first(b) && !b.text.is_empty(),
                    Kind::Bullet | Kind::Check(_) => !b.text.is_empty(),
                    Kind::Text | Kind::Table | Kind::Raw => false,
                };
                let next = a.tail.matches('\n').count() == 1;
                let near = !apart && !a.text.is_empty() && next;
                near && (open && (a.made || became_words(b)) || became_words(a))
            });
            // What stood behind an empty block in the same line goes below it once that has words.
            if let Some(a) = above
                && a.made
                && !a.text.is_empty()
                && !out.ends_with('\n')
            {
                out.push('\n');
                if b.depth > a.depth {
                    out.push('\n');
                    out.push_str(&" ".repeat(a.indent));
                }
            }
            if runs_on || joins {
                out.push('\n');
            }
            out.push_str(&b.lead);
            out.push_str(&b.text);
            // An empty item has nothing nested in it behind a blank line.
            let below = self.blocks.get(n + 1).filter(|x| x.depth > b.depth);
            if b.made && b.kind.is_item() && b.text.is_empty() && below.is_some() {
                out.push('\n');
                // For Markdown `[ ]` is text. A line right below would underline it, and an empty item
                // or a number other than 1 would go on with it.
                let apart = |x: &Block| match x.kind {
                    Kind::Number => x.text.is_empty() || !first(x),
                    _ => x.text.is_empty() || !x.kind.is_item(),
                };
                if matches!(b.kind, Kind::Check(_)) && below.is_some_and(apart) {
                    out.push('\n');
                }
            } else {
                out.push_str(&b.tail);
            }
            above = Some(b);
        }
        out
    }
}
