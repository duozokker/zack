//! Deterministic domain-to-skill export of published workspace knowledge.
use crate::{
    Tx, links,
    scope::{self, Viewer, object_ref, open},
    wire::{db, instant, json},
};
use chrono::SecondsFormat;
use std::{collections::HashSet, fmt::Write, ops::Range};
use zack_proto::*;

// The linearity test counts scanner work independently of CPU scheduling.
// Each test thread owns its counter. No instrumentation in the server.
#[cfg(test)]
thread_local! {
    static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
fn scanned(bytes: usize) {
    VISITS.set(VISITS.get() + bytes);
}

/// Hard ceiling for `SKILL.md` lines.
const ENTRY_LINES: usize = 349;
/// Bytes of steps copied into `SKILL.md`. Without it a few endless lines double the bundle.
const ENTRY_STEPS: usize = 64 * 1024;
/// Index entries kept in `SKILL.md` before the list moves to `references/index.md`.
const INDEX_ENTRIES: usize = 120;
const CONTENTS_ABOVE: usize = 200;
/// Limits on the selected rows, checked before any of them are collected.
const MAX_PAGES: i64 = 2_000;
const MAX_BYTES: i64 = 12 * 1024 * 1024;
/// Allowance for the generated text and JSON around each page or fact.
const ROW_BYTES: i64 = 512;

#[derive(serde::Deserialize)]
struct Source {
    id: Id,
    slug: String,
    title: String,
    markdown: String,
    purpose: Purpose,
    rev: i64,
    created_at: Time,
    updated_at: Time,
    author: String,
    project: Option<String>,
    /// Note and quote of the version's evidence. Judged with the page, never exported.
    proof: String,
    /// The page the evidence cites, if that page may be exported too.
    source: Option<String>,
    facts: Vec<SourceFact>,
}
#[derive(serde::Deserialize)]
struct SourceFact {
    id: Id,
    rev: i64,
    kind: String,
    text: String,
    source_ref: String,
    author: String,
    valid_from: Time,
    valid_until: Option<Time>,
}

/// Shared pages of workspace $1 whose current version a human wrote or accepted. `text` is
/// that immutable version with LF line ends. The pattern only spares pages that cannot opt
/// in the trip to `opt_in`, which decides.
const REVIEWED: &str = r#"reviewed AS (
    SELECT p.id,p.slug,p.title,p.purpose,p.rev,p.current_rev,p.created_at,p.updated_at,p.project_id,v.author_id,v.evidence,
        replace(replace(v.markdown,E'\r\n',E'\n'),E'\r',E'\n')||E'\n' AS text
    FROM pages p
    JOIN page_versions v ON v.workspace_id=$1 AND v.page_id=p.id AND v.rev=p.current_rev AND v.scope='workspace'
    JOIN actors a ON a.workspace_id=$1 AND a.id=v.author_id
    WHERE p.workspace_id=$1 AND p.scope='workspace' AND p.archived_at IS NULL AND v.markdown LIKE '---%portable:%'
    AND (a.kind='human' OR EXISTS (
        SELECT FROM proposals s JOIN actors r ON r.workspace_id=$1 AND r.id=s.reviewer_id AND r.kind='human'
        WHERE s.workspace_id=$1 AND s.op='page.save' AND s.target_id=p.id AND s.state='accepted' AND s.base_rev+1=p.current_rev))
)"#;

/// The next reviewed pages after $2, each up to and including the first line after the
/// opening one that starts with `---`. No other line can close the front matter.
const HEADS: &str = r#"SELECT id,current_rev,
    split_part(text,E'\n---',1)||E'\n---'||split_part(split_part(text,E'\n---',2),E'\n',1)||E'\n'
    FROM reviewed WHERE id>$2 AND strpos(text,E'\n---')>0 ORDER BY id LIMIT $3"#;
/// Heads held in memory at once. Each is at most as long as a page.
const HEADS_AT_ONCE: i64 = 64;

/// What may leave the workspace. Nothing does by default.
///
/// `approved`: reviewed pages whose text opts in, see `opt_in`. $9 to $12 are the verdicts:
/// page, version and the characters to cut from its text. A verdict counts for the version
/// it was made on, so it cannot reach text nobody checked, and everything else about the
/// page is judged again here.
///
/// `portable`: approved pages, and facts on them that a human recorded, whose chain of
/// sources ends in an approved page. What rests on an issue, a comment, a request, a contact, a
/// note on one or an agent's fact never gets here, because those are no `node`.
const PORTABLE: &str = r#"approved AS (
    SELECT r.*,left(r.text,o.at)||substr(r.text,o.at+o.len+1) AS markdown
    FROM reviewed r JOIN unnest($9::uuid[],$10::bigint[],$11::int[],$12::int[]) o(id,rev,at,len)
    ON o.id=r.id AND o.rev=r.current_rev
), nodes(ref,source) AS (
    SELECT 'page:'||id,CASE WHEN evidence->>'source_ref' ~ '^((issue|comment|request|contact|contact_note|fact):|Z-|ZCK-)' THEN evidence->>'source_ref' END
    FROM approved
    UNION ALL
    SELECT 'fact:'||f.id,f.source_ref
    FROM memory_facts f JOIN approved p ON p.id=f.page_id JOIN actors a ON a.workspace_id=$1 AND a.id=f.author_id
    WHERE f.workspace_id=$1 AND f.archived_at IS NULL AND a.kind='human'
), portable(ref) AS (
    SELECT ref FROM nodes WHERE source IS NULL
    UNION
    SELECT n.ref FROM nodes n JOIN portable o ON o.ref=n.source
)"#;

/// One statement reads everything in the bundle, so it is a single snapshot. The nil reader
/// owns nothing, which limits facts to what every member can see. The pages are null, and
/// never collected, when the selection is over budget.
const SNAPSHOT: &str = r#"selected AS (
    SELECT p.* FROM approved p WHERE 'page:'||p.id IN (SELECT ref FROM portable)
    AND ($3::uuid IS NULL OR p.project_id=$3) AND ($4::uuid[] IS NULL OR p.id=ANY($4))
), stated AS (
    SELECT f.* FROM memory_facts f JOIN selected p ON p.id=f.page_id
    WHERE f.workspace_id=$1 AND f.valid_from<=$5 AND (f.valid_until IS NULL OR f.valid_until>$5)
    AND 'fact:'||f.id IN (SELECT ref FROM portable)
    AND FACT_OPEN
), size AS (
    SELECT (SELECT count(*) FROM selected) AS pages,
        (SELECT coalesce(sum(octet_length(markdown)+octet_length(title)+$8),0) FROM selected)
        +(SELECT coalesce(sum(octet_length(text)+$8),0) FROM stated) AS bytes
) SELECT w.sync_seq,CASE WHEN s.pages<=$6 AND s.bytes<=$7 THEN (SELECT coalesce(jsonb_agg(jsonb_build_object(
        'id',p.id,'slug',p.slug,'title',p.title,'markdown',p.markdown,'purpose',p.purpose,'rev',p.rev,
        'created_at',p.created_at,'updated_at',p.updated_at,'author',a.name,'project',j.name,
        'proof',concat_ws(E'\n',p.evidence->>'note',p.evidence->>'quote'),
        'source',(SELECT o.ref FROM portable o WHERE o.ref=p.evidence->>'source_ref' AND o.ref LIKE 'page:%'),
        'facts',(SELECT coalesce(jsonb_agg(jsonb_build_object('id',f.id,'rev',f.rev,'kind',f.kind,'text',f.text,
            'source_ref',f.source_ref,'author',b.name,'valid_from',f.valid_from,'valid_until',f.valid_until)
            ORDER BY f.valid_from,f.id),'[]') FROM stated f
            JOIN actors b ON b.workspace_id=$1 AND b.id=f.author_id WHERE f.page_id=p.id)
    ) ORDER BY p.id),'[]')
    FROM selected p JOIN actors a ON a.workspace_id=$1 AND a.id=p.author_id
    LEFT JOIN projects j ON j.workspace_id=$1 AND j.id=p.project_id) END
    FROM workspaces w,size s WHERE w.id=$1"#;

/// Finds the opt-in of a page: its text starts with a YAML front matter block that has the
/// top-level entry `portable: true`. Returns the bytes to cut, which are the line of that
/// entry and blank ones after it, or the whole block when nothing else is in it. `text` has LF line ends and may
/// stop after the block.
///
/// The block has to be plain enough that every YAML reader agrees on its entries. What
/// `Front` does not know is no opt-in: anchors, aliases, tags, merge keys, `? ` keys,
/// escaped keys, unquoted keys that are no text, keys repeated in one mapping at any depth,
/// tabs as indentation, unusual white space in keys, unusual line breaks.
fn opt_in(text: &str) -> Option<Range<usize>> {
    const OPEN: &str = "---\n";
    if !text.starts_with(OPEN) {
        return None;
    }
    // Not even quotes may hold a document marker, so the first one ends the block.
    let mut end = OPEN.len();
    let fence = loop {
        let line = text[end..].split_inclusive('\n').next()?;
        if line.starts_with("---") {
            break line;
        }
        if line
            .strip_prefix("...")
            .is_some_and(|l| l.trim_start() != l)
        {
            return None;
        }
        end += line.len();
    };
    let front = &text[OPEN.len()..end];
    let odd = |c: char| {
        c.is_control() && !matches!(c, '\n' | '\t')
            || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
    };
    if !fence[3..].trim_matches([' ', '\t', '\n']).is_empty() || front.contains(odd) {
        return None;
    }
    let entry = Front { text: front, at: 0 }.portable()?;
    let alone = front[..entry.start].trim().is_empty() && front[entry.end..].trim().is_empty();
    Some(if alone {
        0..end + fence.len()
    } else {
        OPEN.len() + entry.start..OPEN.len() + entry.end
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Map,
    List,
}
/// Where a flow collection stands: before an entry, after its `:`, after text that may
/// still turn out to be a key, or after the whole entry.
#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Start,
    Value,
    Text,
    Done,
}
struct Key {
    name: String,
    /// Just after the colon.
    end: usize,
}
/// What a key written as `raw` is called, to compare it with others. Only single quotes
/// double an apostrophe. `None` for keys whose spelling does not settle that: escapes, as
/// `"\x70ortable"` is a way to write `portable`, several lines, unusual white space, and
/// unquoted keys that are no text.
fn key_name(raw: &str) -> Option<String> {
    // Any other white space at the end is part of the key.
    let raw = raw.trim_end_matches([' ', '\t', '\n']);
    if raw.contains(|c: char| c != ' ' && c.is_whitespace() || c.is_control()) {
        return None;
    }
    let inner = |quote| raw.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(name) = inner('\'') {
        Some(name.replace("''", "'"))
    } else if let Some(name) = inner('"') {
        (!name.contains('\\')).then(|| name.to_owned())
    } else {
        (!is_special(raw)).then(|| raw.to_owned())
    }
}
/// Whether some YAML 1.1 or 1.2 reader may take this unquoted key for something other than
/// text: a null, boolean, number or time. Those have many spellings, `11` is also `0xB`,
/// and in 1.1 `013` and `1:30` are numbers too. Text like `v2` or `2026-notes` is fine.
fn is_special(plain: &str) -> bool {
    let plain = plain.to_ascii_lowercase();
    if matches!(
        plain.as_str(),
        "" | "~" | "null" | "y" | "n" | "yes" | "no" | "true" | "false" | "on" | "off" | "=" | "<<"
    ) {
        return true;
    }
    let digits = plain.strip_prefix(['+', '-']).unwrap_or(&plain);
    if matches!(digits, ".inf" | ".nan") {
        return true;
    }
    // This also keeps the words out that Rust reads as floats.
    if !digits.starts_with(|c: char| c == '.' || c.is_ascii_digit()) {
        return false;
    }
    let digits = digits.replace('_', "");
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(rest) = digits.strip_prefix(prefix) {
            return rest.chars().all(|c| c.is_digit(radix));
        }
    }
    digits.parse::<f64>().is_ok() || is_base_60(&digits) || is_time(&digits)
}
/// `1:30` or `1:30:15.5`.
fn is_base_60(text: &str) -> bool {
    text.contains(':')
        && text.split(':').all(|part| {
            part.starts_with(|c: char| c.is_ascii_digit()) && part.parse::<f64>().is_ok()
        })
}
/// A date like `2026-12-27`, alone or with a time of day after it. `text` is in lowercase.
fn is_time(text: &str) -> bool {
    let end = text.find(['t', ' ']).unwrap_or(text.len());
    let (date, time) = text.split_at(end);
    let parts: Vec<_> = date.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 4
        && parts[1..].iter().all(|part| matches!(part.len(), 1 | 2))
        && parts.concat().bytes().all(|c| c.is_ascii_digit())
        && time
            .bytes()
            .all(|c| c.is_ascii_digit() || b"t z:.+-".contains(&c))
}
/// Reader for the YAML in front matter. It keeps no values, only finds where they end. All
/// nesting is read, because a quote or bracket opened deep inside can run on to column zero.
/// Every method returns `None` for what is malformed or unknown.
struct Front<'a> {
    text: &'a str,
    at: usize,
}
impl Front<'_> {
    fn byte(&self, at: usize) -> Option<u8> {
        #[cfg(test)]
        scanned(1);
        self.text.as_bytes().get(at).copied()
    }
    /// Whether white space or the end is at `at`.
    fn gap(&self, at: usize) -> bool {
        matches!(self.byte(at), None | Some(b' ' | b'\t' | b'\n'))
    }
    /// First position from `at` that holds none of `set`.
    fn skip(&self, at: usize, set: &[u8]) -> usize {
        at + run(&self.text.as_bytes()[at..], |c| set.contains(&c))
    }
    /// Start of the line after the one at `at`.
    fn next_line(&self, at: usize) -> usize {
        let next = self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |n| at + n + 1);
        #[cfg(test)]
        scanned(next - at);
        next
    }
    /// Start of the next line, if this one holds only white space or a comment from `at` on.
    fn line_end(&self, at: usize) -> Option<usize> {
        let at = self.skip(at, b" \t");
        match self.byte(at) {
            None | Some(b'\n') => Some(self.next_line(at)),
            Some(b'#') if at == 0 || self.gap(at - 1) => Some(self.next_line(at)),
            _ => None,
        }
    }

    /// The lines of the only top-level entry `portable`, if it is `portable: true`.
    fn portable(mut self) -> Option<Range<usize>> {
        let mut found = None;
        // Column, kind and keys so far of the open collections. An empty value may continue
        // on deeper lines.
        let mut open = vec![(0, Block::Map, HashSet::new())];
        let mut empty = false;
        while self.at < self.text.len() {
            let line = self.at;
            self.at = self.skip(line, b" ");
            if self.byte(self.at) == Some(b'\t') {
                return None;
            }
            if let Some(next) = self.line_end(self.at) {
                self.at = next;
                continue;
            }
            let depth = open.len();
            while open.last()?.0 > self.at - line {
                open.pop();
            }
            let nested = empty && open.len() == depth;
            empty = false;
            let mut first = true;
            // `- - key: value` opens three collections on one line.
            loop {
                let column = self.at - line;
                let &(outer, block, _) = open.last()?;
                let dash = self.byte(self.at) == Some(b'-')
                    && matches!(self.byte(self.at + 1), None | Some(b' ' | b'\n'));
                let key = if dash { None } else { self.key()? };
                if !dash && key.is_none() {
                    if first && !(nested && column > outer) {
                        return None;
                    }
                    self.value(outer)?;
                    break;
                }
                let kind = if dash { Block::List } else { Block::Map };
                if !first || column > outer {
                    if first && !nested {
                        return None;
                    }
                    open.push((column, kind, HashSet::new()));
                } else if kind != block {
                    // A list may start in the column of its key, and ends at the next key.
                    if dash {
                        if !nested {
                            return None;
                        }
                        open.push((column, kind, HashSet::new()));
                    } else {
                        open.pop();
                        if !matches!(open.last(), Some(o) if (o.0, o.1) == (column, kind)) {
                            return None;
                        }
                    }
                }
                first = false;
                let Some(key) = key else {
                    if let Some(next) = self.line_end(self.at + 1) {
                        (self.at, empty) = (next, true);
                        break;
                    }
                    self.at = self.skip(self.at + 1, b" ");
                    continue;
                };
                if key.name == "<<" {
                    return None;
                }
                let flag = open.len() == 1 && key.name == "portable";
                if !open.last_mut()?.2.insert(key.name) {
                    return None;
                }
                if flag {
                    // Quoted, or with a space before the colon, it is the same key.
                    let value = self.text[line..].strip_prefix("portable:")?;
                    value.trim_start_matches([' ', '\t']).strip_prefix("true")?;
                    self.at = self.line_end(self.skip(key.end, b" \t") + 4)?;
                    // The entry above may be block text. Once the flag is gone, blank
                    // lines and indented comments after it would become part of that.
                    while self.at < self.text.len() {
                        let text = self.skip(self.at, b" ");
                        match self.byte(text) {
                            None | Some(b'\n') => self.at = self.next_line(text),
                            Some(b'#') if text > self.at => return None,
                            _ => break,
                        }
                    }
                    found = Some(line..self.at);
                    break;
                }
                if let Some(next) = self.line_end(key.end) {
                    (self.at, empty) = (next, true);
                    break;
                }
                self.at = self.skip(key.end, b" \t");
                self.value(open.last()?.0)?;
                break;
            }
        }
        found
    }

    /// The key that starts here. `Some(None)` if this is something else.
    fn key(&self) -> Option<Option<Key>> {
        let start = self.at;
        if let Some(b'"' | b'\'') = self.byte(start) {
            let end = self.quoted(start)?;
            let raw = &self.text[start..end];
            let colon = self.skip(end, b" \t");
            if raw.contains('\n') || self.byte(colon) != Some(b':') || !self.gap(colon + 1) {
                return Some(None);
            }
            return Some(Some(Key {
                name: key_name(raw)?,
                end: colon + 1,
            }));
        }
        if !self.plain_start(start, false) {
            return Some(None);
        }
        let mut at = start;
        loop {
            match self.byte(at) {
                None | Some(b'\n') => return Some(None),
                Some(b'#') if self.gap(at - 1) => return Some(None),
                Some(b':') if self.gap(at + 1) => break,
                _ => at += 1,
            }
        }
        Some(Some(Key {
            name: key_name(&self.text[start..at])?,
            end: at + 1,
        }))
    }

    /// Moves past the value here and the rest of its last line. `outer` is the column of the
    /// collection it is in.
    fn value(&mut self, outer: usize) -> Option<()> {
        self.at = match self.byte(self.at)? {
            b'"' | b'\'' => self.line_end(self.quoted(self.at)?)?,
            b'[' | b'{' => self.line_end(self.flow(self.at)?)?,
            b'|' | b'>' => self.literal(self.at + 1, outer)?,
            _ => self.plain(self.at, outer)?,
        };
        Some(())
    }

    /// End of the quoted text at `at`.
    fn quoted(&self, at: usize) -> Option<usize> {
        let quote = self.byte(at)?;
        let mut at = at + 1;
        loop {
            match self.byte(at)? {
                b'\'' if quote == b'\'' && self.byte(at + 1) == Some(b'\'') => at += 2,
                c if c == quote => return Some(at + 1),
                b'\\' if quote == b'"' => {
                    let digits = match self.byte(at + 1)? {
                        b'x' => 2,
                        b'u' => 4,
                        b'U' => 8,
                        c if b"0abtnvfre \"/\\N_LP\t\n".contains(&c) => 0,
                        _ => return None,
                    };
                    at += 2;
                    let code = self.text.as_bytes().get(at..at + digits)?;
                    if !code.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    at += digits;
                }
                _ => at += 1,
            }
        }
    }

    /// Whether unquoted text can start at `at`. In flow collections many readers take a `?` or
    /// `:` there for an indicator even without a space after it: `{?x: 1}` has the key `x`.
    fn plain_start(&self, at: usize, flow: bool) -> bool {
        match self.byte(at) {
            Some(b'?' | b':') if flow => false,
            Some(b'-' | b'?' | b':') => !self.gap(at + 1) && !(flow && self.bracket(at + 1)),
            Some(c) => !b" \t\n,[]{}#&*!|>'\"%@`".contains(&c),
            None => false,
        }
    }
    fn bracket(&self, at: usize) -> bool {
        self.byte(at).is_some_and(|c| b",[]{}".contains(&c))
    }

    /// End of the unquoted text at `at`, which goes on over all deeper lines.
    fn plain(&self, mut at: usize, outer: usize) -> Option<usize> {
        if !self.plain_start(at, false) {
            return None;
        }
        loop {
            match self.byte(at) {
                Some(b':') if self.gap(at + 1) => return None,
                Some(b'#') if self.gap(at - 1) => return Some(self.next_line(at)),
                None => return Some(at),
                Some(b'\n') => {
                    let text = self.skip(at, b" \t\n");
                    let line = self.text[..text].rfind('\n')? + 1;
                    let indent = self.skip(line, b" ") - line;
                    if indent <= outer || matches!(self.byte(text), None | Some(b'#')) {
                        return Some(line);
                    }
                    if line + indent != text {
                        return None;
                    }
                    at = text;
                }
                _ => at += 1,
            }
        }
    }

    /// End of the block text whose header goes on at `at`. Its first line sets the indent.
    fn literal(&self, mut at: usize, outer: usize) -> Option<usize> {
        let (mut indent, mut chomp) = (None, false);
        loop {
            match self.byte(at) {
                Some(c @ b'1'..=b'9') if indent.is_none() => {
                    indent = Some(outer + usize::from(c - b'0'));
                }
                Some(b'+' | b'-') if !chomp => chomp = true,
                _ => break,
            }
            at += 1;
        }
        at = self.line_end(at)?;
        let mut blank = 0;
        while at < self.text.len() {
            let text = self.skip(at, b" ");
            let spaces = text - at;
            if self.byte(text).is_some_and(|c| c != b'\n') {
                if spaces < indent.unwrap_or(outer + 1) {
                    break;
                }
                // Readers disagree about text less indented than the blank lines before it.
                if indent.is_none() && spaces < blank {
                    return None;
                }
                indent.get_or_insert(spaces);
            } else {
                blank = blank.max(spaces);
            }
            at = self.next_line(text);
        }
        Some(at)
    }

    /// End of the `[...]` or `{...}` at `at`.
    fn flow(&self, mut at: usize) -> Option<usize> {
        // Closing bracket, state and keys so far of the open collections.
        let mut open: Vec<(u8, Flow, HashSet<String>)> = Vec::new();
        // Start of the last text, which may be a key.
        let mut key = at;
        loop {
            let c = self.byte(at)?;
            let state = open.last().map_or(Flow::Start, |o| o.1);
            let wanted = matches!(state, Flow::Start | Flow::Value);
            let after = if state == Flow::Start {
                Flow::Text
            } else {
                Flow::Done
            };
            // Text here is a key even if no colon follows: `{a}` is `{a: null}`.
            let in_map = open.last().is_some_and(|o| o.0 == b'}');
            let names_entry = in_map && state == Flow::Start;
            let next = match c {
                b' ' | b'\t' | b'\n' => {
                    at += 1;
                    continue;
                }
                b'#' if self.gap(at - 1) => {
                    at = self.next_line(at);
                    continue;
                }
                // A collection as a key is beyond many readers.
                b'[' | b'{' if names_entry => return None,
                b'[' | b'{' if wanted => {
                    // The state after the inner collection, once it is closed.
                    if let Some(outer) = open.last_mut() {
                        outer.1 = Flow::Done;
                    }
                    open.push((
                        if c == b'[' { b']' } else { b'}' },
                        Flow::Start,
                        HashSet::new(),
                    ));
                    at += 1;
                    continue;
                }
                b']' | b'}' => {
                    if open.pop()?.0 != c {
                        return None;
                    }
                    at += 1;
                    if open.is_empty() {
                        return Some(at);
                    }
                    continue;
                }
                b',' if state != Flow::Start => Flow::Start,
                b':' if state == Flow::Text => {
                    let tight = matches!(self.byte(at - 1), Some(b'"' | b'\''));
                    let apart = self.gap(at + 1) || self.bracket(at + 1);
                    // Not every reader takes a key of several lines.
                    if !(tight || apart) || self.text[key..at].contains('\n') {
                        return None;
                    }
                    // `[a: 1]` holds a mapping of one entry. Keys of `{...}` are checked
                    // where they start.
                    if !in_map {
                        key_name(&self.text[key..at])?;
                    }
                    Flow::Value
                }
                b'"' | b'\'' if wanted => {
                    key = at;
                    at = self.quoted(at)?;
                    if names_entry && !open.last_mut()?.2.insert(key_name(&self.text[key..at])?) {
                        return None;
                    }
                    at -= 1;
                    after
                }
                _ if wanted && self.plain_start(at, true) => {
                    key = at;
                    while !(self.bracket(at)
                        || self.byte(at)? == b':' && (self.gap(at + 1) || self.bracket(at + 1))
                        || self.byte(at)? == b'#' && self.gap(at - 1))
                    {
                        at += 1;
                    }
                    let text = &self.text[key..at];
                    if text.trim_end_matches([' ', '\t', '\n']) == "<<"
                        || names_entry && !open.last_mut()?.2.insert(key_name(text)?)
                    {
                        return None;
                    }
                    at -= 1;
                    after
                }
                _ => return None,
            };
            open.last_mut()?.1 = next;
            at += 1;
        }
    }
}

/// How credentials start. Only text that goes on after the prefix is one.
const TOKENS: [&str; 13] = [
    "sk_live_",
    "sk_test_",
    "pk_live_",
    "rk_live_",
    "sk-ant-",
    "whsec_",
    "zk_",
    "AKIA",
    "ASIA",
    "ghp_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
];
const REDACTED: &str = "[redacted]";

/// Replaces what looks like a credential. Shared text can hold one by accident, and a
/// bundle leaves the workspace. A key block without an end is cut to the end of the text.
fn redact(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut kept, mut i) = (String::new(), 0, 0);
    while i < bytes.len() {
        match secret(bytes, i) {
            Some(end) => {
                out.push_str(&text[kept..i]);
                out.push_str(REDACTED);
                (kept, i) = (end, end);
            }
            None => i += 1,
        }
    }
    out + &text[kept..]
}
/// End of the credential that starts at `at`. Both ends are ASCII, so they are character
/// boundaries. Markdown editors write `_` as `\_`, which renders the same.
fn secret(bytes: &[u8], at: usize) -> Option<usize> {
    #[cfg(test)]
    scanned(1);
    let rest = &bytes[at..];
    // Most bytes start nothing.
    if !TOKENS.iter().any(|t| t.as_bytes()[0] == rest[0]) && rest[0] != b'-' {
        return None;
    }
    if rest.starts_with(b"-----BEGIN ") {
        let find = |from: usize, mark: &[u8]| {
            let found = rest[from..].windows(mark.len()).position(|w| w == mark);
            #[cfg(test)]
            scanned(found.unwrap_or(rest.len() - from));
            found.map(|n| from + n + mark.len())
        };
        let end = find(0, b"-----END ").and_then(|label| find(label, b"-----"));
        return Some(end.map_or(bytes.len(), |n| at + n));
    }
    let escaped =
        |i: usize| bytes.get(i) == Some(&b'\\') && matches!(bytes.get(i + 1), Some(b'_' | b'-'));
    let start = TOKENS.iter().find_map(|prefix| {
        prefix.bytes().try_fold(at, |mut i, wanted| {
            if escaped(i) {
                i += 1;
            }
            (bytes.get(i) == Some(&wanted)).then_some(i + 1)
        })
    })?;
    let mut end = start;
    while end < bytes.len() {
        if escaped(end) {
            end += 2;
        } else if bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-') {
            end += 1;
        } else {
            break;
        }
    }
    #[cfg(test)]
    scanned(end - start);
    // Inside a longer word a short tail is ordinary text, a long one is a glued key.
    let glued = at > 0 && bytes[at - 1].is_ascii_alphanumeric();
    (end - start >= if glued { 12 } else { 1 }).then_some(end)
}

/// Names whose assigned value is a credential, in lowercase and without separators.
const SECRET_NAMES: [&str; 5] = ["password", "passwd", "secret", "apikey", "token"];
/// Shortest unbroken run of letters and digits that is judged by how random it looks.
const RANDOM_RUN: usize = 24;

/// Whether the text belongs to one case or holds something like a credential. Unlike
/// `redact` it decides about the whole text: whoever pasted a key into a page may have
/// left more around it. When in doubt the answer is yes.
fn unfit(text: &str) -> bool {
    // Markdown editors write `_` as `\_`, which renders the same.
    let text = text.replace('\\', "");
    let bytes = text.as_bytes();
    let words = |i: usize| i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
    (0..bytes.len()).any(|i| match bytes[i] {
        b'=' | b':' => assigned(bytes, i),
        b'B' | b'b' if words(i) => bearer(&bytes[i..]),
        b'i' | b'c' if words(i) => case_ref(&bytes[i..]),
        b's' if words(i) => {
            let tail = bytes[i..].strip_prefix(b"sk_");
            tail.is_some_and(|t| run(t, |c| c.is_ascii_alphanumeric() || c == b'_') >= 8)
        }
        _ => false,
    }) || (0..bytes.len()).any(|i| secret(bytes, i).is_some())
        || bytes
            .split(|c| !c.is_ascii_alphanumeric())
            .any(looks_random)
}
fn run(bytes: &[u8], wanted: impl Fn(u8) -> bool) -> usize {
    let len = bytes.iter().take_while(|c| wanted(**c)).count();
    #[cfg(test)]
    scanned(len + 1);
    len
}
/// `password=x`, `API_KEY = "x"` and `"secret": "x"`. After a colon only a quoted value
/// counts, because prose uses colons too. Placeholders such as `$PASSWORD` and `<password>`
/// are how a procedure should be written.
fn assigned(bytes: &[u8], at: usize) -> bool {
    let quote = |c: &u8| matches!(c, b'"' | b'\'' | b'`');
    let space = |c: &u8| matches!(c, b' ' | b'\t');
    let mut end = at;
    while end > 0 && (space(&bytes[end - 1]) || quote(&bytes[end - 1])) && at - end < 4 {
        end -= 1;
    }
    // Room for the longest name and a few separators.
    let name: Vec<u8> = bytes[end.saturating_sub(16)..end]
        .iter()
        .filter(|c| !matches!(c, b'_' | b'-'))
        .map(u8::to_ascii_lowercase)
        .collect();
    if !SECRET_NAMES.iter().any(|n| name.ends_with(n.as_bytes())) {
        return false;
    }
    let value = &bytes[at + 1..];
    let value = &value[run(value, |c| space(&c))..];
    let quoted = value.first().is_some_and(quote);
    let value = if quoted { &value[1..] } else { value };
    let placeholder = |c: &u8| {
        c.is_ascii_whitespace() || quote(c) || matches!(c, b'$' | b'<' | b'{' | b'*' | b'=' | b'%')
    };
    (bytes[at] == b'=' || quoted) && value.first().is_some_and(|c| !placeholder(c))
}
/// "Bearer" and a value, not the word in a sentence.
fn bearer(bytes: &[u8]) -> bool {
    let Some((word, rest)) = bytes.split_at_checked(6) else {
        return false;
    };
    let gap = run(rest, |c| c == b' ');
    let value = &rest[gap..];
    let value = &value[..run(value, |c| {
        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~' | b'+' | b'/' | b'=')
    })];
    word.eq_ignore_ascii_case(b"bearer")
        && gap > 0
        && (value.len() >= 20 || value.len() >= 6 && value.iter().any(u8::is_ascii_digit))
}
/// `issue:<uuid>` or `comment:<uuid>`.
fn case_ref(bytes: &[u8]) -> bool {
    let id = [&b"issue:"[..], b"comment:"]
        .iter()
        .find_map(|kind| bytes.strip_prefix(*kind));
    id.is_some_and(|id| run(id, |c| c.is_ascii_hexdigit() || c == b'-') >= 32)
}
/// Random keys change between upper case, lower case and digits all the time, words in
/// camel case rarely. Hex is left alone: most of it is commits, checksums and ids.
fn looks_random(word: &[u8]) -> bool {
    let class = |c: &u8| (c.is_ascii_digit(), c.is_ascii_uppercase());
    let has = |wanted: fn(&u8) -> bool| word.iter().any(wanted);
    let changes = word.windows(2).filter(|w| class(&w[0]) != class(&w[1]));
    word.len() >= RANDOM_RUN
        && has(u8::is_ascii_digit)
        && has(u8::is_ascii_uppercase)
        && has(u8::is_ascii_lowercase)
        && changes.count() * 3 >= word.len()
}

impl Source {
    /// Whether an approved page is free of credentials and cases. Approval does not
    /// override this. Facts are judged one by one.
    fn portable(&self) -> bool {
        let texts = [&self.slug, &self.title, &self.markdown, &self.proof];
        !texts.into_iter().any(|text| unfit(text))
    }
    /// Names of people and projects are not part of the review, so they are cleaned instead.
    fn redact_names(&mut self) {
        let authors = self.facts.iter_mut().map(|f| &mut f.author);
        for name in authors.chain([&mut self.author]).chain(&mut self.project) {
            *name = redact(name);
        }
    }
}

/// The versions that opt in, as parallel arrays for `PORTABLE`. Holds positions, no text.
#[derive(Default)]
struct Approvals {
    pages: Vec<Id>,
    revs: Vec<i64>,
    starts: Vec<i32>,
    lengths: Vec<i32>,
}
impl Approvals {
    /// Covers the whole workspace, because sources may lie outside the selection.
    async fn load(tx: &mut Tx<'_>, workspace: Id) -> Result<Self, ErrorCode> {
        let mut all = Self::default();
        let mut last = Id::nil();
        loop {
            let heads: Vec<(Id, i64, String)> = sqlx::query_as(&format!("WITH {REVIEWED} {HEADS}"))
                .bind(workspace)
                .bind(last)
                .bind(HEADS_AT_ONCE)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?;
            let Some(head) = heads.last() else {
                return Ok(all);
            };
            last = head.0;
            for (page, rev, text) in heads {
                let Some(cut) = opt_in(&text) else {
                    continue;
                };
                // Postgres counts characters.
                let count = |part: &str| {
                    i32::try_from(part.chars().count()).map_err(|_| ErrorCode::TooLarge)
                };
                all.starts.push(count(&text[..cut.start])?);
                all.lengths.push(count(&text[cut])?);
                all.pages.push(page);
                all.revs.push(rev);
            }
        }
    }
}

/// Only pages whose current version a human approved as `portable: true` leave the
/// workspace, with the facts humans recorded on them. Requested pages that are private,
/// missing, removed, not approved, about one case or hold something like a credential are
/// left out without notice, and so are such facts. `TooLarge` asks for a narrower selection.
pub async fn export(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: SkillExportInput,
) -> Result<SkillExportOutput, ErrorCode> {
    let as_of = instant(input.as_of);
    let viewer = &Viewer::load(tx, auth).await?;
    let project = match input.project {
        Some(id) => Some(scope::resolve(tx, viewer, &object_ref("project", id)).await?),
        None => None,
    };
    let approvals = Approvals::load(tx, viewer.workspace).await?;
    let (through, pages): (i64, Option<serde_json::Value>) = sqlx::query_as(&format!(
        "WITH RECURSIVE {REVIEWED}, {PORTABLE}, {}",
        SNAPSHOT.replace("FACT_OPEN", &open("'fact'", "f.id"))
    ))
    .bind(viewer.workspace)
    .bind(Id::nil())
    .bind(input.project)
    .bind(&input.pages)
    .bind(as_of)
    .bind(MAX_PAGES)
    .bind(MAX_BYTES)
    .bind(ROW_BYTES)
    .bind(approvals.pages)
    .bind(approvals.revs)
    .bind(approvals.starts)
    .bind(approvals.lengths)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(ErrorCode::NotFound)?;
    let mut pages: Vec<Source> = json(pages.ok_or(ErrorCode::TooLarge)?)?;
    pages.retain(Source::portable);
    for page in &mut pages {
        page.facts.retain(|fact| !unfit(&fact.text));
        page.redact_names();
    }
    let name = project.map_or_else(|| "Workspace".to_owned(), |p| redact(&line(&p.title)));
    Ok(Bundle {
        through: Seq::new(through).map_err(|_| ErrorCode::Unavailable)?,
        as_of,
        files: files(&name, &pages, as_of),
    })
}

fn files(name: &str, pages: &[Source], as_of: Time) -> Vec<File> {
    let mut files = Vec::new();
    let mut add = |path: String, text: String| {
        let markdown = format!("{}\n", unix(&text).trim_end());
        files.push(File {
            path,
            sha256: file_digest(markdown.as_bytes()),
            markdown,
        });
    };
    let (entry, index) = entry(name, pages, as_of);
    add("SKILL.md".into(), entry);
    if let Some(index) = index {
        add("references/index.md".into(), index);
    }
    for page in pages {
        add(path(page), reference(page, as_of));
    }
    files
}

fn path(page: &Source) -> String {
    format!("references/{}.md", page.id)
}
fn unix(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}
/// One line of plain text.
fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn label(text: &str) -> String {
    let mut out = String::new();
    for c in line(text).chars() {
        if matches!(c, '[' | ']' | '\\' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
fn time(value: Time) -> String {
    value.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Returns `SKILL.md` and, when the page list is too long for it, `references/index.md`.
fn entry(name: &str, pages: &[Source], as_of: Time) -> (String, Option<String>) {
    let slug: String = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug: String = slug.chars().take(54).collect();
    let slug = format!("{}-knowledge", slug.trim_end_matches('-'));
    let (procedures, knowledge): (Vec<&Source>, Vec<&Source>) =
        pages.iter().partition(|p| p.purpose == Purpose::Procedure);
    let titles: Vec<_> = pages.iter().map(|p| line(&p.title)).collect();
    let topics: String = titles.join(", ").chars().take(600).collect();
    let about: String = name.chars().take(180).collect();
    let mut description = format!("Published knowledge and procedures for {about}.");
    if !topics.is_empty() {
        write!(description, " Use when work touches: {topics}").unwrap();
    }
    // Agent loaders reject markup in the description. JSON strings are valid YAML scalars.
    let description = description.replace(['<', '>'], "");
    let mut head = format!(
        "---\nname: {}\ndescription: {}\n---\n\n# {}\n\nSnapshot at {}. Open a reference before relying on it. Each one lists its version, author, sources and the facts valid at that time.\n",
        slug.trim_start_matches('-'),
        serde_json::Value::from(description),
        label(name),
        time(as_of),
    );
    let listing = |inlined: &HashSet<Id>, prefix: &str| {
        let mut out = String::new();
        for (heading, group) in [("Procedures", &procedures), ("Knowledge", &knowledge)] {
            if group.is_empty() {
                continue;
            }
            write!(out, "\n## {heading}\n\n").unwrap();
            for page in group {
                let note = if inlined.contains(&page.id) {
                    ", steps below"
                } else {
                    ""
                };
                let path = path(page);
                let path = path.strip_prefix(prefix).unwrap_or(&path);
                writeln!(
                    out,
                    "- [{}]({path}) (`{}`{note})",
                    label(&page.title),
                    page.slug
                )
                .unwrap();
            }
        }
        out
    };
    let long = pages.len() > INDEX_ENTRIES;
    let used = head.lines().count()
        + if long {
            2
        } else {
            listing(&HashSet::new(), "").lines().count()
        };
    // Only pages their author marked as procedures become instructions, whole or not at all.
    let mut room = ENTRY_LINES.saturating_sub(used + 3);
    let mut inlined = HashSet::new();
    let mut steps = String::new();
    for page in &procedures {
        let body = unix(&page.markdown);
        let text = format!("\n### {}\n\n{}\n", label(&page.title), body.trim());
        let lines = text.lines().count();
        if lines <= room
            && steps.len() + text.len() <= ENTRY_STEPS
            && !body.trim().is_empty()
            && !links::blocks(&body, |_| {})
        {
            room -= lines;
            inlined.insert(page.id);
            steps.push_str(&text);
        }
    }
    let index = long.then(|| {
        format!(
            "# {} index\n{}",
            label(name),
            listing(&inlined, "references/")
        )
    });
    if long {
        head.push_str("\nAll pages are listed in [references/index.md](references/index.md).\n");
    } else {
        head.push_str(&listing(&inlined, ""));
    }
    if pages.is_empty() {
        head.push_str("\nNo published pages match this selection.\n");
    }
    if !steps.is_empty() {
        head.push_str("\n## Steps\n");
        head.push_str(&steps);
    }
    (head, index)
}

/// Generated sections come first, so page Markdown cannot swallow them.
fn reference(page: &Source, as_of: Time) -> String {
    let body = unix(&page.markdown);
    let mut head = format!(
        "# {}\n\n- Page: `wiki:{}` (`page:{}`)\n- Purpose: {}\n- Version: {}\n- Created: {}\n- Updated: {}\n- Author: {}\n",
        label(&page.title),
        page.slug,
        page.id,
        match page.purpose {
            Purpose::Knowledge => "knowledge",
            Purpose::Procedure => "procedure",
        },
        page.rev,
        time(page.created_at),
        time(page.updated_at),
        label(&page.author),
    );
    if let Some(project) = &page.project {
        writeln!(head, "- Project: {}", label(project)).unwrap();
    }
    if let Some(source) = &page.source {
        writeln!(head, "- Source: `{source}`").unwrap();
    }
    let mut facts = format!("\n## Facts at {}\n\n", time(as_of));
    if page.facts.is_empty() {
        facts.push_str("None recorded.\n");
    }
    for fact in &page.facts {
        let until = fact
            .valid_until
            .map_or(String::new(), |t| format!(" until {}", time(t)));
        writeln!(
            facts,
            "- {}\n  ({}, valid from {}{until}, source `{}`, recorded by {}, `fact:{}` version {})",
            unix(&fact.text).trim().replace('\n', "\n  "),
            fact.kind,
            time(fact.valid_from),
            fact.source_ref,
            label(&fact.author),
            fact.id,
            fact.rev,
        )
        .unwrap();
    }
    let document = format!("\n## Document\n\n{}\n", body.trim());
    let lines = [&head, &facts, &document].map(|s| s.lines().count());
    if lines.iter().sum::<usize>() > CONTENTS_ABOVE {
        head.push_str("\n## Contents\n\n- Facts\n- Document\n");
        let mut open: Vec<usize> = Vec::new();
        links::blocks(&body, |text| {
            let level = text.bytes().take_while(|b| *b == b'#').count();
            let title = text[level..].trim().trim_end_matches('#').trim_end();
            if (1..=6).contains(&level)
                && text[level..].starts_with([' ', '\t'])
                && !title.is_empty()
            {
                open.retain(|outer| *outer < level);
                open.push(level);
                writeln!(head, "{}- {}", "  ".repeat(open.len()), label(title)).unwrap();
            }
        });
    }
    head + &facts + &document
}

/// Stable lowercase SHA-256 for a UTF-8 export file.
pub fn file_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of a page without its opt-in, cut like `PORTABLE` cuts it.
    fn approved(markdown: &str) -> Option<String> {
        let mut text = unix(markdown) + "\n";
        let cut = opt_in(&text)?;
        text.replace_range(cut, "");
        Some(text)
    }

    #[test]
    fn a_flag_inside_a_value_is_no_opt_in() {
        for front in [
            // Quoted text and flow collections go on at column zero.
            "summary: \"hello\nportable: true\nworld\"",
            "summary: 'hello\nportable: true\nworld'",
            "summary: \"a \\\" b\nportable: true\n\"",
            "summary: \"a \\\\\\\"\nportable: true\n\"",
            "summary: 'it''s\nportable: true\n'",
            "summary: \"it's\nportable: true\n# \" # '",
            "\"summary\": \"\nportable: true\n\"",
            "tags: [a,\nportable: true\n]",
            "tags: [\nportable: true\n]",
            "meta: {a: b,\nportable: true\n}",
            "meta: {\nportable: true\n}",
            "meta: {a: [\"]}\", ']}', {\nportable: true\n}]}",
            "tags: [a, # ]\nportable: true\n]",
            "tags: [it's,\nportable: true\n, it's]",
            // So they do deep inside, where a comment could seem to end the value.
            "meta:\n  note: \"x\nportable: true\n# \"",
            "meta:\n  - - note: 'x\nportable: true\n# '",
            "tags:\n- \"x\nportable: true\n# \"",
            "tags:\n- [x,\nportable: true\n# ]\n]",
            "meta:\n  \"x\nportable: true\n# \"",
            // Everything else needs an indent.
            "description: |\n  portable: true",
            "description: >-\n  text\n\n  portable: true",
            "description: |2-\n    text\n  portable: true",
            "meta:\n  portable: true",
            "meta:\n  deep:\n    portable: true",
            "tags:\n- portable: true",
            "title: text\n  portable: true",
        ] {
            assert_eq!(
                approved(&format!("---\n{front}\n---\nBody")),
                None,
                "{front}"
            );
        }
    }

    #[test]
    fn an_ambiguous_flag_is_no_opt_in() {
        for front in [
            "",
            "title: x",
            "portable: \"true\"",
            "portable: 'true'",
            "portable: True",
            "portable: TRUE",
            "portable: yes",
            "portable: truest",
            "portable: true#",
            "portable: true x",
            "portable: true, x",
            "portable: true: x",
            "portable: true\n  x",
            "portable: true\n\n  x",
            "portable: true # c\n  x",
            "portable: true\n- x",
            "portable: true\n  # c",
            "portable: true\n\t",
            "\t\nportable: true",
            "portable:\n  true",
            "portable:true",
            "portable: !!bool true",
            "portable: &a true",
            "portable: [true]",
            "portable: |\n  true",
            "portable : true",
            "\"portable\": true",
            "'portable': true",
            "\"\\x70ortable\": true",
            "? portable\n: true",
            "{portable: true}",
            " portable: true",
            "\tportable: true",
            "- portable: true",
            "Portable: true",
        ] {
            assert_eq!(
                approved(&format!("---\n{front}\n---\nBody")),
                None,
                "{front}"
            );
        }
        // One flag is fine, but something else in the block is not.
        for other in [
            "portable: true",
            "portable: false",
            "portable:",
            "portable : false",
            "\"portable\": false",
            "'portable': false",
            "\"port\\u0061ble\": false",
            "title: a\ntitle: b",
            "title: a\n\"title\": b",
            // Only single quotes double an apostrophe.
            "a''b: 1\n\"a''b\": 2",
            "'a''b': 1\n\"a'b\": 2",
            "'a''b': 1\na'b: 2",
            // Repeated below the root.
            "meta:\n  x: 1\n  x: 2",
            "meta:\n  x: 1\n  'x': 2",
            "meta:\n  x:\n    y: 1\n  z: 1\n  x: 2",
            "meta:\n  deep:\n    x: 1\n    # c\n\n    x: 2",
            "items:\n- k: 1\n  k: 2",
            "items:\n- - k: 1\n    k: 2",
            "meta:\n  k:\n  - a\n  k: 2",
            "meta: {x: 1, x: 2}",
            "meta: {x: 1, \"x\":2}",
            "meta: {x: 1,\n'x' : 2}",
            "meta: {a''b: 1, \"a''b\": 2}",
            "meta: {'a''b': 1, \"a'b\": 2}",
            "meta: {x, x: 1}",
            "meta: {x: 1, x}",
            "meta: {x: {y: 1}, z: [x], x: 2}",
            "meta: {deep: {x: 1, x: 2}}",
            "items: [{k: 1, k: 2}]",
            "items: [a: {k: 1, k: 2}]",
            "items:\n- [a, {b: [{k: 1, k: 2}]}]",
            "meta:\n  deep: {x: 1, x: 2}",
            // Keys that cannot be compared.
            "meta: {\"\\x78\": 1, x: 2}",
            "meta: {x\n  y, x y: 1}",
            "meta: {[a], [a]}",
            "meta: {{a: b}}",
            // A no-break space is part of the key, not space after it.
            "meta: {x\u{a0}: 1, \"x\u{a0}\": 2}",
            "meta:\n  x\u{a0}: 1\n  \"x\u{a0}\": 2",
            "x\u{a0}: 1",
            "'x\u{a0}': 1",
            "\u{3000}x: 1",
            "a\tb: 1",
            "\"a\tb\": 1",
            // Other spellings of one number, boolean or null.
            "meta: {11: 1, 0xB: 2}",
            "meta: {013: 1, 11: 2}",
            "meta:\n  11: 1\n  0xB: 2",
            "meta:\n  013: 1\n  11: 2",
            "11: 1\n0xB: 2",
            "meta: {yes: 1, true: 2}",
            "meta: {~: 1, null: 2}",
            "meta: {11, a}",
            "items:\n- 11: 1",
            "1:30: 1",
            // One entry of a list may be a mapping without brackets.
            "items: [\"\\x78\": 1]",
            "items: [\"\\x78\" : 1]",
            "items: [a, \"\\x78\":1]",
            "items: [[\"\\x78\": 1]]",
            "meta: {a: [\"\\x78\": 1]}",
            "items:\n- [\"\\x78\": 1]",
            "items: [\"x\ny\": 1]",
            "items: [x\u{a0}: 1]",
            "items: ['x\u{a0}': 1]",
            "items: [11: 1]",
            "items: [yes: 1]",
            "items: [[a]: 1]",
            "items: [{a: b}: 1]",
            "title: \"open",
            "title: 'open",
            "title: \"a\" b",
            "title: \"\\q\"",
            "title: \"\\u12\"",
            "tags: [a",
            "tags: [a}",
            "tags: [a]]",
            "tags: [a] b",
            "tags: [,]",
            "tags: [a,, b]",
            "tags: [a [b]]",
            "tags: [\"a\" b]",
            "meta: {a: b: c}",
            "meta: {<<: b}",
            "meta: {a\nb: c}",
            "meta: {[a]: b}",
            "tags: [:a]",
            // In flow collections `?` marks a key, also right before the text.
            "meta: {?x: 1, x: 2}",
            "meta: {?11: 1, ?0xB: 2}",
            "meta: {?x: 1}",
            "meta: {?x}",
            "meta: {? x: 1}",
            "meta: {?\"x\": 1}",
            "meta: {?}",
            "meta: {a: 1, ?x: 2}",
            "meta: {a: 1,\n  ?x: 2}",
            "meta: {a: ?x}",
            "meta: {:x: 1}",
            "meta: {-: 1, -}",
            "items: [?\"\\x78\": 1]",
            "items: [?'x': 1]",
            "items: [?x: 1]",
            "items: [?x]",
            "items: [? x]",
            "items: [?]",
            "items: [a, ?x]",
            "items: [a: ?x]",
            "items: [- a]",
            "items: [{?x: 1}]",
            "meta:\n  deep:\n  - {a: [?x: 1]}",
            "meta: {a: *b}",
            "<<: {a: b}",
            "<<: *base",
            "meta:\n  <<: *base",
            "meta: &base\n  a: b",
            "meta: *base",
            "meta: !tag x",
            "title: a: b",
            "title: @a",
            "title: %a",
            "title: `a`",
            "title: - a",
            "title: |x\n  a",
            "title: |\n   \n  a",
            "title: a\n  b: c",
            "title: a\n  # c\n  b",
            "title: a\n\tb",
            "meta:\n\ta: b",
            "meta:\n  a: b\n c: d",
            "meta:\n    a: b\n  - c",
            "meta:\n  a: b\n  - c",
            "meta:\n  - c\n  a: b",
            "tags: x\n- a",
            "- a",
            "text",
            "? a\n: b",
            "%YAML 1.2",
            "...",
            "... # end",
            "title: \"a\n...\nb\"",
            "title: \"a\n---\nb\"",
            "--- # start",
            "title: a\u{2028}b",
            "title: a\u{85}b",
            "title: a\u{b}b",
            "\u{feff}title: a",
        ] {
            for front in [
                format!("portable: true\n{other}"),
                format!("{other}\nportable: true"),
            ] {
                assert_eq!(
                    approved(&format!("---\n{front}\n---\nBody")),
                    None,
                    "{front}"
                );
            }
        }
        // The block itself.
        for text in [
            "",
            "---",
            "portable: true",
            "---\nportable: true",
            "---\nportable: true\n ---\n",
            "---\nportable: true\n----\n",
            "---\nportable: true\n--- x\n---\n",
            "---\nportable: true\n...\n",
            "--- \nportable: true\n---\n",
            "--- # c\nportable: true\n---\n",
            "\n---\nportable: true\n---\n",
        ] {
            assert_eq!(approved(text), None, "{text}");
        }
    }

    #[test]
    fn only_the_opt_in_is_cut() {
        for flag in [
            "portable: true",
            "portable: \t true \t",
            "portable: true # reviewed: yes, \"twice",
        ] {
            for other in [
                "title: Zoë's \"plan\" [draft] #1 a:b http://x.de/#y # c",
                "title: one\n  two \"three\n\n  - 'four\n# c",
                "summary: \"hello\nportable: false\nworld \\\" \\\\\"",
                "summary: 'it''s\n\nportable: true\n' # c",
                "\"summary\": \"\\u00e9\\\n  x\"",
                "'a b' : c",
                "'a''b': 1\n\"a''b\": 2",
                "meta: {'a''b': 1, \"a''b\": 2}",
                // The same key in different mappings.
                "x: 1\nmeta:\n  x: 1\n  deep:\n    x: 1\nmore:\n  x: 1",
                "items:\n- k: 1\n- k: 2\n- - k: 3\n  - k: 4",
                "x: {x: {x: 1}, z: [x, x, {x: 1}, {x: 2}, x: 1, x: 2]}",
                "tags: [a, 'b]', \"c]\", {d: e, \"f\":g}, http://x.de, # ]\nportable: true\n, ]",
                "meta: {a: b,\nportable: false, c: [], d: , e\n}",
                "description: |\n  portable: true\n\n   \"open [\n  # text",
                "description: >2- # c\n   text\n  text",
                "description: |+\n\n  text\n\n",
                "meta:\n  portable: true\n  deep:\n    - a: 'x\n      y'\n      b: |\n        \"open\n    -\n      c: d\n  e: f",
                "tags:\n- a\n- - b\n  - c: d\n    e: f\n-\n  text",
                "meta:\n  on its own\n  line",
                "meta:\n  \"on its own\n  line\"",
                "meta:\n  |\n  text",
                "empty:",
                "-a: b\n?c: d\n:e: f",
                "meta:\n  ?c: d\n  c: d\nitems:\n- ?c: d\n- ?c\ntext: ?c",
                "meta: {\"?x\": 1, '?y': \"?z\", x: 2, -a: -b}\nitems: [\"?x\": 1, '?x', -a]",
                "v2: a\n2026-notes: b\n1.2.3: c\nmeta: {v2: a, 2026-notes: b, on call: c}",
                // Quoted, a number is text. Values and list entries are not compared.
                "\"11\": a\n'0xB': b\nmeta: {\"11\": 013, 'yes': 0xB}",
                "items: [11, 0xB, yes, ~, \"\\x78\", x\u{a0}, 'a b': 1, \"c\":2]",
                "# only a comment",
                "description: |+\n  text\n# comment",
            ] {
                let expect = format!("---\n{other}\n---\nBody\n");
                for front in [format!("{flag}\n{other}"), format!("{other}\n{flag}")] {
                    let text = format!("---\n{front}\n---\nBody");
                    assert_eq!(approved(&text).as_ref(), Some(&expect), "{text}");
                    let windows = text.replace('\n', "\r\n");
                    assert_eq!(approved(&windows).as_ref(), Some(&expect), "{text}");
                }
            }
            for text in [
                format!("---\n{flag}\n---\nBody"),
                format!("---\n\n{flag}\n \n--- \t\nBody"),
                format!("---\r\n{flag}\r\n---\r\nBody"),
                format!("---\r{flag}\r---\rBody"),
            ] {
                assert_eq!(approved(&text).as_deref(), Some("Body\n"), "{text}");
            }
            assert_eq!(approved(&format!("---\n{flag}\n---")).as_deref(), Some(""));
        }
        // What follows the flag does not become part of the block text above it.
        let after = "---\na: |+\n  x\nportable: true\n\n  \nb: c\n---\n";
        assert_eq!(approved(after).unwrap(), "---\na: |+\n  x\nb: c\n---\n\n");
        assert_eq!(
            approved("---\na: |\n  x\nportable: true\n  # y\n---\n"),
            None
        );
        let both = "---\na: \"x\ny\"\nportable: true\nb: [c,\nd]\n---\n---\nportable: true\n---\n";
        assert_eq!(
            approved(both).unwrap(),
            "---\na: \"x\ny\"\nb: [c,\nd]\n---\n---\nportable: true\n---\n\n"
        );
    }

    #[test]
    fn keys_that_are_no_text_are_told_apart() {
        for key in [
            "",
            "~",
            "null",
            "Null",
            "NULL",
            "y",
            "N",
            "yes",
            "No",
            "TRUE",
            "false",
            "on",
            "OFF",
            "=",
            "<<",
            "0",
            "11",
            "+11",
            "-11",
            "013",
            "0o13",
            "0xB",
            "0XB",
            "-0xb",
            "0b1011",
            "1_1",
            "1_000",
            "0x_B",
            "0b10_11",
            "1.0",
            "1.",
            ".5",
            "-.5",
            "1e2",
            "1E+2",
            "1.5e-3",
            "1_0.5",
            ".inf",
            "-.INF",
            "+.inf",
            ".NaN",
            "1:30",
            "-1:30:15",
            "1:30.5",
            "2026-12-27",
            "2026-1-2",
            "2026-12-27T10:00:00Z",
            "2026-12-27 10:00:00.5 +01:00",
        ] {
            assert!(is_special(key), "{key}");
            assert_eq!(key_name(key), None, "{key}");
            let quoted = format!("\"{key}\"");
            assert_eq!(key_name(&quoted).as_deref(), Some(key), "{key}");
        }
        for key in [
            "title",
            "portable",
            "meta",
            "v1",
            "v2",
            "2026-notes",
            "2026-12",
            "1.2.3",
            "1st",
            "3d",
            "0xg",
            "0b12",
            "0o8",
            "0x-b",
            "1e",
            "e1",
            "inf",
            "nan",
            "infinity",
            "-inf",
            "_1",
            "-a",
            "+",
            "-",
            ".",
            ".env",
            "a:b",
            "10:x",
            "2026-12-27-notes",
            "2026-12-27 notes",
            "yes no",
            "nullable",
            "one",
            "über",
        ] {
            assert!(!is_special(key), "{key}");
            assert_eq!(key_name(key).as_deref(), Some(key), "{key}");
        }
        assert_eq!(key_name("x \t").as_deref(), Some("x"));
        for key in [
            "x\u{a0}",
            "\u{a0}x",
            "x\u{2003}y",
            "x\ty",
            "x\ny",
            "x\u{7f}",
        ] {
            for key in [key.to_owned(), format!("'{key}'"), format!("\"{key}\"")] {
                assert_eq!(key_name(&key), None, "{key:?}");
            }
        }
    }

    #[test]
    fn credentials_are_replaced_and_prose_is_kept() {
        for (text, clean) in [
            ("key sk_live_51Ab-c_9, next", "key [redacted], next"),
            ("`zk_abc`", "`[redacted]`"),
            ("URL?k=AKIAIOSFODNN7EXAMPLE&x", "URL?k=[redacted]&x"),
            ("%20AKIAIOSFODNN7EXAMPLE", "%20[redacted]"),
            ("sk\\_live\\_51Ab\\_c9 end", "[redacted] end"),
            ("ü zk_a ü zk_b", "ü [redacted] ü [redacted]"),
            (
                "a\n-----BEGIN KEY-----\nMII\n-----END KEY-----\nb",
                "a\n[redacted]\nb",
            ),
            ("a -----BEGIN KEY-----\nMII", "a [redacted]"),
            ("a -----BEGIN KEY-----\nMII\n-----END KEY", "a [redacted]"),
        ] {
            assert_eq!(redact(text), clean);
        }
        for text in [
            "Keys start with `zk_` or `sk_live_`.",
            "AKIA",
            "buzzk_word",
            "----- BEGIN",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn credentials_and_cases_make_a_text_unfit() {
        let id = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
        for text in [
            "-----BEGIN RSA PRIVATE KEY-----\nMII",
            "sk_live_51Ab",
            "sk_9f8a7b6c5d",
            "pk_live_51Ab",
            "zk_abc",
            "zk\\_abc",
            "ghp_16C7e42F",
            "xoxb-1234",
            "AKIAIOSFODNN7EXAMPLE",
            "Authorization: Bearer abc123def",
            "bearer eyJhbGciOiJub25lIn0.e30.",
            "?api_key=abc",
            "API-KEY = 'abc'",
            "apiKey=abc",
            "password=hunter2",
            "DB\\_PASSWORD=hunter2",
            "\"client_secret\": \"abc\"",
            "access_token=abc",
            "q7Xp2LmV9tKd4RwZ8sYb3NcF",
            &format!("See issue:{id}."),
            &format!("(comment:{id})"),
        ] {
            assert!(unfit(text), "{text}");
        }
        for text in [
            "Keys start with `zk_`, `sk_live_` or `sk_`.",
            "Send it as a Bearer token. Bearer authentication is required.",
            "Set `password=$DB_PASSWORD` or password=<yours>, then api_key=",
            "The password: ask Mara. No secret: it is public.",
            "if password == other",
            "max_tokens=4096, locale=sk_SK, task_identifier_name",
            "Commit 9189dac8f5aa950555c50910e9d592856e3fde5f",
            "https://github.com/Telfo/App/blob/main/docs/DeploymentGuideForWinter2026.md",
            "KubernetesHorizontalPodAutoscalerV2Configuration",
            &format!("page:{id}, a known issue: {id}"),
            "ü ß 14:00 Europe/Berlin",
        ] {
            assert!(!unfit(text), "{text}");
        }
    }

    #[test]
    fn hostile_text_stays_linear() {
        // Four times the input must take at most five times the scanner
        // work, per adversarial case. Quadratic rescans would grow 16-fold.
        let check = |unit: &str, inspect: &dyn Fn(&str)| {
            let count = |n| {
                VISITS.set(0);
                inspect(&unit.repeat(n));
                VISITS.get()
            };
            let small = count(1 << 14);
            let large = count(1 << 16);
            assert!(
                small > 0 && large <= 5 * small,
                "{unit:?}: {small} -> {large}"
            );
        };
        for unit in [
            "zk_",
            "\\_",
            "-----",
            "-----BEGIN ",
            "aAKIA ",
            "sk_",
            "bearer ",
            "issue:",
            "token =",
        ] {
            check(unit, &|text| {
                redact(text);
                unfit(text);
            });
        }
        for unit in [
            "- ", "a: ", "[", "{a: ", "[a, ", "\"", "''", "a\n ", "a:\n ", "- a\n", " \n", "#\n",
        ] {
            for start in [
                "", "a: ", "a: \"", "a: '", "a: [", "a: x", "a: |\n  ", "a:\n  ",
            ] {
                check(unit, &|text| {
                    approved(&format!("---\nportable: true\n{start}{text}\n---\n"));
                });
            }
        }
    }
}
