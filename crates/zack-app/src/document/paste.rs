//! Copy and paste with other apps: HTML from the web becomes Markdown, and Markdown goes out as HTML.
use rune::{Block, Mark, TextEdit};
use rune_markdown::{Event, Parser, Tag, TagEnd};
use std::fmt::Write;

/// The Markdown of a paste. `plain` is the same content without formatting.
pub fn markdown(html: &str, plain: &str) -> String {
    let t = TextEdit::from_html(html);
    let formatted = !t.marks().is_empty() || t.blocks().iter().any(|b| *b != Block::Paragraph);
    // Markdown somebody copied from an editor comes with coloured HTML around it.
    if !formatted || t.text.trim().is_empty() {
        return plain.replace("\r\n", "\n");
    }
    let mut out = String::new();
    let mut at = 0;
    let mut above: Option<Block> = None;
    for (n, line) in t.text.split('\n').enumerate() {
        let block = t.blocks().get(n).copied().unwrap_or(Block::Paragraph);
        let words = if block == Block::Rule {
            "---".into()
        } else if block == Block::Code {
            line.to_string()
        } else {
            inline(&t, at, line)
        };
        at += line.len() + 1;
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
        if words.trim().is_empty() && !code {
            above = None;
            continue;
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
            Mark::Bold | Mark::Italic | Mark::Strike | Mark::Code | Mark::Link(_)
        );
        if a < b && kind {
            marks.push((a, b, &m.mark));
        }
    }
    // A link goes around everything else, code goes inside.
    let rank = |m: &Mark| match m {
        Mark::Link(_) => 0,
        Mark::Code => 2,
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
                m => sign(m),
            });
        }
        let text = &t.text[w[0]..w[1]];
        if on.contains(&&Mark::Code) {
            out.push_str(text);
        } else {
            for c in text.chars() {
                if matches!(c, '*' | '`' | '[' | ']' | '\\' | '<') {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        open = on;
    }
    for m in open.into_iter().rev() {
        out.push_str(&close(m));
    }
    out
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
        Mark::Link(u) if u.contains([' ', '(', ')']) => format!("](<{u}>)"),
        Mark::Link(u) => format!("]({u})"),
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
