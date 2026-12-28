//! Finds and edits one server below the top-level `mcp_servers:` of a YAML file, line by line.
//! It understands the block form that people write there and refuses every other form.
use crate::{adapters::Launch, toml_section::strings};

const KEY: &str = "mcp_servers";
type Parsed<T> = Result<T, String>;

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Absent,
    /// The launch, where the entry has it in the form that `write` makes.
    Found(Option<Launch>),
}
struct Line<'a> {
    start: usize,
    text: &'a str,
}
impl Line<'_> {
    fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start_matches(' ').len()
    }
    /// Blank lines and comments do not end a block.
    fn silent(&self) -> bool {
        let text = self.text.trim();
        text.is_empty() || text.starts_with('#')
    }
    fn end(&self) -> usize {
        self.start + self.text.len()
    }
}
/// Where the section and the entry are, as line numbers. `end` is behind the last line.
struct Found {
    header: usize,
    indent: usize,
    entry: Option<(usize, usize)>,
    others: bool,
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let mut start = 0;
    text.split_inclusive('\n')
        .map(|text| {
            start += text.len();
            Line {
                start: start - text.len(),
                text,
            }
        })
        .collect()
}
/// `key:` with nothing behind it but a comment.
fn opens(text: &str, key: &str) -> bool {
    text.trim()
        .strip_prefix(key)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|rest| {
            rest.is_empty() || rest.trim_start().starts_with('#') && rest.starts_with(' ')
        })
}
/// Whether the line gives this key a value, in any way of writing it.
fn names(text: &str, key: &str) -> bool {
    let text = text.trim();
    // An anchor, a tag or the mark of a long key may stand in front.
    let marked = text.starts_with(['&', '!', '?']);
    let text = match text.split_once(' ') {
        Some((_, rest)) if marked => rest.trim_start(),
        _ => text,
    };
    let bare = ['"', '\'']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.split_once(*q));
    let (name, rest) = bare.unwrap_or_else(|| {
        let end = text.find(": ").unwrap_or(text.trim_end_matches(':').len());
        text.split_at(end)
    });
    name.trim_end() == key && (marked || rest.trim_start().starts_with(':'))
}
/// The value at the start of `text`, without a comment behind it.
fn value(text: &str) -> &str {
    let (mut quote, mut escaped, mut before) = (None, false, ' ');
    for (at, c) in text.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if c == '\\' => escaped = true,
            // `''` inside single quotes closes and opens again.
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '#' && before.is_whitespace() => return text[..at].trim_end(),
            None if matches!(c, '"' | '\'') && " [,'".contains(before) => quote = Some(c),
            None => {}
        }
        before = c;
    }
    text.trim_end()
}
fn find(lines: &[Line]) -> Parsed<Option<Found>> {
    let tabbed = |l: &Line| l.text.trim_start_matches(' ').starts_with('\t');
    if lines.iter().any(|l| !l.silent() && tabbed(l)) {
        return Err("tabs in the indentation".into());
    }
    let top: Vec<usize> = (0..lines.len())
        .filter(|&i| !lines[i].silent() && lines[i].indent() == 0)
        .collect();
    let item = |i: usize| lines[i].text.starts_with("- ") || lines[i].text.trim_end() == "-";
    // The items of a list may stand as far left as its key, but not without one.
    if top.iter().any(|&i| lines[i].text.starts_with(['{', '[']))
        || top.first().is_some_and(|&i| item(i))
    {
        return Err("the file is not written as plain lines".into());
    }
    let next = |i: usize| (i + 1..lines.len()).find(|&n| !lines[n].silent());
    let top: Vec<usize> = top
        .into_iter()
        .filter(|&i| names(lines[i].text, KEY))
        .collect();
    let header = match top[..] {
        [] => return Ok(None),
        [i] if opens(lines[i].text, KEY) && !next(i).is_some_and(item) => i,
        _ => return Err(format!("{KEY} is not written as a plain block")),
    };
    let body: Vec<usize> = (header + 1..lines.len())
        .filter(|&i| !lines[i].silent())
        .take_while(|&i| lines[i].indent() > 0)
        .collect();
    let indent = body.first().map_or(2, |&i| lines[i].indent());
    let children: Vec<usize> = body
        .iter()
        .copied()
        .filter(|&i| lines[i].indent() <= indent)
        .collect();
    let mut entry = None;
    for (n, &i) in children
        .iter()
        .enumerate()
        .filter(|(_, i)| names(lines[**i].text, "zack"))
    {
        if entry.is_some() || !opens(lines[i].text, "zack") {
            return Err(format!("{KEY}.zack is not written as a plain block"));
        }
        let next = children.get(n + 1).copied().unwrap_or(lines.len());
        let last = body.iter().copied().rfind(|&l| l < next).unwrap_or(i);
        entry = Some((i, last + 1));
    }
    Ok(Some(Found {
        header,
        indent,
        others: children.len() > usize::from(entry.is_some()),
        entry,
    }))
}
/// Where the value of this field directly below the entry starts, and the value.
fn field<'a>(
    lines: &[Line<'a>],
    (from, to): (usize, usize),
    name: &str,
) -> Option<(usize, &'a str)> {
    let indent = lines[from + 1..to].iter().find(|l| !l.silent())?.indent();
    let mut own = lines[from + 1..to].iter().filter(|l| l.indent() == indent);
    own.find_map(|line| {
        let rest = line.text[indent..].strip_prefix(name)?.strip_prefix(": ")?;
        let rest = rest.trim_start();
        Some((line.end() - rest.len(), value(rest)))
    })
}

pub fn read(text: &str) -> Parsed<Entry> {
    let lines = lines(text);
    let Some(entry) = find(&lines)?.and_then(|f| f.entry) else {
        return Ok(Entry::Absent);
    };
    let command = field(&lines, entry, "command").and_then(|(_, v)| strings(&format!("[{v}]")));
    let args = field(&lines, entry, "args").and_then(|(_, v)| strings(v));
    Ok(Entry::Found(command.zip(args).and_then(
        |(mut command, args)| {
            (command.len() == 1).then(|| Launch {
                command: command.remove(0),
                args,
            })
        },
    )))
}
/// Adds the entry, or replaces only the values of its `command` and `args`.
pub fn write(text: &str, launch: &Launch) -> Parsed<String> {
    let lines = lines(text);
    let command = serde_json::json!(launch.command).to_string();
    let args: Vec<String> = launch
        .args
        .iter()
        .map(|a| serde_json::json!(a).to_string())
        .collect();
    let args = format!("[{}]", args.join(", "));
    let block = |indent: usize| {
        let pad = " ".repeat(indent);
        format!("{pad}zack:\n{pad}  command: {command}\n{pad}  args: {args}\n")
    };
    let mut out = text.to_owned();
    match find(&lines)? {
        None => {
            // A second document or an end marker would put the new key somewhere else.
            if lines
                .iter()
                .skip(1)
                .any(|l| ["---", "..."].contains(&l.text.trim_end()))
            {
                return Err("the file holds more than one document".into());
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out += &format!("{KEY}:\n{}", block(2));
        }
        Some(Found {
            entry: Some(entry), ..
        }) => {
            let mut at = [("command", command), ("args", args)].map(|(name, new)| {
                field(&lines, entry, name).map(|(start, old)| (start..start + old.len(), new))
            });
            at.sort_by_key(|e| std::cmp::Reverse(e.as_ref().map(|e| e.0.start)));
            for edit in at {
                let (range, new) = edit.ok_or_else(|| format!("{KEY}.zack is incomplete"))?;
                out.replace_range(range, &new);
            }
        }
        Some(f) => {
            let mut at = lines[f.header].end();
            if !lines[f.header].text.ends_with('\n') {
                out.push('\n');
                at += 1;
            }
            out.insert_str(at, &block(f.indent));
        }
    }
    Ok(out)
}
/// Removes the entry. With `made`, the section goes too once not even a comment is in it.
pub fn remove(text: &str, made: bool) -> Parsed<String> {
    let lines = lines(text);
    let Some(Found {
        header,
        entry: Some((from, to)),
        others,
        ..
    }) = find(&lines)?
    else {
        return Ok(text.into());
    };
    let plain = lines[header].text.trim_end() == format!("{KEY}:");
    let noted = |l: &Line| l.indent() > 0 && l.text.trim().starts_with('#');
    let after = lines[to..].iter().take_while(|l| l.silent());
    let bare = plain && !others && !lines[header + 1..from].iter().chain(after).any(noted);
    let from = if made && bare { header } else { from };
    let mut out = text.to_owned();
    out.replace_range(lines[from].start..lines[to - 1].end(), "");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn launch(command: &str) -> Launch {
        Launch {
            command: command.into(),
            args: vec!["mcp".into()],
        }
    }
    #[test]
    fn adds_changes_and_removes_only_its_own_lines() {
        let entry = |pad: &str, c: &str| {
            format!("{pad}zack:\n{pad}  command: \"{c}\"\n{pad}  args: [\"mcp\"]\n")
        };
        for (before, after) in [
            (
                String::new(),
                format!("mcp_servers:\n{}", entry("  ", "/z")),
            ),
            (
                "a: 1".into(),
                format!("a: 1\nmcp_servers:\n{}", entry("  ", "/z")),
            ),
            (
                "a: 1\nmcp_servers: # mine\n    # first\n    x:\n      url: u\n\nb: 2\n".into(),
                format!(
                    "a: 1\nmcp_servers: # mine\n{}    # first\n    x:\n      url: u\n\nb: 2\n",
                    entry("    ", "/z")
                ),
            ),
        ] {
            assert_eq!(read(&before), Ok(Entry::Absent));
            let text = write(&before, &launch("/z")).unwrap();
            assert_eq!(text, after);
            assert_eq!(read(&text), Ok(Entry::Found(Some(launch("/z")))));
            let moved = write(&text, &launch("/new")).unwrap();
            assert_eq!(moved, after.replace("/z\"", "/new\""));
            let gone = remove(&text, !before.contains(KEY)).unwrap();
            assert_eq!(gone.trim_end(), before.trim_end());
        }
    }
    #[test]
    fn refuses_what_it_does_not_understand() {
        for text in [
            "mcp_servers: {}\n",
            "\"mcp_servers\":\n  a: 1\n",
            "mcp_servers:\n  zack: {command: z}\n",
            "mcp_servers:\n\tzack:\n",
            "a: 1\n---\nb: 2\n",
            "mcp_servers : \n  a: 1\n",
            "? mcp_servers\n: a: 1\n",
            "&x mcp_servers:\n  a: 1\n",
            "mcp_servers:\n  \"zack\":\n    url: u\n",
            "{mcp_servers: {}}\n",
            "- a\n",
            "-\n  a: 1\n",
            "mcp_servers:\n# mine\n- a\n",
        ] {
            assert!(write(text, &launch("/z")).is_err(), "{text}");
        }
        let foreign = "mcp_servers:\n  zack:\n    url: https://x\n";
        assert_eq!(read(foreign), Ok(Entry::Found(None)));
    }
    #[test]
    fn a_line_that_only_mentions_the_key_is_no_section() {
        for text in [
            "disabled_mcp_servers: []\n",
            "mcp_servers_timeout: 5\n",
            "note: see mcp_servers below\n",
            "\"my mcp_servers: x\": 1\n",
            "tools: [mcp_servers] # mcp_servers: none\n",
            "list:\n- a\n- zack: 1\n- mcp_servers: 1\n",
        ] {
            let added = write(text, &launch("/z")).unwrap();
            assert!(
                added.starts_with(&format!("{text}mcp_servers:\n")),
                "{added}"
            );
            assert_eq!(remove(&added, true).unwrap(), text);
            // Next to a real section it changes nothing either.
            let both = format!("{text}mcp_servers:\n  other:\n    url: https://x\n");
            let added = write(&both, &launch("/z")).unwrap();
            assert_eq!(read(&added), Ok(Entry::Found(Some(launch("/z")))));
            assert_eq!(remove(&added, true).unwrap(), both);
        }
    }
    #[test]
    fn comments_behind_our_values_stay_and_do_not_hide_them() {
        let entry = |command: &str, args: &str| {
            format!(
                "mcp_servers:\n  zack: # ours\n    command:  {command}   # my # note\n    args: {args} # \"two\"\n"
            )
        };
        for quoted in ["\"/a #b/z\"", "'/a #b/z'"] {
            let text = entry(quoted, "[\"mcp\"]");
            assert_eq!(read(&text), Ok(Entry::Found(Some(launch("/a #b/z")))));
            let moved = write(&text, &launch("/new")).unwrap();
            assert_eq!(moved, entry("\"/new\"", "[\"mcp\"]"));
        }
        // The value repeats the name of its field.
        let text = "mcp_servers:\n  zack:\n    command: 'command'\n    args: ['mcp']\n";
        let moved = write(text, &launch("/new")).unwrap();
        assert!(moved.contains("command: \"/new\"\n"), "{moved}");
    }
}
