//! Block catalog, slash menu, link-picker triggers (`[[` and `@`), and Markdown helpers
//! shared by the rich document editor and upload/file handling.

use crate::i18n::messages;
use super::doc::CalloutKind;

/// Replace `start..end` with `text`, then select `caret` (in the new text's byte offsets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub caret: (usize, usize),
}

/// Group heading inside the `/` and `+` block menu (`wiki-design.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashGroup {
    Grundlagen,
    Hervorheben,
    Einfuegen,
    Verlinken,
}

impl SlashGroup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Grundlagen => messages::desktop_wiki_core_slash_basic(),
            Self::Hervorheben => messages::desktop_wiki_core_slash_emphasis(),
            Self::Einfuegen => messages::desktop_wiki_core_slash_insert(),
            Self::Verlinken => messages::desktop_wiki_core_slash_links(),
        }
    }
}

/// One block in the slash menu, `+` menu, and "Umwandeln in …" menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Text,
    Heading(u8),
    Bullets,
    Numbers,
    Checklist,
    Quote,
    Rule,
    Callout(CalloutKind),
    Toggle,
    Table,
    Upload,
    Code,
    Mermaid,
    Artifact,
    LinkPage,
    NewSubpage,
}

pub struct SlashItem {
    pub group: SlashGroup,
    pub block: Block,
    pub title: fn() -> &'static str,
    /// The Markdown or keyboard hint shown on the right.
    pub hint: &'static str,
    pub keywords: &'static [&'static str],
}

/// The grouped block menu (`wiki-design.md`), in exact order.
pub const SLASH: &[SlashItem] = &[
    // Grundlagen
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Text, title: messages::desktop_wiki_core_slash_text, hint: "", keywords: &["absatz", "paragraph", "text"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Heading(1), title: messages::desktop_wiki_core_heading_one, hint: "#", keywords: &["heading", "titel", "h1", "ueberschrift"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Heading(2), title: messages::desktop_wiki_core_heading_two, hint: "##", keywords: &["heading", "titel", "h2", "ueberschrift"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Heading(3), title: messages::desktop_wiki_core_heading_three, hint: "###", keywords: &["heading", "titel", "h3", "ueberschrift"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Bullets, title: messages::desktop_wiki_core_bullet_list, hint: "-", keywords: &["bullet", "aufzählung", "aufzaehlung", "punkte", "list"] }, // i18n-ignore: search aliases
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Numbers, title: messages::desktop_wiki_core_numbered_list, hint: "1.", keywords: &["ordered", "zahlen", "nummer", "list"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Checklist, title: messages::desktop_wiki_core_checklist, hint: "[ ]", keywords: &["todo", "aufgaben", "task", "checkbox", "check"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Quote, title: messages::desktop_wiki_core_quote, hint: ">", keywords: &["quote", "blockquote"] },
    SlashItem { group: SlashGroup::Grundlagen, block: Block::Rule, title: messages::desktop_wiki_core_divider, hint: "---", keywords: &["hr", "linie", "divider", "trenner"] },
    // Hervorheben
    SlashItem { group: SlashGroup::Hervorheben, block: Block::Callout(CalloutKind::Note), title: messages::desktop_wiki_core_note_callout, hint: "", keywords: &["callout", "note", "info", "tipp", "kasten"] },
    SlashItem { group: SlashGroup::Hervorheben, block: Block::Callout(CalloutKind::Warning), title: messages::desktop_wiki_core_warning_callout, hint: "", keywords: &["warning", "achtung", "caution", "callout"] },
    SlashItem { group: SlashGroup::Hervorheben, block: Block::Toggle, title: messages::desktop_wiki_core_collapsible, hint: "", keywords: &["toggle", "details", "klappbar", "collapsible", "einklappen"] },
    // Einfügen
    SlashItem { group: SlashGroup::Einfuegen, block: Block::Table, title: messages::desktop_wiki_core_table, hint: "", keywords: &["table", "spalten", "grid"] },
    SlashItem { group: SlashGroup::Einfuegen, block: Block::Upload, title: messages::desktop_wiki_core_image_or_file, hint: "", keywords: &["image", "bild", "datei", "file", "upload", "anhang", "foto"] },
    SlashItem { group: SlashGroup::Einfuegen, block: Block::Code, title: messages::desktop_wiki_core_code, hint: "```", keywords: &["codeblock", "snippet", "quelltext"] },
    SlashItem { group: SlashGroup::Einfuegen, block: Block::Mermaid, title: messages::desktop_wiki_core_diagram, hint: "", keywords: &["diagramm", "mermaid", "flowchart", "graph", "chart"] },
    SlashItem { group: SlashGroup::Einfuegen, block: Block::Artifact, title: messages::desktop_wiki_core_html_artifact, hint: "", keywords: &["html", "artefakt", "artifact", "widget"] },
    // Verlinken
    SlashItem { group: SlashGroup::Verlinken, block: Block::LinkPage, title: messages::desktop_wiki_core_link_page, hint: "[[", keywords: &["link", "verlinken", "verweis", "seite", "page", "wiki"] },
    SlashItem { group: SlashGroup::Verlinken, block: Block::NewSubpage, title: messages::desktop_wiki_core_new_subpage, hint: "", keywords: &["unterseite", "subpage", "neu", "child", "seite"] },
];

/// Blocks offered in the Formatleiste's `Text ▾` / "Umwandeln in …" menu (`wiki-design.md`).
pub const CONVERT_BLOCKS: &[Block] = &[
    Block::Text,
    Block::Heading(1),
    Block::Heading(2),
    Block::Heading(3),
    Block::Bullets,
    Block::Numbers,
    Block::Checklist,
    Block::Quote,
    Block::Code,
];

/// The slash items matching what was typed after `/`.
pub fn filter(query: &str) -> Vec<&'static SlashItem> {
    let q = query.trim().to_lowercase();
    SLASH
        .iter()
        .filter(|item| {
            q.is_empty()
                || (item.title)().to_lowercase().contains(&q)
                || item.keywords.iter().any(|k| k.starts_with(&q))
                || item.group.label().to_lowercase().starts_with(&q)
        })
        .collect()
}

/// Trigger that opened the inline link picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTrigger {
    /// `[[` — pages, tasks, projects, people.
    Bracket,
    /// `@` — people first, then pages, tasks, projects.
    Mention,
}

/// Byte range of the line holding `at`.
pub fn line_at(text: &str, at: usize) -> (usize, usize) {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (start, end)
}

/// The `/query` before a collapsed caret, if a slash menu should be open: `/` at the start of a
/// line or after a space, no space in the query, outside code.
pub fn slash_at(text: &str, caret: usize, in_code: bool) -> Option<(usize, String)> {
    if in_code {
        return None;
    }
    let (line_start, _) = line_at(text, caret);
    let before = &text[line_start..caret.min(text.len())];
    let slash = before.rfind('/')?;
    let query = &before[slash + 1..];
    if query.chars().any(char::is_whitespace) || query.chars().count() > 24 {
        return None;
    }
    let lead = &before[..slash];
    if !(lead.is_empty() || lead.ends_with(' ') || lead.ends_with('\u{a0}')) {
        return None;
    }
    Some((line_start + slash, query.to_string()))
}

/// Detects `[[query` or `@query` right before a collapsed caret, outside code blocks.
pub fn link_trigger_at(text: &str, caret: usize, in_code: bool) -> Option<(usize, LinkTrigger, String)> {
    if in_code {
        return None;
    }
    let (line_start, _) = line_at(text, caret);
    let before = &text[line_start..caret.min(text.len())];

    if let Some(at) = before.rfind("[[") {
        let query = &before[at + 2..];
        if !query.contains(']') && !query.contains('\n') && query.chars().count() <= 40 {
            return Some((line_start + at, LinkTrigger::Bracket, query.to_string()));
        }
    }

    if let Some(at) = before.rfind('@') {
        let lead = &before[..at];
        let boundary = lead.is_empty()
            || lead.ends_with(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | ',' | ';' | ':' | '„'));
        let query = &before[at + 1..];
        if boundary && !query.chars().any(char::is_whitespace) && query.chars().count() <= 32 {
            return Some((line_start + at, LinkTrigger::Mention, query.to_string()));
        }
    }

    None
}

/// The one splice that turns `old` into `new`, with `caret` in `new`'s offsets.
pub fn diff_splice(old: &str, new: &str, caret: (usize, usize)) -> Splice {
    let prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let mut prefix = prefix.min(old.len()).min(new.len());
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max_suffix = (old.len() - prefix).min(new.len() - prefix);
    let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    Splice { start: prefix, end: old.len() - suffix, text: new[prefix..new.len() - suffix].to_string(), caret }
}

/// Toggles the checkbox on line `line` (0-based) of raw Markdown `text`, if it is a checklist item.
#[allow(dead_code)]
pub fn toggle_check(text: &str, line: usize) -> Option<String> {
    let mut offset = 0;
    for (index, content) in text.split('\n').enumerate() {
        if index == line {
            let indent = content.len() - content.trim_start().len();
            let rest = &content[indent..];
            let flipped = if let Some(after) = rest.strip_prefix("- [ ]").or_else(|| rest.strip_prefix("* [ ]")) {
                format!("{}[x]{after}", &rest[..2])
            } else if let Some(after) = rest
                .strip_prefix("- [x]")
                .or_else(|| rest.strip_prefix("- [X]"))
                .or_else(|| rest.strip_prefix("* [x]"))
                .or_else(|| rest.strip_prefix("* [X]"))
            {
                format!("{}[ ]{after}", &rest[..2])
            } else {
                return None;
            };
            let start = offset + indent;
            return Some(format!("{}{}{}", &text[..start], flipped, &text[offset + content.len()..]));
        }
        offset += content.len() + 1;
    }
    None
}

/// Markdown for an uploaded file: an image for the formats the web shows inline, otherwise a
/// link to the download.
pub fn file_markdown(name: &str, id: &str, image: bool) -> String {
    let label: String = name
        .chars()
        .flat_map(|c| match c {
            '[' | ']' | '\\' => vec!['\\', c],
            '\n' | '\r' => vec![' '],
            c => vec![c],
        })
        .collect();
    let src = format!("/api/v1/files/{id}");
    if image { format!("![{label}]({src})") } else { format!("[{label}]({src})") }
}

/// The MIME type for a file name, by extension, as browsers report it for uploads.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

/// The image formats the web shows inline (`showable` in `uploads.ts`; no SVG).
pub fn showable(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp" | "image/avif")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_grouped_slash_menu_in_german_and_english() {
        assert_eq!(filter("").len(), SLASH.len());
        assert_eq!((filter("h2")[0].title)(), "Überschrift 2");
        assert_eq!(filter("tab")[0].block, Block::Table);
        assert_eq!(filter("hin")[0].block, Block::Callout(CalloutKind::Note));
        assert_eq!(filter("warn")[0].block, Block::Callout(CalloutKind::Warning));
        assert_eq!(filter("aufklapp")[0].block, Block::Toggle);
        assert_eq!(filter("toggle")[0].block, Block::Toggle);
        assert_eq!(filter("unter")[0].block, Block::NewSubpage);
        assert_eq!(filter("liste").len(), 3);
        assert_eq!(slash_at("Absatz\n/tab", 11, false), Some((7, "tab".into())));
        assert!(slash_at("a/b", 3, false).is_none());
        assert!(slash_at("/tab", 4, true).is_none());
    }

    #[test]
    fn detects_bracket_and_mention_link_triggers() {
        assert_eq!(
            link_trigger_at("Siehe [[Onb", 11, false),
            Some((6, LinkTrigger::Bracket, "Onb".into()))
        );
        assert_eq!(
            link_trigger_at("Mit @le", 7, false),
            Some((4, LinkTrigger::Mention, "le".into()))
        );
        assert!(link_trigger_at("mail@example.com", 16, false).is_none());
        assert!(link_trigger_at("[[fertig]]", 10, false).is_none());
        assert!(link_trigger_at("[[code", 6, true).is_none());
    }

    #[test]
    fn writes_file_markdown() {
        assert_eq!(file_markdown("Plan [v2].png", "f1", true), "![Plan \\[v2\\].png](/api/v1/files/f1)");
        assert_eq!(file_markdown("a.pdf", "f2", false), "[a.pdf](/api/v1/files/f2)");
        assert!(showable(mime_for("x.JPG")) && !showable(mime_for("x.svg")));
    }

    #[test]
    fn toggles_checkboxes_by_line() {
        let text = "# A\n- [ ] eins\n  - [x] zwei";
        assert_eq!(toggle_check(text, 1).unwrap(), "# A\n- [x] eins\n  - [x] zwei");
        assert_eq!(toggle_check(text, 2).unwrap(), "# A\n- [ ] eins\n  - [ ] zwei");
        assert!(toggle_check(text, 0).is_none());
    }
}
