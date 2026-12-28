//! JSON and JSONC with source spans. Edits splice text, so everything else keeps its bytes.
use crate::argv;
use serde::Deserialize;
use serde_json::Value;

pub struct Node {
    start: usize,
    end: usize,
    kind: Kind,
}
enum Kind {
    Scalar(Value),
    Array(Vec<Node>),
    Object(Vec<Member>),
}
struct Member {
    key: String,
    key_start: usize,
    value: Node,
}
type Parsed<T> = Result<T, String>;

struct Parser<'a> {
    text: &'a str,
    at: usize,
}
pub fn parse(text: &str) -> Parsed<Node> {
    let mut p = Parser { text, at: 0 };
    if text.starts_with('\u{feff}') {
        p.at = 3;
    }
    let node = p.value(0)?;
    p.space()?;
    if p.at < text.len() {
        return Err(p.error("unexpected text after the document"));
    }
    Ok(node)
}
/// Rejects repeated keys, which a map would silently collapse.
pub fn check_unique(text: &str) -> Parsed<()> {
    parse(text)?.unique()
}
/// What the document says. It has to say every name once: of two, a client reads only one, and
/// nobody could tell what became of the other.
pub fn read(text: &str) -> Parsed<Value> {
    let root = parse(text)?;
    root.unique()?;
    Ok(root.to_value())
}

/// What is wrong, and in which line.
pub fn on_line(text: &str, at: usize, what: &str) -> String {
    let line = text[..at.min(text.len())].matches('\n').count() + 1;
    format!("{what} on line {line}")
}
impl Parser<'_> {
    fn error(&self, what: &str) -> String {
        on_line(self.text, self.at, what)
    }
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }
    fn space(&mut self) -> Parsed<()> {
        loop {
            let rest = &self.text[self.at..];
            if rest.starts_with([' ', '\t', '\r', '\n']) {
                self.at += 1;
            } else if rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if rest.starts_with("/*") {
                self.at += rest
                    .find("*/")
                    .ok_or_else(|| self.error("unclosed comment"))?
                    + 2;
            } else {
                return Ok(());
            }
        }
    }
    fn string(&mut self) -> Parsed<String> {
        let start = self.at;
        if self.peek() != Some(b'"') {
            return Err(self.error("expected a string"));
        }
        self.at += 1;
        loop {
            match self.peek() {
                Some(b'"') => break,
                Some(b'\\') => self.at += 2,
                Some(_) => self.at += 1,
                None => return Err(self.error("unclosed string")),
            }
        }
        self.at += 1;
        serde_json::from_str(&self.text[start..self.at]).map_err(|_| self.error("invalid string"))
    }
    fn value(&mut self, depth: usize) -> Parsed<Node> {
        if depth > 128 {
            return Err(self.error("nesting is too deep"));
        }
        self.space()?;
        let start = self.at;
        let kind = match self.peek() {
            Some(b'"') => Kind::Scalar(self.string()?.into()),
            Some(b'{') => {
                self.at += 1;
                let mut members = vec![];
                while !self.closes(b'}', members.is_empty())? {
                    let key_start = self.at;
                    let key = self.string()?;
                    self.space()?;
                    if self.peek() != Some(b':') {
                        return Err(self.error("expected ':'"));
                    }
                    self.at += 1;
                    let value = self.value(depth + 1)?;
                    members.push(Member {
                        key,
                        key_start,
                        value,
                    });
                }
                Kind::Object(members)
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = vec![];
                while !self.closes(b']', items.is_empty())? {
                    items.push(self.value(depth + 1)?);
                }
                Kind::Array(items)
            }
            Some(_) => {
                let rest = &self.text[self.at..];
                let len = rest
                    .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
                    .unwrap_or(rest.len());
                let value = serde_json::from_str(&rest[..len])
                    .map_err(|_| self.error("unexpected value"))?;
                self.at += len;
                Kind::Scalar(value)
            }
            None => return Err(self.error("unexpected end")),
        };
        Ok(Node {
            start,
            end: self.at,
            kind,
        })
    }
    /// Moves to the next element, or past the closing bracket. A trailing comma is fine.
    fn closes(&mut self, bracket: u8, first: bool) -> Parsed<bool> {
        self.space()?;
        if !first && self.peek() == Some(b',') {
            self.at += 1;
            self.space()?;
        } else if !first && self.peek() != Some(bracket) {
            return Err(self.error("expected ','"));
        }
        let closed = self.peek() == Some(bracket);
        self.at += usize::from(closed);
        Ok(closed)
    }
}

impl Node {
    fn unique(&self) -> Parsed<()> {
        match &self.kind {
            Kind::Scalar(_) => Ok(()),
            Kind::Array(items) => items.iter().try_for_each(Self::unique),
            Kind::Object(members) => {
                let mut seen = std::collections::HashSet::new();
                members.iter().try_for_each(|m| {
                    if !seen.insert(&m.key) {
                        return Err(format!("duplicate key {:?}", m.key));
                    }
                    m.value.unique()
                })
            }
        }
    }
    fn strings(&self) -> Option<Vec<argv::Item>> {
        let Kind::Array(items) = &self.kind else {
            return None;
        };
        let item = |node: &Node| match &node.kind {
            Kind::Scalar(Value::String(value)) => Some(argv::Item {
                span: node.start..node.end,
                value: value.clone(),
            }),
            _ => None,
        };
        items.iter().map(item).collect()
    }
    pub fn to_value(&self) -> Value {
        match &self.kind {
            Kind::Scalar(v) => v.clone(),
            Kind::Array(items) => items.iter().map(Self::to_value).collect(),
            Kind::Object(members) => members
                .iter()
                .map(|m| (m.key.clone(), m.value.to_value()))
                .collect(),
        }
    }
}

pub fn set(text: &str, path: &[&str], value: &Value) -> Parsed<String> {
    if text.trim().is_empty() {
        let mut text = pretty(&nest(path, value), "");
        text.push('\n');
        return Ok(text);
    }
    let root = parse(text)?;
    let mut node = &root;
    let mut indent = String::new();
    for (depth, key) in path.iter().enumerate() {
        let Kind::Object(members) = &node.kind else {
            return Err(format!("{} is not an object", path[..depth].join(".")));
        };
        let mut found = members.iter().filter(|m| m.key == *key);
        match (found.next(), found.next()) {
            (Some(_), Some(_)) => return Err(format!("duplicate key {key:?}")),
            (Some(member), None) => {
                indent = line_indent(text, member.key_start).into();
                node = &member.value;
            }
            (None, _) => {
                return Ok(insert(
                    text,
                    node,
                    members,
                    key,
                    &nest(&path[depth + 1..], value),
                ));
            }
        }
    }
    if let (Some(items), Ok(new)) = (node.strings(), Vec::<String>::deserialize(value)) {
        return Ok(argv::splice(text, node.start + 1, &items, &new, |at| {
            let mut p = Parser { text, at };
            // The document parsed, so its comments are closed.
            let _ = p.space();
            p.at
        }));
    }
    let value = match text.trim().contains('\n') {
        true => pretty(value, &indent),
        false => value.to_string(),
    };
    Ok([&text[..node.start], &value, &text[node.end..]].concat())
}
fn nest(path: &[&str], value: &Value) -> Value {
    path.iter().rev().fold(value.clone(), |inner, key| {
        Value::Object([(key.to_string(), inner)].into_iter().collect())
    })
}
fn line_indent(text: &str, at: usize) -> &str {
    let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}
fn pretty(value: &Value, indent: &str) -> String {
    format!("{value:#}").replace('\n', &format!("\n{indent}"))
}
fn insert(text: &str, object: &Node, members: &[Member], key: &str, value: &Value) -> String {
    // One-line documents stay on one line.
    let compact = value.to_string();
    let key = Value::from(key);
    let close = object.end - 1;
    let last = members.last();
    let after = last.map_or(object.start + 1, |m| m.value.end);
    if last.is_some() && !text[object.start..object.end].contains('\n') {
        return format!("{},{key}:{compact}{}", &text[..after], &text[after..]);
    }
    let outer = line_indent(text, object.start);
    let indent = match last {
        Some(m) => line_indent(text, m.key_start).to_owned(),
        None => format!("{outer}  "),
    };
    let tail = text[after..close].trim_end();
    // Comments may sit between the last value and an existing trailing comma.
    let comma = if last.is_none() || has_comma(tail) {
        ""
    } else {
        ","
    };
    let value = pretty(value, &indent);
    let kept_end = after + tail.len();
    let gap = &text[kept_end..close];
    let gap = if gap.contains('\n') {
        gap.to_owned()
    } else {
        format!("\n{outer}")
    };
    format!(
        "{}{comma}{tail}\n{indent}{key}: {value}{gap}{}",
        &text[..after],
        &text[close..]
    )
}
/// Removes every value that `gone` names by its path and content, and what is left empty by
/// that. Items of a list have the key `[]`. Everything else keeps its bytes. Returns the new
/// text and how many values went.
pub fn prune(text: &str, gone: &dyn Fn(&[&str], &Value) -> bool) -> Parsed<(String, usize)> {
    if text.trim().is_empty() {
        return Ok((text.into(), 0));
    }
    let root = parse(text)?;
    let mut cut = Cut {
        text,
        gone,
        emptied: true,
        edits: vec![],
        count: 0,
    };
    cut.inside(&root, &mut vec![]);
    let count = cut.count;
    Ok((cut.done(), count))
}
/// A group of hooks without a hook is only a matcher that matches nothing.
fn is_group<'a>(keys: impl IntoIterator<Item = &'a String>) -> bool {
    let keys: Vec<&str> = keys.into_iter().map(String::as_str).collect();
    keys.contains(&"hooks") && keys.iter().all(|key| ["hooks", "matcher"].contains(key))
}
/// The same on what a document says. Whether the value itself goes.
pub fn prune_value(
    value: &mut Value,
    path: &mut Vec<String>,
    gone: &dyn Fn(&[&str], &Value) -> bool,
) -> bool {
    let at: Vec<&str> = path.iter().map(String::as_str).collect();
    if gone(&at, value) {
        return true;
    }
    let listed = path.last().is_some_and(|key| key == "[]");
    let mut inside = |key: &str, value: &mut Value| {
        path.push(key.into());
        let goes = prune_value(value, path, gone);
        path.pop();
        !goes
    };
    match value {
        Value::Object(members) => {
            let before = members.len();
            let group = listed && is_group(members.keys());
            members.retain(|key, value| inside(key, value));
            before > 0 && (members.is_empty() || group && !members.contains_key("hooks"))
        }
        Value::Array(items) => {
            let before = items.len();
            items.retain_mut(|value| inside("[]", value));
            items.is_empty() && before > 0
        }
        _ => false,
    }
}
/// Removes `section.key` and nothing else. With `made`, the section goes too once not even a
/// comment is in it.
pub fn remove(text: &str, section: &str, key: &str, made: bool) -> Parsed<String> {
    let one = |text: &str, path: &[&str]| -> Parsed<String> {
        let mut cut = Cut {
            text,
            gone: &|at, _| at == path,
            emptied: false,
            edits: vec![],
            count: 0,
        };
        cut.inside(&parse(text)?, &mut vec![]);
        Ok(cut.done())
    };
    let out = one(text, &[section, key])?;
    let root = parse(&out)?;
    let Kind::Object(members) = &root.kind else {
        return Ok(out);
    };
    let bare = members.iter().any(|m| {
        let object = matches!(m.value.kind, Kind::Object(_));
        let inside = out[m.value.start..m.value.end].trim_matches(['{', '}']);
        m.key == section && object && inside.trim().is_empty()
    });
    if made && bare {
        one(&out, &[section])
    } else {
        Ok(out)
    }
}
struct Cut<'a> {
    text: &'a str,
    gone: &'a dyn Fn(&[&str], &Value) -> bool,
    /// Whether an object or a list goes too once nothing is left in it.
    emptied: bool,
    edits: Vec<std::ops::Range<usize>>,
    count: usize,
}
impl Cut<'_> {
    fn done(mut self) -> String {
        self.edits.sort_by_key(|e| std::cmp::Reverse(e.start));
        let mut out = self.text.to_owned();
        for edit in self.edits {
            out.replace_range(edit, "");
        }
        out
    }
    /// Whether this value goes as a whole.
    fn all<'n>(&mut self, node: &'n Node, path: &mut Vec<&'n str>) -> bool {
        if (self.gone)(path, &node.to_value()) {
            self.count += 1;
            return true;
        }
        let kept = self.edits.len();
        let whole = self.inside(node, path);
        if whole {
            self.edits.truncate(kept);
        }
        whole
    }
    /// Plans the cuts below this value. True once nothing of it is left.
    fn inside<'n>(&mut self, node: &'n Node, path: &mut Vec<&'n str>) -> bool {
        let listed = path.last() == Some(&"[]");
        let mut children = vec![];
        let mut handlers = false;
        match &node.kind {
            Kind::Scalar(_) => return false,
            Kind::Array(items) => {
                for item in items {
                    path.push("[]");
                    children.push((item.start, item.end, self.all(item, path)));
                    path.pop();
                }
            }
            Kind::Object(members) => {
                let group = listed && is_group(members.iter().map(|m| &m.key));
                for m in members {
                    path.push(&m.key);
                    let all = self.all(&m.value, path);
                    path.pop();
                    handlers |= all && group && m.key == "hooks";
                    children.push((m.key_start, m.value.end, all));
                }
            }
        }
        let last = children.iter().rposition(|c| !c.2);
        // The document itself stays, even with nothing in it.
        let nothing = last.is_none() && !children.is_empty();
        if self.emptied && !path.is_empty() && (handlers || nothing) {
            return true;
        }
        let comma = |end: usize| {
            let mut p = Parser {
                text: self.text,
                at: end,
            };
            let _ = p.space();
            (p.peek() == Some(b',')).then_some(p.at)
        };
        for (start, end, _) in children.iter().filter(|c| c.2) {
            let line = self.text[..*start].trim_end();
            // A comment in front would swallow what follows on the same line.
            let noted = line.rfind('\n').map_or(line, |n| &line[n..]).contains("//");
            let after = comma(*end).map_or(*end, |c| c + 1);
            let breaks = self.text[after..].trim_start_matches([' ', '\t', '\r']);
            let from = if noted && !breaks.starts_with('\n') {
                *start
            } else {
                line.len()
            };
            self.edits.push(from..*end);
            if let Some(c) = comma(*end) {
                self.edits.push(c..c + 1);
            }
        }
        // JSON allows no comma after the last item, so it goes unless there was one before.
        if let Some(end) = children.last().filter(|c| c.2).map(|c| c.1)
            && comma(end).is_none()
            && let Some(c) = last.and_then(|n| comma(children[n].1))
        {
            self.edits.push(c..c + 1);
        }
        false
    }
}
fn has_comma(tail: &str) -> bool {
    let mut p = Parser { text: tail, at: 0 };
    p.space().is_ok() && p.peek() == Some(b',')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splices_without_touching_neighbours() {
        let value = json!({"command":"/z"});
        for (before, after) in [
            (
                "",
                "{\n  \"m\": {\n    \"zack\": {\n      \"command\": \"/z\"\n    }\n  }\n}\n",
            ),
            (
                "{}",
                "{\n  \"m\": {\n    \"zack\": {\n      \"command\": \"/z\"\n    }\n  }\n}",
            ),
            (
                r#"{"b":1,"a":2}"#,
                r#"{"b":1,"a":2,"m":{"zack":{"command":"/z"}}}"#,
            ),
            (
                r#"{"m":{"x":{}}}"#,
                r#"{"m":{"x":{},"zack":{"command":"/z"}}}"#,
            ),
            (
                "{\n\t\"m\": {\n\t\t\"x\": 1 // keep\n\t}\n}",
                "{\n\t\"m\": {\n\t\t\"x\": 1, // keep\n\t\t\"zack\": {\n\t\t  \"command\": \"/z\"\n\t\t}\n\t}\n}",
            ),
            (
                "{\n  \"m\": {\n    \"x\": 1, /* c */\n  },\n}\n",
                "{\n  \"m\": {\n    \"x\": 1, /* c */\n    \"zack\": {\n      \"command\": \"/z\"\n    }\n  },\n}\n",
            ),
            (
                "{\"m\": {\"zack\": 7, \"y\": 1}}",
                "{\"m\": {\"zack\": {\"command\":\"/z\"}, \"y\": 1}}",
            ),
        ] {
            let edited = set(before, &["m", "zack"], &value).unwrap();
            assert_eq!(edited, after);
            assert_eq!(parse(&edited).unwrap().to_value()["m"]["zack"], value);
            assert_eq!(set(&edited, &["m", "zack"], &value).unwrap(), edited);
        }
    }
    #[test]
    fn refuses_ambiguous_or_broken_input() {
        for text in [
            "{\"m\":[]}",
            "{\"m\":{},\"m\":{}}",
            "{\"m\":",
            "[]",
            "{} x",
            "{,}",
            "{\"a\" 1}",
        ] {
            assert!(set(text, &["m", "zack"], &json!(1)).is_err(), "{text}");
        }
        assert!(check_unique(r#"{"a":[{"b":1,"b":2}]}"#).is_err());
        assert!(check_unique(r#"{"a":[{"b":1},{"b":2}]}"#).is_ok());
    }
    #[test]
    fn prunes_and_leaves_every_other_byte() {
        let ours = |path: &[&str], v: &Value| v == "z" || path == ["m", "zack"];
        for (before, after, count) in [
            (
                "{\n  \"a\": 1,\n  \"m\": {\n    \"zack\": {}\n  }\n}\n",
                "{\n  \"a\": 1\n}\n",
                1,
            ),
            (
                "{\n  \"m\": {\n    \"zack\": {}, // old\n    \"x\": 1 // keep\n  },\n}\n",
                "{\n  \"m\": { // old\n    \"x\": 1 // keep\n  },\n}\n",
                1,
            ),
            (r#"{"l":["a","z","b"]}"#, r#"{"l":["a","b"]}"#, 1),
            (r#"{"l":["a","z"],"k":2}"#, r#"{"l":["a"],"k":2}"#, 1),
            (r#"{"l":["z","z"],"k":2}"#, r#"{"k":2}"#, 2),
            (
                "{\"l\":[\"a\", // why\n\"z\"]}",
                "{\"l\":[\"a\" // why\n]}",
                1,
            ),
            // The group goes with its last hook, its neighbour stays.
            (
                r#"{"hooks":{"Stop":[{"matcher":"*","hooks":["z"]},{"matcher":"b","hooks":["z","k"]}]}}"#,
                r#"{"hooks":{"Stop":[{"matcher":"b","hooks":["k"]}]}}"#,
                2,
            ),
            (r#"{"hooks":["z"]}"#, "{}", 1),
            (r#"{"empty":{},"l":[]}"#, r#"{"empty":{},"l":[]}"#, 0),
            ("", "", 0),
        ] {
            let (text, n) = prune(before, &ours).unwrap();
            assert_eq!((text.as_str(), n), (after, count), "{before}");
            assert!(text.is_empty() || parse(&text).is_ok(), "{text}");
        }
    }
}
