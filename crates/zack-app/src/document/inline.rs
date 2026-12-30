//! What stands inside a line of text: bold, code, links, `[[pages]]` and issues. Only for showing it,
//! the text itself stays the Markdown somebody wrote.
use super::options;
use rune_markdown::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Style {
    Strong,
    Emph,
    Strike,
    Code,
    Link(String),
    /// Slug of the page. The inner range is a label or empty.
    Page(String),
    Issue(String),
    /// A backslash that only protects the next character.
    Escape,
    /// An entity such as `&amp;` and what it stands for.
    Entity(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// With its marks.
    pub all: Range<usize>,
    /// Without them.
    pub inner: Range<usize>,
    pub style: Style,
}

/// `Z-42`, also as `Z-42` in braces.
fn issue(s: &str) -> bool {
    zack_proto::Ref::is_issue_key(s)
}

/// The word of a quote whose first line is `[!NOTE]` or one of its kind, and where that mark ends.
pub fn callout(text: &str) -> Option<(usize, &'static str)> {
    let line = text.lines().next()?.trim_end();
    let name = line.strip_prefix("[!")?.strip_suffix(']')?;
    let mut words = ["Note", "Tip", "Important", "Warning", "Caution"].into_iter();
    let word = words.find(|w| w.eq_ignore_ascii_case(name))?;
    Some((line.len(), word))
}

/// The marks in a text, in order of their start.
pub fn marks(text: &str) -> Vec<Mark> {
    let mut out: Vec<Mark> = vec![];
    let mut open: Vec<(usize, Style, Range<usize>)> = vec![];
    let mut plain: Vec<Range<usize>> = vec![];
    let options = options() - Options::ENABLE_FOOTNOTES - Options::ENABLE_TABLES;
    let events = Parser::new_inline(text, options).into_offset_iter();
    for (e, r) in events {
        // The text between the marks is what the events inside cover.
        if let Some(o) = open.last_mut()
            && !matches!(e, Event::End(_))
        {
            o.2.start = o.2.start.min(r.start);
            o.2.end = o.2.end.max(r.end);
        }
        let style = match &e {
            Event::Start(Tag::Strong) => Style::Strong,
            Event::Start(Tag::Emphasis) => Style::Emph,
            Event::Start(Tag::Strikethrough) => Style::Strike,
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                Style::Link(dest_url.to_string())
            }
            Event::End(
                TagEnd::Strong
                | TagEnd::Emphasis
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image,
            ) => {
                if let Some((start, style, inner)) = open.pop() {
                    let all = start..r.end;
                    // `[](url)` has nothing to show but itself.
                    if inner.start < inner.end {
                        if let Some(o) = open.last_mut() {
                            o.2.end = o.2.end.max(all.end);
                        }
                        out.push(Mark { all, inner, style });
                    }
                }
                continue;
            }
            Event::Code(_) => {
                let s = &text[r.clone()];
                let ticks = s.len() - s.trim_start_matches('`').len();
                let inner = r.start + ticks..(r.end - ticks).max(r.start + ticks);
                out.push(Mark {
                    all: r,
                    inner,
                    style: Style::Code,
                });
                continue;
            }
            // A backslash at the end of a line breaks it and is not part of the text.
            Event::HardBreak if text[r.clone()].starts_with('\\') => {
                out.push(Mark {
                    all: r.start..r.start + 1,
                    inner: r.start..r.start,
                    style: Style::Escape,
                });
                continue;
            }
            Event::Text(t) => {
                if text[r.clone()].starts_with('&') && **t != text[r.clone()] {
                    out.push(Mark {
                        all: r.clone(),
                        inner: r.end..r.end,
                        style: Style::Entity(t.to_string()),
                    });
                } else if !open.iter().any(|o| matches!(o.1, Style::Link(_))) {
                    plain.push(r);
                }
                continue;
            }
            _ => continue,
        };
        open.push((r.start, style, text.len()..0));
    }
    let covered: Vec<Range<usize>> = out
        .iter()
        .filter(|m| matches!(m.style, Style::Code | Style::Link(_)))
        .map(|m| m.all.clone())
        .collect();
    // `[text](/wiki/page)`, as version 1 wrote it, is `[[page|text]]`.
    for m in &mut out {
        if let Style::Link(url) = &m.style
            && !text[m.all.clone()].starts_with('!')
            && let Some(page) = zack_proto::wiki_address(url)
        {
            m.style = Style::Page(page.into());
        }
    }
    let free = |r: &Range<usize>| !covered.iter().any(|c| c.start < r.end && r.start < c.end);
    let mut add = |all: Range<usize>, inner: Range<usize>, style| {
        if free(&all) {
            out.push(Mark { all, inner, style });
        }
    };
    for (at, _) in text.match_indices("[[") {
        let body = at + 2;
        let Some(len) = text[body..].find("]]") else {
            break;
        };
        let words = &text[body..body + len];
        if words.contains(['\n', '[']) || words.trim().is_empty() {
            continue;
        }
        let (target, label) = match words.split_once('|') {
            Some((t, l)) => (
                t.trim_end_matches('\\'),
                body + words.len() - l.len()..body + len,
            ),
            None => (words, body..body),
        };
        let target = target.trim();
        let target = target.strip_prefix("wiki:").unwrap_or(target);
        let style = if issue(target) {
            Style::Issue(target.into())
        } else {
            Style::Page(target.into())
        };
        add(at..body + len + 2, label, style);
    }
    for (at, _) in text.match_indices('{') {
        let Some(len) = text.as_bytes()[at..]
            .iter()
            .take(23)
            .position(|b| *b == b'}')
        else {
            continue;
        };
        if issue(&text[at + 1..at + len]) {
            let id = text[at + 1..at + len].to_string();
            add(at..at + len + 1, at..at, Style::Issue(id));
        }
    }
    for r in &plain {
        // The parser leaves the backslash out of the text it reports.
        if r.start > 0 && text.as_bytes()[r.start - 1] == b'\\' {
            add(r.start - 1..r.start, r.start..r.start, Style::Escape);
        }
        // Addresses nobody put in marks are links as well.
        let words = &text[r.clone()];
        for scheme in ["https://", "http://"] {
            for (at, _) in words.match_indices(scheme) {
                let word = words[at..].split(|c: char| c.is_whitespace() || "<>\"`".contains(c));
                let word = word.into_iter().next().unwrap_or_default();
                let mut word =
                    word.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_']);
                if !word.contains('(') {
                    word = word.trim_end_matches(')');
                }
                if word.len() > scheme.len() {
                    let all = r.start + at..r.start + at + word.len();
                    add(all.clone(), all, Style::Link(word.into()));
                }
            }
        }
    }
    out.sort_by_key(|m| (m.all.start, std::cmp::Reverse(m.all.end)));
    out
}

/// The image a paragraph consists of: its address and its description.
pub fn image(text: &str) -> Option<(String, String)> {
    let mut found = None;
    let mut alt = String::new();
    let mut inside = false;
    for e in Parser::new_inline(text.trim(), options()) {
        match e {
            Event::Start(Tag::Image { dest_url, .. }) if found.is_none() => {
                (found, inside) = (Some(dest_url.to_string()), true);
            }
            Event::End(TagEnd::Image) => inside = false,
            Event::Text(t) if inside => alt.push_str(&t),
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
            _ => return None,
        }
    }
    Some((found?, alt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tear_pbt::prelude::*;

    fn show(text: &str) -> String {
        let part = |m: Mark| {
            let (all, inner) = (&text[m.all], &text[m.inner]);
            format!("{all}={inner}:{:?}", m.style)
        };
        marks(text)
            .into_iter()
            .map(part)
            .collect::<Vec<_>>()
            .join(" ¦ ")
    }
    #[test]
    fn marks_of_a_line() {
        let case = |text: &str, want: &str| assert_eq!(show(text), want, "{text:?}");
        case("ä **fett** x", "**fett**=fett:Strong");
        case("**a *b* c**", "**a *b* c**=a *b* c:Strong ¦ *b*=b:Emph");
        case("~~x~~ `a*b*`", "~~x~~=x:Strike ¦ `a*b*`=a*b*:Code");
        case(
            "[Text](https://a.b/c)",
            "[Text](https://a.b/c)=Text:Link(\"https://a.b/c\")",
        );
        case(
            "**[[pay]]**",
            "**[[pay]]**=[[pay]]:Strong ¦ [[pay]]=:Page(\"pay\")",
        );
        case("[[pay|Geld]]", "[[pay|Geld]]=Geld:Page(\"pay\")");
        // The same link as version 1 wrote it.
        case(
            "- [**Geld** hier](/wiki/ops/pay#fees)",
            "[**Geld** hier](/wiki/ops/pay#fees)=**Geld** hier:Page(\"ops/pay\") ¦ **Geld**=Geld:Strong",
        );
        case(
            "[a [[b]]](/wiki/c)",
            "[a [[b]]](/wiki/c)=a [[b]]:Page(\"c\")",
        );
        case("![a](/wiki/c)", "![a](/wiki/c)=a:Link(\"/wiki/c\")");
        case("[a](/wiki/)", "[a](/wiki/)=a:Link(\"/wiki/\")");
        case(
            "[[Z-4]] {Z-42} {Z-x}",
            "[[Z-4]]=:Issue(\"Z-4\") ¦ {Z-42}=:Issue(\"Z-42\")",
        );
        case("`[[pay]]` \\*a", "`[[pay]]`=[[pay]]:Code ¦ \\=:Escape");
        case(
            "see https://a.b/c.",
            "https://a.b/c=https://a.b/c:Link(\"https://a.b/c\")",
        );
        case("a\\\nb  \nc", "\\=:Escape");
        case("a &amp; b", "&amp;=:Entity(\"&\")");
        case("2 * 3 * 4 and snake_case_name", "");
        case(
            "[[ALPHA-1]] {B2-2}",
            r#"[[ALPHA-1]]=:Issue("ALPHA-1") ¦ {B2-2}=:Issue("B2-2")"#,
        );
        assert_eq!(
            image("![Bild](a.png)"),
            Some(("a.png".into(), "Bild".into()))
        );
        assert_eq!(image("![Bild](a.png) dazu"), None);
        assert_eq!(image("Text"), None);
    }
    #[tear_pbt::test]
    fn marks_stay_inside_the_text() {
        property(crate::document::tests::soup(), |_, text| {
            for m in marks(&text) {
                assert!(
                    m.all.start <= m.inner.start && m.inner.end <= m.all.end,
                    "{m:?}"
                );
                assert!(text.get(m.all.clone()).is_some() && text.get(m.inner).is_some());
            }
        })
        .seed(1)
        .check();
    }

    #[test]
    fn a_callout_is_alone_in_the_first_line() {
        assert_eq!(callout("[!NOTE]\nText"), Some((7, "Note")));
        assert_eq!(callout("[!tip]  \nText"), Some((6, "Tip")));
        assert_eq!(callout("[!IMPORTANT]"), Some((12, "Important")));
        assert_eq!(callout("[!WARNING]\n"), Some((10, "Warning")));
        assert_eq!(callout("[!CAUTION]\r\nText"), Some((10, "Caution")));
        for s in [
            "",
            "[!NOTE] Text",
            "Text\n[!NOTE]",
            "[!OTHER]\nText",
            "[NOTE]",
            "[!NOTE",
        ] {
            assert_eq!(callout(s), None, "{s}");
        }
    }
}
