//! Finds and edits one TOML table. All other bytes, comments included, stay as they are.
use crate::argv;

type Parsed<T> = Result<T, String>;

struct Statement {
    /// Where its line starts, indentation included.
    start: usize,
    /// Behind its line break.
    end: usize,
    /// Full key path from the document root.
    path: Vec<String>,
    kind: Kind,
}
enum Kind {
    Table,
    ArrayTable,
    Pair { value: std::ops::Range<usize> },
}
struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl Scanner<'_> {
    fn error(&self, what: &str) -> String {
        let line = self.text[..self.at.min(self.text.len())]
            .matches('\n')
            .count()
            + 1;
        format!("{what} on line {line}")
    }
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }
    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        self.at += if found { token.len() } else { 0 };
        found
    }
    fn blanks(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start_matches([' ', '\t']).len();
    }
    fn end_line(&mut self) -> Parsed<()> {
        self.blanks();
        if self.rest().starts_with('#') {
            self.at += self.rest().find('\n').unwrap_or(self.rest().len());
        }
        self.eat("\r");
        if self.eat("\n") || self.rest().is_empty() {
            return Ok(());
        }
        Err(self.error("unexpected text"))
    }
    /// Skips any quoted string and returns its decoded text if it is a single-line form.
    fn string(&mut self) -> Parsed<Option<String>> {
        let start = self.at;
        for (quote, escapes) in [("\"\"\"", true), ("'''", false)] {
            if self.eat(quote) {
                while !self.eat(quote) {
                    self.step(escapes)?;
                }
                // Up to two extra quotes belong to the string itself.
                while self.rest().starts_with(&quote[..1]) {
                    self.at += 1;
                }
                return Ok(None);
            }
        }
        let quote = self.rest()[..1].to_owned();
        self.at += 1;
        while !self.eat(&quote) {
            if self.rest().starts_with('\n') {
                return Err(self.error("unclosed string"));
            }
            self.step(quote == "\"")?;
        }
        let raw = &self.text[start..self.at];
        Ok(if quote == "'" {
            Some(raw[1..raw.len() - 1].into())
        } else {
            serde_json::from_str(raw).ok()
        })
    }
    fn step(&mut self, escapes: bool) -> Parsed<()> {
        let mut chars = self.rest().chars();
        let first = chars.next().ok_or_else(|| self.error("unclosed string"))?;
        let mut len = first.len_utf8();
        if escapes && first == '\\' {
            len += chars.next().map_or(0, char::len_utf8);
        }
        self.at += len;
        Ok(())
    }
    fn key(&mut self) -> Parsed<Vec<String>> {
        let mut path = vec![];
        loop {
            self.blanks();
            let part = if self.rest().starts_with(['"', '\'']) {
                self.string()?
                    .ok_or_else(|| self.error("unsupported key"))?
            } else {
                let rest = self.rest();
                let bare = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
                let part = rest[..rest.find(|c| !bare(c)).unwrap_or(rest.len())].to_owned();
                if part.is_empty() {
                    return Err(self.error("expected a key"));
                }
                self.at += part.len();
                part
            };
            path.push(part);
            self.blanks();
            if !self.eat(".") {
                return Ok(path);
            }
        }
    }
    fn value(&mut self) -> Parsed<std::ops::Range<usize>> {
        self.blanks();
        let start = self.at;
        let mut end = start;
        let mut depth = 0;
        loop {
            match self.rest().chars().next() {
                None if depth == 0 => break,
                None => return Err(self.error("unclosed bracket")),
                Some('"' | '\'') => {
                    self.string()?;
                    end = self.at;
                }
                Some('#') if depth == 0 => break,
                Some('#') => self.at += self.rest().find('\n').unwrap_or(self.rest().len()),
                Some('\n' | '\r') if depth == 0 => break,
                Some(c) => {
                    match c {
                        '[' | '{' => depth += 1,
                        ']' | '}' if depth == 0 => return Err(self.error("unmatched bracket")),
                        ']' | '}' => depth -= 1,
                        _ => {}
                    }
                    self.at += c.len_utf8();
                    if !c.is_whitespace() {
                        end = self.at;
                    }
                }
            }
        }
        if start == end {
            return Err(self.error("missing value"));
        }
        Ok(start..end)
    }
}

fn scan(text: &str) -> Parsed<Vec<Statement>> {
    let mut s = Scanner { text, at: 0 };
    s.eat("\u{feff}");
    let mut table = vec![];
    let mut found = vec![];
    while s.at < text.len() {
        let start = s.at;
        s.blanks();
        if s.rest().starts_with(['#', '\n', '\r']) || s.rest().is_empty() {
            s.end_line()?;
        } else if s.eat("[") {
            let array = s.eat("[");
            table = s.key()?;
            if !s.eat(if array { "]]" } else { "]" }) {
                return Err(s.error("unclosed table header"));
            }
            s.end_line()?;
            found.push(Statement {
                start,
                end: s.at,
                path: table.clone(),
                kind: if array { Kind::ArrayTable } else { Kind::Table },
            });
        } else {
            let mut path = table.clone();
            path.extend(s.key()?);
            if !s.eat("=") {
                return Err(s.error("expected '='"));
            }
            let value = s.value()?;
            s.end_line()?;
            found.push(Statement {
                start,
                end: s.at,
                path,
                kind: Kind::Pair { value },
            });
        }
    }
    Ok(found)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Absent,
    /// `command` and string `args` where the table has them in that form.
    Table {
        command: Option<String>,
        args: Option<Vec<String>>,
    },
    /// Dotted or inline definitions that this editor leaves alone.
    Other,
}
fn string_value(text: &str) -> Option<String> {
    let mut s = Scanner { text, at: 0 };
    if !text.starts_with(['"', '\'']) {
        return None;
    }
    let value = s.string().ok()??;
    s.rest().is_empty().then_some(value)
}
/// Offset after any blanks, line breaks and comments.
fn skip_gap(text: &str, at: usize) -> usize {
    let mut s = Scanner { text, at };
    loop {
        s.at += s.rest().len() - s.rest().trim_start().len();
        if !s.rest().starts_with('#') {
            return s.at;
        }
        s.at += s.rest().find('\n').unwrap_or(s.rest().len());
    }
}
/// The items of an array that holds only single-line strings, with offsets into `text`.
fn string_items(text: &str, array: std::ops::Range<usize>) -> Option<Vec<argv::Item>> {
    let text = &text[..array.end];
    let mut s = Scanner {
        text,
        at: array.start,
    };
    let mut items = vec![];
    if !s.eat("[") {
        return None;
    }
    loop {
        s.at = skip_gap(text, s.at);
        if s.eat("]") {
            return s.rest().is_empty().then_some(items);
        }
        if !s.rest().starts_with(['"', '\'']) {
            return None;
        }
        let start = s.at;
        let value = s.string().ok()??;
        items.push(argv::Item {
            span: start..s.at,
            value,
        });
        s.at = skip_gap(text, s.at);
        if !s.eat(",") && !s.rest().starts_with(']') {
            return None;
        }
    }
}

/// The strings of an array such as `["a", 'b']`.
pub fn strings(array: &str) -> Option<Vec<String>> {
    let items = string_items(array, 0..array.len())?;
    Some(items.into_iter().map(|i| i.value).collect())
}

pub fn read(text: &str, table: &[&str]) -> Parsed<Entry> {
    let mut entry = Entry::Absent;
    for statement in scan(text)? {
        let path: Vec<&str> = statement.path.iter().map(String::as_str).collect();
        match statement.kind {
            Kind::Table if path == table => {
                if entry != Entry::Absent {
                    return Ok(Entry::Other);
                }
                entry = Entry::Table {
                    command: None,
                    args: None,
                };
            }
            // `mcp_servers = {...}` is closed, so nothing can be added to it.
            Kind::Pair { .. } | Kind::ArrayTable if table.starts_with(&path) => {
                return Ok(Entry::Other);
            }
            Kind::Pair { value } if path.starts_with(table) => match &mut entry {
                Entry::Table { command, args } => match path[table.len()..] {
                    ["command"] => *command = string_value(&text[value]),
                    ["args"] => {
                        *args = string_items(text, value)
                            .map(|items| items.into_iter().map(|i| i.value).collect());
                    }
                    _ => {}
                },
                _ => return Ok(Entry::Other),
            },
            // [mcp_servers.zack.env] without its parent table.
            _ if path.starts_with(table) && entry == Entry::Absent => return Ok(Entry::Other),
            _ => {}
        }
    }
    Ok(entry)
}

/// Appends the table, or replaces only its `command` and `args` values.
pub fn write(text: &str, table: &[&str], command: &str, args: &[String]) -> Parsed<String> {
    let quote = |s: &str| serde_json::Value::from(s).to_string();
    let values = [
        ("command", quote(command)),
        (
            "args",
            format!(
                "[{}]",
                args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(", ")
            ),
        ),
    ];
    let statements = scan(text)?;
    let exists = |s: &Statement| matches!(s.kind, Kind::Table) && s.path == table;
    if !statements.iter().any(exists) {
        let gap = match text {
            "" => "",
            t if t.ends_with("\n\n") => "",
            t if t.ends_with('\n') => "\n",
            _ => "\n\n",
        };
        let body: String = values.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
        return Ok(format!("{text}{gap}[{}]\n{body}", table.join(".")));
    }
    let old = |key: &str| {
        let mut path: Vec<&str> = table.into();
        path.push(key);
        statements
            .iter()
            .find_map(|s| match &s.kind {
                Kind::Pair { value } if s.path == path => Some(value.clone()),
                _ => None,
            })
            .ok_or_else(|| format!("{} has no {key}", table.join(".")))
    };
    let (command_at, args_at) = (old("command")?, old("args")?);
    let set_command = |text: &str| {
        let mut text = text.to_owned();
        if string_value(&text[command_at.clone()]).as_deref() != Some(command) {
            text.replace_range(command_at.clone(), &quote(command));
        }
        text
    };
    let set_args = |text: &str| match string_items(text, args_at.clone()) {
        Some(items) => argv::splice(text, args_at.start + 1, &items, args, |at| {
            skip_gap(text, at)
        }),
        None => {
            let mut text = text.to_owned();
            text.replace_range(args_at.clone(), &values[1].1);
            text
        }
    };
    // The later one first, so the offsets of the other stay valid.
    Ok(if command_at.start < args_at.start {
        set_command(&set_args(text))
    } else {
        set_args(&set_command(text))
    })
}

/// Removes the lines of the table and its subtables, and `note` in front of it if that line is
/// there. Blank lines and comments around them stay, because the next line may need them.
pub fn remove(text: &str, table: &[&str], note: &str) -> Parsed<String> {
    if !matches!(read(text, table)?, Entry::Table { .. }) {
        return Ok(text.into());
    }
    let mut parts: Vec<std::ops::Range<usize>> = vec![];
    let mut ours = false;
    for s in scan(text)? {
        if matches!(s.kind, Kind::Pair { .. }) {
            // A pair belongs to the header above it.
            if let Some(part) = parts.last_mut().filter(|_| ours) {
                part.end = s.end;
            }
            continue;
        }
        let path = s.path.iter().take(table.len());
        ours = path.map(String::as_str).eq(table.iter().copied());
        if ours {
            parts.push(s.start..s.end);
        }
    }
    let mut out = text.to_owned();
    for mut part in parts.into_iter().rev() {
        let above = &text[..part.start];
        if let Some(rest) = above.strip_suffix('\n').unwrap_or(above).strip_suffix(note)
            && !note.is_empty()
            && (rest.is_empty() || rest.ends_with('\n'))
        {
            part.start = rest.len();
            // At the end of the file the blank line in front came with the note.
            if part.end == text.len() && rest.ends_with("\n\n") {
                part.start -= 1;
            }
        }
        out.replace_range(part, "");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: &[&str] = &["mcp_servers", "zack"];

    #[test]
    fn appends_and_replaces_only_two_values() {
        let args = vec!["mcp".to_owned(), "p \"q\"".to_owned()];
        let before = "# top\nmodel = \"x\" # why\nnotes = \"\"\"\n[mcp_servers.zack]\n\"\"\"\n[mcp_servers.other]\nargs = [\n  \"a\", # c ]\n]\n";
        let added = write(before, T, "/z", &args).unwrap();
        assert_eq!(
            added,
            format!(
                "{before}\n[mcp_servers.zack]\ncommand = \"/z\"\nargs = [\"mcp\", \"p \\\"q\\\"\"]\n"
            )
        );
        let entry = Entry::Table {
            command: Some("/z".into()),
            args: Some(args.clone()),
        };
        assert_eq!(read(&added, T).unwrap(), entry);
        let custom = added.replace(
            "command = \"/z\"",
            "timeout = 9 # mine\ncommand = '/old' # bin",
        );
        assert_eq!(
            write(&custom, T, "/z", &args).unwrap(),
            added.replace(
                "command = \"/z\"",
                "timeout = 9 # mine\ncommand = \"/z\" # bin"
            )
        );
    }
    #[test]
    fn sees_every_foreign_form() {
        for text in [
            "mcp_servers = { zack = 1 }",
            "mcp_servers.zack.command = 'x'",
            "[mcp_servers]\nzack = { command = 'x' }",
            "[mcp_servers.\"zack\".env]\nA = '1'",
            "[[mcp_servers]]\nx = 1",
        ] {
            assert_eq!(read(text, T).unwrap(), Entry::Other, "{text}");
        }
        assert_eq!(
            read("[mcp_servers.zack2]\na = 1", T).unwrap(),
            Entry::Absent
        );
        for text in ["a = \"x", "[a", "a", "a = [1", "a = 1 2]", "a = \"\"\"x"] {
            assert!(read(text, T).is_err(), "{text}");
        }
    }
    #[test]
    fn removes_one_table_and_its_subtables() {
        let gone = |t: &str| remove(t, &["m", "zack"], "# note").unwrap();
        for (before, after) in [
            (
                "a = 1 # x\n\n# note\n[m.zack]\ncommand = \"z\"\n[m.zack.env]\nA = \"1\"\n\n# mine\n[m.other]\nb = 2\n",
                "a = 1 # x\n\n\n# mine\n[m.other]\nb = 2\n",
            ),
            ("a = 1\n\n# note\n[m.zack]\nb = 2\n", "a = 1\n"),
            ("a = 1\n\n[m.zack]\nb = 2\n", "a = 1\n\n"),
            ("a = 1\n\n[m.zack]\nb = 2\n[m.x]\n", "a = 1\n\n[m.x]\n"),
            ("[m.zack]\nb = 2\n", ""),
            ("[m.zacky]\nb = 2\n", "[m.zacky]\nb = 2\n"),
            (
                "s = \"\"\"\n[m.zack]\n\"\"\"\n",
                "s = \"\"\"\n[m.zack]\n\"\"\"\n",
            ),
        ] {
            assert_eq!(gone(before), after, "{before}");
        }
    }
}
