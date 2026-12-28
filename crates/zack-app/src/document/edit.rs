//! Editing a page: what Enter, Backspace, Tab, a paste or a drag do to its blocks, with undo.
//!
//! Every change replaces a run of blocks by another run. A block nobody touches keeps its bytes. Its
//! neighbours only get a missing line end or blank line, never a different one.
use super::{Block, Doc, Kind};
use crate::state::caret::put;
use rune::TextEdit;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Where a caret can stand: a block, or a cell of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    pub block: u64,
    pub cell: Option<(usize, usize)>,
}
impl From<u64> for Spot {
    fn from(block: u64) -> Self {
        Self { block, cell: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub spot: Spot,
    pub anchor: usize,
    pub focus: usize,
}
impl Caret {
    pub fn at(block: u64, at: usize) -> Self {
        Self {
            spot: block.into(),
            anchor: at,
            focus: at,
        }
    }
}

#[derive(Clone, Debug)]
struct Step {
    at: usize,
    old: Vec<Block>,
    new: Vec<Block>,
    before: Option<Caret>,
    after: Option<Caret>,
    /// Typing that the next letter may join.
    open: bool,
    /// What `Editor::stamp` was when it happened.
    stamp: usize,
}

/// Both sides changed the same place of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Dispute {
    /// My blocks there, also those I took out since. Empty when I had deleted them all.
    pub mine: Vec<u64>,
    /// The block behind that place, `None` at the end of the page. It counts when none of mine is
    /// left.
    pub before: Option<u64>,
    pub theirs: String,
    /// Where that stands in their page, and what was there before both of us.
    there: Range<usize>,
    base: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Mine,
    Theirs,
    Both,
}

/// Where the text of a paste comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Plain text. A single line goes into a line as it is, whatever it looks like.
    Text,
    /// Blocks of another app, already as Markdown.
    Web,
    /// Blocks of Zack, byte for byte.
    Zack,
}

/// Blocks that were cut out, as long as nothing else happened to the page.
struct Cut {
    version: u64,
    focus: Option<Caret>,
    picked: Option<(u64, u64)>,
    md: String,
}

#[derive(Default)]
pub struct Editor {
    pub doc: Doc,
    pub fields: HashMap<Spot, TextEdit>,
    pub focus: Option<Spot>,
    /// Whole blocks, from the first one picked to the last.
    pub picked: Option<(u64, u64)>,
    pub disputes: Vec<Dispute>,
    /// The page of the others that `disputes` came from.
    theirs: String,
    cut: Option<Cut>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Goes on every undo step, so somebody with an undo of their own can tell what came first.
    pub stamp: usize,
    /// Counts up with every change.
    pub version: u64,
}

const STEPS: usize = 500;

fn trailing(tail: &str) -> &str {
    &tail[tail.trim_end().len()..]
}
/// Move the lines of `s` by `by` columns. The first line only counts when it starts one.
fn shift(s: &str, first: bool, by: isize) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for (n, line) in s.split_inclusive('\n').enumerate() {
        let empty = line.trim_end_matches(['\n', '\r']).is_empty();
        // An open last line is where the text of the block goes on.
        let open = !line.ends_with('\n');
        if n == 0 && !first || empty && !open {
            out.push_str(line);
        } else if by >= 0 {
            out.extend(std::iter::repeat_n(' ', by.unsigned_abs()));
            out.push_str(line);
        } else {
            let blank = line.bytes().take_while(|b| *b == b' ').count();
            out.push_str(&line[blank.min(by.unsigned_abs())..]);
        }
    }
    if s.is_empty() && first && by > 0 {
        out.extend(std::iter::repeat_n(' ', by.unsigned_abs()));
    }
    out
}

impl Block {
    pub(super) fn new(kind: Kind, text: &str) -> Self {
        let mut b = Self {
            id: 0,
            kind,
            depth: 0,
            indent: 0,
            ordinal: 0,
            lead: String::new(),
            text: String::new(),
            tail: String::new(),
            made: true,
        };
        b.mark(0, '-');
        if b.kind == Kind::Rule {
            b.text = "---".into();
        } else {
            b.set_plain(text);
        }
        b
    }
    /// Give the block the marks of its kind, starting in column `col`.
    fn mark(&mut self, col: usize, bullet: char) {
        let pad = " ".repeat(col);
        let mark = match &self.kind {
            Kind::Bullet => format!("{bullet} "),
            Kind::Check(done) => format!("{bullet} [{}] ", if *done { 'x' } else { ' ' }),
            Kind::Number => format!("{}. ", self.ordinal.max(1)),
            Kind::Heading(l) => "#".repeat((*l).into()) + " ",
            Kind::Quote => "> ".into(),
            Kind::Code(lang) => format!("```{lang}\n"),
            Kind::Text | Kind::Table | Kind::Rule | Kind::Raw => String::new(),
        };
        self.indent = col
            + match self.kind {
                Kind::Bullet | Kind::Check(_) => 2,
                Kind::Number => mark.len(),
                _ => 0,
            };
        self.lead = pad.clone() + &mark;
        if matches!(self.kind, Kind::Code(_)) {
            self.tail = format!("\n{pad}```");
        } else {
            self.tail.clear();
        }
    }
    /// Where the marks of the block start: the column its parent's text starts in.
    fn column(&self) -> usize {
        if !self.kind.is_item() {
            return self.indent;
        }
        let mark = self.lead.trim_start();
        let mark = mark.split_once('[').map_or(mark, |m| m.0);
        // `-` alone counts as if a space followed.
        let len = mark.chars().count() + usize::from(!mark.ends_with([' ', '\t']));
        self.indent.saturating_sub(len)
    }
    fn shift(&mut self, by: isize) {
        let by = by.max(-(self.column() as isize));
        if by == 0 {
            return;
        }
        // Only the line the block starts in, not blank lines at the top of the page.
        let at = self.lead.rfind('\n').map_or(0, |n| n + 1);
        if matches!(self.kind, Kind::Code(_)) {
            let open = self.lead.ends_with('\n') && !self.text.is_empty();
            self.lead = shift(&self.lead, true, by);
            if open && by > 0 {
                self.lead.push_str(&" ".repeat(by.unsigned_abs()));
            }
        } else {
            self.lead = self.lead[..at].to_string() + &shift(&self.lead[at..], true, by);
        }
        self.text = shift(&self.text, false, by);
        let closing = self.tail.trim_end().len();
        self.tail = shift(&self.tail[..closing], false, by) + &self.tail[closing..];
        self.indent = self.indent.saturating_add_signed(by);
    }
    /// Text that was cut out of a line can start like a list or a heading without being one.
    pub(super) fn guard(&mut self) {
        if self.kind != Kind::Text && !self.kind.is_item() {
            return;
        }
        let text = self.plain();
        if Doc::parse(&text).blocks[0].kind == Kind::Text {
            return;
        }
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if text[digits..].starts_with(|c: char| c.is_ascii_punctuation()) {
            self.set_plain(&format!("{}\\{}", &text[..digits], &text[digits..]));
        }
    }
    /// A paragraph, heading, list item or quote: text that can flow into a neighbour.
    pub fn is_prose(&self) -> bool {
        !self.kind.is_verbatim() && self.kind != Kind::Rule
    }
}

/// What typing at the start of a paragraph turns it into, and how many bytes that takes.
pub fn shortcut(text: &str) -> Option<(Kind, usize)> {
    let (mark, _) = text.split_once(' ')?;
    let kind = match mark {
        "-" | "*" | "+" => Kind::Bullet,
        "[]" | "[" => Kind::Check(false),
        "[x]" | "[X]" => Kind::Check(true),
        ">" => Kind::Quote,
        _ if !mark.is_empty() && mark.len() <= 6 && mark.bytes().all(|b| b == b'#') => {
            Kind::Heading(mark.len() as u8)
        }
        _ => {
            let n = mark.strip_suffix(['.', ')'])?;
            (n.len() <= 9 && n.parse::<u32>().is_ok()).then_some(Kind::Number)?
        }
    };
    if mark == "[" {
        return text.starts_with("[ ] ").then_some((kind, 4));
    }
    Some((kind, mark.len() + 1))
}

impl Editor {
    /// With ids of its own, so the caret of one page never ends up in another one.
    pub fn numbered(md: &str, page: u64) -> Self {
        let mut e = Self::open(md);
        let from = page << 32;
        e.doc.next += from;
        e.doc.blocks.iter_mut().for_each(|b| b.id += from);
        e
    }
    pub fn open(md: &str) -> Self {
        Self {
            doc: Doc::parse(md),
            ..Self::default()
        }
    }
    pub fn index(&self, id: u64) -> Option<usize> {
        self.doc.blocks.iter().position(|b| b.id == id)
    }
    pub fn block(&self, id: u64) -> Option<&Block> {
        self.doc.blocks.iter().find(|b| b.id == id)
    }
    /// The text in a place, as a person edits it.
    pub fn text(&self, spot: Spot) -> Option<String> {
        let b = self.block(spot.block)?;
        match spot.cell {
            None => Some(b.plain()),
            Some((r, c)) => b.cells().get(r)?.get(c).cloned(),
        }
    }
    /// The field of a place. Made when it is needed, so 5,000 blocks do not need 5,000 of them.
    pub fn field(&mut self, spot: Spot) -> Option<&mut TextEdit> {
        if !self.fields.contains_key(&spot) {
            let text = self.text(spot)?;
            self.fields.insert(spot, TextEdit::new(text));
        }
        self.fields.get_mut(&spot)
    }
    /// The caret in the text of the page. The field may have blanks at the start of a line that the
    /// page does not keep.
    pub fn caret(&self) -> Option<Caret> {
        let spot = self.focus?;
        let f = self.fields.get(&spot)?;
        let text = self.text(spot)?;
        let place = |at: usize| {
            let mut kept = text.chars().peekable();
            let before = f.text.char_indices().take_while(|(n, _)| *n < at);
            before
                .filter_map(|(_, c)| kept.next_if_eq(&c))
                .map(char::len_utf8)
                .sum()
        };
        Some(Caret {
            spot,
            anchor: place(f.anchor),
            focus: place(f.focus),
        })
    }
    /// Put the caret somewhere. The window still has to focus the field.
    pub fn place(&mut self, c: Caret) {
        self.picked = None;
        if let Some(f) = self.field(c.spot) {
            let fit = |at: usize| f.text.floor_char_boundary(at.min(f.text.len()));
            let (a, b) = (fit(c.anchor), fit(c.focus));
            f.set_selection(a, b);
            self.focus = Some(c.spot);
        }
    }

    // ── Replacing blocks ───────────────────────────────────────────────────

    /// Column in which a block at `depth` behind `at` starts.
    fn column(&self, at: usize, depth: usize) -> usize {
        let parent = |b: &&Block| b.kind.is_item() && b.depth + 1 == depth;
        match depth {
            0 => 0,
            _ => self.doc.blocks[..at]
                .iter()
                .rfind(parent)
                .map_or(0, |b| b.indent),
        }
    }
    /// The block and everything nested in it.
    fn tree(&self, at: usize) -> Range<usize> {
        let b = &self.doc.blocks;
        let deep = |x: &&Block| x.depth > b[at].depth;
        let end = if b[at].kind.is_item() {
            at + 1 + b[at + 1..].iter().take_while(deep).count()
        } else {
            at + 1
        };
        at..end
    }
    fn eol(&self) -> &'static str {
        let crlf = self.doc.blocks.iter().find_map(|b| {
            let at = b.tail.find('\n')?;
            Some(b.tail[..at].ends_with('\r'))
        });
        if crlf == Some(true) { "\r\n" } else { "\n" }
    }
    /// Make sure the block at `n` ends far enough before the next one.
    fn seam(&mut self, n: usize) {
        let eol = self.eol();
        let Some([a, b]) = self.doc.blocks.get_mut(n..n + 2) else {
            return;
        };
        // Only a list that starts with 1 can follow the text it is nested in without a blank line.
        let mark = b.lead.trim_start();
        let first = b.kind != Kind::Number || mark.starts_with("1.") || mark.starts_with("1)");
        let item = b.kind.is_item() && (b.depth <= a.depth || first);
        let need = if a.kind.is_item() && item { 1 } else { 2 };
        let have = trailing(&a.tail).matches('\n').count();
        if have < need {
            a.tail.truncate(a.tail.trim_end().len());
            a.tail.push_str(&eol.repeat(need));
        }
    }
    /// The one way blocks change. Returns the ids of the new ones.
    fn splice(&mut self, r: Range<usize>, new: Vec<Block>, open: bool) -> Vec<u64> {
        self.put(r, new, open, 0..0)
    }
    /// [`Self::splice`] with blocks of which `known` already stood behind each other like this.
    fn put(
        &mut self,
        r: Range<usize>,
        new: Vec<Block>,
        open: bool,
        known: Range<usize>,
    ) -> Vec<u64> {
        let before = self.caret();
        // One more on both sides, whose line ends may change.
        let wide = r.start.saturating_sub(1)..(r.end + 1).min(self.doc.blocks.len());
        let old = self.doc.blocks[wide.clone()].to_vec();
        let end = self
            .doc
            .blocks
            .last()
            .map(|b| trailing(&b.tail).to_string());
        let last = r.end == self.doc.blocks.len();
        // An empty page has no end to keep.
        let last = last && !self.doc.blocks.iter().all(|b| b.source().is_empty());
        let mut ids = vec![];
        let new: Vec<Block> = new
            .into_iter()
            .map(|mut b| {
                if b.id == 0 {
                    b.id = self.doc.next;
                    self.doc.next += 1;
                }
                ids.push(b.id);
                b
            })
            .collect();
        let count = new.len();
        // The same block in the same place already stood well behind the one above it.
        let alike = |a: &Block, b: &Block| (a.id, &a.kind, a.depth) == (b.id, &b.kind, b.depth);
        let same = self.doc.blocks[r.clone()]
            .first()
            .zip(new.first())
            .is_some_and(|(a, b)| alike(a, b));
        let from = if same {
            r.start
        } else {
            r.start.saturating_sub(1)
        };
        for b in &self.doc.blocks[r.clone()] {
            self.fields.retain(|s, _| s.block != b.id);
        }
        self.doc.blocks.splice(r.clone(), new);
        if self.doc.blocks.is_empty() {
            self.doc.push(Kind::Text, "", "", "");
        }
        for n in from..r.start + count {
            if n < r.start + known.start || n + 1 >= r.start + known.end {
                self.seam(n);
            }
        }
        self.anchor(&old[r.start - wide.start..][..r.len()], r.start, count);
        // The page keeps the end it had.
        if last && let (Some(end), Some(b)) = (end, self.doc.blocks.last_mut()) {
            b.tail.truncate(b.tail.trim_end().len());
            b.tail.push_str(&end);
        }
        self.doc.number();
        let tail = self.doc.blocks.len() - wide.start;
        let grown = (wide.len() + count)
            .saturating_sub(r.len())
            .max(1)
            .min(tail);
        let new = self.doc.blocks[wide.start..wide.start + grown].to_vec();
        self.version += 1;
        self.redo.clear();
        self.undo.push(Step {
            at: wide.start,
            old,
            new,
            before,
            after: None,
            open,
            stamp: self.stamp,
        });
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        ids
    }
    /// The blocks in `old` became the `count` blocks at `at`. A choice about one of them stays where it
    /// was, whatever happened to the block.
    fn anchor(&mut self, old: &[Block], at: usize, count: usize) {
        if self.disputes.is_empty() {
            return;
        }
        let was: HashSet<u64> = old.iter().map(|b| b.id).collect();
        let now: HashSet<u64> = self.doc.blocks.iter().map(|b| b.id).collect();
        let end = (at + count).min(self.doc.blocks.len());
        let new = self.doc.blocks[at.min(end)..end].iter().map(|b| b.id);
        let new: Vec<u64> = new.filter(|id| !was.contains(id)).collect();
        let next = self.doc.blocks.get(end).map(|b| b.id);
        for d in &mut self.disputes {
            let gone = |id: &u64| was.contains(id) && !now.contains(id);
            // The first block behind `id` that is still there.
            let behind = |id: &dyn Fn(&u64) -> bool| {
                let at = old.iter().rposition(|b| id(&b.id));
                let rest = old[at.map_or(old.len(), |n| n + 1)..].iter();
                rest.map(|b| b.id).find(|id| now.contains(id)).or(next)
            };
            if d.mine.iter().any(gone) && !d.mine.iter().any(|id| now.contains(id)) {
                // What was put in its place is my version now.
                d.before = behind(&|id| d.mine.contains(id));
                d.mine.extend(&new);
            } else if let Some(b) = d.before.filter(|b| gone(b)) {
                d.before = new.first().copied().or_else(|| behind(&|id| *id == b));
            }
        }
    }
    /// My blocks a choice is about that are still in the page.
    pub fn disputed(&self, d: &Dispute) -> Vec<u64> {
        let known = |id: &&u64| self.index(**id).is_some();
        d.mine.iter().filter(known).copied().collect()
    }
    /// Where the caret is after the last change, for redo.
    fn land(&mut self, c: Caret) {
        self.place(c);
        let c = self.caret();
        if let Some(s) = self.undo.last_mut() {
            s.after = c;
        }
    }
    /// The change that follows belongs to the last one: one undo takes both back.
    fn joined(&mut self, steps: usize) {
        while self.undo.len() > steps + 1 {
            let (Some(b), Some(a)) = (self.undo.pop(), self.undo.pop()) else {
                return;
            };
            // Cover both runs. `a` is described in the page before it, `b` in the page after it.
            let start = a.at.min(b.at);
            let a_new = a.at..a.at + a.new.len();
            let b_old = b.at..b.at + b.old.len();
            let end = a_new.end.max(b_old.end);
            // The page between the two changes, as far as it matters.
            let mid = |n: usize| -> Block {
                if a_new.contains(&n) {
                    a.new[n - a.at].clone()
                } else if b_old.contains(&n) {
                    b.old[n - b.at].clone()
                } else {
                    // Neither touched it, so it still is in the page.
                    let now = if n < b.at {
                        n
                    } else {
                        n + b.new.len() - b.old.len()
                    };
                    self.doc.blocks[now].clone()
                }
            };
            let mut old: Vec<Block> = (start..a.at).map(mid).collect();
            old.extend(a.old.clone());
            old.extend((a_new.end..end).map(mid));
            let mut new: Vec<Block> = (start..b.at).map(mid).collect();
            new.extend(b.new.clone());
            new.extend((b_old.end..end).map(mid));
            self.undo.push(Step {
                at: start,
                old,
                new,
                before: a.before,
                after: b.after,
                open: false,
                stamp: a.stamp,
            });
        }
    }
    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.swap(s.at, s.new.len(), &s.old, s.before);
        self.redo.push(s);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.swap(s.at, s.old.len(), &s.new, s.after);
        self.undo.push(s);
        true
    }
    fn swap(&mut self, at: usize, len: usize, to: &[Block], caret: Option<Caret>) {
        let end = (at + len).min(self.doc.blocks.len());
        let at = at.min(end);
        let old: Vec<Block> = self.doc.blocks.splice(at..end, to.to_vec()).collect();
        self.doc.number();
        self.anchor(&old, at, to.len());
        self.fields.clear();
        self.version += 1;
        self.picked = None;
        self.focus = None;
        match caret {
            Some(c) => self.place(c),
            None => {
                if let Some(b) = to.first() {
                    self.place(Caret::at(b.id, usize::MAX));
                }
            }
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    /// Stamp of the step the next undo takes back.
    pub fn newest(&self) -> Option<usize> {
        self.undo.last().map(|s| s.stamp)
    }
    pub fn has_steps(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty()
    }
    /// The page leaves the screen: no caret, nothing picked, but every step can still be undone.
    pub fn rest(&mut self) {
        self.pause();
        self.fields.clear();
        (self.focus, self.picked, self.cut) = (None, None, None);
    }
    /// The next letter starts a new undo step.
    pub fn pause(&mut self) {
        if let Some(s) = self.undo.last_mut() {
            s.open = false;
        }
    }

    // ── Typing ─────────────────────────────────────────────────────────────

    /// Take over what was typed into the field of `spot`. True when it turned the block into another.
    pub fn typed(&mut self, spot: Spot) -> bool {
        let Some(f) = self.fields.get(&spot) else {
            return false;
        };
        let (text, at) = (f.text.clone(), f.focus);
        let Some(n) = self.index(spot.block) else {
            return false;
        };
        let old = self.doc.blocks[n].clone();
        let mut b = old.clone();
        match spot.cell {
            // Markdown has no white space in front of a paragraph. Four of them would make it code.
            None if b.is_prose() => b.set_plain(text.trim_start_matches([' ', '\t'])),
            None => b.set_plain(&text),
            Some((r, c)) => b.set_cell(r, c, &text),
        }
        if b == old {
            return false;
        }
        self.focus = Some(spot);
        self.picked = None;
        self.version += 1;
        self.redo.clear();
        self.doc.blocks[n] = b.clone();
        let after = self.caret();
        // One word is one step, as in every other editor.
        let space = text[..at.min(text.len())].ends_with(char::is_whitespace);
        match self.undo.last_mut() {
            Some(s) if s.open && s.new.iter().any(|x| x.id == b.id) => {
                s.new.iter_mut().filter(|x| x.id == b.id).for_each(|x| {
                    x.clone_from(&b);
                });
                s.after = after;
                s.open = !space;
            }
            _ => {
                let was = Caret::at(b.id, at.min(old.text.len()));
                let was = Caret { spot, ..was };
                self.undo.push(Step {
                    at: n,
                    before: Some(was),
                    old: vec![old],
                    new: vec![b],
                    after,
                    open: !space,
                    stamp: self.stamp,
                });
                if self.undo.len() > STEPS {
                    self.undo.remove(0);
                }
            }
        }
        if spot.cell.is_some() {
            return false;
        }
        self.pattern(n, at)
    }
    /// `# `, `- `, `1. `, `[] `, `> `, three backticks and `---` turn a paragraph into what they mean.
    fn pattern(&mut self, n: usize, at: usize) -> bool {
        let b = self.doc.blocks[n].clone();
        let text = b.plain();
        let (id, plain) = (b.id, b.kind == Kind::Text);
        if plain && text == "---" {
            self.pause();
            self.turn(id, Kind::Rule);
            let n = self.index(id).unwrap_or(n);
            if n + 1 == self.doc.blocks.len() {
                let steps = self.undo.len() - 1;
                self.insert(n + 1, vec![Block::new(Kind::Text, "")]);
                self.joined(steps);
            }
            let next = self.doc.blocks[n + 1].id;
            self.land(Caret::at(next, 0));
            return true;
        }
        let Some((kind, len)) = shortcut(&text).filter(|x| x.1 == at) else {
            return false;
        };
        // In a bullet, only a checkbox means more than the bullet itself.
        let fits = plain || b.kind.is_item() && matches!(kind, Kind::Check(_)) && kind != b.kind;
        if !fits {
            return false;
        }
        self.pause();
        let mut new = b.clone();
        new.set_plain(&text[len..]);
        if kind == Kind::Number {
            new.ordinal = text
                .split(['.', ')'])
                .next()
                .map_or(1, |d| d.parse().unwrap_or(1));
        }
        self.become_kind(n, new, kind);
        self.land(Caret::at(id, 0));
        true
    }

    /// Replace block `n` by `new`, turned into `kind`. What is nested in it stays with it, or moves up
    /// when `kind` cannot hold it.
    fn become_kind(&mut self, n: usize, mut new: Block, kind: Kind) {
        let tree = self.tree(n);
        let (was, mut plain) = (self.doc.blocks[n].clone(), new.plain());
        if was.kind == Kind::Rule {
            plain.clear();
        }
        let column = if was.depth == 0 {
            0
        } else {
            self.column(n, was.depth)
        };
        let end = trailing(&was.tail).to_string();
        let from_mark = was.kind.is_verbatim() || kind.is_verbatim();
        new.kind = kind;
        if new.kind == Kind::Number && was.kind != Kind::Text {
            new.ordinal = 1;
        }
        // Go on with the bullets and numbers above.
        let above = self.doc.blocks[..n]
            .iter()
            .rfind(|b| b.depth <= was.depth)
            .filter(|b| b.depth == was.depth);
        let bullet = above
            .filter(|b| matches!(b.kind, Kind::Bullet | Kind::Check(_)))
            .and_then(|b| b.lead.trim_start().chars().next())
            .unwrap_or('-');
        if new.kind == Kind::Number
            && let Some(b) = above.filter(|b| b.kind == Kind::Number)
        {
            new.ordinal = b.ordinal + 1;
        }
        new.text.clear();
        new.made = true;
        new.mark(column, bullet);
        if new.kind == Kind::Rule {
            new.text = "---".into();
        } else {
            let flat = matches!(new.kind, Kind::Heading(_));
            new.set_plain(&if flat && !from_mark {
                plain.replace('\n', " ")
            } else {
                plain
            });
        }
        new.guard();
        new.tail.push_str(&end);
        let mut all = vec![new];
        for b in &self.doc.blocks[tree.start + 1..tree.end] {
            let mut b = b.clone();
            if all[0].kind.is_item() {
                b.shift(all[0].indent as isize - was.indent as isize);
            } else {
                b.shift(column as isize - was.indent as isize);
                b.depth -= 1;
            }
            all.push(b);
        }
        self.splice(tree, all, false);
    }
    pub fn turn(&mut self, id: u64, kind: Kind) {
        let Some(n) = self.index(id) else { return };
        let b = self.doc.blocks[n].clone();
        if b.kind == kind {
            return;
        }
        let at = self.caret().map_or(usize::MAX, |c| c.focus);
        self.become_kind(n, b, kind);
        self.land(Caret::at(id, at));
    }
    /// Tick or untick. One character of the page changes.
    pub fn toggle(&mut self, id: u64) {
        let Some(n) = self.index(id) else { return };
        let mut b = self.doc.blocks[n].clone();
        let Kind::Check(done) = b.kind else { return };
        let Some(at) = b.lead.rfind('[') else { return };
        let mark = if done { " " } else { "x" };
        b.lead.replace_range(at + 1..at + 2, mark);
        b.kind = Kind::Check(!done);
        let focus = self.caret();
        self.splice(n..n + 1, vec![b], false);
        if let Some(c) = focus {
            self.land(c);
        }
    }
    pub fn set_language(&mut self, id: u64, lang: &str) {
        let Some(n) = self.index(id) else { return };
        let mut b = self.doc.blocks[n].clone();
        let Kind::Code(_) = b.kind else { return };
        let plain = b.plain();
        match b.fence().map(str::to_string) {
            Some(f) => {
                let at = b.lead.find(&f).map_or(0, |x| x + f.len());
                let line = b.lead[at..]
                    .find(['\r', '\n'])
                    .map_or(b.lead.len(), |x| at + x);
                // Whatever stands behind the language is not ours.
                let rest = b.lead[at..line].trim_start();
                let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let new = format!("{f}{lang}{}", &rest[word..]);
                b.lead.replace_range(at - f.len()..line, &new);
                b.kind = Kind::Code(lang.into());
            }
            None => {
                let end = trailing(&b.tail).to_string();
                let column = b.indent;
                b.kind = Kind::Code(lang.into());
                b.text.clear();
                b.mark(column, '-');
                b.set_plain(&plain);
                b.tail.push_str(&end);
            }
        }
        self.splice(n..n + 1, vec![b], false);
        self.land(Caret::at(id, 0));
    }

    // ── Keys ───────────────────────────────────────────────────────────────

    /// Put blocks in front of block `at`.
    fn insert(&mut self, at: usize, new: Vec<Block>) -> Vec<u64> {
        self.splice(at..at, new, false)
    }
    /// A block that goes on where `like` ends, in the same list.
    fn next_to(like: &Block, kind: Kind) -> Block {
        let mut b = Block::new(Kind::Text, "");
        b.kind = kind;
        b.depth = like.depth;
        b.ordinal = like.ordinal + 1;
        let bullet = like.lead.trim_start().chars().next();
        let bullet = bullet.filter(|c| "-*+".contains(*c)).unwrap_or('-');
        b.mark(like.column(), bullet);
        if b.kind == Kind::Number && like.kind == Kind::Number {
            let close = if like.lead.contains(')') { ')' } else { '.' };
            b.lead = b.lead.replace('.', &close.to_string());
        }
        b
    }

    /// Enter. False when the field itself should break the line.
    pub fn enter(&mut self) -> bool {
        let Some(c) = self.caret() else { return false };
        let Some(n) = self.index(c.spot.block) else {
            return false;
        };
        let b = self.doc.blocks[n].clone();
        if c.spot.cell.is_some() {
            return self.cell_below(c.spot);
        }
        let text = b.plain();
        let (from, to) = (c.anchor.min(c.focus), c.anchor.max(c.focus));
        match &b.kind {
            Kind::Text => {
                // Three backticks and a language.
                if let Some(lang) = text
                    .strip_prefix("```")
                    .filter(|l| !l.contains(['`', '\n']))
                {
                    let mut new = b.clone();
                    new.set_plain("");
                    self.become_kind(n, new, Kind::Code(lang.trim().into()));
                    self.land(Caret::at(b.id, 0));
                    return true;
                }
            }
            Kind::Quote => {
                // An empty line at the end leaves the quote.
                if text.is_empty() {
                    self.turn(b.id, Kind::Text);
                } else if from == to && to == text.len() && text.ends_with('\n') {
                    let steps = self.undo.len();
                    let mut q = b.clone();
                    q.set_plain(text.trim_end_matches('\n'));
                    let mut p = Self::next_to(&b, Kind::Text);
                    p.tail = trailing(&b.tail).into();
                    q.tail.clear();
                    let ids = self.splice(n..n + 1, vec![q, p], false);
                    self.land(Caret::at(ids[1], 0));
                    self.joined(steps);
                } else {
                    return false;
                }
                return true;
            }
            k if k.is_verbatim() => return false,
            Kind::Rule => return self.write_below(b.id),
            _ => {}
        }
        if b.kind.is_item() && text.is_empty() {
            if b.depth > 0 {
                return self.nest(false);
            }
            self.turn(b.id, Kind::Text);
            return true;
        }
        let kind = match &b.kind {
            Kind::Check(_) => Kind::Check(false),
            Kind::Heading(_) => Kind::Text,
            k => k.clone(),
        };
        if from == to && from == 0 && !text.is_empty() {
            // Room above. The block itself, with everything in it, only moves down.
            let mut new = Self::next_to(&b, kind);
            new.ordinal = b.ordinal;
            self.insert(n, vec![new]);
            self.land(Caret::at(b.id, 0));
            return true;
        }
        let tree = self.tree(n);
        if to == text.len() && tree.len() > 1 && from == to {
            // Nothing to split off. The new item goes on top of the nested ones, or below them.
            let child = self.doc.blocks[n + 1].clone();
            let (at, new) = if child.kind.is_item() {
                let kind = match child.kind {
                    Kind::Check(_) => Kind::Check(false),
                    ref k => k.clone(),
                };
                let mut new = Self::next_to(&child, kind);
                new.ordinal = child.ordinal;
                (n + 1, new)
            } else {
                (tree.end, Self::next_to(&b, kind))
            };
            let ids = self.insert(at, vec![new]);
            self.land(Caret::at(ids[0], 0));
            return true;
        }
        let mut first = b.clone();
        first.set_plain(text[..from].trim_end_matches('\n'));
        first.guard();
        let mut second = Self::next_to(&b, kind);
        second.set_plain(text[to..].trim_start_matches([' ', '\n']));
        second.guard();
        second.tail.push_str(&b.tail);
        if b.kind.is_item() {
            // Tight lists stay tight, loose ones loose.
            let next = self.doc.blocks.get(n + 1);
            let sibling = |x: &&Block| x.kind.is_item() && x.depth == b.depth;
            let list = next.filter(sibling).is_some()
                || self.doc.blocks[..n].last().filter(sibling).is_some();
            if !list {
                first.tail.clear();
            }
        } else {
            first.tail.clear();
        }
        let ids = self.splice(n..n + 1, vec![first, second], false);
        self.land(Caret::at(ids[1], 0));
        true
    }
    /// An empty paragraph below a block, to go on writing.
    pub fn write_below(&mut self, id: u64) -> bool {
        let Some(n) = self.index(id) else {
            return false;
        };
        let end = self.tree(n).end;
        // Inside a list it stays in there, or what follows would lose its place.
        let new = match end == self.doc.blocks.len() {
            true => Block::new(Kind::Text, ""),
            false => Self::next_to(&self.doc.blocks[n], Kind::Text),
        };
        let ids = self.insert(end, vec![new]);
        self.land(Caret::at(ids[0], 0));
        true
    }
    /// Put a new block of `kind` where the caret is: in place of an empty paragraph, or below.
    pub fn add(&mut self, id: u64, mut new: Block) {
        let Some(n) = self.index(id) else { return };
        let b = &self.doc.blocks[n];
        let steps = self.undo.len();
        let depth = b.depth;
        let column = self.column(n, depth);
        let at = if b.kind == Kind::Text && b.text.is_empty() {
            new.tail.push_str(trailing(&b.tail));
            n..n + 1
        } else {
            let end = self.tree(n).end;
            end..end
        };
        new.depth = depth;
        new.shift(column as isize);
        let still = matches!(new.kind, Kind::Rule | Kind::Raw);
        let table = new.kind == Kind::Table;
        let ids = self.splice(at.clone(), vec![new], false);
        if still {
            if at.start + 1 == self.doc.blocks.len() {
                self.insert(at.start + 1, vec![Block::new(Kind::Text, "")]);
            }
            let next = self.doc.blocks[at.start + 1].id;
            self.land(Caret::at(next, 0));
        } else {
            let mut c = Caret::at(ids[0], 0);
            c.spot.cell = table.then_some((0, 0));
            self.land(c);
        }
        self.joined(steps);
    }

    /// Backspace at the start of a block. False when the field should delete in its text.
    pub fn backspace(&mut self) -> bool {
        let Some(c) = self.caret() else { return false };
        let start = self
            .fields
            .get(&c.spot)
            .is_some_and(|f| (f.anchor, f.focus) == (0, 0));
        if c.spot.cell.is_some() {
            return start;
        }
        let Some(n) = self.index(c.spot.block) else {
            return false;
        };
        if !start {
            return false;
        }
        let b = self.doc.blocks[n].clone();
        match &b.kind {
            Kind::Text => {}
            k if k.is_item() && b.depth > 0 => return self.nest(false),
            // Code and the like only go once they are empty.
            k if k.is_verbatim() && !b.text.is_empty() => return true,
            _ => {
                self.turn(b.id, Kind::Text);
                self.land(Caret::at(b.id, 0));
                return true;
            }
        }
        let Some(above) = n.checked_sub(1).map(|n| self.doc.blocks[n].clone()) else {
            return true;
        };
        if above.kind == Kind::Rule {
            self.splice(n - 1..n, vec![], false);
            self.land(Caret::at(b.id, 0));
        } else if above.is_prose() {
            self.unite(n - 1);
        } else if b.text.is_empty() {
            self.splice(n..n + 1, vec![], false);
            self.pick(above.id, above.id);
        } else {
            self.pick(above.id, above.id);
        }
        true
    }
    /// Delete at the end of a block. False when the field should delete in its text.
    pub fn delete(&mut self) -> bool {
        let Some(c) = self.caret().filter(|c| c.spot.cell.is_none()) else {
            return false;
        };
        let Some(n) = self.index(c.spot.block) else {
            return false;
        };
        let end = |f: &TextEdit| (f.anchor, f.focus) == (f.text.len(), f.text.len());
        if !self.fields.get(&c.spot).is_some_and(end) || !self.doc.blocks[n].is_prose() {
            return false;
        }
        match self.doc.blocks.get(n + 1).cloned() {
            Some(b) if b.is_prose() => self.unite(n),
            Some(b) if b.kind == Kind::Rule => {
                self.splice(n + 1..n + 2, vec![], false);
                self.land(c);
            }
            Some(b) => self.pick(b.id, b.id),
            None => {}
        }
        true
    }
    /// Append block `n + 1` to block `n`.
    fn unite(&mut self, n: usize) {
        let steps = self.undo.len();
        let mut a = self.doc.blocks[n].clone();
        let below = self.doc.blocks[n + 1].clone();
        if below.kind.is_item() {
            // Its children have to come out first.
            self.become_kind(n + 1, below.clone(), Kind::Text);
        }
        let b = self.doc.blocks[n + 1].clone();
        let (x, y) = (a.plain(), b.plain());
        a.set_plain(&(x.clone() + &y));
        a.tail.truncate(a.tail.trim_end().len());
        a.tail.push_str(trailing(&b.tail));
        let id = a.id;
        self.splice(n..n + 2, vec![a], false);
        self.land(Caret::at(id, x.len()));
        self.joined(steps);
    }

    /// Tab and Shift Tab on list items. True when there was something to nest.
    pub fn nest(&mut self, deeper: bool) -> bool {
        let caret = self.caret();
        let Some(r) = self.range() else { return false };
        let steps = self.undo.len();
        let mut n = r.start;
        let mut any = false;
        while n < r.end {
            let tree = self.tree(n);
            any |= if deeper {
                self.nest_one(n)
            } else {
                self.unnest_one(n)
            };
            n = tree.end;
        }
        if any {
            self.joined(steps);
            if let Some(c) = caret {
                self.land(c);
            }
        }
        any
    }
    fn nest_one(&mut self, n: usize) -> bool {
        let b = &self.doc.blocks[n];
        let above = self.doc.blocks[..n].iter().rfind(|x| x.depth <= b.depth);
        let Some(to) = above
            .filter(|x| x.depth == b.depth && x.kind.is_item() && b.kind.is_item())
            .map(|x| x.indent)
        else {
            return false;
        };
        let by = to as isize - b.column() as isize;
        let tree = self.tree(n);
        self.move_tree(tree, by, 1);
        self.renumber(n);
        true
    }
    /// A numbered item goes on with the list it now stands in, or starts one.
    fn renumber(&mut self, n: usize) {
        let b = &self.doc.blocks[n];
        if b.kind != Kind::Number {
            return;
        }
        let above = self.doc.blocks[..n].iter().rfind(|x| x.depth <= b.depth);
        let above = above.filter(|x| x.depth == b.depth && x.kind == Kind::Number);
        let number = above.map_or(1, |x| x.ordinal + 1).to_string();
        let at = b.lead.len() - b.lead.trim_start().len();
        let end = b.lead[at..].find(['.', ')']).map_or(at, |x| at + x);
        if b.lead[at..end] == number {
            return;
        }
        let by = number.len() as isize - (end - at) as isize;
        let tree = self.tree(n);
        let mut new = self.doc.blocks[tree.clone()].to_vec();
        new[0].lead.replace_range(at..end, &number);
        new[0].indent = new[0].indent.saturating_add_signed(by);
        new[0].text = shift(&new[0].text, false, by);
        for x in &mut new[1..] {
            x.shift(by);
        }
        self.splice(tree, new, false);
    }
    fn unnest_one(&mut self, n: usize) -> bool {
        let b = &self.doc.blocks[n];
        if b.depth == 0 {
            return false;
        }
        let above = |x: &&Block| x.kind.is_item() && x.depth + 1 == b.depth;
        let Some(parent) = self.doc.blocks[..n].iter().rfind(above) else {
            return false;
        };
        let (from, by) = (
            parent.indent,
            parent.column() as isize - b.column() as isize,
        );
        let depth = b.depth;
        let new = self.doc.blocks[n].indent.saturating_add_signed(by);
        let item = b.kind.is_item();
        let tree = self.tree(n);
        // What followed it under the same parent is now nested in it.
        let rest = self.doc.blocks[tree.end..]
            .iter()
            .take_while(|x| x.depth >= depth)
            .count();
        self.move_tree(tree.clone(), by, -1);
        if rest > 0 {
            let rest = tree.end..tree.end + rest;
            if item {
                self.move_tree(rest, new as isize - from as isize, 0);
            } else {
                self.move_tree(rest, by, -1);
            }
        }
        self.renumber(n);
        true
    }
    fn move_tree(&mut self, r: Range<usize>, by: isize, depth: isize) {
        let new = self.doc.blocks[r.clone()]
            .iter()
            .map(|b| {
                let mut b = b.clone();
                b.shift(by);
                b.depth = b.depth.saturating_add_signed(depth);
                b
            })
            .collect();
        self.splice(r, new, false);
    }

    // ── Whole blocks ───────────────────────────────────────────────────────

    pub fn pick(&mut self, from: u64, to: u64) {
        self.focus = None;
        self.picked = Some((from, to));
    }
    /// The picked blocks, or the one with the caret. What is nested in the last one belongs to it.
    pub fn range(&self) -> Option<Range<usize>> {
        let Some((a, b)) = self.picked else {
            let n = self.index(self.focus?.block)?;
            return Some(n..n + 1);
        };
        let (a, b) = (self.index(a)?, self.index(b)?);
        let (a, b) = (a.min(b), a.max(b));
        Some(a..self.tree(b).end)
    }
    /// The picked blocks as Markdown that stands on its own.
    pub fn copy(&self) -> String {
        let Some(r) = self.range() else {
            return String::new();
        };
        if r.len() == self.doc.blocks.len() {
            return self.doc.markdown();
        }
        let blocks = &self.doc.blocks[r];
        // Only what stands in a list has to come out of it.
        let top = blocks.iter().all(|b| b.depth > 0);
        let by = blocks.iter().map(Block::column).min().filter(|_| top);
        let mut out: String = blocks
            .iter()
            .map(|b| {
                let mut b = b.clone();
                b.shift(-(by.unwrap_or(0) as isize));
                b.source()
            })
            .collect();
        out.truncate(out.trim_end().len());
        out
    }
    pub fn cut(&mut self) -> String {
        let md = self.copy();
        self.remove();
        self.cut = Some(Cut {
            version: self.version,
            focus: self.caret(),
            picked: self.picked,
            md: md.clone(),
        });
        md
    }
    /// Pasting right after cutting is no edit at all: every byte is back where it was.
    fn put_back(&mut self, md: &str) -> bool {
        let same = self.cut.as_ref().is_some_and(|c| {
            (c.version, c.focus, c.picked) == (self.version, self.caret(), self.picked)
                && c.md == md
        });
        let Some(s) = self.undo.last().filter(|_| same).cloned() else {
            return false;
        };
        self.swap(s.at, s.new.len(), &s.old, None);
        self.redo.clear();
        self.undo.push(Step {
            at: s.at,
            old: s.new,
            new: s.old,
            before: s.after,
            after: self.caret(),
            open: false,
            stamp: self.stamp,
        });
        true
    }
    /// Children that lose their parent with `r` move up to where it was.
    fn free(&mut self, r: &Range<usize>) {
        while let Some(b) = self.doc.blocks.get(r.end) {
            let top = self.doc.blocks[r.clone()].iter().map(|b| b.depth).min();
            if b.depth <= top.unwrap_or(0) || !self.unnest_one(r.end) {
                break;
            }
        }
    }
    pub fn remove(&mut self) {
        let Some(r) = self.range() else { return };
        let steps = self.undo.len();
        self.free(&r);
        let mut new = vec![];
        if r.start == 0 && r.end == self.doc.blocks.len() {
            new.push(Block::new(Kind::Text, ""));
        }
        self.splice(r.clone(), new, false);
        self.repair(steps);
        let last = self.doc.blocks.len() - 1;
        let b = self.doc.blocks[r.start.min(last)].clone();
        let mut c = Caret::at(b.id, if r.start > last { usize::MAX } else { 0 });
        c.spot.cell = (b.kind == Kind::Table).then_some((0, 0));
        self.land(c);
        if b.kind == Kind::Rule || b.is_mermaid() || super::inline::image(&b.text).is_some() {
            self.pick(b.id, b.id);
        }
    }
    /// Write in place of the picked blocks, as typing over selected text does. The first one keeps
    /// what it is.
    pub fn replace(&mut self, text: &str) {
        let Some(r) = self.range() else { return };
        let steps = self.undo.len();
        self.free(&r);
        let mut like = self.doc.blocks[r.start].clone();
        like.ordinal = like.ordinal.saturating_sub(1);
        let kind = match &like.kind {
            Kind::Check(_) => Kind::Check(false),
            k if like.is_prose() => k.clone(),
            _ => Kind::Text,
        };
        let mut new = Self::next_to(&like, kind);
        new.set_plain(text.trim_start_matches([' ', '\t']));
        new.tail = trailing(&self.doc.blocks[r.end - 1].tail).into();
        let ids = self.splice(r, vec![new], false);
        self.repair(steps);
        self.land(Caret::at(ids[0], usize::MAX));
        // The rest of the word belongs to the same step.
        if let Some(s) = self.undo.last_mut() {
            s.open = !text.ends_with(char::is_whitespace);
        }
    }
    pub fn duplicate(&mut self) {
        let Some(r) = self.range() else { return };
        let r = r.start..self.tree(r.end - 1).end;
        let mut new = self.doc.blocks[r.clone()].to_vec();
        new.iter_mut().for_each(|b| b.id = 0);
        let steps = self.undo.len();
        let ids = self.insert(r.end, new);
        self.repair(steps);
        self.pick(ids[0], ids[ids.len() - 1]);
    }
    /// Move the picked blocks in front of block `gap`.
    pub fn move_to(&mut self, gap: usize) -> bool {
        let Some(r) = self.range() else { return false };
        let r = r.start..self.tree(r.end - 1).end;
        if gap >= r.start && gap <= r.end || gap > self.doc.blocks.len() {
            return false;
        }
        let steps = self.undo.len();
        let mut run = self.doc.blocks[r.clone()].to_vec();
        // It stands as deep as what follows it.
        let depth = self.doc.blocks.get(gap).map_or(0, |b| b.depth);
        let column = self.column(gap, depth) as isize;
        // Picked blocks may start deep in a list and end above it. Every top one lands at `depth`.
        let (mut top, mut by, mut deep) = (usize::MAX, 0, 0);
        for b in &mut run {
            if b.depth < top {
                top = b.depth;
                by = column - b.column() as isize;
                deep = depth as isize - b.depth as isize;
            }
            b.shift(by);
            b.depth = b.depth.saturating_add_signed(deep);
        }
        let ids: Vec<u64> = run.iter().map(|b| b.id).collect();
        self.splice(r.clone(), vec![], false);
        let to = if gap > r.start { gap - r.len() } else { gap };
        // Removing everything leaves an empty paragraph, but then there is no other gap.
        self.insert(to, run);
        self.renumber(to);
        self.repair(steps);
        self.pick(ids[0], ids[ids.len() - 1]);
        true
    }

    // ── Paste, merge ───────────────────────────────────────────────────────

    /// Insert text at the caret, or in place of the picked blocks.
    pub fn paste(&mut self, text: &str) {
        self.paste_from(text, Source::Text);
    }
    pub fn paste_from(&mut self, md: &str, from: Source) {
        if from == Source::Zack && self.put_back(md) {
            return;
        }
        let steps = self.undo.len();
        let text = md.replace("\r\n", "\n");
        let words = text.trim_matches('\n');
        let mut new = Doc::parse(match from {
            Source::Zack => md,
            _ => md.trim_matches(['\n', '\r']),
        })
        .blocks;
        for b in &mut new {
            b.id = 0;
        }
        let one = new.len() == 1 && new[0].kind == Kind::Text;
        if let Some(r) = self.picked.and_then(|_| self.range()) {
            if one {
                self.replace(words);
                return self.pause();
            }
            self.free(&r);
            self.settle_in(&mut new, r.start);
            let known = 0..new.len();
            let ids = self.put(r, new, false, known);
            self.mend(steps, &ids);
            return self.land_on(ids[ids.len() - 1]);
        }
        let Some(c) = self.caret() else { return };
        let Some(n) = self.index(c.spot.block) else {
            return;
        };
        let b = self.doc.blocks[n].clone();
        if b.kind == Kind::Rule {
            self.write_below(b.id);
            self.paste_from(md, from);
            return self.joined(steps);
        }
        let (at, to) = (c.anchor.min(c.focus), c.anchor.max(c.focus));
        let plain = self.text(c.spot).unwrap_or_default();
        // In code, in a cell and in the middle of a line the clipboard is only text.
        let line = from == Source::Text && !words.contains('\n') && !plain.is_empty();
        if !b.is_prose() || c.spot.cell.is_some() || one || line {
            let code = !b.is_prose() && c.spot.cell.is_none();
            self.pause();
            if let Some(f) = self.field(c.spot) {
                f.insert(if code { &text } else { words });
            }
            self.typed(c.spot);
            self.pause();
            self.land_here();
            return;
        }
        self.settle_in(&mut new, n);
        if (at, to) == (0, 0) && !plain.is_empty() {
            // In front of a block that stays as it is.
            let known = 0..new.len();
            let ids = self.put(n..n, new, false, known);
            self.mend(steps, &ids);
            return self.land_on(ids[ids.len() - 1]);
        }
        // In an empty block the paste takes its place, otherwise it goes between the two halves.
        let mut all = vec![];
        if at > 0 {
            let mut first = b.clone();
            if at < plain.len() {
                first.set_plain(plain[..at].trim_end_matches('\n'));
                first.guard();
            }
            if to < plain.len() {
                first.tail.truncate(first.tail.trim_end().len());
            }
            all.push(first);
        }
        let known = all.len()..all.len() + new.len();
        let last = known.end - 1;
        all.append(&mut new);
        if to < plain.len() {
            let kind = match &b.kind {
                Kind::Heading(_) => Kind::Text,
                k => k.clone(),
            };
            let mut rest = Self::next_to(&b, kind);
            rest.set_plain(plain[to..].trim_start_matches([' ', '\n']));
            rest.guard();
            all.push(rest);
        }
        // An empty page takes the end of what is pasted.
        if !(self.doc.blocks.len() == 1 && b.source().is_empty())
            && let Some(x) = all.last_mut()
        {
            x.tail.truncate(x.tail.trim_end().len());
            x.tail.push_str(trailing(&b.tail));
        }
        // Children of a list item stay behind everything that was pasted.
        let ids = self.put(n..n + 1, all, false, known.clone());
        self.mend(steps, &ids[known]);
        self.land_on(ids[last]);
    }
    /// Make blocks from elsewhere stand as deep as block `n`.
    fn settle_in(&self, new: &mut [Block], n: usize) {
        let depth = self.doc.blocks[n].depth;
        let column = self.column(n, depth) as isize;
        for b in new {
            b.shift(column);
            b.depth += depth;
        }
    }
    /// The caret behind a block that was just put there.
    fn land_on(&mut self, id: u64) {
        let mut c = Caret::at(id, usize::MAX);
        if let Some(b) = self.block(id).filter(|b| b.kind == Kind::Table) {
            let rows = b.cells();
            let wide = rows.first().map_or(1, Vec::len);
            c.spot.cell = Some((rows.len().max(1) - 1, wide.max(1) - 1));
        }
        self.land(c);
    }
    fn land_here(&mut self) {
        let c = self.caret();
        if let Some(s) = self.undo.last_mut() {
            s.after = c;
        }
    }
    /// Blocks whose parent is gone move up until they have one.
    fn repair(&mut self, steps: usize) {
        self.mend(steps, &[]);
    }
    /// [`Self::repair`], except for the blocks in `well`: they came with their parents.
    fn mend(&mut self, steps: usize, well: &[u64]) {
        let well: HashSet<u64> = well.iter().copied().collect();
        // Only what the last steps changed, and what stood nested below that, can have another
        // parent now. However odd the rest of the page is, it stays as it was written.
        let all = self.doc.blocks.len();
        let done = self.undo.get(steps..).unwrap_or_default();
        let known = !done.is_empty() && self.undo.len() < STEPS;
        let (from, to) = if known {
            // Every step moves what stands below it, also what a step before it changed.
            let (mut from, mut to) = (all, 0);
            for s in done {
                (from, to) = (from.min(s.at), to.max(s.at + s.old.len()));
                to = to - s.old.len() + s.new.len();
            }
            let to = to.min(all);
            let rest = self.doc.blocks[to..].iter();
            (from, to + rest.take_while(|b| b.depth > 0).count())
        } else {
            (0, all)
        };
        for n in from..to {
            if well.contains(&self.doc.blocks[n].id) {
                continue;
            }
            // Once to a parent and once to its column. An item behind another marker in the same line,
            // as in `* *`, has no column of its own to move to.
            for _ in 0..2 {
                let b = &self.doc.blocks[n];
                let (depth, column) = (b.depth, b.column());
                let above = self.doc.blocks[..n].iter().rfind(|b| b.depth < depth);
                let parent = above.filter(|b| b.kind.is_item() && b.depth + 1 == depth);
                let (by, deep) = match parent {
                    _ if depth == 0 => break,
                    // Another parent than before may need more room for its number.
                    Some(p)
                        if !b.lead.contains('\t')
                            && (column < p.indent
                                || column > p.indent + 3
                                || column != p.indent && !b.kind.is_item()) =>
                    {
                        (p.indent as isize - column as isize, 0)
                    }
                    Some(_) => break,
                    None => (-(column as isize), -(depth as isize)),
                };
                let tree = self.tree(n);
                let caret = self.caret();
                self.move_tree(tree, by, deep);
                if let Some(c) = caret {
                    self.land(c);
                }
            }
        }
        self.joined(steps);
    }

    /// Take another version of the page. Blocks that are the same in both stay who they are, with the
    /// caret in them, and what was done to them can still be undone.
    fn adopt(&mut self, md: &str) {
        let old = std::mem::replace(&mut self.doc, Doc::parse(md));
        let next = old.next;
        self.doc.next += next;
        for b in &mut self.doc.blocks {
            b.id += next;
        }
        let pairs = super::merge::matches(&old.blocks, &self.doc.blocks);
        let mut moved = vec![];
        let mut tails = HashMap::new();
        let (mut x, mut y) = (0, 0);
        let end = (old.blocks.len(), self.doc.blocks.len());
        for (a, b) in pairs.into_iter().chain([end]) {
            // The same number of blocks in between: the same blocks, edited.
            if a - x == b - y {
                for n in 0..a - x {
                    self.doc.blocks[y + n].id = old.blocks[x + n].id;
                }
            }
            if a > x || b > y {
                moved.push(Moved {
                    at: x,
                    was: a - x,
                    now: b - y,
                });
            }
            if let (Some(o), Some(n)) = (old.blocks.get(a), self.doc.blocks.get_mut(b)) {
                n.id = o.id;
                // A blank just typed at the end of a line stays part of the text.
                let own = o.lead.clone() + &o.text;
                if (&n.kind, n.depth) == (&o.kind, o.depth)
                    && let Some(tail) = n.source().strip_prefix(&own)
                {
                    n.tail = tail.into();
                    (n.lead, n.text) = (o.lead.clone(), o.text.clone());
                }
                if n.tail != o.tail {
                    tails.insert(o.id, (o.tail.clone(), n.tail.clone()));
                }
            }
            (x, y) = (a + 1, b + 1);
        }
        // The field with the caret stays that field, also with another text in it.
        let here = self.focus.take();
        let fields = std::mem::take(&mut self.fields);
        for (spot, mut f) in fields {
            let Some(text) = self.text(spot) else {
                continue;
            };
            if here == Some(spot) {
                put(&mut f, &text);
            }
            if text == f.text {
                self.fields.insert(spot, f);
            }
        }
        let undo = std::mem::take(&mut self.undo);
        self.undo = carry(undo, true, moved.clone(), &tails);
        let redo = std::mem::take(&mut self.redo);
        self.redo = carry(redo, false, moved, &tails);
        self.version += 1;
        let known = |id: u64| self.doc.blocks.iter().any(|b| b.id == id);
        if self.picked.is_some_and(|(a, b)| !known(a) || !known(b)) {
            self.picked = None;
        }
        self.focus = here.filter(|s| self.fields.contains_key(s));
        if self.focus.is_some() {
            self.picked = None;
        }
    }
    /// Merge what somebody else saved into the open page. `base` is what both started from.
    pub fn merge(&mut self, base: &str, theirs: &str) {
        let (md, clashes) = super::merge(base, &self.doc.markdown(), theirs);
        if md != self.doc.markdown() {
            self.adopt(&md);
        }
        let mut at = 0;
        let spans: Vec<(u64, Range<usize>)> = self
            .doc
            .blocks
            .iter()
            .map(|b| {
                let start = at + b.lead.len();
                at += b.source().len();
                (b.id, start..(start + b.text.len()).max(start + 1))
            })
            .collect();
        self.disputes = clashes
            .into_iter()
            .map(|c| Dispute {
                mine: spans
                    .iter()
                    .filter(|(_, s)| s.start < c.at.end && s.end > c.at.start)
                    .map(|x| x.0)
                    .collect(),
                before: spans.iter().find(|x| x.1.start >= c.at.end).map(|x| x.0),
                theirs: c.theirs,
                there: c.there,
                base: c.base,
            })
            .collect();
        self.theirs = theirs.into();
    }
    /// What the page stands against since the last merge: their version, and the one before both in
    /// the places nobody decided yet.
    pub fn base(&self) -> String {
        let open = self.disputes.iter().map(|d| (&d.there, &*d.base));
        super::resolved(&self.theirs, open)
    }
    pub fn settle(&mut self, n: usize, pick: Pick) {
        if n >= self.disputes.len() {
            return;
        }
        let d = self.disputes.remove(n);
        if pick == Pick::Mine {
            return;
        }
        let mut new = vec![];
        if !d.theirs.trim().is_empty() {
            new = Doc::parse(&d.theirs).blocks;
            for b in &mut new {
                b.id = 0;
            }
        }
        let steps = self.undo.len();
        let mut mine: Vec<usize> = d.mine.iter().filter_map(|id| self.index(*id)).collect();
        mine.sort_unstable();
        let gap = d.before.and_then(|b| self.index(b));
        let gap = gap.unwrap_or(self.doc.blocks.len());
        let r = match (mine.first().copied(), mine.last()) {
            (Some(a), Some(b)) if pick == Pick::Theirs && b - a < mine.len() => a..*b + 1,
            (Some(a), _) if pick == Pick::Theirs => {
                // Only my blocks go, not what somebody put between them.
                for n in mine[1..].iter().rev() {
                    self.splice(*n..n + 1, vec![], false);
                }
                a..a + 1
            }
            (_, Some(b)) => b + 1..b + 1,
            _ => gap..gap,
        };
        let known = 0..new.len();
        self.put(r, new, false, known);
        self.repair(steps);
        // Their blocks may stand in a list, which their own text does not tell.
        let read = Doc::parse(&self.doc.markdown()).blocks;
        if read.len() == self.doc.blocks.len() {
            for (b, r) in self.doc.blocks.iter_mut().zip(read) {
                if (&b.kind, &b.text) == (&r.kind, &r.text) {
                    (b.depth, b.indent) = (r.depth, r.indent);
                }
            }
        }
    }
}

/// A stretch of blocks that a merge replaced, in the page before it.
#[derive(Clone, Copy, Debug)]
struct Moved {
    at: usize,
    was: usize,
    now: usize,
}
/// Steps that lead away from a page, one behind the other, made to fit the page after a merge. Those
/// that touch what the merge changed are left out. `back` for undo.
fn carry(
    steps: Vec<Step>,
    back: bool,
    mut moved: Vec<Moved>,
    tails: &HashMap<u64, (String, String)>,
) -> Vec<Step> {
    let same = |a: &Block, b: &Block| {
        (a.id, &a.kind, a.depth) == (b.id, &b.kind, b.depth) && a.source() == b.source()
    };
    let mut out = vec![];
    for mut s in steps.into_iter().rev() {
        // Steps are recorded with their neighbours. Only what they really changed counts.
        let pairs = || s.old.iter().zip(&s.new);
        let head = pairs().take_while(|(a, b)| same(a, b)).count();
        let ends = s.old.iter().rev().zip(s.new.iter().rev());
        let tail = ends.take_while(|(a, b)| same(a, b)).count();
        let tail = tail.min(s.old.len().min(s.new.len()) - head);
        for list in [&mut s.old, &mut s.new] {
            list.truncate(list.len() - tail);
            list.drain(..head);
            for b in list {
                if let Some((was, now)) = tails.get(&b.id)
                    && b.tail == *was
                {
                    b.tail.clone_from(now);
                }
            }
        }
        s.at += head;
        let (here, there) = if back {
            (s.new.len(), s.old.len())
        } else {
            (s.old.len(), s.new.len())
        };
        let (from, to) = (s.at, s.at + here);
        let by = there as isize - here as isize;
        // How far the merge moved this place.
        let shift: isize = moved
            .iter()
            .filter(|m| m.at + m.was <= from)
            .map(|m| m.now as isize - m.was as isize)
            .sum();
        let before = |m: &Moved| m.at + m.was <= from;
        let behind = |m: &Moved| !before(m) && m.at >= to;
        let hit: Vec<Moved> = moved
            .iter()
            .copied()
            .filter(|m| !before(m) && !behind(m))
            .collect();
        for m in &mut moved {
            if behind(m) {
                m.at = m.at.saturating_add_signed(by);
            }
        }
        if let (Some(a), Some(z)) = (hit.first(), hit.last()) {
            // It is part of what the merge changed from here on.
            let (at, end) = (a.at.min(from), (z.at + z.was).max(to));
            let whole = Moved {
                at,
                was: (end - at).saturating_add_signed(by),
                now: end - at + hit.iter().map(|m| m.now).sum::<usize>()
                    - hit.iter().map(|m| m.was).sum::<usize>(),
            };
            let n = moved.iter().take_while(|m| before(m)).count();
            moved.splice(n..n + hit.len(), [whole]);
        } else if here + there > 0 {
            s.at = s.at.saturating_add_signed(shift);
            out.push(s);
        }
    }
    out.reverse();
    out
}

// ── Tables ─────────────────────────────────────────────────────────────────

/// What Markdown drops around the text of a cell. Any other white space is part of it.
const BLANK: [char; 3] = [' ', '\t', '\r'];

/// The cells of one line of a table, without the white space around them.
fn cells(line: &str) -> Vec<Range<usize>> {
    let mut bars = vec![];
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        if c == '|' && !escaped {
            bars.push(at);
        }
        escaped = c == '\\' && !escaped;
    }
    let body = line.len() - line.trim_start_matches(BLANK).len();
    let end = line.trim_end_matches(BLANK).len();
    let mut edges = vec![];
    if bars.first() != Some(&body) {
        edges.push(body);
    }
    edges.extend(bars.iter().map(|b| b + 1));
    if bars.last().is_none_or(|b| b + 1 != end) {
        edges.push(end + 1);
    }
    edges
        .windows(2)
        .map(|w| {
            let cell = &line[w[0]..(w[1] - 1).max(w[0])];
            let from = w[0] + (cell.len() - cell.trim_start_matches(BLANK).len());
            from..from + cell.trim_matches(BLANK).len()
        })
        .collect()
}

/// The text of a cell as it stands between two bars. A line break is written `<br>`. A bar in the
/// text and somebody's own `<br>` need a backslash, and then every backslash in front of one of the
/// three needs one too. Behind a backslash at the end comes a blank: some readers take any bar right
/// behind one for text.
pub(super) fn cell_source(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut run = 0;
    for (at, c) in text.char_indices().filter(|c| c.1 != '\r') {
        let own = c == '|' || text[at..].starts_with("<br>");
        if own || c == '\n' {
            out.extend(std::iter::repeat_n('\\', run + usize::from(own)));
        }
        run = if c == '\\' { run + 1 } else { 0 };
        match c {
            '\n' => out.push_str("<br>"),
            c => out.push(c),
        }
    }
    if run > 0 {
        out.push(' ');
    }
    out
}
/// The opposite of [`cell_source`].
fn cell_text(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while !rest.is_empty() {
        let run = rest.len() - rest.trim_start_matches('\\').len();
        let next = &rest[run..];
        let (keep, put, skip) = if let Some(r) = next.strip_prefix('|') {
            (run / 2, "|", rest.len() - r.len())
        } else if next.starts_with("<br>") {
            let own = !run.is_multiple_of(2);
            (run / 2, if own { "<br>" } else { "\n" }, run + 4)
        } else {
            let len = next.chars().next().map_or(0, char::len_utf8);
            (run, &next[..len], run + len)
        };
        out.push_str(&rest[..keep]);
        out.push_str(put);
        rest = &rest[skip..];
    }
    out
}

impl Block {
    /// The rows of a table: the head first, without the line of dashes.
    pub fn cells(&self) -> Vec<Vec<String>> {
        if self.kind != Kind::Table {
            return vec![];
        }
        let lines = self.lines().0;
        let width = lines.first().map_or(0, |l| cells(l).len());
        let rows = lines.iter().enumerate().filter(|(n, _)| *n != 1);
        rows.map(|(_, l)| {
            let mut row: Vec<String> = cells(l).into_iter().map(|r| cell_text(&l[r])).collect();
            row.resize(width, String::new());
            row
        })
        .collect()
    }
    /// `-1` left, `0` centre, `1` right, for every column.
    pub fn aligns(&self) -> Vec<i8> {
        let lines = self.lines().0;
        let Some(l) = lines.get(1) else {
            return vec![];
        };
        cells(l)
            .into_iter()
            .map(
                |r| match (l[r.clone()].starts_with(':'), l[r].ends_with(':')) {
                    (true, true) => 0,
                    (false, true) => 1,
                    _ => -1,
                },
            )
            .collect()
    }
    fn edit_lines(&mut self, f: impl Fn(usize, &str) -> Option<String>) {
        let text = self.plain();
        let new: Vec<String> = text
            .split('\n')
            .enumerate()
            .filter_map(|(n, l)| f(n, l))
            .collect();
        self.set_plain(&new.join("\n"));
    }
    /// Replace one cell. The others, their padding and the bars stay as they are.
    pub fn set_cell(&mut self, row: usize, col: usize, text: &str) {
        let known = self.cells();
        if known.get(row).and_then(|r| r.get(col)).map(String::as_str) == Some(text) {
            return;
        }
        let at = if row == 0 { 0 } else { row + 1 };
        let new = cell_source(text);
        let old = self.clone();
        self.edit_lines(|n, l| {
            if n != at {
                return Some(l.into());
            }
            let mut l = l.to_string();
            while cells(&l).len() <= col {
                let end = l.trim_end().len();
                l.truncate(end);
                l.push_str(if l.ends_with('|') { "  |" } else { " |  |" });
            }
            let old: Vec<String> = cells(&l).into_iter().map(|r| l[r].to_string()).collect();
            let mut row = old.clone();
            row[col] = new.trim_matches(BLANK).into();
            let r = cells(&l).swap_remove(col);
            if r.is_empty() && !new.is_empty() {
                // `||` and `|  |` both end up as `| new |`.
                let from = l[..r.start].rfind('|').map_or(0, |b| b + 1);
                let to = l[r.end..].find('|').map_or(l.len(), |b| r.end + b);
                l.replace_range(from..to, &format!(" {new} "));
            } else {
                l.replace_range(r, &new);
            }
            // Without its outer bars a row can lose an empty cell at its ends.
            let still = cells(&l).into_iter().map(|r| &l[r]).eq(row.iter());
            Some(if still { l } else { barred(&row) })
        });
        // Nor may the row look like something else than a row now.
        let whole = |b: &Self| {
            let read = Doc::parse(&b.plain()).blocks;
            read.len() == 1 && read[0].kind == Kind::Table
        };
        let bare = |b: &Self| {
            let line = b
                .plain()
                .lines()
                .nth(at)
                .map(|l| l.trim_start().to_string());
            line.is_none_or(|l| !l.starts_with('|'))
        };
        if bare(self) && whole(&old) && !whole(self) {
            self.edit_lines(|n, l| {
                let row = cells(l).into_iter().map(|r| &l[r]).collect::<Vec<_>>();
                Some(if n == at { barred(&row) } else { l.into() })
            });
        }
    }
}
fn barred<S: AsRef<str>>(row: &[S]) -> String {
    let row: Vec<&str> = row.iter().map(AsRef::as_ref).collect();
    format!("| {} |", row.join(" | "))
}

impl Editor {
    /// The cell under this one, or a new row, or out of the table.
    fn cell_below(&mut self, spot: Spot) -> bool {
        let (Some((r, c)), Some(b)) = (spot.cell, self.block(spot.block)) else {
            return false;
        };
        let rows = b.cells();
        if r + 1 < rows.len() {
            let spot = Spot {
                cell: Some((r + 1, c)),
                ..spot
            };
            self.place(Caret {
                spot,
                anchor: 0,
                focus: usize::MAX,
            });
            return true;
        }
        if r > 0 && rows[r].iter().all(String::is_empty) {
            // Enter in an empty last row leaves the table, as it leaves a list.
            let steps = self.undo.len();
            self.table_row(spot, false);
            self.write_below(spot.block);
            self.joined(steps);
            return true;
        }
        self.table_row(spot, true);
        true
    }
    /// The next or previous cell. Tab behind the last one adds a row.
    pub fn cell_step(&mut self, forward: bool) -> bool {
        let Some(spot) = self.focus else { return false };
        let (Some((r, c)), Some(b)) = (spot.cell, self.block(spot.block)) else {
            return false;
        };
        let rows = b.cells();
        let width = rows.first().map_or(1, Vec::len);
        let at = r * width + c;
        let to = if forward {
            at + 1
        } else {
            at.saturating_sub(1)
        };
        if to >= rows.len() * width {
            self.table_row(spot, true);
        }
        let spot = Spot {
            cell: Some((to / width, to % width)),
            ..spot
        };
        self.place(Caret {
            spot,
            anchor: 0,
            focus: usize::MAX,
        });
        true
    }
    fn table(&mut self, spot: Spot, f: impl FnOnce(&mut Block), cell: (usize, usize)) {
        let Some(n) = self.index(spot.block) else {
            return;
        };
        let mut b = self.doc.blocks[n].clone();
        f(&mut b);
        self.splice(n..n + 1, vec![b], false);
        let mut c = Caret::at(spot.block, 0);
        c.spot.cell = Some(cell);
        self.land(c);
    }
    /// Add a row below, or take this one out.
    pub fn table_row(&mut self, spot: Spot, add: bool) {
        let Some((r, c)) = spot.cell else { return };
        let width = self
            .block(spot.block)
            .and_then(|b| Some(b.cells().first()?.len()))
            .unwrap_or(1);
        // The head cannot go. Its new row stands below the line of dashes.
        let line = if r == 0 { 1 } else { r + 1 };
        if !add && r == 0 {
            return;
        }
        let empty = format!("|{}", "  |".repeat(width));
        let to = if add { r + 1 } else { r - 1 };
        self.table(
            spot,
            |b| {
                b.edit_lines(|n, l| match (n == line, add) {
                    (true, true) => Some(format!("{l}\n{empty}")),
                    (true, false) => None,
                    _ => Some(l.into()),
                });
            },
            (to, c),
        );
    }
    /// Add a column to the right, or take this one out.
    pub fn table_column(&mut self, spot: Spot, add: bool) {
        let Some((r, c)) = spot.cell else { return };
        let width = self
            .block(spot.block)
            .and_then(|b| Some(b.cells().first()?.len()))
            .unwrap_or(1);
        if !add && width < 2 {
            return;
        }
        let to = if add { c + 1 } else { c.min(width - 2) };
        self.table(
            spot,
            |b| {
                b.edit_lines(|n, l| {
                    // Every line gets its outer bars, or the parts would not line up.
                    let mut row: Vec<&str> = cells(l).into_iter().map(|r| &l[r]).collect();
                    // A row may have more cells than the head. Nobody sees them, but they stay.
                    row.resize(row.len().max(width), if n == 1 { "---" } else { "" });
                    if add {
                        row.insert(c + 1, if n == 1 { "---" } else { "" });
                    } else {
                        row.remove(c);
                    }
                    Some(barred(&row))
                });
            },
            (r, to),
        );
    }
}

/// A new block for the `/` menu.
pub fn fresh(kind: Kind) -> Block {
    match kind {
        Kind::Table => {
            let mut b = Block::new(Kind::Table, "");
            b.text = "|  |  |\n| --- | --- |\n|  |  |".into();
            b
        }
        k => Block::new(k, ""),
    }
}
