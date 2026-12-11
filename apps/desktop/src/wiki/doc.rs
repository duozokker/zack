//! Native rich document engine for the wiki: wraps Rune's rich [`TextEdit`] with
//! first-class support for every block and mark in the wiki design, lossless Markdown
//! parsing and serialization, live Markdown typing shortcuts, rich HTML/Markdown paste,
//! embedded interactive blocks (tables, images, files, callouts, toggles, Mermaid
//! diagrams, HTML artifacts, raw passthrough), and cursor-preserving remote updates.

use crate::i18n::messages;
use rune::{Block, ClipboardContent, Mark, MarkRange, TextEdit};
use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};

/// Canonical highlight marker stored as `Mark::Color(HIGHLIGHT_HEX)` inside `TextEdit`.
/// Rendered as a warm amber highlight pill via `El::decorations`, serialized as `==text==`.
pub const HIGHLIGHT_HEX: &str = "#f5d76e";

const FILES: &str = "/api/v1/files/";

/// The five GitHub-alert callout kinds (`wiki-design.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub fn token(self) -> &'static str {
        match self {
            Self::Note => "NOTE", // i18n-ignore: Markdown syntax
            Self::Tip => "TIP", // i18n-ignore: Markdown syntax
            Self::Important => "IMPORTANT", // i18n-ignore: Markdown syntax
            Self::Warning => "WARNING", // i18n-ignore: Markdown syntax
            Self::Caution => "CAUTION", // i18n-ignore: Markdown syntax
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Note => messages::desktop_wiki_core_note_callout(),
            Self::Tip => messages::desktop_wiki_core_tip_callout(),
            Self::Important => messages::desktop_wiki_core_important_callout(),
            Self::Warning => messages::desktop_wiki_core_warning_callout(),
            Self::Caution => messages::desktop_wiki_core_caution_callout(),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Note => Self::Tip,
            Self::Tip => Self::Important,
            Self::Important => Self::Warning,
            Self::Warning => Self::Caution,
            Self::Caution => Self::Note,
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token.trim().to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note), // i18n-ignore: Markdown syntax
            "TIP" => Some(Self::Tip), // i18n-ignore: Markdown syntax
            "IMPORTANT" => Some(Self::Important), // i18n-ignore: Markdown syntax
            "WARNING" => Some(Self::Warning), // i18n-ignore: Markdown syntax
            "CAUTION" => Some(Self::Caution), // i18n-ignore: Markdown syntax
            _ => None,
        }
    }
}

/// An embedded interactive block anchored in [`RichDoc::edit`] by `Mark::Pill("emb:<id>")`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Embed {
    Table {
        rows: Vec<Vec<String>>,
        has_header: bool,
        /// Column alignment from the divider row: `""`, `"left"`, `"center"` or `"right"`.
        align: Vec<String>,
    },
    Image {
        alt: String,
        src: String,
        width: Option<u32>,
    },
    File {
        name: String,
        src: String,
    },
    Callout {
        kind: CalloutKind,
        body: String,
    },
    Toggle {
        summary: String,
        body: String,
        open: bool,
    },
    Mermaid {
        code: String,
    },
    Artifact {
        code: String,
    },
    /// Raw HTML, YAML front matter, footnote definitions, or unknown constructs kept verbatim.
    Raw {
        markdown: String,
    },
}

/// One heading extracted from the open document for "Auf dieser Seite" (TOC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingItem {
    pub line: usize,
    pub offset: usize,
    pub level: u8,
    pub text: String,
}

/// A parsed checklist pill id (`chk:<uid>:<0|1>:<depth>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckPill {
    pub uid: u64,
    pub checked: bool,
    pub depth: u8,
}

pub fn format_check_pill(uid: u64, checked: bool, depth: u8) -> String {
    format!("chk:{uid}:{}:{}", u8::from(checked), depth.min(3))
}

pub fn parse_check_pill(id: &str) -> Option<CheckPill> {
    let rest = id.strip_prefix("chk:")?;
    let mut parts = rest.split(':');
    let uid = parts.next()?.parse().ok()?;
    let checked = parts.next()? == "1";
    let depth = parts.next()?.parse::<u8>().ok()?.min(3);
    Some(CheckPill { uid, checked, depth })
}

pub fn format_embed_pill(id: u64) -> String {
    format!("emb:{id}")
}

pub fn parse_embed_pill(id: &str) -> Option<u64> {
    id.strip_prefix("emb:")?.parse().ok()
}

/// Creates a fresh rich [`TextEdit`] configured with the exact marks and blocks the wiki supports.
pub fn new_rich_edit(text: impl Into<String>, marks: Vec<MarkRange>, blocks: Vec<Block>, soft_breaks: Vec<u32>) -> TextEdit {
    let mut edit = TextEdit::from_parts(text, marks, blocks)
        .with_soft_breaks(soft_breaks)
        .with_return_inserts_newline(true)
        .allow_marks([
            Mark::Bold,
            Mark::Italic,
            Mark::Strike,
            Mark::Code,
            Mark::Link(String::new()),
            Mark::Color(String::new()),
        ])
        .allow_blocks([
            Block::Paragraph,
            Block::Heading(1),
            Block::Heading(2),
            Block::Heading(3),
            Block::Heading(4),
            Block::Heading(5),
            Block::Heading(6),
            Block::Bullet(0),
            Block::Numbered(0),
            Block::Quote,
            Block::Code,
            Block::Rule,
        ]);
    edit.set_caret(0);
    edit.clear_history();
    edit
}

/// The native rich document behind an open wiki page.
pub struct RichDoc {
    pub edit: TextEdit,
    /// Append-only arena of embedded block snapshots so undo/redo restores any embed state.
    pub embeds: HashMap<u64, Embed>,
    pub next_id: u64,
    /// Code block languages indexed by contiguous `Block::Code` run order.
    pub code_langs: Vec<String>,
    /// Content-hash fallback so undone/restored code blocks recover their language tag.
    code_lang_memory: HashMap<u64, String>,
    /// Exact original Markdown from the server; returned unchanged while `!dirty`.
    raw_source: Option<String>,
    pub dirty: bool,
    /// Which embed currently has its source editor ("Quelltext") or active toolbar open.
    pub active_embed: Option<u64>,
    pub editing_source: Option<u64>,
    /// Active table cell `(embed_id, row, col)` for toolbar actions & Tab navigation.
    pub active_cell: Option<(u64, usize, usize)>,
    /// Live `TextEdit` buffers for table cells `(embed_id, row, col)`.
    pub cell_edits: HashMap<(u64, usize, usize), TextEdit>,
    /// Live `TextEdit` buffers for embed fields `(embed_id, slot)`:
    /// - Image caption: slot 0
    /// - Callout body: slot 0
    /// - Toggle summary: slot 0, Toggle body: slot 1
    /// - Mermaid / Artifact / Raw code: slot 0
    pub field_edits: HashMap<(u64, u8), TextEdit>,
    /// Link titles (`[text](url "Titel")`) by URL, written back unchanged.
    pub link_titles: HashMap<String, String>,
    /// Start numbers of ordered lists that do not start at 1, by [`list_key`] of their first item.
    pub list_starts: HashMap<u64, usize>,
}

impl Default for RichDoc {
    fn default() -> Self {
        Self::from_markdown("")
    }
}

/// One stretch of a page shown read-only: text with its parsed blocks and marks (links,
/// formatting, checkboxes), or an embedded block on its own.
#[derive(Clone)]
pub enum Shown {
    Text(TextEdit),
    Embed(Embed),
}

impl RichDoc {
    /// The page cut into read-only stretches (a version preview): the same parsed lines, blocks
    /// and marks as the live editor shows, each embedded block on its own between them.
    pub fn shown(&self) -> Vec<Shown> {
        let paras = self.edit.paragraphs();
        let marks = self.edit.marks();
        let blocks = self.edit.blocks();
        let soft = self.edit.soft_breaks();
        let embeds: Vec<Option<u64>> = (0..paras.len()).map(|i| self.embed_on_line(i).map(|(_, e)| e)).collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < paras.len() {
            if let Some(eid) = embeds[i] {
                if let Some(embed) = self.embeds.get(&eid) {
                    out.push(Shown::Embed(embed.clone()));
                }
                i += 1;
                continue;
            }
            let first = i;
            while i < paras.len() && embeds[i].is_none() {
                i += 1;
            }
            let (a, b) = (paras[first].range.start, paras[i - 1].range.end);
            let mine: Vec<MarkRange> = marks
                .iter()
                .filter(|m| m.start >= a && m.end <= b && (m.start < m.end || m.start < b))
                .map(|m| MarkRange { start: m.start - a, end: m.end - a, mark: m.mark.clone() })
                .collect();
            if self.edit.text[a..b].trim().is_empty() && mine.is_empty() {
                continue;
            }
            let lines: Vec<u32> = soft.iter().filter(|&&l| l as usize > first && (l as usize) < i).map(|&l| l - first as u32).collect();
            out.push(Shown::Text(new_rich_edit(self.edit.text[a..b].to_string(), mine, blocks[first..i].to_vec(), lines)));
        }
        out
    }
    pub fn from_markdown(source: &str) -> Self {
        parse_markdown(source)
    }

    pub fn alloc_uid(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn alloc_embed(&mut self, embed: Embed) -> u64 {
        let id = self.alloc_uid();
        self.embeds.insert(id, embed);
        id
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// The canonical Markdown representing this document (or exact server bytes if untouched).
    pub fn to_markdown(&self) -> String {
        if !self.dirty {
            if let Some(raw) = &self.raw_source {
                return raw.clone();
            }
        }
        serialize_markdown(self)
    }

    /// Marks the current serialized Markdown as the saved baseline (after a save finishes).
    pub fn mark_saved(&mut self, saved_md: String) {
        self.raw_source = Some(saved_md);
        self.dirty = false;
    }

    pub fn raw_source(&self) -> Option<&str> {
        self.raw_source.as_deref()
    }

    pub fn line_of_offset(&self, offset: usize) -> usize {
        self.edit.text[..offset.min(self.edit.text.len())].bytes().filter(|&b| b == b'\n').count()
    }

    /// Place attachments after the hit block. Lists, code blocks and soft lines stay together.
    pub fn file_drop_anchor(&self, at: usize) -> usize {
        let paragraphs = self.edit.paragraphs();
        let mut lines = paragraphs.iter().skip(self.line_of_offset(at));
        let Some(hit) = lines.next() else { return self.edit.text.len() };
        let mut end = hit.range.end;
        for next in lines {
            if !(next.soft_break
                || (hit.block.is_list() && next.block.is_list())
                || (hit.block == Block::Code && next.block == Block::Code))
            {
                break;
            }
            end = next.range.end;
        }
        end
    }

    /// Replaces the document from a fresh server copy while preserving the user's logical cursor
    /// and selection position across concurrent edits (e.g. live SSE updates from an agent).
    pub fn apply_remote(&mut self, new_md: &str) {
        let old_plain = self.edit.text.clone();
        let (old_anchor, old_focus) = (self.edit.anchor, self.edit.focus);
        let old_focused = self.edit.focused;

        let mut next = parse_markdown(new_md);
        let new_anchor = map_text_offset(&old_plain, &next.edit.text, old_anchor);
        let new_focus = map_text_offset(&old_plain, &next.edit.text, old_focus);
        next.edit.set_selection(new_anchor, new_focus);
        next.edit.focused = old_focused;
        *self = next;
    }

    /// Whether the document has no visible content at all.
    pub fn is_empty(&self) -> bool {
        self.edit.text.trim().is_empty() && self.edit.pills().next().is_none()
    }

    /// All H1–H3 headings in document order, for the "Auf dieser Seite" table of contents.
    pub fn headings(&self) -> Vec<HeadingItem> {
        let mut out = Vec::new();
        for p in self.edit.paragraphs() {
            if let Block::Heading(level) = p.block {
                if (1..=3).contains(&level) {
                    let text = self.edit.text[p.range.clone()].trim();
                    if !text.is_empty() {
                        out.push(HeadingItem {
                            line: p.index,
                            offset: p.range.start,
                            level,
                            text: text.to_string(),
                        });
                    }
                }
            }
        }
        out
    }

    /// Active heading line index at or above the current caret.
    pub fn active_heading_line(&self) -> Option<usize> {
        let caret = self.edit.range().0;
        let mut current = None;
        for h in self.headings() {
            if h.offset <= caret {
                current = Some(h.line);
            } else {
                break;
            }
        }
        current
    }

    /// Checklist pill on `line_idx`, if that line is a checklist item: `(byte_range, CheckPill)`.
    pub fn checklist_on_line(&self, line_idx: usize) -> Option<(std::ops::Range<usize>, CheckPill)> {
        let p = self.edit.paragraphs().into_iter().nth(line_idx)?;
        if p.block != Block::Paragraph {
            return None;
        }
        self.edit.pills().find_map(|(range, id)| {
            (range.start == p.range.start)
                .then(|| parse_check_pill(id).map(|chk| (range, chk)))
                .flatten()
        })
    }

    /// Embed pill on `line_idx`, if that line anchors an embedded block: `(byte_range, embed_id)`.
    pub fn embed_on_line(&self, line_idx: usize) -> Option<(std::ops::Range<usize>, u64)> {
        let p = self.edit.paragraphs().into_iter().nth(line_idx)?;
        self.edit.pills().find_map(|(range, id)| {
            (range.start >= p.range.start && range.end <= p.range.end)
                .then(|| parse_embed_pill(id).map(|eid| (range, eid)))
                .flatten()
        })
    }

    /// The line index holding byte offset `at`.
    pub fn line_of(&self, at: usize) -> usize {
        let at = at.min(self.edit.text.len());
        self.edit.text.as_bytes()[..at].iter().filter(|&&b| b == b'\n').count()
    }

    /// Whether Highlight (`==text==`) is active on the current selection or caret.
    pub fn has_highlight(&self) -> bool {
        self.edit.active_color().is_some()
    }

    /// Toggles `==highlight==` on the selection or pending typing style.
    pub fn toggle_highlight(&mut self) {
        let next = if self.has_highlight() { None } else { Some(HIGHLIGHT_HEX) };
        self.edit.set_color(next);
        self.mark_dirty();
    }

    /// Toggles a checklist item by its pill id (returns true if toggled).
    pub fn toggle_check_pill(&mut self, pill_id: &str) -> bool {
        let Some(chk) = parse_check_pill(pill_id) else { return false };
        let Some((range, _)) = self.edit.pills().find(|(_, id)| *id == pill_id) else { return false };
        let range = range.clone();
        let (old_a, old_b) = (self.edit.anchor, self.edit.focus);
        let new_id = format_check_pill(chk.uid, !chk.checked, chk.depth);
        self.edit.undo_group(|e| {
            e.replace_with_pill(range, new_id, " ");
            e.set_selection(old_a.min(e.text.len()), old_b.min(e.text.len()));
        });
        self.mark_dirty();
        true
    }

    /// Converts the current line to or from a checklist item.
    pub fn toggle_checklist_current_line(&mut self) {
        let line = self.line_of(self.edit.range().0);
        if let Some((range, _)) = self.checklist_on_line(line) {
            self.edit.undo_group(|e| {
                e.set_selection(range.start, range.end);
                e.insert("");
            });
            self.mark_dirty();
            return;
        }
        let uid = self.alloc_uid();
        let pid = format_check_pill(uid, false, 0);
        let p = match self.edit.paragraphs().into_iter().nth(line) {
            Some(p) => p,
            None => return,
        };
        let (a, b) = (self.edit.anchor, self.edit.focus);
        self.edit.undo_group(|e| {
            e.set_block(Block::Paragraph);
            e.replace_with_pill(p.range.start..p.range.start, pid, " ");
            e.set_selection((a + 1).min(e.text.len()), (b + 1).min(e.text.len()));
        });
        self.mark_dirty();
    }

    /// Sets the block style of the current line/selection (converting away from checklist if needed).
    pub fn set_line_block(&mut self, block: Block) {
        let line = self.line_of(self.edit.range().0);
        let existing_chk = self.checklist_on_line(line).map(|(r, _)| r);
        self.edit.undo_group(|e| {
            if let Some(range) = existing_chk {
                let (a, b) = (e.anchor, e.focus);
                e.set_selection(range.start, range.end);
                e.insert("");
                let na = if a >= range.end { a - range.len() } else { a.min(range.start) };
                let nb = if b >= range.end { b - range.len() } else { b.min(range.start) };
                e.set_selection(na, nb);
            }
            if block == Block::Rule {
                e.insert_rule();
            } else {
                e.set_block(block);
            }
        });
        self.sync_code_langs();
        self.mark_dirty();
    }

    /// Inserts an embedded block on its own line at the current caret (replacing `remove` if given,
    /// e.g. a typed `/query` slash trigger), and leaves a fresh paragraph below when appropriate.
    pub fn insert_embed(&mut self, embed: Embed, remove: Option<(usize, usize)>) -> u64 {
        let eid = self.alloc_embed(embed);
        let pill_id = format_embed_pill(eid);
        self.edit.undo_group(|e| {
            if let Some((a, b)) = remove {
                e.set_selection(a, b);
                e.insert("");
            }
            let pos = e.range().0;
            let line_start = e.text[..pos].rfind('\n').map_or(0, |i| i + 1);
            let line_end = e.text[pos..].find('\n').map_or(e.text.len(), |i| pos + i);
            let has_pill = e.pills().any(|(r, _)| r.start < line_end && r.end > line_start);
            let line_empty = !has_pill && e.text[line_start..line_end].trim().is_empty();
            if line_empty {
                e.set_selection(line_start, line_end);
                e.set_block(Block::Paragraph);
                e.replace_with_pill(line_start..line_end, pill_id, " ");
                let after = e.range().1;
                if after == e.text.len() {
                    e.insert("\n");
                }
            } else {
                e.set_selection(line_end, line_end);
                e.insert("\n");
                e.set_block(Block::Paragraph);
                let at = e.range().1;
                e.replace_with_pill(at..at, pill_id, " ");
                let after = e.range().1;
                if after == e.text.len() {
                    e.insert("\n");
                }
            }
        });
        self.active_embed = Some(eid);
        self.mark_dirty();
        eid
    }

    /// Replaces an existing embedded block with an updated snapshot as one undoable edit.
    pub fn replace_embed(&mut self, old_id: u64, next: Embed) -> u64 {
        let old_pill = format_embed_pill(old_id);
        let Some((range, _)) = self.edit.pills().find(|(_, id)| *id == old_pill) else {
            self.embeds.insert(old_id, next);
            self.mark_dirty();
            return old_id;
        };
        let range = range.clone();
        let new_id = self.alloc_embed(next);
        let new_pill = format_embed_pill(new_id);
        let (a, b) = (self.edit.anchor, self.edit.focus);
        self.edit.undo_group(|e| {
            e.replace_with_pill(range, new_pill, " ");
            e.set_selection(a.min(e.text.len()), b.min(e.text.len()));
        });
        if self.active_embed == Some(old_id) {
            self.active_embed = Some(new_id);
        }
        if self.editing_source == Some(old_id) {
            self.editing_source = Some(new_id);
        }
        self.mark_dirty();
        new_id
    }

    /// Deletes an embedded block cleanly in one undo step.
    pub fn delete_embed(&mut self, embed_id: u64) -> bool {
        let pill = format_embed_pill(embed_id);
        let Some((range, _)) = self.edit.pills().find(|(_, id)| *id == pill) else { return false };
        let line_start = self.edit.text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = self.edit.text[range.end..].find('\n').map_or(self.edit.text.len(), |i| range.end + i);
        let (del_start, del_end) = if line_end < self.edit.text.len() {
            (line_start, line_end + 1)
        } else if line_start > 0 {
            (line_start - 1, line_end)
        } else {
            (line_start, line_end)
        };
        self.edit.undo_group(|e| {
            e.set_selection(del_start, del_end);
            e.insert("");
        });
        if self.active_embed == Some(embed_id) {
            self.active_embed = None;
        }
        if self.editing_source == Some(embed_id) {
            self.editing_source = None;
        }
        self.mark_dirty();
        true
    }

    /// Duplicates the current line/block below itself as one undo step.
    pub fn duplicate_current_block(&mut self) {
        let line = self.line_of(self.edit.range().0);
        let Some(p) = self.edit.paragraphs().into_iter().nth(line) else { return };
        if let Some((_, eid)) = self.embed_on_line(line) {
            if let Some(embed) = self.embeds.get(&eid).cloned() {
                self.edit.set_caret(p.range.end);
                self.insert_embed(embed, None);
                return;
            }
        }
        let line_text = self.edit.text[p.range.clone()].to_string();
        let line_marks: Vec<MarkRange> = self
            .edit
            .marks()
            .iter()
            .filter_map(|m| {
                let s = m.start.max(p.range.start);
                let e = m.end.min(p.range.end);
                (s < e).then(|| {
                    let mark = match &m.mark {
                        Mark::Pill(id) => {
                            if let Some(chk) = parse_check_pill(id) {
                                Mark::Pill(format_check_pill(self.next_id, chk.checked, chk.depth))
                            } else {
                                m.mark.clone()
                            }
                        }
                        other => other.clone(),
                    };
                    MarkRange { start: s - p.range.start, end: e - p.range.start, mark }
                })
            })
            .collect();
        if line_marks.iter().any(|m| matches!(&m.mark, Mark::Pill(id) if id.starts_with("chk:"))) {
            self.next_id += 1;
        }
        let insert_at = p.range.end;
        let block = p.block;
        self.edit.undo_group(|e| {
            e.set_selection(insert_at, insert_at);
            e.insert("\n");
            let new_start = e.range().1;
            e.set_block(block);
            e.insert(&line_text);
            let mut marks = e.marks().to_vec();
            for m in line_marks {
                marks.push(MarkRange {
                    start: new_start + m.start,
                    end: new_start + m.end,
                    mark: m.mark,
                });
            }
            e.set_marks(marks);
            e.set_caret(new_start + line_text.len());
        });
        self.mark_dirty();
    }

    /// Deletes the current line/block in one undo step.
    pub fn delete_current_block(&mut self) {
        let line = self.line_of(self.edit.range().0);
        if let Some((_, eid)) = self.embed_on_line(line) {
            self.delete_embed(eid);
            return;
        }
        let Some(p) = self.edit.paragraphs().into_iter().nth(line) else { return };
        let (del_start, del_end) = if p.range.end < self.edit.text.len() {
            (p.range.start, p.range.end + 1)
        } else if p.range.start > 0 {
            (p.range.start - 1, p.range.end)
        } else {
            (p.range.start, p.range.end)
        };
        self.edit.undo_group(|e| {
            e.set_selection(del_start, del_end);
            e.insert("");
        });
        self.mark_dirty();
    }

    /// Moves the current line/block up (`delta == -1`) or down (`delta == 1`) in one undo step (`⌘⇧↑`/`⌘⇧↓`).
    pub fn move_current_block(&mut self, delta: isize) -> bool {
        let paras = self.edit.paragraphs();
        let line = self.line_of(self.edit.range().0);
        let target = line.checked_add_signed(delta);
        let Some(target) = target.filter(|&t| t < paras.len() && t != line) else {
            return false;
        };
        let (first, second) = if line < target { (line, target) } else { (target, line) };
        let p1 = &paras[first];
        let p2 = &paras[second];
        let span_start = p1.range.start;
        let span_end = p2.range.end;
        let t1 = self.edit.text[p1.range.clone()].to_string();
        let t2 = self.edit.text[p2.range.clone()].to_string();
        let b1 = p1.block;
        let b2 = p2.block;
        let caret_in_line = self.edit.range().0.saturating_sub(paras[line].range.start);

        let marks_in = |r: &std::ops::Range<usize>| -> Vec<MarkRange> {
            self.edit
                .marks()
                .iter()
                .filter_map(|m| {
                    let s = m.start.max(r.start);
                    let e = m.end.min(r.end);
                    (s < e).then(|| MarkRange { start: s - r.start, end: e - r.start, mark: m.mark.clone() })
                })
                .collect()
        };
        let m1 = marks_in(&p1.range);
        let m2 = marks_in(&p2.range);

        let swapped = format!("{t2}\n{t1}");
        let new_line_start = if line < target {
            span_start + t2.len() + 1
        } else {
            span_start
        };
        let new_caret = new_line_start + caret_in_line.min(if line < target { t1.len() } else { t2.len() });

        self.edit.undo_group(|e| {
            let mut kept_marks: Vec<MarkRange> = e
                .marks()
                .iter()
                .filter(|m| m.end <= span_start || m.start >= span_end)
                .cloned()
                .collect();
            for m in m2 {
                kept_marks.push(MarkRange {
                    start: span_start + m.start,
                    end: span_start + m.end,
                    mark: m.mark,
                });
            }
            for m in m1 {
                kept_marks.push(MarkRange {
                    start: span_start + t2.len() + 1 + m.start,
                    end: span_start + t2.len() + 1 + m.end,
                    mark: m.mark,
                });
            }
            e.set_selection(span_start, span_end);
            e.insert(&swapped);
            let mut blocks = e.blocks().to_vec();
            if second < blocks.len() {
                blocks[first] = b2;
                blocks[second] = b1;
            }
            e.set_blocks(blocks);
            e.set_marks(kept_marks);
            e.set_caret(new_caret);
        });
        self.sync_code_langs();
        self.mark_dirty();
        true
    }

    /// Handles `Enter` inside checklists (continues checklist or exits on empty item) and
    /// fenced code triggers (```` ```lang ```` + Enter). Returns `true` if handled.
    pub fn handle_enter(&mut self, shift: bool, language: crate::i18n::Lang) -> bool {
        let (a, b) = self.edit.range();
        if a != b || shift {
            return false;
        }
        let line = self.line_of(a);
        let Some(p) = self.edit.paragraphs().into_iter().nth(line) else { return false };

        // 1. Check for ```lang fence trigger on a paragraph line.
        if p.block == Block::Paragraph && a == p.range.end {
            let text = self.edit.text[p.range.clone()].trim();
            if let Some(rest) = text.strip_prefix("```") {
                let info = rest.trim().to_string();
                let lower = info.to_ascii_lowercase();
                if lower == "mermaid" {
                    self.insert_embed(
                        Embed::Mermaid { code: messages::desktop_wiki_core_mermaid_template_in(language).into() },
                        Some((p.range.start, p.range.end)),
                    );
                    return true;
                }
                if lower.split_whitespace().collect::<Vec<_>>() == ["html", "artifact"] {
                    self.insert_embed(
                        Embed::Artifact { code: messages::desktop_wiki_core_artifact_template_in(language).into() },
                        Some((p.range.start, p.range.end)),
                    );
                    return true;
                }
                let run_idx = self.code_run_index_before_line(line);
                self.edit.undo_group(|e| {
                    e.set_selection(p.range.start, p.range.end);
                    e.insert("");
                    e.set_block(Block::Code);
                });
                self.insert_code_lang(run_idx, info);
                self.mark_dirty();
                return true;
            }
            // Horizontal rule `---` + Enter.
            if text == "---" || text == "***" || text == "___" {
                self.edit.undo_group(|e| {
                    e.set_selection(p.range.start, p.range.end);
                    e.insert("");
                    e.insert_rule();
                });
                self.mark_dirty();
                return true;
            }
        }

        // 2. Checklist item continuation or exit.
        if let Some((pill_range, chk)) = self.checklist_on_line(line) {
            let content = self.edit.text[pill_range.end..p.range.end].trim();
            if content.is_empty() {
                // Empty checklist item: outdent if nested, else turn into normal paragraph.
                if chk.depth > 0 {
                    let new_id = format_check_pill(chk.uid, false, chk.depth - 1);
                    self.edit.undo_group(|e| {
                        e.replace_with_pill(pill_range, new_id, " ");
                    });
                } else {
                    self.edit.undo_group(|e| {
                        e.set_selection(pill_range.start, p.range.end);
                        e.insert("");
                    });
                }
                self.mark_dirty();
                return true;
            }
            let uid = self.alloc_uid();
            let next_id = format_check_pill(uid, false, chk.depth);
            self.edit.undo_group(|e| {
                e.insert("\n");
                let at = e.range().1;
                e.replace_with_pill(at..at, next_id, " ");
            });
            self.mark_dirty();
            return true;
        }

        // 3. Embed line: pressing Enter right after an embed pill starts a fresh paragraph below.
        if let Some((pill_range, _)) = self.embed_on_line(line) {
            let at = if a <= pill_range.start { pill_range.start } else { p.range.end };
            self.edit.undo_group(|e| {
                e.set_selection(at, at);
                e.insert("\n");
                e.set_block(Block::Paragraph);
            });
            self.mark_dirty();
            return true;
        }

        false
    }

    /// Handles `Tab` / `Shift+Tab` inside checklists (indent/outdent) and code blocks (2 spaces).
    pub fn handle_tab(&mut self, shift: bool) -> bool {
        let (a, b) = self.edit.range();
        let line = self.line_of(a);
        if let Some((pill_range, chk)) = self.checklist_on_line(line) {
            let next_depth = if shift {
                chk.depth.saturating_sub(1)
            } else {
                (chk.depth + 1).min(3)
            };
            if next_depth != chk.depth {
                let new_id = format_check_pill(chk.uid, chk.checked, next_depth);
                self.edit.undo_group(|e| {
                    e.replace_with_pill(pill_range, new_id, " ");
                    e.set_selection(a.min(e.text.len()), b.min(e.text.len()));
                });
                self.mark_dirty();
            }
            return true;
        }
        if self.edit.active_block() == Block::Code && !shift {
            self.edit.insert("  ");
            self.mark_dirty();
            return true;
        }
        false
    }

    /// Handles `Backspace` right after a checklist pill (converts to normal paragraph cleanly).
    pub fn handle_backspace(&mut self) -> bool {
        let (a, b) = self.edit.range();
        if a != b {
            return false;
        }
        let line = self.line_of(a);
        if let Some((pill_range, chk)) = self.checklist_on_line(line) {
            if a == pill_range.end {
                if chk.depth > 0 {
                    let new_id = format_check_pill(chk.uid, chk.checked, chk.depth - 1);
                    self.edit.undo_group(|e| {
                        e.replace_with_pill(pill_range, new_id, " ");
                    });
                } else {
                    self.edit.undo_group(|e| {
                        e.set_selection(pill_range.start, pill_range.end);
                        e.insert("");
                    });
                }
                self.mark_dirty();
                return true;
            }
        }
        false
    }

    /// Applies live Markdown typing shortcuts right after a character was inserted into `self.edit`.
    /// Every rule executes inside `undo_group` so `Mod+Z` reverts cleanly.
    pub fn apply_input_rules(&mut self) -> bool {
        let (a, b) = self.edit.range();
        if a != b || a == 0 {
            return false;
        }
        let line = self.line_of(a);
        let Some(p) = self.edit.paragraphs().into_iter().nth(line) else { return false };
        if matches!(p.block, Block::Code | Block::Rule) {
            return false;
        }

        let before = &self.edit.text[p.range.start..a];

        // ── Block prefix shortcuts (triggered on trailing space) ──
        if before.ends_with(' ') {
            // Inside a bullet item: `[ ] ` or `[x] ` converts bullet into a checklist item.
            if let Block::Bullet(depth) = p.block {
                let check = match before {
                    "[ ] " => Some(false),
                    "[x] " | "[X] " => Some(true),
                    _ => None,
                };
                if let Some(checked) = check {
                    let uid = self.alloc_uid();
                    let pid = format_check_pill(uid, checked, depth);
                    self.edit.undo_group(|e| {
                        e.set_selection(p.range.start, a);
                        e.insert("");
                        e.set_block(Block::Paragraph);
                        e.replace_with_pill(p.range.start..p.range.start, pid, " ");
                    });
                    self.mark_dirty();
                    return true;
                }
            }

            if p.block == Block::Paragraph && self.checklist_on_line(line).is_none() {
                let block_hit = match before {
                    "# " => Some(Block::Heading(1)),
                    "## " => Some(Block::Heading(2)),
                    "### " => Some(Block::Heading(3)),
                    "#### " => Some(Block::Heading(4)),
                    "- " | "* " | "+ " => Some(Block::Bullet(0)),
                    "1. " | "1) " => Some(Block::Numbered(0)),
                    "> " => Some(Block::Quote),
                    _ => None,
                };
                if let Some(blk) = block_hit {
                    self.edit.undo_group(|e| {
                        e.set_selection(p.range.start, a);
                        e.insert("");
                        e.set_block(blk);
                    });
                    self.mark_dirty();
                    return true;
                }
                let check_hit = match before {
                    "[ ] " | "- [ ] " | "* [ ] " => Some(false),
                    "[x] " | "[X] " | "- [x] " | "- [X] " | "* [x] " => Some(true),
                    _ => None,
                };
                if let Some(checked) = check_hit {
                    let uid = self.alloc_uid();
                    let pid = format_check_pill(uid, checked, 0);
                    self.edit.undo_group(|e| {
                        e.set_selection(p.range.start, a);
                        e.insert("");
                        e.replace_with_pill(p.range.start..p.range.start, pid, " ");
                    });
                    self.mark_dirty();
                    return true;
                }
                if before == "--- " {
                    self.edit.undo_group(|e| {
                        e.set_selection(p.range.start, a);
                        e.insert("");
                        e.insert_rule();
                    });
                    self.mark_dirty();
                    return true;
                }
            }
        }

        // ── Inline formatting shortcuts (**x**, *x*, ~~x~~, `x`, ==x==) ──
        // Never fire inside an inline code mark.
        if self.edit.has_mark(&Mark::Code) {
            return false;
        }
        let rules: &[(&str, Mark)] = &[
            ("**", Mark::Bold),
            ("~~", Mark::Strike),
            ("==", Mark::Color(HIGHLIGHT_HEX.into())),
            ("`", Mark::Code),
            ("*", Mark::Italic),
        ];
        for (delim, mark) in rules {
            if !before.ends_with(delim) {
                continue;
            }
            // Avoid firing single `*` when the user just typed `**`.
            if *delim == "*" && before.ends_with("**") {
                continue;
            }
            let body_end = before.len() - delim.len();
            if body_end <= delim.len() {
                continue;
            }
            let search_area = &before[..body_end];
            // Find the matching opening delimiter on this line.
            let Some(open_rel) = search_area.rfind(delim) else { continue };
            // For `*`, ensure opening `*` is not part of `**`.
            if *delim == "*" && open_rel > 0 && search_area.as_bytes()[open_rel - 1] == b'*' {
                continue;
            }
            let inner = &search_area[open_rel + delim.len()..];
            if inner.is_empty() || inner.starts_with(' ') || inner.ends_with(' ') || inner.contains('\n') {
                continue;
            }
            let open_abs = p.range.start + open_rel;
            let inner_text = inner.to_string();
            let mark = mark.clone();
            self.edit.undo_group(|e| {
                e.set_selection(open_abs, a);
                e.insert(&inner_text);
                let end_abs = open_abs + inner_text.len();
                e.set_selection(open_abs, end_abs);
                e.set_mark(mark);
                e.set_caret(end_abs);
                // Reset pending typing style so subsequent typing does not stay trapped inside the mark.
                e.clear_typing_style();
            });
            self.mark_dirty();
            return true;
        }

        false
    }

    /// Pastes rich clipboard content (URL over selection, HTML with tables/marks/blocks,
    /// Markdown text, or plain text). Returns `true` if handled.
    pub fn paste_clipboard(&mut self, content: &ClipboardContent) -> bool {
        let plain = content.text();
        let (a, b) = self.edit.range();

        // 1. Pasting a URL over selected text turns the selection into a link!
        if a < b {
            let trimmed = plain.trim();
            if !trimmed.contains(char::is_whitespace)
                && (trimmed.starts_with("https://")
                    || trimmed.starts_with("http://")
                    || trimmed.starts_with("mailto:")
                    || trimmed.starts_with("/wiki/")
                    || trimmed.starts_with("/projekte/"))
            {
                self.edit.set_link(Some(trimmed));
                self.mark_dirty();
                return true;
            }
        }

        // 2. Inside a code block, always paste literal plain text.
        if self.edit.active_block() == Block::Code {
            self.edit.paste(plain);
            self.mark_dirty();
            return true;
        }

        // 3. HTML clipboard content (from browser, Notion, Docs, Notes, or another Zack page).
        if let Some(html) = content.html().filter(|h| !h.trim().is_empty()) {
            if html_has_rich_structure(html) {
                let md = html_to_markdown(html);
                if !md.trim().is_empty() && looks_like_markdown(&md) {
                    self.paste_markdown(&md);
                    return true;
                }
                // Let Rune's native HTML paste handle standard inline/block HTML cleanly!
                self.edit.paste_html(html, plain);
                self.normalize_highlight_colors();
                self.sync_code_langs();
                self.mark_dirty();
                return true;
            }
        }

        // 4. Plain text that contains Markdown syntax arrives formatted!
        if looks_like_markdown(plain) {
            self.paste_markdown(plain);
            return true;
        }

        false
    }

    /// Parses a Markdown snippet and splices its rich blocks, marks, checklists, and embeds
    /// into `self` at the current selection as a single undo step.
    pub fn paste_markdown(&mut self, md: &str) {
        let mut frag = parse_markdown(md);
        // Remap fragment embed & checklist UIDs so they never collide with `self`.
        let mut id_map: HashMap<u64, u64> = HashMap::new();
        for (old_id, embed) in frag.embeds.drain() {
            let new_id = self.alloc_embed(embed);
            id_map.insert(old_id, new_id);
        }
        let mut frag_marks = frag.edit.marks().to_vec();
        for m in &mut frag_marks {
            if let Mark::Pill(ref mut id) = m.mark {
                if let Some(old_eid) = parse_embed_pill(id) {
                    if let Some(&new_eid) = id_map.get(&old_eid) {
                        *id = format_embed_pill(new_eid);
                    }
                } else if let Some(chk) = parse_check_pill(id) {
                    let uid = self.alloc_uid();
                    *id = format_check_pill(uid, chk.checked, chk.depth);
                }
            }
        }

        let mut frag_text = frag.edit.text.clone();
        let mut frag_blocks = frag.edit.blocks().to_vec();
        let mut frag_soft = frag.edit.soft_breaks().to_vec();
        let frag_langs = frag.code_langs;
        self.link_titles.extend(frag.link_titles.drain());
        self.list_starts.extend(frag.list_starts.drain());

        let (a, b) = self.edit.range();
        // A block (table, image, code, heading …) pasted inside a line splits that line: the
        // text before and after it stays, each in a paragraph of its own.
        let pill_at = |marks: &[MarkRange], at: usize| marks.iter().any(|m| m.start == at && matches!(m.mark, Mark::Pill(_)));
        let last_start = frag_text.rfind('\n').map_or(0, |i| i + 1);
        let first_is_block = frag_blocks.first().is_some_and(|k| *k != Block::Paragraph) || pill_at(&frag_marks, 0);
        let last_is_block = frag_blocks.last().is_some_and(|k| *k != Block::Paragraph) || pill_at(&frag_marks, last_start);
        let here_start = self.edit.text[..a].rfind('\n').map_or(0, |i| i + 1);
        let here_end = self.edit.text[b..].find('\n').map_or(self.edit.text.len(), |i| b + i);
        if last_is_block && b < here_end {
            frag_text.push('\n');
            frag_blocks.push(Block::Paragraph);
        }
        if first_is_block && a > here_start {
            frag_text.insert(0, '\n');
            frag_blocks.insert(0, Block::Paragraph);
            for m in &mut frag_marks {
                m.start += 1;
                m.end += 1;
            }
            for sb in &mut frag_soft {
                *sb += 1;
            }
        }
        let insert_line = self.line_of(a);
        let code_run_before = self.code_run_index_before_line(insert_line);

        self.edit.undo_group(|e| {
            let orig_blocks = e.blocks().to_vec();
            let line_start = e.text[..a].rfind('\n').map_or(0, |i| i + 1);
            let line_end = e.text[b..].find('\n').map_or(e.text.len(), |i| b + i);
            let line_empty = a == line_start && b == line_end;
            let orig_blk = orig_blocks.get(insert_line).copied().unwrap_or(Block::Paragraph);

            // Replace selection with fragment text.
            e.set_selection(a, b);
            e.insert(&frag_text);

            // Apply fragment blocks.
            let mut blocks = e.blocks().to_vec();
            if frag_blocks.len() == 1 {
                if (line_empty || a == line_start) && orig_blk == Block::Paragraph && frag_blocks[0] != Block::Paragraph {
                    if let Some(slot) = blocks.get_mut(insert_line) {
                        *slot = frag_blocks[0];
                    }
                }
            } else if frag_blocks.len() > 1 {
                if (line_empty || a == line_start) && orig_blk == Block::Paragraph {
                    if let Some(slot) = blocks.get_mut(insert_line) {
                        *slot = frag_blocks[0];
                    }
                }
                for (k, &blk) in frag_blocks.iter().enumerate().skip(1) {
                    if let Some(slot) = blocks.get_mut(insert_line + k) {
                        *slot = blk;
                    }
                }
            }
            e.set_blocks(blocks);

            // Apply fragment soft breaks.
            if !frag_soft.is_empty() {
                let mut soft = e.soft_breaks().to_vec();
                for sb in frag_soft {
                    soft.push((insert_line + sb as usize) as u32);
                }
                e.set_soft_breaks(soft);
            }

            // Apply fragment marks shifted by `a`.
            if !frag_marks.is_empty() {
                let mut marks = e.marks().to_vec();
                for m in frag_marks {
                    marks.push(MarkRange {
                        start: a + m.start,
                        end: a + m.end,
                        mark: m.mark,
                    });
                }
                e.set_marks(marks);
            }

            e.set_caret(a + frag_text.len());
        });

        for (i, lang) in frag_langs.into_iter().enumerate() {
            self.insert_code_lang(code_run_before + i, lang);
        }
        self.sync_code_langs();
        self.mark_dirty();
    }

    /// Serializes the current selection to both clean Markdown (plain text) and rich HTML.
    pub fn copy_selection(&self) -> Option<ClipboardContent> {
        let (a, b) = self.edit.range();
        if a == b {
            return None;
        }
        let md = serialize_range(self, a, b);
        let html = self.edit.selected_html();
        let mut content = ClipboardContent::new(md);
        if !html.is_empty() {
            content = content.with_html(html);
        }
        Some(content)
    }

    /// Ensures any `Mark::Color` imported by Rune's HTML paste is normalized to our single
    /// semantic highlight color (or dropped so arbitrary web ink colors never sneak in).
    fn normalize_highlight_colors(&mut self) {
        let mut changed = false;
        let mut marks = self.edit.marks().to_vec();
        marks.retain_mut(|m| {
            if let Mark::Color(ref mut hex) = m.mark {
                if hex.eq_ignore_ascii_case(HIGHLIGHT_HEX) {
                    *hex = HIGHLIGHT_HEX.into();
                    true
                } else {
                    changed = true;
                    false
                }
            } else {
                true
            }
        });
        if changed {
            self.edit.set_marks(marks);
        }
    }

    /// Returns all contiguous `Block::Code` runs as `(run_index, first_line, last_line, byte_start, byte_end, lang)`.
    pub fn code_runs(&self) -> Vec<(usize, usize, usize, usize, usize, String)> {
        let paras = self.edit.paragraphs();
        let mut runs = Vec::new();
        let mut i = 0;
        let mut run_idx = 0;
        while i < paras.len() {
            if paras[i].block == Block::Code {
                let first = i;
                let start = paras[i].range.start;
                while i + 1 < paras.len() && paras[i + 1].block == Block::Code {
                    i += 1;
                }
                let last = i;
                let end = paras[i].range.end;
                let lang = self
                    .code_langs
                    .get(run_idx)
                    .cloned()
                    .or_else(|| {
                        let hash = hash_str(&self.edit.text[start..end]);
                        self.code_lang_memory.get(&hash).cloned()
                    })
                    .unwrap_or_default();
                runs.push((run_idx, first, last, start, end, lang));
                run_idx += 1;
            }
            i += 1;
        }
        runs
    }

    pub fn set_code_lang(&mut self, run_idx: usize, lang: String) {
        self.sync_code_langs();
        if run_idx < self.code_langs.len() {
            self.code_langs[run_idx] = lang.clone();
            if let Some((_, _, _, start, end, _)) = self.code_runs().into_iter().nth(run_idx) {
                let hash = hash_str(&self.edit.text[start..end]);
                self.code_lang_memory.insert(hash, lang);
            }
            self.mark_dirty();
        }
    }

    fn code_run_index_before_line(&self, line: usize) -> usize {
        let blocks = self.edit.blocks();
        let mut count = 0;
        let mut in_code = false;
        for &b in blocks.iter().take(line) {
            if b == Block::Code && !in_code {
                count += 1;
                in_code = true;
            } else if b != Block::Code {
                in_code = false;
            }
        }
        count
    }

    fn insert_code_lang(&mut self, idx: usize, lang: String) {
        let idx = idx.min(self.code_langs.len());
        self.code_langs.insert(idx, lang);
    }

    pub fn sync_code_langs(&mut self) {
        let runs = self.code_runs();
        let mut next = Vec::with_capacity(runs.len());
        for (i, _, _, start, end, existing) in runs {
            let hash = hash_str(&self.edit.text[start..end]);
            let lang = self
                .code_langs
                .get(i)
                .filter(|l| !l.is_empty())
                .cloned()
                .or_else(|| self.code_lang_memory.get(&hash).cloned())
                .unwrap_or(existing);
            if !lang.is_empty() {
                self.code_lang_memory.insert(hash, lang.clone());
            }
            next.push(lang);
        }
        self.code_langs = next;
    }

    /// Ensures a live cell `TextEdit` exists for table `(embed_id, row, col)` and returns a mutable ref.
    pub fn cell_edit_mut(&mut self, embed_id: u64, row: usize, col: usize) -> &mut TextEdit {
        let initial = match self.embeds.get(&embed_id) {
            Some(Embed::Table { rows, .. }) => rows
                .get(row)
                .and_then(|r| r.get(col))
                .cloned()
                .unwrap_or_default(),
            _ => String::new(),
        };
        self.cell_edits.entry((embed_id, row, col)).or_insert_with(|| {
            let mut e = TextEdit::new(initial);
            e.set_return_inserts_newline(true);
            e
        })
    }

    /// Syncs a live cell `TextEdit` back into `Embed::Table`.
    pub fn sync_cell(&mut self, embed_id: u64, row: usize, col: usize) {
        let Some(text) = self.cell_edits.get(&(embed_id, row, col)).map(|e| e.text.clone()) else {
            return;
        };
        if let Some(Embed::Table { rows, .. }) = self.embeds.get_mut(&embed_id) {
            if let Some(cell) = rows.get_mut(row).and_then(|r| r.get_mut(col)) {
                if *cell != text {
                    *cell = text;
                    self.dirty = true;
                }
            }
        }
    }

    /// Ensures a live field `TextEdit` exists for embed `(embed_id, slot)` and returns a mutable ref.
    pub fn field_edit_mut(&mut self, embed_id: u64, slot: u8, single_line: bool) -> &mut TextEdit {
        let initial = match (self.embeds.get(&embed_id), slot) {
            (Some(Embed::Image { alt, .. }), 0) => alt.clone(),
            (Some(Embed::Callout { body, .. }), 0) => body.clone(),
            (Some(Embed::Toggle { summary, .. }), 0) => summary.clone(),
            (Some(Embed::Toggle { body, .. }), 1) => body.clone(),
            (Some(Embed::Mermaid { code }), 0) => code.clone(),
            (Some(Embed::Artifact { code }), 0) => code.clone(),
            (Some(Embed::Raw { markdown }), 0) => markdown.clone(),
            _ => String::new(),
        };
        self.field_edits.entry((embed_id, slot)).or_insert_with(|| {
            let mut e = TextEdit::new(initial);
            if single_line {
                e.set_single_line(true);
            } else {
                e.set_return_inserts_newline(true);
            }
            e
        })
    }

    /// Syncs a live embed field `TextEdit` back into `self.embeds`.
    pub fn sync_field(&mut self, embed_id: u64, slot: u8) {
        let Some(text) = self.field_edits.get(&(embed_id, slot)).map(|e| e.text.clone()) else {
            return;
        };
        let changed = match (self.embeds.get_mut(&embed_id), slot) {
            (Some(Embed::Image { alt, .. }), 0) if *alt != text => {
                *alt = text;
                true
            }
            (Some(Embed::Callout { body, .. }), 0) if *body != text => {
                *body = text;
                true
            }
            (Some(Embed::Toggle { summary, .. }), 0) if *summary != text => {
                *summary = text;
                true
            }
            (Some(Embed::Toggle { body, .. }), 1) if *body != text => {
                *body = text;
                true
            }
            (Some(Embed::Mermaid { code }), 0) if *code != text => {
                *code = text;
                true
            }
            (Some(Embed::Artifact { code }), 0) if *code != text => {
                *code = text;
                true
            }
            (Some(Embed::Raw { markdown }), 0) if *markdown != text => {
                *markdown = text;
                true
            }
            _ => false,
        };
        if changed {
            self.dirty = true;
        }
    }

    /// Structural table mutation, recorded as a single undoable step in `self.edit`.
    pub fn mutate_table(&mut self, embed_id: u64, f: impl FnOnce(&mut Vec<Vec<String>>, &mut bool)) -> Option<u64> {
        let Some(Embed::Table { mut rows, mut has_header, mut align }) = self.embeds.get(&embed_id).cloned() else {
            return None;
        };
        // Alignment rides along as a marked extra row, so inserted and removed columns keep
        // the alignment of the columns they sit next to.
        let cols_before = rows.iter().map(Vec::len).max().unwrap_or(0);
        align.resize(cols_before, String::new());
        rows.push(align.iter().map(|a| format!("\u{0}{a}")).collect());
        f(&mut rows, &mut has_header);
        let is_align_row = |r: &Vec<String>| r.iter().any(|c| c.starts_with('\u{0}')) && r.iter().all(|c| c.is_empty() || c.starts_with('\u{0}'));
        if let Some(pos) = rows.iter().position(is_align_row) {
            align = rows.remove(pos).into_iter().map(|c| c.trim_start_matches('\u{0}').to_string()).collect();
        }
        if rows.is_empty() || rows[0].is_empty() {
            self.delete_embed(embed_id);
            return None;
        }
        let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        for r in &mut rows {
            r.resize(cols, String::new());
        }
        align.resize(cols, String::new());
        let new_id = self.replace_embed(embed_id, Embed::Table { rows, has_header, align });
        // Clear stale cell buffers for old id; new id's buffers populate lazily.
        self.cell_edits.retain(|(id, _, _), _| *id != embed_id && *id != new_id);
        Some(new_id)
    }

    /// Returns all `/api/v1/files/<id>` image IDs referenced by `Embed::Image` or inline links.
    pub fn image_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for (_, pid) in self.edit.pills() {
            if let Some(eid) = parse_embed_pill(pid) {
                if let Some(Embed::Image { src, .. }) = self.embeds.get(&eid) {
                    if let Some(id) = file_id(src) {
                        if !ids.iter().any(|x| x == id) {
                            ids.push(id.to_string());
                        }
                    }
                }
            }
        }
        ids
    }
}

/// Only the workspace's own files load by themselves (as on the web): an image from anywhere
/// else would tell that server who reads the page, so it stays a link.
pub fn attachment_src(src: &str) -> bool {
    src.strip_prefix(FILES).is_some_and(valid_file_id)
}

/// A workspace file id: one path segment of letters, digits, `_` and `-` — never `..`, a
/// slash, an encoded separator or a whole address. The downloader takes nothing else.
pub fn valid_file_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The one rule for which links may open (the web's `allowedHref`): addresses here and web,
/// mail and phone links. A `javascript:` link is shown but never opened.
pub fn allowed_href(href: &str) -> bool {
    let plain: String = href.chars().filter(|c| *c > ' ').collect();
    let mut chars = plain.char_indices();
    let Some((_, first)) = chars.next() else { return true };
    if !first.is_ascii_alphabetic() {
        return true;
    }
    for (at, c) in chars {
        if c == ':' {
            let scheme = plain[..at].to_ascii_lowercase();
            return matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel");
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return true;
        }
    }
    true
}

/// The one parser for workspace file addresses (live images, version previews, opening and
/// saving attachments): `/api/v1/files/<id>`, a query or fragment after it ignored, and only
/// when the id is valid (see [`valid_file_id`]).
pub fn file_id(src: &str) -> Option<&str> {
    let id = src.strip_prefix(FILES)?;
    let id = id.split(['?', '#']).next().unwrap_or(id);
    valid_file_id(id).then_some(id)
}

/// A stable key for a string (for element keys).
pub fn hash_key(s: &str) -> u64 {
    hash_str(s)
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Maps a caret offset from `old` to `new` using common prefix/suffix anchoring so concurrent
/// edits above or below the cursor keep the user's caret anchored to the same surrounding text.
pub fn map_text_offset(old: &str, new: &str, offset: usize) -> usize {
    let offset = offset.min(old.len());
    let splice = super::edit::diff_splice(old, new, (0, 0));
    let mapped = if offset <= splice.start {
        offset
    } else if offset >= splice.end {
        offset + splice.text.len() - (splice.end - splice.start)
    } else {
        // Inside the replaced chunk: keep relative progress clamped to new chunk.
        let rel = offset - splice.start;
        splice.start + rel.min(splice.text.len())
    };
    let mut clamped = mapped.min(new.len());
    while clamped > 0 && !new.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}

// ── Markdown Parser ──────────────────────────────────────────────────────────────────────────

struct DocBuilder {
    text: String,
    marks: Vec<MarkRange>,
    blocks: Vec<Block>,
    soft_breaks: Vec<u32>,
    embeds: HashMap<u64, Embed>,
    code_langs: Vec<String>,
    code_lang_memory: HashMap<u64, String>,
    next_id: u64,
    link_titles: HashMap<String, String>,
    list_starts: HashMap<u64, usize>,
}

impl DocBuilder {
    fn new() -> Self {
        Self {
            text: String::new(),
            marks: Vec::new(),
            blocks: Vec::new(),
            soft_breaks: Vec::new(),
            embeds: HashMap::new(),
            code_langs: Vec::new(),
            code_lang_memory: HashMap::new(),
            next_id: 1,
            link_titles: HashMap::new(),
            list_starts: HashMap::new(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn start_line(&mut self, block: Block, soft: bool) -> usize {
        if !self.blocks.is_empty() {
            self.text.push('\n');
        }
        let line_idx = self.blocks.len();
        self.blocks.push(block);
        if soft && line_idx > 0 {
            self.soft_breaks.push(line_idx as u32);
        }
        self.text.len()
    }

    fn push_inline_line(&mut self, block: Block, raw_inline: &str, soft: bool) -> usize {
        let start = self.start_line(block, soft);
        parse_inline_into(raw_inline, &mut self.text, &mut self.marks, start);
        start
    }

    fn push_checklist_line(&mut self, checked: bool, depth: u8, raw_inline: &str) {
        let start = self.start_line(Block::Paragraph, false);
        let uid = self.alloc_id();
        self.text.push(' ');
        self.marks.push(MarkRange {
            start,
            end: start + 1,
            mark: Mark::Pill(format_check_pill(uid, checked, depth)),
        });
        parse_inline_into(raw_inline, &mut self.text, &mut self.marks, start + 1);
    }

    fn push_embed(&mut self, embed: Embed) {
        let id = self.alloc_id();
        self.embeds.insert(id, embed);
        let start = self.start_line(Block::Paragraph, false);
        self.text.push(' ');
        self.marks.push(MarkRange {
            start,
            end: start + 1,
            mark: Mark::Pill(format_embed_pill(id)),
        });
    }

    fn push_code_block(&mut self, lang: String, code: &str) {
        if self.blocks.last() == Some(&Block::Code) {
            self.start_line(Block::Paragraph, false);
        }
        let hash = hash_str(code);
        if !lang.is_empty() {
            self.code_lang_memory.insert(hash, lang.clone());
        }
        self.code_langs.push(lang);
        for line in code.split('\n') {
            self.start_line(Block::Code, false);
            self.text.push_str(line);
        }
    }

    fn finish(self, raw: String) -> RichDoc {
        let edit = new_rich_edit(self.text, self.marks, self.blocks, self.soft_breaks);
        RichDoc {
            edit,
            embeds: self.embeds,
            next_id: self.next_id,
            code_langs: self.code_langs,
            code_lang_memory: self.code_lang_memory,
            raw_source: Some(raw),
            dirty: false,
            active_embed: None,
            editing_source: None,
            active_cell: None,
            cell_edits: HashMap::new(),
            field_edits: HashMap::new(),
            link_titles: self.link_titles,
            list_starts: self.list_starts,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Number,
    Check(bool),
}

fn parse_list_item(line: &str) -> Option<(usize, ListKind, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        if let Some(t) = after.strip_prefix("[ ] ") {
            return Some((indent, ListKind::Check(false), t));
        }
        if let Some(t) = after.strip_prefix("[x] ").or_else(|| after.strip_prefix("[X] ")) {
            return Some((indent, ListKind::Check(true), t));
        }
        if after == "[ ]" {
            return Some((indent, ListKind::Check(false), ""));
        }
        if matches!(after, "[x]" | "[X]") {
            return Some((indent, ListKind::Check(true), ""));
        }
        return Some((indent, ListKind::Bullet, after));
    }
    if matches!(rest, "-" | "*" | "+") {
        return Some((indent, ListKind::Bullet, ""));
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &rest[digits..];
        if let Some(t) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return Some((indent, ListKind::Number, t));
        }
        if after == "." || after == ")" {
            return Some((indent, ListKind::Number, ""));
        }
    }
    None
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && (trimmed.len() == hashes || trimmed[hashes..].starts_with(' ')) {
        return Some((hashes as u8, trimmed[hashes..].trim()));
    }
    None
}

fn is_rule_line(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.bytes().all(|b| b == b'-')
            || compact.bytes().all(|b| b == b'*')
            || compact.bytes().all(|b| b == b'_'))
}

fn is_table_divider(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('-') || !trimmed.starts_with('|') {
        return false;
    }
    let cells = split_table_cells(trimmed);
    !cells.is_empty() && cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

pub fn split_table_cells(line: &str) -> Vec<String> {
    let inner = line.trim();
    let inner = inner.strip_prefix('|').unwrap_or(inner);
    let inner = if inner.ends_with('|') && !ends_with_escaped_pipe(inner) {
        &inner[..inner.len() - 1]
    } else {
        inner
    };
    let mut out = vec![String::new()];
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            out.last_mut().unwrap().push('|');
            chars.next();
        } else if c == '|' {
            out.push(String::new());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out.into_iter()
        .map(|cell| {
            cell.trim()
                .replace("<br>", "\n")
                .replace("<br/>", "\n")
                .replace("<br />", "\n") // i18n-ignore: Markdown line break syntax
        })
        .collect()
}

fn ends_with_escaped_pipe(s: &str) -> bool {
    let without_pipe = &s[..s.len().saturating_sub(1)];
    let slashes = without_pipe.bytes().rev().take_while(|&b| b == b'\\').count();
    slashes % 2 == 1
}

/// Parses `![alt](src)` or `![alt](src "=480")` if that is the whole paragraph.
pub fn parse_image_only(text: &str) -> Option<(String, String, Option<u32>)> {
    let body = text.trim().strip_prefix("![")?;
    // Find unescaped `](`
    let mut mid = None;
    let bytes = body.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b']' && bytes[i + 1] == b'(' {
            mid = Some(i);
            break;
        }
        i += 1;
    }
    let mid = mid?;
    let rest = body[mid + 2..].strip_suffix(')')?;
    if rest.contains('\n') {
        return None;
    }
    let alt = unescape_md(&body[..mid]);
    let rest = rest.trim();
    // Optional width title ` "=480"`
    let (src, width) = if let Some(quote_start) = rest.find(" \"=") {
        let src = rest[..quote_start].trim();
        let tail = rest[quote_start + 3..].strip_suffix('"')?;
        let w = tail.trim().parse::<u32>().ok()?;
        (src, Some(w))
    } else if rest.contains(' ') {
        return None;
    } else {
        (rest, None)
    };
    if src.is_empty() {
        return None;
    }
    Some((alt, src.to_string(), width))
}

/// Parses `[name](/api/v1/files/<id>)` alone in a paragraph.
pub fn parse_file_only(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    if trimmed.starts_with("![") {
        return None;
    }
    let body = trimmed.strip_prefix('[')?;
    let mid = body.rfind("](")?;
    let target = body[mid + 2..].strip_suffix(')')?;
    (target.starts_with(FILES) && !target.contains(' ') && !body[..mid].contains("]("))
        .then(|| (unescape_md(&body[..mid]), target.to_string()))
}

fn is_footnote_def(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("[^") else { return false };
    rest.find("]:").is_some_and(|i| i > 0 && !rest[..i].contains(char::is_whitespace))
}

fn starts_raw_html_block(trimmed: &str) -> bool {
    if trimmed.starts_with("<!--") {
        return true;
    }
    if !trimmed.starts_with('<') || trimmed.starts_with("<http") || trimmed.starts_with("<details") {
        return false;
    }
    let after = trimmed.trim_start_matches('<').trim_start_matches('/');
    let tag: String = after.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "div" | "section" | "article" | "table" | "iframe" | "figure" | "aside" | "header" | "footer" | "nav" | "style" | "script" | "svg" | "p" | "ul" | "ol" | "dl" | "pre"
    )
}

fn starts_block(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || parse_heading(trimmed).is_some()
        || super::model::fence_marker(line).is_some()
        || trimmed.starts_with('|')
        || trimmed.starts_with('>')
        || trimmed.starts_with("<details")
        || is_rule_line(trimmed)
        || parse_list_item(line).is_some()
        || is_footnote_def(trimmed)
        || starts_raw_html_block(trimmed)
}

/// What inline parsing needs from the whole document: link reference definitions in, link
/// titles out. Set for the duration of one [`parse_markdown`].
#[derive(Default)]
struct ParseCtx {
    refs: HashMap<String, (String, Option<String>)>,
    titles: HashMap<String, String>,
    /// Inside a link label: bare addresses are not links of their own there.
    in_link: bool,
}

/// Key of a link title: the link's address and its text.
pub fn title_key(url: &str, text: &str) -> String {
    format!("{url}\u{0}{text}")
}

thread_local! {
    static PARSE_CTX: std::cell::RefCell<ParseCtx> = std::cell::RefCell::new(ParseCtx::default());
}

/// Key under which an ordered list's start number is kept: its depth and its first item's text.
pub fn list_key(depth: usize, first_item: &str) -> u64 {
    hash_str(&format!("{depth}\u{0}{first_item}"))
}

/// Splits a link destination with an optional title: `url`, `<url with space>`, `url "Titel"`.
fn split_link_target(raw: &str) -> Option<(String, Option<String>)> {
    let raw = raw.trim();
    let (dest, rest) = if let Some(after) = raw.strip_prefix('<') {
        let end = after.find('>')?;
        (after[..end].to_string(), after[end + 1..].trim())
    } else {
        let end = raw.find(char::is_whitespace).unwrap_or(raw.len());
        (raw[..end].to_string(), raw[end..].trim())
    };
    if rest.is_empty() {
        return Some((dest, None));
    }
    let (open, close) = match rest.chars().next()? {
        '"' => ('"', '"'),
        '\'' => ('\'', '\''),
        '(' => ('(', ')'),
        _ => return None,
    };
    let inner = rest.strip_prefix(open)?.strip_suffix(close)?;
    Some((dest, Some(unescape_md(inner))))
}

/// `[label]: url "Titel"` (not a footnote `[^1]:`).
fn parse_link_definition(line: &str) -> Option<(String, String, Option<String>)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start().strip_prefix('[')?;
    if rest.starts_with('^') {
        return None;
    }
    let close = rest.find("]:")?;
    let label = &rest[..close];
    if label.trim().is_empty() || label.contains('[') || label.contains(']') {
        return None;
    }
    let (dest, title) = split_link_target(&rest[close + 2..])?;
    (!dest.is_empty()).then(|| (normalize_label(label), dest, title))
}

fn normalize_label(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Column alignment of a table divider cell (`:--`, `--:`, `:-:`).
fn divider_align(cell: &str) -> String {
    let c = cell.trim();
    match (c.starts_with(':'), c.ends_with(':') && c.len() > 1) {
        (true, true) => "center",
        (true, false) => "left",
        (false, true) => "right",
        _ => "",
    }
    .to_string()
}

fn is_indented_code(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
}

pub fn parse_markdown(source: &str) -> RichDoc {
    let lines: Vec<&str> = source
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    // Link reference definitions apply anywhere in the document; they are read once here and
    // written back as inline links, like the web editor does.
    let mut refs = HashMap::new();
    let mut fence: Option<String> = None;
    let mut skip = vec![false; lines.len()];
    for (n, line) in lines.iter().enumerate() {
        if let Some(open) = &fence {
            let close = super::model::fence_marker(line);
            if close.as_ref().is_some_and(|c| c.starts_with(&open[..1]) && c.len() >= open.len())
                && line.trim().len() == close.as_ref().map_or(0, String::len)
            {
                fence = None;
            }
            continue;
        }
        if let Some(open) = super::model::fence_marker(line) {
            fence = Some(open);
            continue;
        }
        if let Some((label, dest, title)) = parse_link_definition(line) {
            refs.entry(label).or_insert((dest, title));
            skip[n] = true;
        }
    }
    PARSE_CTX.with(|ctx| *ctx.borrow_mut() = ParseCtx { refs, ..ParseCtx::default() });
    let mut doc = parse_blocks(source, &lines, &skip);
    doc.link_titles = PARSE_CTX.with(|ctx| std::mem::take(&mut *ctx.borrow_mut()).titles);
    doc
}

fn parse_blocks(source: &str, lines: &[&str], skip: &[bool]) -> RichDoc {
    // Only the outermost parse notes its constructs; nested parses (callout bodies …) do not.
    let mut noted = CONSTRUCTS.with(|c| c.borrow_mut().take());
    let doc = parse_blocks_noting(source, lines, skip, noted.as_mut());
    if noted.is_some() {
        CONSTRUCTS.with(|c| *c.borrow_mut() = noted);
    }
    doc
}

fn parse_blocks_noting(source: &str, lines: &[&str], skip: &[bool], mut noted: Option<&mut Vec<Construct>>) -> RichDoc {
    let mut b = DocBuilder::new();
    let mut i = 0;
    let mut open: Option<(usize, usize)> = None;
    let note = |noted: &mut Option<&mut Vec<Construct>>, open: &mut Option<(usize, usize)>, end: usize| {
        if let (Some(list), Some((start, first))) = (noted.as_deref_mut(), open.take()) {
            list.push(Construct { lines: (start, end), first, definition: false });
        }
    };

    // 1. Optional YAML front matter at very top of document.
    if lines.first().is_some_and(|l| l.trim() == "---") && lines.len() >= 3 {
        if let Some(close) = lines[1..].iter().position(|l| l.trim() == "---" || l.trim() == "...") {
            let block = &lines[1..=close];
            if block.iter().any(|l| l.contains(':')) {
                b.push_embed(Embed::Raw {
                    markdown: lines[..=close + 1].join("\n"),
                });
                i = close + 2;
                open = Some((0, 0));
            }
        }
    }

    let mut list_levels: Vec<usize> = Vec::new();
    let mut prev_numbered: Option<usize> = None;
    while i < lines.len() {
        note(&mut noted, &mut open, i);
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || skip[i] {
            if skip[i] {
                if let Some(list) = noted.as_deref_mut() {
                    list.push(Construct { lines: (i, i + 1), first: b.blocks.len(), definition: true });
                }
            }
            i += 1;
            continue;
        }
        open = Some((i, b.blocks.len()));

        // 2. List / Checklist items (track nesting levels).
        if let Some((indent, kind, text)) = parse_list_item(line) {
            while list_levels.last().is_some_and(|&l| l > indent) {
                list_levels.pop();
            }
            if list_levels.last().is_none_or(|&l| l < indent) {
                list_levels.push(indent);
            }
            let depth = (list_levels.len().saturating_sub(1)).min(3) as u8;
            let mut item_lines = vec![text.to_string()];
            let mut hard = line.ends_with("  ") || line.ends_with('\\');
            i += 1;
            while i < lines.len()
                && !lines[i].trim().is_empty()
                && parse_list_item(lines[i]).is_none()
                && !starts_block(lines[i])
            {
                if hard {
                    if let Some(last) = item_lines.last_mut() {
                        if last.ends_with('\\') {
                            last.pop();
                        }
                        *last = last.trim_end().to_string();
                    }
                    item_lines.push(lines[i].trim().to_string());
                } else if let Some(last) = item_lines.last_mut() {
                    if !last.is_empty() {
                        last.push(' ');
                    }
                    last.push_str(lines[i].trim());
                }
                hard = lines[i].ends_with("  ") || lines[i].ends_with('\\');
                i += 1;
            }
            match kind {
                ListKind::Bullet => {
                    for (idx, seg) in item_lines.iter().enumerate() {
                        b.push_inline_line(Block::Bullet(depth), seg, idx > 0);
                    }
                }
                ListKind::Number => {
                    let number: usize = line.trim_start().bytes().take_while(u8::is_ascii_digit).fold(0, |n, d| n * 10 + (d - b'0') as usize);
                    let first_of_run = prev_numbered.is_none_or(|d| d < depth as usize);
                    for (idx, seg) in item_lines.iter().enumerate() {
                        let start = b.push_inline_line(Block::Numbered(depth), seg, idx > 0);
                        if idx == 0 && first_of_run && number != 1 {
                            let key = list_key(depth as usize, &b.text[start..]);
                            b.list_starts.insert(key, number);
                        }
                    }
                    prev_numbered = Some(depth as usize);
                    continue;
                }
                ListKind::Check(done) => {
                    b.push_checklist_line(done, depth, &item_lines.join(" "));
                }
            }
            prev_numbered = prev_numbered.filter(|&d| d < depth as usize);
            continue;
        }
        list_levels.clear();
        prev_numbered = None;

        // 3. Fenced code / Mermaid / HTML artifact.
        if let Some(open) = super::model::fence_marker(line) {
            let info = line.trim_start()[open.len()..].trim().to_string();
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let close = super::model::fence_marker(lines[i]);
                if close.as_ref().is_some_and(|c| c.starts_with(&open[..1]) && c.len() >= open.len())
                    && lines[i].trim().len() == close.as_ref().map_or(0, String::len)
                {
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            i += 1;
            let body = code.join("\n");
            let info_lower = info.to_ascii_lowercase();
            let words: Vec<&str> = info_lower.split_whitespace().collect();
            if words.first() == Some(&"mermaid") {
                b.push_embed(Embed::Mermaid { code: body });
            } else if words == ["html", "artifact"] || words.contains(&"artifact") {
                b.push_embed(Embed::Artifact { code: body });
            } else {
                b.push_code_block(info, &body);
            }
            continue;
        }

        // 4. Headings (H1–H6).
        if let Some((level, text)) = parse_heading(trimmed) {
            b.push_inline_line(Block::Heading(level), text, false);
            i += 1;
            continue;
        }

        // 5. Horizontal Rule.
        if is_rule_line(trimmed) {
            b.start_line(Block::Rule, false);
            i += 1;
            continue;
        }

        // 6. `<details>` Toggle block (`wiki-design.md:77`).
        if trimmed.starts_with("<details") {
            let start_i = i;
            let mut raw_lines = Vec::new();
            let mut closed = false;
            let mut depth = 0usize;
            while i < lines.len() {
                raw_lines.push(lines[i]);
                depth += lines[i].matches("<details").count();
                depth = depth.saturating_sub(lines[i].matches("</details>").count());
                i += 1;
                if depth == 0 {
                    closed = true;
                    break;
                }
            }
            if closed {
                let joined = raw_lines.join("\n");
                if let Some((summary, body)) = parse_details_block(&joined) {
                    b.push_embed(Embed::Toggle { summary, body, open: false });
                    continue;
                }
            }
            b.push_embed(Embed::Raw { markdown: lines[start_i..i].join("\n") });
            continue;
        }

        // 7. GFM Pipe Table.
        if trimmed.starts_with('|') && i + 1 < lines.len() && is_table_divider(lines[i + 1]) {
            let mut rows = vec![split_table_cells(lines[i])];
            let mut align: Vec<String> = split_table_cells(lines[i + 1]).iter().map(|c| divider_align(c)).collect();
            i += 2; // Skip header & divider row.
            // Only the line under the header divides; a later line of hyphens is a row.
            while i < lines.len() && lines[i].trim().starts_with('|') {
                rows.push(split_table_cells(lines[i]));
                i += 1;
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            for r in &mut rows {
                r.resize(cols, String::new());
            }
            align.resize(cols, String::new());
            b.push_embed(Embed::Table { rows, has_header: true, align });
            continue;
        }

        // 8. Blockquote OR GitHub Callout (`> [!NOTE]` .. `> [!CAUTION]`).
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let after = &lines[i].trim_start()[1..];
                let inner = after.strip_prefix(' ').unwrap_or(after);
                quote_lines.push(inner);
                i += 1;
            }
            if let Some(first) = quote_lines.first() {
                let f = first.trim();
                if let Some(tag) = f.strip_prefix("[!").and_then(|s| s.strip_suffix(']')) {
                    if let Some(kind) = CalloutKind::from_token(tag) {
                        let body = quote_lines[1..].join("\n").trim().to_string();
                        b.push_embed(Embed::Callout { kind, body });
                        continue;
                    }
                }
            }
            if b.blocks.last() == Some(&Block::Quote) {
                b.start_line(Block::Paragraph, false);
            }
            for (idx, qline) in quote_lines.iter().enumerate() {
                let soft = idx > 0 && !qline.is_empty() && !quote_lines[idx - 1].is_empty();
                let clean = qline.strip_suffix('\\').unwrap_or(qline).trim_end();
                b.push_inline_line(Block::Quote, clean, soft);
            }
            continue;
        }

        // 9. Footnote definition or raw HTML block (kept verbatim!).
        if is_footnote_def(trimmed) {
            let mut raw_lines = vec![line];
            i += 1;
            while i < lines.len() && (lines[i].starts_with("  ") || lines[i].starts_with('\t')) {
                raw_lines.push(lines[i]);
                i += 1;
            }
            b.push_embed(Embed::Raw { markdown: raw_lines.join("\n") });
            continue;
        }
        if starts_raw_html_block(trimmed) {
            let mut raw_lines = vec![line];
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                raw_lines.push(lines[i]);
                i += 1;
            }
            b.push_embed(Embed::Raw { markdown: raw_lines.join("\n") });
            continue;
        }

        // 10. Indented code (four spaces or a tab), written back fenced.
        if is_indented_code(line) {
            let mut code: Vec<&str> = Vec::new();
            while i < lines.len() && (is_indented_code(lines[i]) || lines[i].trim().is_empty()) {
                let l = lines[i];
                code.push(l.strip_prefix("    ").or_else(|| l.strip_prefix('\t')).unwrap_or(l.trim_start()));
                i += 1;
            }
            while code.last().is_some_and(|l| l.trim().is_empty()) {
                code.pop();
            }
            b.push_code_block(String::new(), &code.join("\n"));
            continue;
        }

        // 11. Paragraph (or standalone Image / File card, or a setext heading).
        let mut para_lines = vec![trimmed.to_string()];
        let mut hard = line.ends_with("  ") || line.ends_with('\\');
        let mut setext: Option<u8> = None;
        i += 1;
        while i < lines.len() && !skip[i] {
            let next = lines[i].trim();
            let underline = |c: char, min: usize| next.len() >= min && next.chars().all(|x| x == c) && lines[i].len() - lines[i].trim_start().len() < 4;
            if underline('=', 1) {
                setext = Some(1);
                i += 1;
                break;
            }
            if underline('-', 2) {
                setext = Some(2);
                i += 1;
                break;
            }
            if starts_block(lines[i]) {
                break;
            }
            if hard {
                if let Some(last) = para_lines.last_mut() {
                    if last.ends_with('\\') {
                        last.pop();
                    }
                    *last = last.trim_end().to_string();
                }
                para_lines.push(lines[i].trim().to_string());
            } else if let Some(last) = para_lines.last_mut() {
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(lines[i].trim());
            }
            hard = lines[i].ends_with("  ") || lines[i].ends_with('\\');
            i += 1;
        }
        if let Some(level) = setext {
            b.push_inline_line(Block::Heading(level), &para_lines.join(" "), false);
            continue;
        }
        if para_lines.len() == 1 {
            if let Some((alt, src, width)) = parse_image_only(&para_lines[0]) {
                b.push_embed(Embed::Image { alt, src, width });
                continue;
            }
            if let Some((name, src)) = parse_file_only(&para_lines[0]) {
                b.push_embed(Embed::File { name, src });
                continue;
            }
        }
        for (idx, seg) in para_lines.iter().enumerate() {
            b.push_inline_line(Block::Paragraph, seg, idx > 0);
        }
    }

    note(&mut noted, &mut open, i.min(lines.len()));
    b.finish(source.to_string())
}

fn parse_details_block(raw: &str) -> Option<(String, String)> {
    let open_end = raw.find('>')?;
    let inner = raw[open_end + 1..].trim();
    let inner = inner.strip_suffix("</details>")?.trim();
    let sum_start = inner.find("<summary>")?;
    let sum_end = inner[sum_start + 9..].find("</summary>")? + sum_start + 9;
    let summary = inner[sum_start + 9..sum_end].trim().to_string();
    let body = inner[sum_end + 10..].trim().to_string();
    Some((summary, body))
}

fn unescape_md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parses inline Markdown (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, `==highlight==`,
/// `[text](url)`, backslash escapes) into `out_text` and `out_marks` (supporting nested marks!).
fn parse_inline_into(source: &str, out_text: &mut String, out_marks: &mut Vec<MarkRange>, _base: usize) {
    let mut rest = source;
    while !rest.is_empty() {
        // Backslash escape
        if let Some(after) = rest.strip_prefix('\\') {
            if let Some(next) = after.chars().next().filter(char::is_ascii_punctuation) {
                out_text.push(next);
                rest = &after[next.len_utf8()..];
                continue;
            }
        }

        // Inline code (supports multi-backtick spans `` `foo` ``)
        if rest.starts_with('`') {
            let ticks = rest.bytes().take_while(|&b| b == b'`').count();
            let delim = &rest[..ticks];
            let body = &rest[ticks..];
            if let Some(end) = body.find(delim) {
                let mut inner = &body[..end];
                if inner.len() >= 2 && inner.starts_with(' ') && inner.ends_with(' ') && inner.trim() != "" {
                    inner = &inner[1..inner.len() - 1];
                }
                let start = out_text.len();
                out_text.push_str(inner);
                if start < out_text.len() {
                    out_marks.push(MarkRange { start, end: out_text.len(), mark: Mark::Code });
                }
                rest = &body[end + ticks..];
                continue;
            }
        }

        // Bold + Italic `***...***`
        if let Some(body) = rest.strip_prefix("***") {
            if let Some(end) = body.find("***").filter(|&e| e > 0) {
                let start = out_text.len();
                parse_inline_into(&body[..end], out_text, out_marks, start);
                let stop = out_text.len();
                if start < stop {
                    out_marks.push(MarkRange { start, end: stop, mark: Mark::Bold });
                    out_marks.push(MarkRange { start, end: stop, mark: Mark::Italic });
                }
                rest = &body[end + 3..];
                continue;
            }
        }

        // Bold `**...**` or `__...__`
        if let Some(body) = rest.strip_prefix("**").or_else(|| rest.strip_prefix("__")) {
            let delim = &rest[..2];
            if let Some(end) = find_closing_delim(body, delim).filter(|&e| e > 0) {
                let start = out_text.len();
                parse_inline_into(&body[..end], out_text, out_marks, start);
                let stop = out_text.len();
                if start < stop {
                    out_marks.push(MarkRange { start, end: stop, mark: Mark::Bold });
                }
                rest = &body[end + 2..];
                continue;
            }
        }

        // Strikethrough `~~...~~`
        if let Some(body) = rest.strip_prefix("~~") {
            if let Some(end) = find_closing_delim(body, "~~").filter(|&e| e > 0) {
                let start = out_text.len();
                parse_inline_into(&body[..end], out_text, out_marks, start);
                let stop = out_text.len();
                if start < stop {
                    out_marks.push(MarkRange { start, end: stop, mark: Mark::Strike });
                }
                rest = &body[end + 2..];
                continue;
            }
        }

        // Highlight `==...==`
        if let Some(body) = rest.strip_prefix("==") {
            if let Some(end) = find_closing_delim(body, "==").filter(|&e| e > 0) {
                let start = out_text.len();
                parse_inline_into(&body[..end], out_text, out_marks, start);
                let stop = out_text.len();
                if start < stop {
                    out_marks.push(MarkRange {
                        start,
                        end: stop,
                        mark: Mark::Color(HIGHLIGHT_HEX.into()),
                    });
                }
                rest = &body[end + 2..];
                continue;
            }
        }

        // Link `[label](url "Titel")` (or inline image fallback `![alt](url)`)
        if let Some(body) = rest.strip_prefix("![").or_else(|| rest.strip_prefix('[')) {
            if let Some((label_end, close_end)) = find_link_bounds(body) {
                if let Some((target, title)) = split_link_target(&body[label_end + 2..close_end]).filter(|(t, _)| !t.is_empty()) {
                    push_link(&body[..label_end], &target, title, out_text, out_marks);
                    rest = &body[close_end + 1..];
                    continue;
                }
            }
            // Reference link `[text][ref]`, `[ref][]` or `[ref]` with a definition elsewhere.
            if let Some((label, target, title, used)) = reference_link(body) {
                push_link(label, &target, title, out_text, out_marks);
                rest = &body[used..];
                continue;
            }
        }

        // Autolink `<https://…>`
        if let Some(body) = rest.strip_prefix('<') {
            if let Some(end) = body.find('>') {
                let url = &body[..end];
                let scheme = url.find(':').is_some_and(|c| c >= 2 && url[..c].chars().all(|ch| ch.is_ascii_alphanumeric() || "+.-".contains(ch)));
                if scheme && !url.contains(char::is_whitespace) && !url.contains('<') {
                    let start = out_text.len();
                    out_text.push_str(url);
                    out_marks.push(MarkRange { start, end: out_text.len(), mark: Mark::Link(url.to_string()) });
                    rest = &body[end + 1..];
                    continue;
                }
            }
        }

        // Character references that read back as characters (`&amp;`, `&lt;`, `&#64;` …).
        if rest.starts_with('&') {
            if let Some((ch, used)) = decode_entity(rest) {
                out_text.push(ch);
                rest = &rest[used..];
                continue;
            }
        }

        // Italic `*...*` or `_..._` (never inside `snake_case`)
        if let Some(body) = rest.strip_prefix('*').or_else(|| rest.strip_prefix('_')) {
            let delim = &rest[..1];
            let intraword = delim == "_" && out_text.chars().last().is_some_and(char::is_alphanumeric);
            if !intraword {
                if let Some(end) = find_closing_single(body, delim.as_bytes()[0]).filter(|&e| e > 0) {
                    let start = out_text.len();
                    parse_inline_into(&body[..end], out_text, out_marks, start);
                    let stop = out_text.len();
                    if start < stop {
                        out_marks.push(MarkRange { start, end: stop, mark: Mark::Italic });
                    }
                    rest = &body[end + 1..];
                    continue;
                }
            }
        }

        // A bare web address is a link (GFM autolink literal), as in the web editor.
        if let Some(len) = bare_url_len(rest, out_text) {
            let start = out_text.len();
            out_text.push_str(&rest[..len]);
            out_marks.push(MarkRange { start, end: out_text.len(), mark: Mark::Link(rest[..len].to_string()) });
            rest = &rest[len..];
            continue;
        }

        // Advance past at least one UTF-8 scalar (handles German umlauts ÄÖÜß safely).
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let special = rest[first..].find(['*', '`', '[', '_', '~', '=', '!', '\\', '<', '&']).map_or(rest.len(), |i| i + first);
        let url = rest[first..].find("http").map_or(rest.len(), |i| i + first);
        let next = special.min(url);
        out_text.push_str(&rest[..next]);
        rest = &rest[next..];
    }
}

/// Length of a bare `http(s)://` address at the start of `rest`: up to whitespace or `<`,
/// without trailing punctuation or an unbalanced `)` (GFM autolink literals).
fn bare_url_len(rest: &str, before: &str) -> Option<usize> {
    if !(rest.starts_with("https://") || rest.starts_with("http://")) {
        return None;
    }
    if before.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '/') || PARSE_CTX.with(|ctx| ctx.borrow().in_link) {
        return None;
    }
    let mut end = rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len());
    loop {
        let url = &rest[..end];
        if url.ends_with(['?', '!', '.', ',', ':', '*', '_', '~', '\'', '"']) {
            end -= 1;
        } else if url.ends_with(')') && url.matches('(').count() < url.matches(')').count() {
            end -= 1;
        } else {
            break;
        }
    }
    let host = &rest[rest.find("://").unwrap() + 3..end];
    (!host.is_empty() && host.contains(|c: char| c.is_alphanumeric())).then_some(end)
}

fn push_link(label: &str, target: &str, title: Option<String>, out_text: &mut String, out_marks: &mut Vec<MarkRange>) {
    let start = out_text.len();
    let outer = PARSE_CTX.with(|ctx| std::mem::replace(&mut ctx.borrow_mut().in_link, true));
    parse_inline_into(label, out_text, out_marks, start);
    PARSE_CTX.with(|ctx| ctx.borrow_mut().in_link = outer);
    if out_text.len() == start {
        out_text.push_str(target);
    }
    if let Some(title) = title {
        let key = title_key(target, &out_text[start..]);
        PARSE_CTX.with(|ctx| ctx.borrow_mut().titles.insert(key, title));
    }
    out_marks.push(MarkRange { start, end: out_text.len(), mark: Mark::Link(target.to_string()) });
}

/// `body` follows an opening `[`: returns the label, target, title and the bytes used.
fn reference_link(body: &str) -> Option<(&str, String, Option<String>, usize)> {
    let close = body.find(']')?;
    let label = &body[..close];
    if label.is_empty() || label.starts_with('^') || label.contains('[') {
        return None;
    }
    let after = &body[close + 1..];
    let (key, used) = if let Some(inner) = after.strip_prefix('[') {
        let end = inner.find(']')?;
        let key = if end == 0 { label } else { &inner[..end] };
        (key, close + 1 + end + 2)
    } else {
        (label, close + 1)
    };
    let (target, title) = PARSE_CTX.with(|ctx| ctx.borrow().refs.get(&normalize_label(key)).cloned())?;
    Some((label, target, title, used))
}

/// `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#64;`, `&#x40;` at the start of `s`; other named
/// references (`&copy;`) stay as written, as in the web editor.
fn decode_entity(s: &str) -> Option<(char, usize)> {
    let end = s.find(';')?;
    let name = &s[1..end];
    let ch = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        _ => {
            let num = name.strip_prefix('#')?;
            let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                (1..=6).contains(&hex.len()).then(|| u32::from_str_radix(hex, 16).ok()).flatten()?
            } else {
                (1..=7).contains(&num.len()).then(|| num.parse::<u32>().ok()).flatten()?
            };
            char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{FFFD}')
        }
    };
    Some((ch, end + 1))
}

fn find_closing_delim(body: &str, delim: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let d = delim.as_bytes();
    let mut i = 0;
    while i + d.len() <= bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if &bytes[i..i + d.len()] == d {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_closing_single(body: &str, ch: u8) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == ch {
            if i + 1 < bytes.len() && bytes[i + 1] == ch {
                i += 2;
                continue;
            }
            if ch == b'_' && body[i + 1..].chars().next().is_some_and(char::is_alphanumeric) {
                i += 1;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_link_bounds(body: &str) -> Option<(usize, usize)> {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    let mut mid = None;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            depth += 1;
        } else if bytes[i] == b']' {
            if depth == 0 && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
                mid = Some(i);
                break;
            }
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    let mid = mid?;
    let mut p_depth = 0usize;
    let mut j = mid + 2;
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j += 2;
            continue;
        }
        if bytes[j] == b'(' {
            p_depth += 1;
        } else if bytes[j] == b')' {
            if p_depth == 0 {
                return Some((mid, j));
            }
            p_depth -= 1;
        }
        j += 1;
    }
    None
}

// ── Markdown Serializer ──────────────────────────────────────────────────────────────────────

/// Dynamic fence longer than any backtick run inside `code` (at least 3 backticks).
pub fn fence_for(code: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for b in code.bytes() {
        if b == b'`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    "`".repeat(max_run.saturating_add(1).max(3))
}

/// Collapses runs of duplicate blank lines outside code fences and trims ends (`tidyMarkdown`).
pub fn tidy_markdown(markdown: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut fence: Option<String> = None;
    let mut blank = 0usize;
    for line in markdown.split('\n') {
        let marker = super::model::fence_marker(line);
        if let Some(open) = &fence {
            if marker.as_ref().is_some_and(|m| m.starts_with(&open[..1]) && m.len() >= open.len())
                && line.trim().len() == marker.as_ref().map_or(0, String::len)
            {
                fence = None;
            }
            out.push(line);
            continue;
        }
        if let Some(m) = marker {
            fence = Some(m);
        }
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push(line);
    }
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// One top-level construct of stored Markdown as the parser read it: its source lines, the
/// first editor line it produced, and whether it is a link reference definition.
#[derive(Clone, Copy, Debug)]
struct Construct {
    lines: (usize, usize),
    first: usize,
    definition: bool,
}

thread_local! {
    /// While set, the next outermost [`parse_blocks`] notes its constructs here.
    static CONSTRUCTS: std::cell::RefCell<Option<Vec<Construct>>> = const { std::cell::RefCell::new(None) };
    /// The last stored text mapped for saving (saves of one page repeat it).
    static MAPPED: std::cell::RefCell<Option<(String, std::rc::Rc<Mapped>)>> = const { std::cell::RefCell::new(None) };
}

/// A block of stored text: it reads as `canon[cs..ce]` and is written at `original[ss..se]`.
#[derive(Clone, Copy, Debug)]
struct Placed {
    cs: usize,
    ce: usize,
    ss: usize,
    se: usize,
    /// A list item: its marker and indent are kept when only its text changes.
    item: bool,
}

/// Stored Markdown laid against what it reads as.
struct Mapped {
    /// What the stored text reads as, written fresh; `None` when that does not read back.
    canon: Option<String>,
    blocks: Vec<Placed>,
    /// Blocks that could not be laid against what they read as (byte ranges): never rewritten.
    unplaced: Vec<(usize, usize)>,
    /// Link reference definitions (byte ranges): they show nothing, links elsewhere use them.
    definitions: Vec<(usize, usize)>,
    /// Every line ends in `\r\n`: lines written fresh do too.
    crlf: bool,
}

fn mapped(original: &str) -> std::rc::Rc<Mapped> {
    if let Some(hit) = MAPPED.with(|c| c.borrow().as_ref().filter(|(o, _)| o == original).map(|(_, m)| m.clone())) {
        return hit;
    }
    CONSTRUCTS.with(|c| *c.borrow_mut() = Some(Vec::new()));
    let doc = parse_markdown(original);
    let constructs = CONSTRUCTS.with(|c| c.borrow_mut().take()).unwrap_or_default();
    let raw: Vec<&str> = original.split('\n').collect();
    let mut starts = Vec::with_capacity(raw.len());
    let mut at = 0usize;
    for line in &raw {
        starts.push(at);
        at += line.len() + 1;
    }
    let content_end = |n: usize| starts[n] + raw[n].strip_suffix('\r').unwrap_or(raw[n]).len();
    let span = |c: &Construct| {
        let (l0, l1) = (c.lines.0.min(raw.len() - 1), c.lines.1.clamp(c.lines.0 + 1, raw.len()));
        let last = (l0..l1).rev().find(|&n| !raw[n].trim().is_empty()).unwrap_or(l0);
        (starts[l0], content_end(last), l0)
    };
    let crlf = original.contains("\r\n") && original.matches('\n').count() == original.matches("\r\n").count();
    let definitions: Vec<(usize, usize)> = constructs.iter().filter(|c| c.definition).map(|c| { let (a, b, _) = span(c); (a, b) }).collect();
    let Some((canon, parts)) = canonical_parts(&doc) else {
        let m = std::rc::Rc::new(Mapped { canon: None, blocks: Vec::new(), unplaced: Vec::new(), definitions, crlf });
        MAPPED.with(|c| *c.borrow_mut() = Some((original.to_string(), m.clone())));
        return m;
    };
    // Where each written part stands in `canon`: from the front, then from the back, as far
    // as the parts line up one after another.
    let parts: Vec<(usize, String)> = parts.into_iter().map(|(at, text)| (at, tidy_markdown(&text))).collect();
    let mut pos: Vec<Option<usize>> = vec![None; parts.len()];
    let mut at = 0usize;
    for (j, (_, text)) in parts.iter().enumerate() {
        let mut from = at;
        while j > 0 && from - at < 2 && canon[from..].starts_with('\n') {
            from += 1;
        }
        if !canon[from..].starts_with(text.as_str()) {
            break;
        }
        pos[j] = Some(from);
        at = from + text.len();
    }
    let mut at = canon.len();
    for (j, (_, text)) in parts.iter().enumerate().rev() {
        let mut to = at;
        while j + 1 < parts.len() && at - to < 2 && canon[..to].ends_with('\n') {
            to -= 1;
        }
        if !canon[..to].ends_with(text.as_str()) || pos[j].is_some_and(|p| p != to - text.len()) {
            break;
        }
        pos[j] = Some(to - text.len());
        at = to - text.len();
    }
    let mut blocks: Vec<Placed> = Vec::new();
    let mut unplaced: Vec<(usize, usize)> = Vec::new();
    for (k, c) in constructs.iter().enumerate() {
        if c.definition {
            continue;
        }
        let (ss, se, l0) = span(c);
        let next = constructs.get(k + 1).map_or(usize::MAX, |n| n.first);
        let mine: Vec<usize> = (0..parts.len()).filter(|&j| parts[j].0 >= c.first && parts[j].0 < next).collect();
        let placed = match (mine.first(), mine.last()) {
            (Some(&j0), Some(&j1)) if mine.iter().all(|&j| pos[j].is_some()) => {
                let (cs, last) = (pos[j0].unwrap_or(0), pos[j1].unwrap_or(0));
                Some(Placed { cs, ce: last + parts[j1].1.len(), ss, se, item: parse_list_item(raw[l0].trim_end_matches('\r')).is_some() })
            }
            _ => None,
        };
        match placed {
            Some(b) if blocks.last().is_none_or(|p| p.ce <= b.cs && p.se <= b.ss) && b.cs <= b.ce => blocks.push(b),
            _ => unplaced.push((ss, se)),
        }
    }
    let m = std::rc::Rc::new(Mapped { canon: Some(canon), blocks, unplaced, definitions, crlf });
    MAPPED.with(|c| *c.borrow_mut() = Some((original.to_string(), m.clone())));
    m
}

/// What stored Markdown reads as, written fresh (to tell a real change from none).
pub fn canonical(original: &str) -> String {
    mapped(original).canon.clone().unwrap_or_else(|| serialize_markdown(&parse_markdown(original)))
}

/// How far around a change the stored text is replaced.
#[derive(Clone, Copy)]
enum Reach {
    /// From the nearest block edge before the change to the nearest after it.
    Edges,
    /// The whole blocks the change touches.
    Blocks,
    /// The touched blocks and the blank lines around them (when a block changes its kind).
    Gaps,
}

impl Mapped {
    /// The stretch to replace as `(canon offset, original offset)` at both ends.
    fn reach(&self, reach: Reach, p: usize, q: usize, canon_len: usize, original_len: usize) -> ((usize, usize), (usize, usize)) {
        let start = (0usize, 0usize);
        let end = (canon_len, original_len);
        let blocks = &self.blocks;
        match reach {
            Reach::Edges => {
                let lo = blocks.iter().flat_map(|b| [(b.cs, b.ss), (b.ce, b.se)]).filter(|a| a.0 <= p).max_by_key(|a| a.0).unwrap_or(start);
                let hi = blocks.iter().flat_map(|b| [(b.cs, b.ss), (b.ce, b.se)]).filter(|a| a.0 >= q).min_by_key(|a| a.0).unwrap_or(end);
                (lo, hi)
            }
            Reach::Blocks | Reach::Gaps => {
                let i = blocks.iter().rposition(|b| b.cs <= p);
                let j = blocks.iter().position(|b| b.ce >= q);
                if matches!(reach, Reach::Blocks) {
                    (i.map_or(start, |i| (blocks[i].cs, blocks[i].ss)), j.map_or(end, |j| (blocks[j].ce, blocks[j].se)))
                } else {
                    let lo = i.and_then(|i| i.checked_sub(1)).map_or(start, |i| (blocks[i].ce, blocks[i].se));
                    let hi = j.and_then(|j| blocks.get(j + 1)).map_or(end, |b| (b.cs, b.ss));
                    (lo, hi)
                }
            }
        }
    }
}

/// How many bytes of a list item line are its indent and marker (`  * `, `1) `).
fn list_marker_len(line: &str) -> Option<(usize, std::mem::Discriminant<ListKind>)> {
    let (indent, kind, _) = parse_list_item(line)?;
    let rest = &line[indent..];
    let marker = match kind {
        ListKind::Number => rest.bytes().take_while(u8::is_ascii_digit).count() + 2,
        _ => 2,
    };
    Some(((indent + marker).min(line.len()), std::mem::discriminant(&kind)))
}

/// Whether `markdown` reads exactly as `fresh` and writes back to it.
fn reads_as(markdown: &str, fresh: &str) -> bool {
    canonical_parts(&parse_markdown(markdown)).is_some_and(|(text, _)| text == fresh)
}

/// The Markdown to store after an edit of a page whose stored text is `original`, given what
/// the editor now holds written fresh (`fresh`, from [`serialize_checked`]). Every byte outside
/// the blocks the edit touched stays exactly as stored — separators, line endings, the end of
/// the file — and only the touched blocks are written fresh (in the page's line endings, list
/// items keeping their marker). `None` when no such text reads back as `fresh`: the save must
/// be refused rather than rewrite text nobody touched.
pub fn write_back(original: &str, fresh: &str) -> Option<String> {
    if original.trim().is_empty() {
        return Some(fresh.to_string());
    }
    let m = mapped(original);
    let canon = m.canon.as_deref()?;
    if canon == fresh {
        return Some(original.to_string());
    }
    let (w, f) = (canon.as_bytes(), fresh.as_bytes());
    let mut p = w.iter().zip(f).take_while(|(a, b)| a == b).count();
    while !canon.is_char_boundary(p) || !fresh.is_char_boundary(p) {
        p -= 1;
    }
    let most = (w.len() - p).min(f.len() - p);
    let mut s = w.iter().rev().zip(f.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
    while !canon.is_char_boundary(w.len() - s) || !fresh.is_char_boundary(f.len() - s) {
        s -= 1;
    }
    let q = w.len() - s;
    for reach in [Reach::Edges, Reach::Blocks, Reach::Gaps] {
        let (lo, hi) = m.reach(reach, p, q, canon.len(), original.len());
        if lo.0 > hi.0 || lo.1 > hi.1 {
            continue;
        }
        // Only blocks whose reading the edit changed may be rewritten; anything else in the
        // stretch (a block that could not be placed, one the edit left alone) refuses it.
        let inside = |a: usize, b: usize| a < hi.1 && b > lo.1;
        if m.unplaced.iter().any(|&(a, b)| inside(a, b)) || m.blocks.iter().any(|b| inside(b.ss, b.se) && !(b.cs <= q && b.ce >= p)) {
            continue;
        }
        let middle = &fresh[lo.0..fresh.len() - (canon.len() - hi.0)];
        let mut tries = vec![middle.to_string()];
        // One list item rewritten whole keeps its indent and marker as stored.
        if let Some(b) = m.blocks.iter().find(|b| b.item && (b.cs, b.ss) == lo && (b.ce, b.se) == hi) {
            if let (Some((stored, kind)), Some((written, kind2))) = (list_marker_len(&original[b.ss..b.se]), list_marker_len(middle)) {
                if kind == kind2 && original[b.ss..b.ss + stored] != middle[..written] {
                    tries.insert(0, format!("{}{}", &original[b.ss..b.ss + stored], &middle[written..]));
                }
            }
        }
        let definitions: Vec<&str> = m.definitions.iter().filter(|&&(a, b)| a >= lo.1 && b <= hi.1 && a < hi.1).map(|&(a, b)| &original[a..b]).collect();
        for mut text in tries {
            if !definitions.is_empty() {
                let body = text.trim_end_matches('\n').len();
                text.truncate(body);
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(&definitions.join("\n"));
            }
            if m.crlf {
                text = text.replace('\n', "\r\n");
            }
            let out = format!("{}{}{}", &original[..lo.1], text, &original[hi.1..]);
            if reads_as(&out, fresh) {
                return Some(out);
            }
        }
    }
    None
}

/// The Markdown that is stored. Text is escaped only where needed; if reading the result back
/// would differ from the document while escaping everything would not, the fully escaped form
/// is stored instead (the same rule as `serializeMarkdown` in the web editor). Where neither
/// reads back, this still returns the plain form (for copying); saving uses
/// [`serialize_checked`], which refuses it.
pub fn serialize_markdown(doc: &RichDoc) -> String {
    serialize_checked(doc).unwrap_or_else(|| serialize_range(doc, 0, doc.edit.text.len()))
}

/// The Markdown to store, or `None` when neither way of writing it reads back as the document.
pub fn serialize_checked(doc: &RichDoc) -> Option<String> {
    canonical_parts(doc).map(|(text, _)| text)
}

/// The stored form with its parts: each written block and the editor line it starts at.
fn canonical_parts(doc: &RichDoc) -> Option<(String, Vec<(usize, String)>)> {
    let want = projection(doc);
    for strict in [false, true] {
        STRICT.with(|s| s.set(strict));
        let parts = serialize_parts(doc, 0, doc.edit.text.len());
        STRICT.with(|s| s.set(false));
        let text = join_parts(&parts);
        if projection(&parse_markdown(&text)) == want {
            return Some((text, parts.into_iter().map(|(_, t, at)| (at, t)).collect()));
        }
    }
    None
}

/// What a reader sees of the text: per line its block, text and formatting runs. A checkbox
/// counts by its state, an embedded block as a placeholder; empty paragraphs do not count.
type Projection = Vec<(String, String, String, Vec<(String, usize, usize)>)>;

fn projection(doc: &RichDoc) -> Projection {
    let marks = doc.edit.marks();
    let text = &doc.edit.text;
    let mut out = Vec::new();
    for p in doc.edit.paragraphs() {
        let (s, mut from) = (p.range.start, p.range.start);
        let e = p.range.end;
        let mut prefix = String::new();
        if let Some(pill) = marks.iter().find(|m| m.start == s && matches!(m.mark, Mark::Pill(_))) {
            if let Mark::Pill(id) = &pill.mark {
                // An embedded block counts by what it writes, so a lossy table or image fails too.
                prefix = match parse_check_pill(id) {
                    Some(c) => format!("chk{}{}", c.checked, c.depth),
                    None => format!("emb{}", parse_embed_pill(id).and_then(|e| doc.embeds.get(&e)).map(|e| tidy_markdown(&serialize_embed(e))).unwrap_or_default()),
                };
            }
            from = pill.end.min(e);
        }
        // Spaces at either end of a line are not written (see `serialize_parts`) and not seen.
        let mut e = e;
        if p.block != Block::Code {
            let line = &text[from..e];
            let lead = line.len() - line.trim_start().len();
            e = from + line.trim_end().len().max(lead);
            from += lead;
        }
        let line = &text[from..e];
        if line.is_empty() && prefix.is_empty() && p.block == Block::Paragraph {
            continue;
        }
        let mut runs: Vec<(String, usize, usize)> = marks
            .iter()
            .filter(|m| !matches!(m.mark, Mark::Pill(_)) && m.start < e && m.end > from)
            .map(|m| (format!("{:?}", m.mark), m.start.max(from) - from, m.end.min(e) - from))
            .filter(|(_, a, b)| a < b)
            .collect();
        runs.sort();
        let mut merged: Vec<(String, usize, usize)> = Vec::with_capacity(runs.len());
        for run in runs {
            match merged.last_mut() {
                Some(last) if last.0 == run.0 && run.1 <= last.2 => last.2 = last.2.max(run.2),
                _ => merged.push(run),
            }
        }
        out.push((format!("{:?}", p.block), prefix, line.to_string(), merged));
    }
    out
}

fn serialize_range(doc: &RichDoc, range_start: usize, range_end: usize) -> String {
    join_parts(&serialize_parts(doc, range_start, range_end))
}

/// The written blocks of a range, each with the editor line it starts at.
fn serialize_parts(doc: &RichDoc, range_start: usize, range_end: usize) -> Vec<(BlockKindOut, String, usize)> {
    let paras = doc.edit.paragraphs();
    let marks = doc.edit.marks();
    // The same answers as `embed_on_line` / `checklist_on_line`, without listing every
    // paragraph again for each line (a long page would take quadratic time).
    let pills: Vec<(std::ops::Range<usize>, String)> = doc.edit.pills().map(|(r, id)| (r, id.to_string())).collect();
    let embed_on_line = |i: usize| {
        let p = &paras[i];
        pills.iter().find_map(|(r, id)| (r.start >= p.range.start && r.end <= p.range.end).then(|| parse_embed_pill(id).map(|e| (r.clone(), e))).flatten())
    };
    let checklist_on_line = |i: usize| {
        let p = &paras[i];
        if p.block != Block::Paragraph {
            return None;
        }
        pills.iter().find_map(|(r, id)| (r.start == p.range.start).then(|| parse_check_pill(id).map(|c| (r.clone(), c))).flatten())
    };
    // Spaces at either end of a line do not survive Markdown: they are not written.
    let inline = |a: usize, b: usize| {
        let line = &doc.edit.text[a..b.max(a)];
        let a2 = a + (line.len() - line.trim_start().len());
        let b2 = (a + line.trim_end().len()).max(a2);
        serialize_inline(&doc.edit.text, marks, &doc.link_titles, a2, b2, true)
    };
    let mut blocks_out: Vec<(BlockKindOut, String)> = Vec::new();
    let mut origins: Vec<usize> = Vec::new();
    let mut origin = 0usize;
    let mut list_nums: [usize; 4] = [0; 4];
    let mut list_parent_is_num: [bool; 4] = [false; 4];
    let mut code_run_idx = 0usize;
    let mut i = 0;

    while i < paras.len() {
        origins.resize(blocks_out.len(), origin);
        origin = i;
        let p = &paras[i];
        // Skip paragraphs completely outside requested range.
        if p.range.end < range_start || (p.range.start > range_end && !(p.range.start == range_end && range_start == range_end)) {
            if p.block == Block::Code && (i == 0 || paras[i - 1].block != Block::Code) {
                code_run_idx += 1;
            }
            i += 1;
            continue;
        }
        let s = p.range.start.max(range_start);
        let e = p.range.end.min(range_end);

        // 1. Contiguous Code block.
        if p.block == Block::Code {
            let lang = doc.code_langs.get(code_run_idx).cloned().unwrap_or_default();
            code_run_idx += 1;
            let mut code_lines = Vec::new();
            while i < paras.len() && paras[i].block == Block::Code {
                let cs = paras[i].range.start.max(range_start);
                let ce = paras[i].range.end.min(range_end);
                if cs <= ce && paras[i].range.end >= range_start && paras[i].range.start <= range_end {
                    code_lines.push(&doc.edit.text[cs..ce]);
                }
                i += 1;
            }
            let code = code_lines.join("\n");
            let fence = fence_for(&code);
            blocks_out.push((BlockKindOut::Standalone, format!("{fence}{lang}\n{code}\n{fence}")));
            list_nums = [0; 4];
            continue;
        }

        // 2. Embedded block line (`emb:<id>`).
        if let Some((pill_range, eid)) = embed_on_line(i) {
            if pill_range.start >= range_start && pill_range.end <= range_end {
                if let Some(embed) = doc.embeds.get(&eid) {
                    blocks_out.push((BlockKindOut::Standalone, serialize_embed(embed)));
                }
            }
            list_nums = [0; 4];
            i += 1;
            continue;
        }

        // 3. Checklist item (`chk:<uid>:<0|1>:<depth>`).
        if let Some((pill_range, chk)) = checklist_on_line(i) {
            let depth = chk.depth as usize;
            let indent = list_indent(depth, &list_parent_is_num);
            list_parent_is_num[depth] = false;
            for c in &mut list_nums[depth..] {
                *c = 0;
            }
            let content_s = pill_range.end.max(s);
            let inline = inline(content_s, e.max(content_s));
            let box_mark = if chk.checked { "[x]" } else { "[ ]" };
            let line = if inline.is_empty() {
                format!("{indent}- {box_mark} ")
            } else {
                format!("{indent}- {box_mark} {inline}")
            };
            blocks_out.push((BlockKindOut::List, line));
            i += 1;
            continue;
        }

        match p.block {
            Block::Heading(level) => {
                list_nums = [0; 4];
                let inline = inline(s, e);
                blocks_out.push((
                    BlockKindOut::Standalone,
                    format!("{} {inline}", "#".repeat(level.clamp(1, 6) as usize)),
                ));
                i += 1;
            }
            Block::Rule => {
                list_nums = [0; 4];
                blocks_out.push((BlockKindOut::Standalone, "---".into()));
                i += 1;
            }
            Block::Bullet(lvl) => {
                let depth = (lvl as usize).min(3);
                let indent = list_indent(depth, &list_parent_is_num);
                list_parent_is_num[depth] = false;
                for c in &mut list_nums[depth..] {
                    *c = 0;
                }
                let mut item = inline(s, e);
                i += 1;
                while i < paras.len() && paras[i].soft_break && paras[i].block == Block::Bullet(lvl) {
                    let ns = paras[i].range.start.max(range_start);
                    let ne = paras[i].range.end.min(range_end);
                    let next_inline = inline(ns, ne);
                    item.push_str(&format!("\\\n{indent}  {next_inline}"));
                    i += 1;
                }
                blocks_out.push((BlockKindOut::List, format!("{indent}- {item}")));
            }
            Block::Numbered(lvl) => {
                let depth = (lvl as usize).min(3);
                let indent = list_indent(depth, &list_parent_is_num);
                list_parent_is_num[depth] = true;
                for c in &mut list_nums[depth + 1..] {
                    *c = 0;
                }
                if list_nums[depth] == 0 {
                    let first = &doc.edit.text[p.range.start..p.range.end];
                    list_nums[depth] = doc.list_starts.get(&list_key(depth, first)).map_or(0, |n| n.saturating_sub(1));
                }
                list_nums[depth] += 1;
                let num = list_nums[depth];
                let mut item = inline(s, e);
                i += 1;
                while i < paras.len() && paras[i].soft_break && paras[i].block == Block::Numbered(lvl) {
                    let ns = paras[i].range.start.max(range_start);
                    let ne = paras[i].range.end.min(range_end);
                    let next_inline = inline(ns, ne);
                    item.push_str(&format!("\\\n{indent}   {next_inline}"));
                    i += 1;
                }
                blocks_out.push((BlockKindOut::List, format!("{indent}{num}. {item}")));
            }
            Block::Quote => {
                list_nums = [0; 4];
                let mut qlines = Vec::new();
                while i < paras.len() && paras[i].block == Block::Quote {
                    let qs = paras[i].range.start.max(range_start);
                    let qe = paras[i].range.end.min(range_end);
                    if paras[i].range.end >= range_start && paras[i].range.start <= range_end {
                        let mut content = inline(qs, qe);
                        // `> > x` is a quote inside a quote: the inner `>` stays as written.
                        if content.starts_with("\\>") && !STRICT.with(std::cell::Cell::get) {
                            content.remove(0);
                        }
                        if content.is_empty() {
                            qlines.push(">".into());
                        } else {
                            qlines.push(format!("> {content}"));
                        }
                    }
                    i += 1;
                }
                blocks_out.push((BlockKindOut::Standalone, qlines.join("\n")));
            }
            Block::Paragraph | Block::Code => {
                list_nums = [0; 4];
                let mut segs = vec![inline(s, e)];
                i += 1;
                while i < paras.len()
                    && paras[i].soft_break
                    && paras[i].block == Block::Paragraph
                    && checklist_on_line(i).is_none()
                    && embed_on_line(i).is_none()
                {
                    let ns = paras[i].range.start.max(range_start);
                    let ne = paras[i].range.end.min(range_end);
                    segs.push(inline(ns, ne));
                    i += 1;
                }
                let joined = segs.join("\\\n");
                if !joined.is_empty() {
                    blocks_out.push((BlockKindOut::Standalone, joined));
                }
            }
        }
    }

    origins.resize(blocks_out.len(), origin);
    blocks_out.into_iter().zip(origins).map(|((kind, text), at)| (kind, text, at)).collect()
}

fn join_parts(parts: &[(BlockKindOut, String, usize)]) -> String {
    let mut out = String::new();
    for (idx, (kind, content, _)) in parts.iter().enumerate() {
        if idx > 0 {
            let prev_kind = parts[idx - 1].0;
            if *kind == BlockKindOut::List && prev_kind == BlockKindOut::List {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        out.push_str(content);
    }
    tidy_markdown(&out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKindOut {
    Standalone,
    List,
}

fn list_indent(depth: usize, parent_is_num: &[bool; 4]) -> String {
    let mut spaces = 0usize;
    for level in 0..depth {
        spaces += if parent_is_num[level] { 3 } else { 2 };
    }
    " ".repeat(spaces)
}

fn serialize_embed(embed: &Embed) -> String {
    match embed {
        Embed::Table { rows, align, .. } => serialize_table(rows, align),
        Embed::Image { alt, src, width } => {
            let safe_alt = escape_bracket_label(alt);
            match width {
                Some(w) => format!("![{safe_alt}]({src} \"={w}\")"),
                None => format!("![{safe_alt}]({src})"),
            }
        }
        Embed::File { name, src } => {
            let safe_name = escape_bracket_label(name);
            format!("[{safe_name}]({src})")
        }
        Embed::Callout { kind, body } => {
            let mut lines = vec![format!("> [!{}]", kind.token())];
            if !body.is_empty() {
                for l in body.split('\n') {
                    if l.is_empty() {
                        lines.push(">".into());
                    } else {
                        lines.push(format!("> {l}"));
                    }
                }
            }
            lines.join("\n")
        }
        Embed::Toggle { summary, body, .. } => {
            format!("<details>\n<summary>{summary}</summary>\n\n{body}\n\n</details>") // i18n-ignore: Markdown syntax
        }
        Embed::Mermaid { code } => {
            let fence = fence_for(code);
            format!("{fence}mermaid\n{code}\n{fence}")
        }
        Embed::Artifact { code } => {
            let fence = fence_for(code);
            format!("{fence}html artifact\n{code}\n{fence}") // i18n-ignore: Markdown syntax
        }
        Embed::Raw { markdown } => markdown.clone(),
    }
}

/// A GFM table written exactly like the web editor (`renderTableToMarkdown` of Tiptap):
/// columns padded to their widest cell (at least 3, counted in UTF-16 units like JavaScript),
/// alignment colons outside the dashes, a line break in a cell as `<br>`.
fn serialize_table(rows: &[Vec<String>], align: &[String]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    // The web measures the cell while its line break is still `\<br>`, then drops the `\`.
    let cell = |c: &str| {
        let mut escaped = String::with_capacity(c.len());
        let mut chars = c.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    escaped.push('\\');
                    if let Some(n) = chars.next() {
                        escaped.push(n);
                    }
                }
                '|' => escaped.push_str("\\|"),
                ch => escaped.push(ch),
            }
        }
        let broken = escaped.replace("\r\n", "\n").split('\n').map(str::trim).collect::<Vec<_>>().join("\\<br>");
        broken.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let texts: Vec<Vec<String>> = rows.iter().map(|r| (0..cols).map(|c| cell(r.get(c).map_or("", String::as_str))).collect()).collect();
    let width = |s: &str| s.encode_utf16().count();
    let widths: Vec<usize> = (0..cols).map(|c| texts.iter().map(|r| width(&r[c])).max().unwrap_or(0).max(3)).collect();
    let pad = |s: &str, w: usize| format!("{s}{}", " ".repeat(w.saturating_sub(width(s))));
    let line = |r: &Vec<String>| format!("| {} |", r.iter().enumerate().map(|(c, t)| pad(t, widths[c])).collect::<Vec<_>>().join(" | "));
    let mut lines = vec![line(&texts[0])];
    let divider: Vec<String> = widths
        .iter()
        .enumerate()
        .map(|(c, &w)| {
            let dashes = "-".repeat(w.max(3));
            match align.get(c).map(String::as_str) {
                Some("left") => format!(":{dashes}"),
                Some("right") => format!("{dashes}:"),
                Some("center") => format!(":{dashes}:"),
                _ => dashes,
            }
        })
        .collect();
    lines.push(format!("| {} |", divider.join(" | ")));
    lines.extend(texts[1..].iter().map(line));
    lines.join("\n").replace("\\<br>", "<br>")
}

fn escape_bracket_label(label: &str) -> String {
    label
        .chars()
        .flat_map(|c| match c {
            '[' | ']' | '\\' => vec!['\\', c],
            '\n' | '\r' => vec![' '],
            c => vec![c],
        })
        .collect()
}

/// Serializes inline marks over `text[start..end]` to clean Markdown.
fn serialize_inline(text: &str, marks: &[MarkRange], titles: &HashMap<String, String>, start: usize, end: usize, escape_line_start: bool) -> String {
    if start >= end {
        return String::new();
    }
    let relevant: Vec<&MarkRange> = marks
        .iter()
        .filter(|m| m.start < end && m.end > start && !matches!(m.mark, Mark::Pill(_)))
        .collect();
    if relevant.is_empty() {
        return escape_plain_text(&text[start..end], escape_line_start);
    }

    // Collect sorted unique boundary offsets inside `start..=end`.
    let mut points = vec![start, end];
    for m in &relevant {
        points.push(m.start.max(start));
        points.push(m.end.min(end));
    }
    points.sort_unstable();
    points.dedup();

    #[derive(Clone, PartialEq, Eq)]
    enum ActiveTag {
        Link(String, Option<String>),
        Bold,
        Italic,
        Strike,
        Highlight,
    }

    impl ActiveTag {
        fn open(&self) -> &'static str {
            match self {
                Self::Link(..) => "[",
                Self::Bold => "**",
                Self::Italic => "*",
                Self::Strike => "~~",
                Self::Highlight => "==",
            }
        }
        fn close(&self, out: &mut String, opened_at: usize) {
            match self {
                Self::Link(url, title) => {
                    if title.is_none() && out.get(opened_at + 1..) == Some(url.as_str()) && is_bare_url(url) {
                        out.remove(opened_at);
                        return;
                    }
                    out.push_str("](");
                    if url.contains(|c: char| c.is_whitespace() || "()<>".contains(c)) {
                        out.push('<');
                        out.push_str(url);
                        out.push('>');
                    } else {
                        out.push_str(url);
                    }
                    if let Some(title) = title {
                        out.push_str(" \"");
                        out.push_str(&title.replace('"', "\\\""));
                        out.push('"');
                    }
                    out.push(')');
                }
                Self::Bold => out.push_str("**"),
                Self::Italic => out.push('*'),
                Self::Strike => out.push_str("~~"),
                Self::Highlight => out.push_str("=="),
            }
        }
    }

    let mut out = String::new();
    let mut open_stack: Vec<ActiveTag> = Vec::new();
    let mut open_at: Vec<usize> = Vec::new();

    for win in points.windows(2) {
        let (a, b) = (win[0], win[1]);
        if a >= b {
            continue;
        }
        let mut want: Vec<ActiveTag> = Vec::new();
        if let Some((url, m)) = relevant.iter().find_map(|m| (m.start <= a && b <= m.end).then(|| m.mark.link_url().map(|u| (u, m))).flatten()) {
            let title = titles.get(&title_key(url, &text[m.start..m.end])).cloned();
            want.push(ActiveTag::Link(url.to_string(), title));
        }
        if relevant.iter().any(|m| m.start <= a && b <= m.end && m.mark == Mark::Bold) {
            want.push(ActiveTag::Bold);
        }
        if relevant.iter().any(|m| m.start <= a && b <= m.end && m.mark == Mark::Italic) {
            want.push(ActiveTag::Italic);
        }
        if relevant.iter().any(|m| m.start <= a && b <= m.end && m.mark == Mark::Strike) {
            want.push(ActiveTag::Strike);
        }
        if relevant.iter().any(|m| m.start <= a && b <= m.end && matches!(m.mark, Mark::Color(_))) {
            want.push(ActiveTag::Highlight);
        }
        let is_code = relevant.iter().any(|m| m.start <= a && b <= m.end && m.mark == Mark::Code);

        // Close tags that differ from common prefix.
        let common = open_stack
            .iter()
            .zip(want.iter())
            .take_while(|(x, y)| x == y)
            .count();
        while open_stack.len() > common {
            if let (Some(tag), Some(at)) = (open_stack.pop(), open_at.pop()) {
                tag.close(&mut out, at);
            }
        }
        // Open newly entered tags.
        for tag in &want[common..] {
            open_at.push(out.len());
            out.push_str(tag.open());
            open_stack.push(tag.clone());
        }

        let slice = &text[a..b];
        if is_code {
            out.push_str(&format_inline_code(slice));
        } else {
            let is_link = open_stack.iter().any(|t| matches!(t, ActiveTag::Link(..)));
            let escaped = escape_plain_text(slice, escape_line_start && a == start);
            if is_link {
                out.push_str(&escaped.replace(']', "\\]"));
            } else {
                out.push_str(&escaped);
            }
        }
    }

    while let (Some(tag), Some(at)) = (open_stack.pop(), open_at.pop()) {
        tag.close(&mut out, at);
    }
    out
}

fn format_inline_code(code: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for b in code.bytes() {
        if b == b'`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let delim = "`".repeat(max_run + 1);
    let pad = code.starts_with('`') || code.ends_with('`') || (code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty());
    if pad {
        format!("{delim} {code} {delim}")
    } else {
        format!("{delim}{code}{delim}")
    }
}

thread_local! {
    /// Set while serializing in strict mode: every ASCII punctuation character is escaped.
    static STRICT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Escapes plain text only where a character would otherwise change meaning, exactly like the
/// web editor's `escapeText` (`apps/web/src/wiki/editor/escape.ts`): `snake_case`, `a < b`,
/// `AT&T` and `[intern]` stay as typed. [`serialize_markdown`] checks the result by parsing it
/// again and falls back to escaping every special character when this is not enough.
fn escape_plain_text(s: &str, line_start: bool) -> String {
    if !STRICT.with(std::cell::Cell::get) {
        return escape_minimal(s, line_start);
    }
    {
        let mut out = String::with_capacity(s.len() * 2);
        for c in s.chars() {
            if c.is_ascii_punctuation() {
                out.push('\\');
            }
            out.push(c);
        }
        out
    }
}

fn escape_minimal(s: &str, line_start: bool) -> String {
    let chars: Vec<char> = s.chars().collect();
    let space = |c: Option<char>| c.is_some_and(char::is_whitespace);
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let punct = |c: Option<char>| c.is_some_and(|c| c.is_ascii_punctuation());
    let mut out = String::with_capacity(s.len() + 8);
    let mut open_bracket = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        match c {
            '\\' => out.push_str(if punct(next) || next.is_none() { "\\\\" } else { "\\" }),
            '`' => out.push_str("\\`"),
            '*' => out.push_str(if space(prev) && space(next) { "*" } else { "\\*" }),
            '_' => out.push_str(if (word(prev) && word(next)) || (space(prev) && space(next)) { "_" } else { "\\_" }),
            '~' => out.push_str(if space(prev) && space(next) { "~" } else { "\\~" }),
            '=' => {
                let edge = i == 0 || i == chars.len() - 1;
                out.push_str(if edge || next == Some('=') || prev == Some('=') { "\\=" } else { "=" });
            }
            '[' => {
                let close = chars[i + 1..].iter().position(|&x| x == ']').map(|p| p + i + 1);
                let after = close.and_then(|c| chars.get(c + 1).copied());
                let task = line_start && i == 0 && {
                    let t: String = chars.iter().take(4).collect();
                    let boxed = |inner: &str| t.strip_prefix(inner).is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace));
                    boxed("[]") || boxed("[ ]") || boxed("[x]") || boxed("[X]")
                };
                if task || (close.is_some() && matches!(after, Some('(' | '[' | ':'))) {
                    open_bracket += 1;
                    out.push_str("\\[");
                } else {
                    out.push('[');
                }
            }
            ']' => {
                if open_bracket > 0 {
                    open_bracket -= 1;
                    out.push_str("\\]");
                } else {
                    out.push(']');
                }
            }
            '<' => {
                let rest: String = chars[i..].iter().collect();
                if next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')) && !is_inline_html_tag(&rest) {
                    out.push_str("&lt;");
                } else {
                    out.push('<');
                }
            }
            '&' => {
                let rest: String = chars[i..chars.len().min(i + 12)].iter().collect();
                out.push_str(if decode_entity(&rest).is_some() { "&amp;" } else { "&" });
            }
            c => out.push(c),
        }
    }
    if line_start { escape_line_start(&out) } else { out }
}

/// `<kbd>`, `</sub>`, `<br/>`: inline HTML a person or agent wrote, kept as written (the web
/// editor keeps it as a raw inline node).
fn is_inline_html_tag(s: &str) -> bool {
    let Some(body) = s.strip_prefix('<') else { return false };
    let body = body.strip_prefix('/').unwrap_or(body);
    let name_len = body.chars().take_while(|c| c.is_ascii_alphanumeric()).count();
    if name_len == 0 || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return false;
    }
    let tag = body[..name_len].to_ascii_lowercase();
    let known = matches!(
        tag.as_str(),
        "kbd" | "sub" | "sup" | "b" | "i" | "u" | "s" | "em" | "strong" | "small" | "mark" | "ins" | "del" | "abbr" | "span" | "br" | "code" | "a" | "img" | "q" | "cite" | "var" | "samp" | "time"
    );
    let rest = &body[name_len..];
    known && rest.find('>').is_some_and(|end| !rest[..end].contains('<') && (end == 0 || rest[..end].starts_with([' ', '/'])))
}

/// What only matters at the start of a line (block syntax), as in `escapeLineStart`.
fn escape_line_start(text: &str) -> String {
    let indent = text.len() - text.trim_start_matches(' ').len();
    if indent > 3 {
        return text.to_string();
    }
    let (pad, body) = text.split_at(indent);
    // Thematic break or setext underline: `---`, `* * *`, `___`, `===`.
    if let Some(first) = body.chars().next().filter(|c| matches!(c, '-' | '*' | '_' | '=')) {
        let marks = body.chars().filter(|&c| c == first).count();
        if marks >= 3 && body.chars().all(|c| c == first || c == ' ') {
            return format!("{pad}\\{body}");
        }
    }
    let at_end_or_space = |r: &str| r.is_empty() || r.starts_with(char::is_whitespace);
    let mut body = body.to_string();
    let hashes = body.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && at_end_or_space(&body[hashes..]) {
        body.insert(0, '\\');
    }
    if body.starts_with(['>', '+', '-']) && at_end_or_space(&body[1..]) {
        body.insert(0, '\\');
    }
    if body.starts_with('>') {
        body.insert(0, '\\');
    }
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && body[digits..].starts_with(['.', ')']) && at_end_or_space(&body[digits + 1..]) {
        body.insert(digits, '\\');
    }
    format!("{pad}{body}")
}

/// A web link whose text is its address is written as the bare address (`bareUrl` on the web).
fn is_bare_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let bad = |c: char| c.is_whitespace() || "<>()[]`".contains(c);
    !rest.is_empty()
        && !rest.chars().any(bad)
        && !url.ends_with(|c: char| ".,;:!?'\"*_~".contains(c))
        && escape_minimal(url, false) == url
}

// ── Rich HTML & Markdown Paste Detection ─────────────────────────────────────────────────────

fn looks_like_markdown(text: &str) -> bool {
    let mut signals = 0usize;
    for line in text.lines().take(60) {
        let t = line.trim();
        if parse_heading(t).is_some()
            || super::model::fence_marker(line).is_some()
            || is_table_divider(t)
            || t.starts_with("> ")
            || t.starts_with("- [ ] ")
            || t.starts_with("- [x] ")
            || t.starts_with("- [X] ")
            || t.starts_with("- ")
            || t.starts_with("1. ")
        {
            signals += 2;
        }
        if t.contains("**") || t.contains("~~") || t.contains("==") || (t.contains("](") && t.contains('[')) || t.contains('`') {
            signals += 1;
        }
        if signals >= 2 {
            return true;
        }
    }
    false
}

fn html_has_rich_structure(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    [
        "<h1", "<h2", "<h3", "<h4", "<strong", "<b ", "<b>", "<em", "<i ", "<i>", "<s ", "<s>",
        "<del", "<code", "<pre", "<a ", "<ul", "<ol", "<li", "<blockquote", "<table", "<mark",
        "<hr", "font-weight", "font-style", "line-through",
    ]
    .iter()
    .any(|tok| lower.contains(tok))
}

/// Converts pasted browser/app HTML (including `<table>`, `<mark>`, headings, lists, links,
/// bold/italic/strike/code, `<pre>`, `<blockquote>`, `<hr>`) into clean Wiki Markdown so it
/// pastes with full native fidelity (including editable tables & highlights!).
pub fn html_to_markdown(html: &str) -> String {
    let mut out = String::new();
    let mut in_skip = 0usize;
    let mut in_pre = false;
    let mut list_stack: Vec<(bool, usize)> = Vec::new(); // (is_ordered, counter)
    let mut link_stack: Vec<String> = Vec::new();
    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell: Option<String> = None;

    let mut rest = html;
    while !rest.is_empty() {
        if let Some(lt) = rest.find('<') {
            let chunk = &rest[..lt];
            if in_skip == 0 && !chunk.is_empty() {
                let decoded = decode_html_entities(chunk);
                let text = if in_pre { decoded } else { collapse_html_ws(&decoded) };
                if let Some(cell) = &mut cur_cell {
                    cell.push_str(&text);
                } else {
                    out.push_str(&text);
                }
            }
            let after_lt = &rest[lt + 1..];
            let Some(gt) = after_lt.find('>') else { break };
            let raw_tag = after_lt[..gt].trim();
            rest = &after_lt[gt + 1..];

            if raw_tag.starts_with("!--") || raw_tag.starts_with('!') || raw_tag.starts_with('?') {
                continue;
            }
            let closing = raw_tag.starts_with('/');
            let body = raw_tag.trim_start_matches('/').trim_end_matches('/').trim();
            let (name, attrs) = body
                .find(|c: char| c.is_ascii_whitespace())
                .map_or((body, ""), |idx| (&body[..idx], &body[idx..]));
            let tag = name.to_ascii_lowercase();

            if matches!(tag.as_str(), "script" | "style" | "head" | "meta" | "title") {
                if closing {
                    in_skip = in_skip.saturating_sub(1);
                } else if !raw_tag.ends_with('/') && tag != "meta" {
                    in_skip += 1;
                }
                continue;
            }
            if in_skip > 0 {
                continue;
            }

            let in_cell = cur_cell.is_some();
            let target = cur_cell.as_mut().unwrap_or(&mut out);
            match (tag.as_str(), closing) {
                ("table", false) => {
                    in_table = true;
                    table_rows.clear();
                }
                ("table", true) => {
                    if in_table && !table_rows.is_empty() {
                        let embed = Embed::Table {
                            rows: std::mem::take(&mut table_rows),
                            has_header: true,
                            align: Vec::new(),
                        };
                        out.push_str("\n\n");
                        out.push_str(&serialize_embed(&embed));
                        out.push_str("\n\n");
                    }
                    in_table = false;
                }
                ("tr", false) if in_table => cur_row.clear(),
                ("tr", true) if in_table => {
                    if !cur_row.is_empty() {
                        table_rows.push(std::mem::take(&mut cur_row));
                    }
                }
                ("td" | "th", false) if in_table => cur_cell = Some(String::new()),
                ("td" | "th", true) if in_table => {
                    if let Some(cell) = cur_cell.take() {
                        cur_row.push(cell.trim().to_string());
                    }
                }
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) if !in_table => {
                    let level = tag.as_bytes()[1].saturating_sub(b'0') as usize;
                    target.push_str("\n\n");
                    target.push_str(&"#".repeat(level));
                    target.push(' ');
                }
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) if !in_table => target.push_str("\n\n"),
                ("p" | "div", false) if !in_table && list_stack.is_empty() => {
                    if !target.is_empty() && !target.ends_with("\n\n") {
                        target.push_str("\n\n");
                    }
                }
                ("p" | "div", true) if !in_table && list_stack.is_empty() => target.push_str("\n\n"),
                ("br", _) => {
                    if in_cell {
                        target.push('\n');
                    } else {
                        target.push_str("\\\n");
                    }
                }
                ("hr", _) if !in_table => target.push_str("\n\n---\n\n"),
                ("strong" | "b", false) => target.push_str("**"),
                ("strong" | "b", true) => target.push_str("**"),
                ("em" | "i", false) => target.push('*'),
                ("em" | "i", true) => target.push('*'),
                ("s" | "del" | "strike", false) => target.push_str("~~"),
                ("s" | "del" | "strike", true) => target.push_str("~~"),
                ("mark", false) => target.push_str("=="),
                ("mark", true) => target.push_str("=="),
                ("pre", false) => {
                    in_pre = true;
                    target.push_str("\n\n```\n");
                }
                ("pre", true) => {
                    in_pre = false;
                    if !target.ends_with('\n') {
                        target.push('\n');
                    }
                    target.push_str("```\n\n");
                }
                ("code", false) if !in_pre => target.push('`'),
                ("code", true) if !in_pre => target.push('`'),
                ("blockquote", false) if !in_table => target.push_str("\n\n> "),
                ("blockquote", true) if !in_table => target.push_str("\n\n"),
                ("ul", false) => {
                    if list_stack.is_empty() {
                        target.push_str("\n\n");
                    }
                    list_stack.push((false, 0));
                }
                ("ol", false) => {
                    if list_stack.is_empty() {
                        target.push_str("\n\n");
                    }
                    list_stack.push((true, 0));
                }
                ("ul" | "ol", true) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        target.push_str("\n\n");
                    }
                }
                ("li", false) => {
                    if !target.is_empty() && !target.ends_with('\n') {
                        target.push('\n');
                    }
                    let depth = list_stack.len().saturating_sub(1);
                    let indent = "  ".repeat(depth);
                    if let Some((ordered, count)) = list_stack.last_mut() {
                        if *ordered {
                            *count += 1;
                            target.push_str(&format!("{indent}{count}. "));
                        } else {
                            target.push_str(&format!("{indent}- "));
                        }
                    } else {
                        target.push_str("- ");
                    }
                }
                ("li", true) => {
                    if !target.ends_with('\n') {
                        target.push('\n');
                    }
                }
                ("a", false) => {
                    if let Some(href) = extract_html_attr(attrs, "href").filter(|u| is_safe_url(u)) {
                        target.push('[');
                        link_stack.push(href);
                    }
                }
                ("a", true) => {
                    if let Some(href) = link_stack.pop() {
                        target.push_str(&format!("]({href})"));
                    }
                }
                _ => {}
            }
        } else {
            if in_skip == 0 {
                let decoded = decode_html_entities(rest);
                let text = if in_pre { decoded } else { collapse_html_ws(&decoded) };
                if let Some(cell) = &mut cur_cell {
                    cell.push_str(&text);
                } else {
                    out.push_str(&text);
                }
            }
            break;
        }
    }
    tidy_markdown(&out)
}

fn collapse_html_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    input
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&amp;", "&")
}

fn extract_html_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let needle = format!("{name}=");
    let at = lower.find(&needle)?;
    let rest = attrs[at + needle.len()..].trim_start();
    if let Some(q) = rest.chars().next().filter(|&c| c == '"' || c == '\'') {
        let inner = &rest[1..];
        let end = inner.find(q)?;
        Some(decode_html_entities(&inner[..end]))
    } else {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        Some(decode_html_entities(&rest[..end]))
    }
}

fn is_safe_url(url: &str) -> bool {
    let t = url.trim().to_ascii_lowercase();
    t.starts_with("https://")
        || t.starts_with("http://")
        || t.starts_with("mailto:")
        || t.starts_with('/')
        || t.starts_with('#')
}

// ── Unit Tests ───────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(md: &str) -> String {
        let mut doc = RichDoc::from_markdown(md);
        doc.mark_dirty();
        doc.to_markdown()
    }

    #[test]
    fn untouched_document_preserves_exact_server_bytes() {
        let raw = "  # Weird   Spacing\n\n\nTrailing space  \n";
        let doc = RichDoc::from_markdown(raw);
        assert!(!doc.dirty);
        assert_eq!(doc.to_markdown(), raw);
    }

    #[test]
    fn round_trips_every_block_and_inline_mark() {
        let md = "\
# Hauptüberschrift

## Abschnitt Zwei

### Unterabschnitt

Ein **fetter** Satz mit *kursiv*, ~~gestrichen~~, `inline_code`, ==markiert== und [internem Link](/wiki/onboarding) sowie **[fetter Link](https://example.com)**.

Sonderzeichen bleiben sauber: snake_case, a < b und AT&T.

Zeile eins\\
Zeile zwei mit weichem Umbruch.

- Punkt eins
  - Unterpunkt mit **Fett**
- Punkt zwei

1. Schritt eins
   - Unterliste im nummerierten Punkt
2. Schritt zwei

- [x] Migration geprüft
  - [ ] Unteraufgabe offen
- [ ] Monitoring aktiv

> Ein Zitat mit *Hervorhebung*.

> [!NOTE]
> Wichtiger Hinweis im Kasten.

> [!WARNING]
> Vorsicht vor Freitags-Deployments.

<details>
<summary>Technische Details aufklappen</summary>

Hier stehen ausführliche Hinweise.

</details>

```rust
fn main() {
    println!(\"Hallo\");
}
```

````md
```
verschachtelt
```
````

```mermaid
graph LR
  A[Start] --> B[Ziel]
```

```html artifact
<div>Hallo</div>
```

| Dienst | Status | Notiz |
| --- | --- | --- |
| API | aktiv | REST \\| SSE |
| DB | aktiv | Zeile 1<br>Zeile 2 |

![Architektur](/api/v1/files/img-1 \"=480\")

[Lastenheft.pdf](/api/v1/files/doc-2)

---";

        let out1 = round_trip(md);
        let out2 = round_trip(&out1);
        assert_eq!(out1, out2, "second round-trip must be completely stable (idempotent)");
        assert!(out1.contains("# Hauptüberschrift"));
        assert!(out1.contains("**fetter**"));
        assert!(out1.contains("*kursiv*"));
        assert!(out1.contains("~~gestrichen~~"));
        assert!(out1.contains("`inline_code`"));
        assert!(out1.contains("==markiert=="));
        assert!(out1.contains("[internem Link](/wiki/onboarding)"));
        assert!(out1.contains("snake_case, a < b und AT&T"));
        assert!(out1.contains("Zeile eins\\\nZeile zwei"));
        assert!(out1.contains("- [x] Migration geprüft"));
        assert!(out1.contains("  - [ ] Unteraufgabe offen"));
        assert!(out1.contains("> [!NOTE]\n> Wichtiger Hinweis im Kasten."));
        assert!(out1.contains("> [!WARNING]\n> Vorsicht vor Freitags-Deployments."));
        assert!(out1.contains("<details>\n<summary>Technische Details aufklappen</summary>"));
        assert!(out1.contains("```rust\nfn main()"));
        assert!(out1.contains("````md\n```\nverschachtelt\n```\n````"));
        assert!(out1.contains("```mermaid\ngraph LR"));
        assert!(out1.contains("```html artifact\n<div>Hallo</div>\n```"));
        assert!(out1.contains("REST \\| SSE"));
        assert!(out1.contains("Zeile 1<br>Zeile 2"));
        assert!(out1.contains("![Architektur](/api/v1/files/img-1 \"=480\")"));
        assert!(out1.contains("[Lastenheft.pdf](/api/v1/files/doc-2)"));
        assert!(out1.contains("\n---"));
    }

    #[test]
    fn preserves_unseen_constructs_verbatim() {
        let md = "\
---
title: Release-Plan
owner: toni
---

Ein normaler Absatz mit Fußnote[^1].

<div class=\"custom-callout\">Roh-HTML bleibt erhalten</div>

[^1]: Die Fußnote bleibt unverändert.";

        let out = round_trip(md);
        assert!(out.contains("title: Release-Plan\nowner: toni"));
        assert!(out.contains("<div class=\"custom-callout\">Roh-HTML bleibt erhalten</div>"));
        assert!(out.contains("[^1]: Die Fußnote bleibt unverändert."));
        assert_eq!(round_trip(&out), out);
    }

    #[test]
    fn live_markdown_input_rules_and_undo() {
        let mut doc = RichDoc::from_markdown("");
        doc.edit.insert("## ");
        assert!(doc.apply_input_rules());
        assert_eq!(doc.edit.active_block(), Block::Heading(2));
        assert_eq!(doc.edit.text, "");
        doc.edit.insert("Kapitel");
        doc.mark_dirty();
        assert_eq!(doc.to_markdown(), "## Kapitel");

        // Undo reverts back cleanly.
        doc.edit.undo();
        assert_eq!(doc.edit.text, "");

        // Inline bold shortcut `**Wort**`
        let mut doc2 = RichDoc::from_markdown("");
        doc2.edit.insert("Hallo **Wort**");
        assert!(doc2.apply_input_rules());
        assert_eq!(doc2.edit.text, "Hallo Wort");
        doc2.mark_dirty();
        assert_eq!(doc2.to_markdown(), "Hallo **Wort**");

        // Checklist shortcut `- [ ] ` and toggle + undo
        let mut doc3 = RichDoc::from_markdown("");
        doc3.edit.insert("- [ ] ");
        assert!(doc3.apply_input_rules());
        doc3.edit.insert("Erledigen");
        doc3.mark_dirty();
        assert_eq!(doc3.to_markdown(), "- [ ] Erledigen");
        let pid = doc3.edit.pills().next().unwrap().1.to_string();
        assert!(doc3.toggle_check_pill(&pid));
        assert_eq!(doc3.to_markdown(), "- [x] Erledigen");
        doc3.edit.undo();
        assert_eq!(doc3.to_markdown(), "- [ ] Erledigen");
    }

    #[test]
    fn rich_html_paste_preserves_formatting_and_tables() {
        let html = "<h2>Bericht</h2><p>Das ist <strong>wichtig</strong>, <em>kursiv</em>, <mark>markiert</mark> und <a href=\"https://zack.example\">ein Link</a>.</p><table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
        let clip = ClipboardContent::new("Bericht\nDas ist wichtig").with_html(html);
        let mut doc = RichDoc::from_markdown("");
        assert!(doc.paste_clipboard(&clip));
        let md = doc.to_markdown();
        assert!(md.contains("## Bericht"), "{md}");
        assert!(md.contains("**wichtig**"), "{md}");
        assert!(md.contains("*kursiv*"), "{md}");
        assert!(md.contains("==markiert=="), "{md}");
        assert!(md.contains("[ein Link](https://zack.example)"), "{md}");
        assert!(md.contains("| A   | B   |\n| --- | --- |\n| 1   | 2   |"), "{md}");
    }

    #[test]
    fn pasting_url_over_selection_creates_link() {
        let mut doc = RichDoc::from_markdown("Siehe Handbuch hier");
        let start = doc.edit.text.find("Handbuch").unwrap();
        doc.edit.set_selection(start, start + "Handbuch".len());
        let clip = ClipboardContent::new("https://zack.example/docs");
        assert!(doc.paste_clipboard(&clip));
        assert_eq!(doc.to_markdown(), "Siehe [Handbuch](https://zack.example/docs) hier");
    }

    #[test]
    fn remote_sse_update_preserves_caret_when_agent_inserts_above() {
        let initial = "## Abschnitt\n\nHier schreibe ich gerade weiter.";
        let mut doc = RichDoc::from_markdown(initial);
        let caret = doc.edit.text.find("gerade").unwrap();
        doc.edit.set_caret(caret);
        let updated = "## Abschnitt\n\nEin Agent hat oben einen neuen Absatz eingefügt.\n\nHier schreibe ich gerade weiter.";
        doc.apply_remote(updated);
        let after = &doc.edit.text[doc.edit.focus..];
        assert!(after.starts_with("gerade"), "caret should stay right before 'gerade', got: {after:?}");
    }

    #[test]
    fn handles_10000_word_document_fast() {
        let para = "Im täglichen Betrieb sammeln sich technische Entscheidungen, Prozessbeschreibungen und Architekturhinweise an vielen Stellen gleichzeitig an. ";
        let section = format!("## Kapitel\n\n{}\n\n", para.repeat(5));
        let large = section.repeat(110); // ~10,000+ words
        let t0 = std::time::Instant::now();
        let mut doc = RichDoc::from_markdown(&large);
        let parse_ms = t0.elapsed().as_millis();
        assert!(doc.headings().len() == 110);
        doc.edit.set_caret(20);
        doc.edit.insert("neu ");
        doc.mark_dirty();
        let t1 = std::time::Instant::now();
        let out = doc.to_markdown();
        let ser_ms = t1.elapsed().as_millis();
        assert!(out.contains("neu "));
        assert!(parse_ms < 500 && ser_ms < 500, "parse={parse_ms}ms ser={ser_ms}ms");
    }

    #[test]
    fn inserting_two_embeds_at_same_offset_keeps_both() {
        let mut doc = RichDoc::from_markdown("");
        doc.edit.set_caret(0);
        doc.insert_embed(
            Embed::Image { alt: "a.png".into(), src: "/api/v1/files/f1".into(), width: None },
            None,
        );
        doc.edit.set_caret(0);
        doc.insert_embed(
            Embed::File { name: "b.toml".into(), src: "/api/v1/files/f2".into() },
            None,
        );
        let md = doc.to_markdown();
        assert!(md.contains("![a.png](/api/v1/files/f1)"), "first embed missing: {md}");
        assert!(md.contains("[b.toml](/api/v1/files/f2)"), "second embed missing: {md}");
    }
}

#[cfg(test)]
mod write_back_tests {
    use super::*;

    /// The web's `markdown.test.ts` "an edit rewrites only the blocks it touched".
    const AGENT: &str = "Titel\n=====\n\nSiehe [die Regeln][regeln] und [Ablauf][].\n\n* eins\n* zwei\n\nMittlerer Absatz.\n\n[regeln]: /wiki/regeln\n[ablauf]: /wiki/ablauf";

    fn fresh(md: &str) -> String {
        serialize_markdown(&parse_markdown(md))
    }

    #[test]
    fn keeps_untouched_blocks_and_reference_definitions_as_written() {
        let edited = fresh(&AGENT.replace("Mittlerer Absatz.", "Geändert."));
        let stored = write_back(AGENT, &edited).unwrap();
        assert_eq!(stored, AGENT.replace("Mittlerer Absatz.", "Geändert."));
        assert_eq!(fresh(&stored), edited);
    }

    #[test]
    fn an_unchanged_document_is_stored_as_it_was() {
        assert_eq!(write_back(AGENT, &fresh(AGENT)).as_deref(), Some(AGENT));
        assert_eq!(canonical(AGENT), fresh(AGENT));
    }

    #[test]
    fn drops_a_deleted_block_and_nothing_else() {
        let stored = write_back(AGENT, &fresh(&AGENT.replace("* eins\n* zwei\n\n", ""))).unwrap();
        assert!(!stored.contains("eins"), "{stored}");
        assert!(stored.contains("[regeln]: /wiki/regeln"), "{stored}");
        assert!(stored.starts_with("Titel\n====="), "{stored}");
    }

    #[test]
    fn an_added_block_at_the_end_keeps_the_rest() {
        let edited = fresh(&format!("{AGENT}\n\nNeu am Ende."));
        let stored = write_back(AGENT, &edited).unwrap();
        assert!(stored.starts_with("Titel\n=====\n\nSiehe [die Regeln][regeln]"), "{stored}");
        assert!(stored.contains("* eins\n* zwei"), "{stored}");
        assert_eq!(fresh(&stored), edited);
    }

    #[test]
    fn writes_everything_fresh_when_the_result_would_read_differently() {
        let edited = fresh("a\n\n\n\n\nb");
        assert_eq!(fresh(&write_back("a\n\n\n\n\nb", &edited).unwrap()), edited);
        // A table edit is never hidden behind an unchanged neighbour.
        let table = "Vorher\n\n|a|b|\n|-|-|\n|1|2|\n\nNachher";
        let edited = fresh(&table.replace("|1|2|", "|1|3|"));
        let stored = write_back(table, &edited).unwrap();
        assert!(stored.contains('3'), "{stored}");
        assert_eq!(fresh(&stored), edited);
    }
}

#[cfg(test)]
mod safe_links {
    use super::*;

    #[test]
    fn only_workspace_images_load_and_only_safe_links_open() {
        assert!(attachment_src("/api/v1/files/a1-b_2"));
        assert!(!attachment_src("https://example.com/y.png"));
        assert!(!attachment_src("/api/v1/files/a1?x=1"));
        assert!(!attachment_src("/api/v1/files/"));
        // one validated segment, whatever the address tries.
        assert_eq!(file_id("/api/v1/files/a1-b_2?download=1#x"), Some("a1-b_2"));
        for bad in [
            "/api/v1/files/../users/me",
            "/api/v1/files/..",
            "/api/v1/files/a/b",
            "/api/v1/files/a%2Fb",
            "/api/v1/files/%2e%2e",
            "/api/v1/files/a\\b",
            "/api/v1/files/https://example.com/x",
            "/api/v1/files//example.com/x",
            "https://example.com/api/v1/files/a1",
            "/api/v1/files/",
        ] {
            assert_eq!(file_id(bad), None, "{bad}");
            assert!(!attachment_src(bad), "{bad}");
        }
        for ok in ["https://example.com", "HTTP://x", "mailto:a@b.example", "tel:+49", "/wiki/onboarding", "#teil", "seite"] {
            assert!(allowed_href(ok), "{ok}");
        }
        for bad in ["javascript:alert(1)", "java\nscript:alert(1)", " JavaScript:x", "data:text/html,x", "file:///etc/passwd"] {
            assert!(!allowed_href(bad), "{bad}");
        }
    }
}

/// The same fixtures as the web editor's `apps/web/src/wiki/markdown.test.ts`: both apps must
/// store the same Markdown for the same content, byte for byte.
#[cfg(test)]
mod parity {
    use super::*;

    fn round_trip(md: &str) -> String {
        let mut doc = RichDoc::from_markdown(md);
        doc.mark_dirty();
        doc.to_markdown()
    }

    const CANONICAL: &[(&str, &str)] = &[
        ("paragraph", "Ein Absatz mit Umlauten: Größe, Maß, Übergabe."),
        ("headings", "# Eins\n\n## Zwei\n\n### Drei\n\n#### Vier\n\n##### Fünf\n\n###### Sechs"),
        ("marks", "**fett**, *kursiv*, ~~durchgestrichen~~, `code`, ==markiert== und ***fett kursiv***"),
        ("nestedMarks", "**fett mit *kursiv* darin** und [**fetter** Link](https://example.com)"),
        (
            "links",
            "[Seite](/wiki/onboarding), [Projekt](/projekte/atlas), [Z-12 Login reparieren](/?t=12) und https://example.com/pfad_mit_unterstrich",
        ),
        ("linkTitle", "[Link](https://example.com \"Mit Titel\")"),
        ("person", "Frag @mara oder @agent-mara."),
        ("hardBreak", "Zeile eins\\\nZeile zwei"),
        ("bullets", "- eins\n- zwei\n  - zwei a\n    - zwei a i\n- drei"),
        ("ordered", "1. eins\n2. zwei\n   1. zwei a\n3. drei"),
        ("orderedStart", "3. drei\n4. vier"),
        ("tasks", "- [ ] offen\n- [x] erledigt\n  - [ ] Teilaufgabe"),
        ("quote", "> Zitat mit **fett**\n>\n> > verschachtelt"),
        (
            "callouts",
            "> [!NOTE]\n> Hinweis\n\n> [!TIP]\n> Tipp\n\n> [!IMPORTANT]\n> Wichtig\n\n> [!WARNING]\n> Warnung mit **fett**\n>\n> - und Liste\n\n> [!CAUTION]\n> Achtung",
        ),
        ("details", "<details>\n<summary>Mehr *dazu*</summary>\n\nInhalt mit **fett**\n\n- Punkt\n\n</details>"),
        (
            "nestedDetails",
            "<details>\n<summary>Außen</summary>\n\n<details>\n<summary>Innen</summary>\n\nTief\n\n</details>\n\n</details>",
        ),
        ("code", "```ts\nconst answer = 2 * 21; // a_b <tag> & `tick`\n```"),
        ("codeNoLanguage", "```\nplain\n```"),
        ("longFence", "````md\n```js\nx\n```\n````"),
        ("mermaid", "```mermaid\ngraph TD\n  A[Start] --> B{Fertig?}\n```"),
        ("artifact", "```html artifact\n<button onclick=\"alert(1)\">*nicht* fett</button>\n```"),
        (
            "table",
            "| Werkzeug | Wer  | Notiz                  |\n| -------- | ---- | ---------------------- |\n| Zack     | alle | Aufgaben \\| Wiki       |\n| Figma    | Ana  | erste<br>zweite Zeile |",
        ),
        ("image", "![Büroplan](/api/v1/files/0b7c2a8e-1111-4c4c-9999-123456789abc)"),
        ("imageWidth", "![Architektur](/api/v1/files/abc \"=480\")"),
        ("imageNoCaption", "![](/api/v1/files/abc)"),
        ("rule", "Oben\n\n---\n\nUnten"),
        ("rawHtml", "<div align=\"center\">\n  <b>Mitte</b>\n</div>"),
        ("rawInline", "Taste <kbd>Strg</kbd> und H<sub>2</sub>O"),
        ("frontMatter", "---\ntitle: Vorne\n---\n\nText"),
        ("footnote", "Mit Fußnote[^1].\n\n[^1]: Die Fußnote."),
        ("plainSymbols", "snake_case, a < b, AT&T, [intern], 3 * 4, 50 % mehr, ca. 5 ~ 6, C# und 1+1=2"),
    ];

    #[test]
    fn what_the_editor_writes_comes_back_unchanged() {
        let failures: Vec<String> = CANONICAL
            .iter()
            .filter_map(|(name, md)| {
                let out = round_trip(md);
                (out != *md).then(|| format!("{name}:\n  in:  {md:?}\n  out: {out:?}"))
            })
            .collect();
        assert!(failures.is_empty(), "{} of {} differ:\n{}", failures.len(), CANONICAL.len(), failures.join("\n"));
    }

    #[test]
    fn a_whole_document_with_everything_in_it() {
        let front = CANONICAL.iter().find(|(n, _)| *n == "frontMatter").unwrap().1;
        let rest: Vec<&str> = CANONICAL.iter().filter(|(n, _)| *n != "frontMatter").map(|(_, md)| *md).collect();
        let whole = std::iter::once(front).chain(rest).collect::<Vec<_>>().join("\n\nAbsatz.\n\n");
        assert_eq!(round_trip(&whole), whole);
    }

    const HAND_WRITTEN: &[(&str, &str, &str)] = &[
        ("setext headings", "Titel\n=====\n\nUnter\n-----", "# Titel\n\n## Unter"),
        ("star and plus bullets", "* eins\n* zwei\n\n+ drei", "- eins\n- zwei\n- drei"),
        ("underscore emphasis", "__fett__ und _kursiv_", "**fett** und *kursiv*"),
        ("paren ordered list", "1) eins\n2) zwei", "1. eins\n2. zwei"),
        ("reference links", "Ein [Link][r].\n\n[r]: https://example.com", "Ein [Link](https://example.com)."),
        ("autolinks", "<https://example.com>", "https://example.com"),
        ("two-space break", "eins  \nzwei", "eins\\\nzwei"),
        ("indented code", "    code", "```\ncode\n```"),
        ("tilde fence", "~~~py\nx = 1\n~~~", "```py\nx = 1\n```"),
        ("table without padding", "|a|b|\n|-|-|\n|1|2|", "| a   | b   |\n| --- | --- |\n| 1   | 2   |"),
        ("aligned table", "| a | b |\n|:--|--:|\n| 1 | 2 |", "| a   | b   |\n| :--- | ---: |\n| 1   | 2   |"),
        ("escaped star", "Ein \\*Stern\\*", "Ein \\*Stern\\*"),
        ("lowercase alert", "> [!note]\n> klein", "> [!NOTE]\n> klein"),
        (
            "details on one line",
            "<details><summary>Kurz</summary>\n\nInhalt\n\n</details>",
            "<details>\n<summary>Kurz</summary>\n\nInhalt\n\n</details>",
        ),
        ("entities", "&copy; und &amp; und &#64;", "&copy; und & und @"),
    ];

    #[test]
    fn hand_written_markdown_is_stored_like_the_web_stores_it() {
        let failures: Vec<String> = HAND_WRITTEN
            .iter()
            .filter_map(|(name, md, stored)| {
                let once = round_trip(md);
                let twice = round_trip(&once);
                (once != *stored || twice != once)
                    .then(|| format!("{name}:\n  in:     {md:?}\n  want:   {stored:?}\n  got:    {once:?}\n  again:  {twice:?}"))
            })
            .collect();
        assert!(failures.is_empty(), "{} of {} differ:\n{}", failures.len(), HAND_WRITTEN.len(), failures.join("\n"));
    }

    #[test]
    fn an_agents_page_survives_a_persons_edit_elsewhere() {
        let agent = [
            "# Release-Notizen",
            "Wir nutzen `snake_case` in der API, also user_id statt userId.",
            "Achtung: a < b && c > d gilt nur für AT&T-Kunden.",
            "<!-- generiert von agent-mara -->",
            "| Feld    | Typ  |\n| ------- | ---- |\n| user_id | uuid |",
        ]
        .join("\n\n");
        let mut doc = RichDoc::from_markdown(&agent);
        let end = doc.edit.text.len();
        doc.edit.set_caret(end);
        doc.edit.insert("\nErgänzt von Hand.");
        doc.mark_dirty();
        let after = doc.to_markdown();
        assert!(after.contains("user_id statt userId"), "{after}");
        assert!(after.contains("a < b && c > d gilt nur für AT&T-Kunden."), "{after}");
        assert!(after.contains("<!-- generiert von agent-mara -->"), "{after}");
        assert!(after.contains("Ergänzt von Hand."), "{after}");
    }

    /// Per-character mark sets, so equal formatting compares equal however the ranges are cut.
    fn marks_per_char(edit: &TextEdit) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        for (i, _) in edit.text.char_indices() {
            let mut set: Vec<String> =
                edit.marks().iter().filter(|m| m.start <= i && i < m.end).map(|m| format!("{:?}", m.mark)).collect();
            set.sort();
            set.dedup();
            out.push(set);
        }
        out
    }

    #[test]
    fn random_text_with_markdown_characters_in_any_mark_and_block_survives() {
        let alphabet: Vec<char> = "abcXYZ äöüß 0123456789 *_~`=[]()<>!#&+-.:|\\/\"'@^{}%$?  ae".chars().collect();
        let mut state: u32 = 42;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state as f64 / 4_294_967_296.0
        };
        let marks: [Option<Mark>; 7] = [
            None,
            Some(Mark::Bold),
            Some(Mark::Italic),
            Some(Mark::Strike),
            Some(Mark::Code),
            Some(Mark::Color(HIGHLIGHT_HEX.into())),
            Some(Mark::Link("https://example.com/x".into())),
        ];
        let blocks = [Block::Paragraph, Block::Heading(2), Block::Bullet(0), Block::Quote];
        let mut failures = Vec::new();
        for _ in 0..400 {
            let len = 1 + (next() * 24.0) as usize;
            let raw: String = (0..len).map(|_| alphabet[(next() * alphabet.len() as f64) as usize]).collect();
            let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            let text = if text.is_empty() { "x".to_string() } else { text };
            let chars: Vec<(usize, char)> = text.char_indices().collect();
            let a = (next() * chars.len() as f64) as usize;
            let b = a + 1 + (next() * (chars.len() - a) as f64) as usize;
            let start = chars[a].0;
            let end = chars.get(b).map_or(text.len(), |c| c.0);
            // A mark never starts or ends on a space: Markdown cannot say that.
            let (start, end) = {
                let slice = &text[start..end];
                let s = start + (slice.len() - slice.trim_start().len());
                let e = end - (slice.len() - slice.trim_end().len());
                (s, e)
            };
            let mark = marks[(next() * marks.len() as f64) as usize].clone();
            let block = blocks[(next() * blocks.len() as f64) as usize].clone();
            let mark_ranges: Vec<MarkRange> =
                mark.filter(|_| start < end).map(|mark| MarkRange { start, end, mark }).into_iter().collect();
            let mut doc = RichDoc::from_markdown("");
            doc.edit = new_rich_edit(text.clone(), mark_ranges, vec![block.clone()], vec![]);
            doc.mark_dirty();
            let stored = doc.to_markdown();
            let back = RichDoc::from_markdown(&stored);
            let same = back.edit.text == doc.edit.text
                && back.edit.blocks().first() == doc.edit.blocks().first()
                && marks_per_char(&back.edit) == marks_per_char(&doc.edit);
            if !same {
                failures.push(format!("{text:?} {block:?} → {stored:?} → {:?}", back.edit.text));
            }
        }
        assert!(failures.is_empty(), "{} of 400 changed, first:\n{}", failures.len(), failures[..failures.len().min(8)].join("\n"));
    }
}

/// The save gate: for every page of the corpus and every block on it, a
/// small edit of that block is saved, and every byte outside that block must come back exactly
/// as stored — separators, line endings and the end of the file included. Where the editor
/// cannot promise that, the save must be refused instead.
#[cfg(test)]
mod save_corpus {
    use super::*;

    /// One block of a page: its text as stored, the bytes after it, and how it is edited
    /// (`None`: a `Z` after the first letter that starts a word; `Some("")`: not editable,
    /// like a link definition or a rule).
    struct B(&'static str, &'static str, Option<&'static str>);

    fn b(text: &'static str, sep: &'static str) -> B {
        B(text, sep, None)
    }
    fn fixed(text: &'static str, sep: &'static str) -> B {
        B(text, sep, Some(""))
    }

    fn pages() -> Vec<(&'static str, Vec<B>)> {
        vec![
            ("heading on a list", vec![b("# h", "\n"), b("* a", "")]),
            ("crlf", vec![b("a", "\r\n\r\n"), b("b", "\r\n")]),
            ("hyphen row", vec![b("# a", "\n"), b("|h|\n|---|\n|-|", "")]),
            ("paragraph", vec![b("a", "")]),
            (
                "nested lists",
                vec![
                    b("Liste:", "\n\n"),
                    b("* eins", "\n"),
                    b("    * eins a", "\n"),
                    b("    * eins b", "\n"),
                    b("* zwei", "\n\n"),
                    b("Zahlen:", "\n\n"),
                    b("1. erstens", "\n"),
                    b("1. zweitens", "\n"),
                    b("   1) innen", "\n"),
                ],
            ),
            (
                "table",
                vec![b("Vorher", "\n\n"), b("| Name | Wert |\n|:-----|-----:|\n| a | 1 |\n| b | 2 |", "\n\n"), b("Nachher", "\n")],
            ),
            (
                "fenced code",
                vec![b("Text", "\n\n"), b("````md\nein ``` Zaun\n````", "\n\n"), b("~~~\nTilde\n~~~", "\n\n"), b("    eingerueckt", "\n")],
            ),
            (
                "html blocks",
                vec![b("<div align=\"center\">\n<b>Fett</b>\n</div>", "\n\n"), b("Danach", "\n\n"), b("<!-- Kommentar -->", "\n")],
            ),
            (
                "reference links",
                vec![
                    b("Siehe [die Regeln][regeln] und [Ablauf][].", "\n\n"),
                    b("Noch ein [Link][regeln].", "\n\n"),
                    fixed("[regeln]: /wiki/regeln \"Regeln\"", "\n"),
                    fixed("[ablauf]: https://example.com/ablauf", "\n"),
                ],
            ),
            ("task lists", vec![b("* [ ] offen", "\n"), b("* [x] fertig", "\n"), b("  * [ ] Teil", "")]),
            ("hard breaks", vec![b("Zeile eins  \nZeile zwei\\\nZeile drei", "\n\n"), b("- Punkt  \n  weiter", "\n")]),
            ("escapes", vec![b("Preis \\*nicht fett\\* und 1\\. kein \\# Titel", "\n\n"), b("\\- kein Punkt", "\n")]),
            (
                "images",
                vec![
                    b("![Plan](/api/v1/files/abc123 \"=320\")", "\n\n"),
                    b("Text mit ![klein](/api/v1/files/x1) Bild.", "\n\n"),
                    b("![Aussen](https://example.com/a.png)", ""),
                ],
            ),
            (
                "setext quotes callouts",
                vec![b("Titel\n=====", "\n\n"), b("> Zitat\n> weiter", "\n\n"), b("> [!NOTE]\n> Hinweis", "\n\n"), b("Unter\n-----", "\n")],
            ),
            (
                "crlf without final newline",
                vec![b("# Kopf", "\r\n\r\n"), b("* a", "\r\n"), b("* b", "\r\n\r\n"), b("```\r\ncode\r\n```", "\r\n\r\n"), b("Ende", "")],
            ),
            (
                "front matter and toggle",
                vec![
                    b("---\ntitle: x\n---", "\n\n"),
                    b("<details>\n<summary>Mehr</summary>\n\nInhalt\n\n</details>", "\n\n"),
                    b("Schluss", "\n\n\n"),
                ],
            ),
            ("no blank lines", vec![b("Absatz", "\n"), b("# Kopf", "\n"), fixed("---", "\n"), b("> Zitat", "\n")]),
        ]
    }

    /// Saves that the editor refuses rather than guarantees: (page, block).
    const REFUSED: &[(&str, usize)] = &[];

    fn auto_edit(text: &str) -> String {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        for (n, &(at, c)) in chars.iter().enumerate() {
            let prev = if n == 0 { '\n' } else { chars[n - 1].1 };
            let next = chars.get(n + 1).map_or(' ', |x| x.1);
            if c.is_alphabetic() && matches!(prev, ' ' | '\n' | '|' | '[' | '*' | '_' | '>') && next != ']' {
                let end = at + c.len_utf8();
                return format!("{}Z{}", &text[..end], &text[end..]);
            }
        }
        panic!("no letter to edit in {text:?}");
    }

    fn reading(md: &str) -> String {
        serialize_markdown(&parse_markdown(md))
    }

    /// What the page would store; `None` when the save is refused.
    fn save(original: &str, fresh: &str) -> Option<String> {
        write_back(original, fresh)
    }

    #[test]
    fn saving_an_edit_keeps_every_byte_outside_the_edited_block() {
        let mut failures = Vec::new();
        let mut refused = Vec::new();
        for (name, blocks) in pages() {
            let page: String = blocks.iter().map(|x| format!("{}{}", x.0, x.1)).collect();
            if save(&page, &reading(&page)).as_deref() != Some(page.as_str()) {
                failures.push(format!("{name}: an unchanged page is not stored as it was"));
            }
            for k in 0..blocks.len() {
                let edited_block = match blocks[k].2 {
                    Some("") => continue,
                    Some(t) => t.to_string(),
                    None => auto_edit(blocks[k].0),
                };
                let before: String = blocks[..k].iter().map(|x| format!("{}{}", x.0, x.1)).collect();
                let after: String = std::iter::once(blocks[k].1.to_string()).chain(blocks[k + 1..].iter().map(|x| format!("{}{}", x.0, x.1))).collect();
                let fresh = reading(&format!("{before}{edited_block}{after}"));
                match save(&page, &fresh) {
                    None if REFUSED.contains(&(name, k)) => refused.push((name, k)),
                    None => failures.push(format!("{name} #{k}: refused")),
                    Some(_) if REFUSED.contains(&(name, k)) => failures.push(format!("{name} #{k}: listed as refused but saved")),
                    Some(out) => {
                        let kept = out.len() >= before.len() + after.len() && out.starts_with(&before) && out.ends_with(&after);
                        if !kept {
                            failures.push(format!("{name} #{k}: {page:?} became {out:?}"));
                        } else if reading(&out) != fresh {
                            failures.push(format!("{name} #{k}: {out:?} does not read as the edit"));
                        }
                    }
                }
            }
        }
        // only the line under the header divides a table; a later row of hyphens is a row.
        let table = parse_markdown("# a\n|h|\n|---|\n|-|");
        let rows = table.embeds.values().find_map(|e| if let Embed::Table { rows, .. } = e { Some(rows.len()) } else { None });
        if rows != Some(2) {
            failures.push(format!("the table has {rows:?} rows, not 2"));
        }
        // a table pasted after `a` in a paragraph keeps `a`, and the save reads as the editor shows.
        let mut doc = RichDoc::from_markdown("a");
        doc.edit.set_caret(1);
        doc.paste_markdown("|h|\n|---|");
        let fresh = doc.to_markdown();
        if !fresh.starts_with("a\n\n|") {
            failures.push(format!("pasting a table after `a` stores {fresh:?}"));
        }
        assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
        assert_eq!(refused.len(), REFUSED.len());
    }

    /// Types `with` over `at..to` of the editor text, as a person would.
    fn typed(md: &str, at: usize, to: usize, with: &str) -> String {
        let mut doc = RichDoc::from_markdown(md);
        doc.edit.set_selection(at, to);
        doc.edit.insert(with);
        doc.mark_dirty();
        serialize_checked(&doc).expect("reads back")
    }

    #[test]
    fn the_review_inputs_store_exactly_what_was_typed() {
        // a heading straight above a list, edited h → H, keeps the line break and `*`.
        assert_eq!(write_back("# h
* a", &typed("# h
* a", 0, 1, "H")).as_deref(), Some("# H
* a"));
        // a CRLF page keeps its line endings and its final newline.
        assert_eq!(write_back("a

b
", &typed("a

b
", 2, 3, "B")).as_deref(), Some("a

B
"));
        // A list item rewritten keeps its marker and indent as stored.
        let nested = "- a
    * b
    * c
";
        assert_eq!(write_back(nested, &typed(nested, 2, 3, "B")).as_deref(), Some("- a
    * B
    * c
"));
        // the paragraph is split around the pasted table, and the save is the whole edit.
        let mut doc = RichDoc::from_markdown("a");
        doc.edit.set_caret(1);
        doc.paste_markdown("|h|\n|---|");
        let fresh = serialize_checked(&doc).expect("reads back");
        assert_eq!(fresh, "a\n\n| h   |\n| --- |");
        assert_eq!(write_back("a", &fresh).as_deref(), Some("a\n\n| h   |\n| --- |"));
        // Pasted between two words, the table stands between two paragraphs.
        let mut doc = RichDoc::from_markdown("vor nach");
        doc.edit.set_caret(4);
        doc.paste_markdown("|h|\n|---|");
        assert_eq!(serialize_checked(&doc).as_deref(), Some("vor\n\n| h   |\n| --- |\n\nnach"));
        // a row of hyphens under the divider is a row.
        assert_eq!(canonical("# a\n|h|\n|---|\n|-|"), "# a\n\n| h   |\n| --- |\n| -   |");
    }

    #[test]
    fn a_save_that_cannot_keep_untouched_text_is_refused() {
        // Nothing stored can be made to read as text that is not written the editor's way.
        assert_eq!(write_back("# h\n* a", "# H\n* a"), None);
        // Content that does not read back as itself is never handed to the save.
        let mut doc = RichDoc::from_markdown("Text\n\n|h|\n|---|");
        for embed in doc.embeds.values_mut() {
            if let Embed::Table { rows, .. } = embed {
                rows.clear();
            }
        }
        doc.mark_dirty();
        assert_eq!(serialize_checked(&doc), None);
    }
}
