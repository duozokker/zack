//! Every text a person reads comes from the catalogs. This reads the sources of the app and of the
//! web pages and names each sentence and each title that is written by hand.
//!
//! To repair one: add it to `locales/all/en.json` and `de.json` under the same key and say
//! `t!("key", name = value)`. A `const` may keep its English text if that text is in the catalog and
//! `worded` stands where it is drawn. What a person never sees belongs into `NAMES` or `FILES`.
use std::path::{Path, PathBuf};

const CATALOG: &str = include_str!("../locales/all/en.json");
/// Where the texts for people are.
const PLACES: [&str; 3] = [
    "zack-app/src",
    "zack-server/src/html",
    "zack-server/src/html.rs",
];
/// Only for a terminal, a log or a developer.
const FILES: &[&str] = &[
    "app.rs",
    "bench.rs",
    "scenes.rs",
    "install.rs",
    "owned.rs",
    "desk.rs",
    "moving.rs",
    "icons.rs",
    "alone.rs",
    "last.rs",
    "main.rs",
    "terminal.rs",
    // What an agent reads at the address of a link.
    "plain.rs",
    // Says both languages by itself: a customer has no language in Zack.
    "help.rs",
];
/// Names, keys on a keyboard, and what other programs read. The same in every language.
const NAMES: &[&str] = &[
    // How an older server refuses what it does not know. The app looks for these words.
    "{op} is not an operation.",
    "A field of {op} has the wrong type",
    "does not accept this value",
    "project.save has no field prefix.",
    "Google Drive",
    "← Google Drive",
    "Alt ↑ ↓",
    "CARGO_PKG_VERSION",
    "Cmd ",
    "Ctrl ",
    "Ctrl",
    "Enter",
    "Esc",
    "Google",
    "Google Drive",
    "Shift",
    "Shift V",
    "Alt Space",
    "Ctrl Space",
    "Downloads",
    "Re",
    "Shift ↑ ↓",
    "Tab",
    "Zack",
    "Zack ",
    "zack {}",
    "zack computer agents on",
    "cmd ret",
    "Alt",
    "Cmd",
    "Alt Space",
    "Ctrl Space",
    "{} MB",
    "{:.1} MB",
    "{kb} KB",
    // The folder, and the start of an answer to a mail.
    "Downloads",
    "Re",
    "Slack",
    "Claude Code",
    "Codex",
    "Hermes Agent",
    "GitHub",
    "Google",
    "Claude Code",
    "Codex",
    "Hermes Agent",
    "Set-Cookie",
    "Shift ",
    "Alt ",
    "Android",
    "Mobile",
    "Macintosh",
    "Applications",
    "Downloads",
    "Accept",
    // Kept in English and looked up with `worded` where they are drawn.
    "No",
    "All",
    "Active",
    "Untitled",
    "{} KB",
    "{}.{} MB",
    // Marks in a text: `[!NOTE]`.
    "Note",
    "Tip",
    "Important",
    "Warning",
    "Caution",
    "Image",
    // An agent or a program reads these.
    "Seen",
    "No",
    "No such route.",
    "Read {0}/setup.md and run zack connect --url {0} to connect yourself to this workspace.",
    "Connect to my Zack workspace: open https://zack.example/connect/K7Q4-M2XD and follow the steps there. The code works once and expires in 10 minutes.",
    "Zack: request {request} was answered after you went on with its fallback. Read it with request.list, then change what the answer changes.",
    "Zack: request {request} changed. Read it with request.list, then continue the work that waited for it.",
    // Columns of a TickTick backup.
    "List Name",
    "Content",
    "Tags",
    "Repeat",
    "Repeats",
    "Is All Day",
    "Start Date",
    "Created Time",
    "Due Date",
    // Keys of what somebody has begun to type.
    "name {project}",
    "goal {project}",
    // Names of the demo, and what is no name of a computer.
    "Leo",
    "Jonas",
    "Mara",
    "Railway",
    "Linux, as administrator",
    "Unknown",
    "Google",
    // Goes into a terminal.
    "zack {}",
    "zack computer agents on",
    "zack: This line was used already or is too old. Run zack computer add again. Nothing was changed here.",
    // Only with a flag for developers.
    "Ship the importer today?",
    "asking: focused {}",
    // Keys inside the program.
    "conflict {}",
    "born {}",
    "push {}",
];
/// Calls whose text no person reads, or that already look the text up.
const CALLS: &[&str] = &[
    "t",
    "tn",
    "worded",
    "lower",
    "expect",
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "panic",
    "unreachable",
    "todo",
    "query",
    "query_as",
    "query_scalar",
    ".key",
    ".role",
    "json",
    "env",
    "var",
    "var_os",
    "include_str",
    "include_bytes",
    "println",
    "eprintln",
    "to_log",
];

struct Text {
    line: usize,
    call: String,
    fixed: bool,
    text: String,
}
/// The texts of a source, each with the call around it and if it belongs to a `const`.
fn texts(source: &str) -> Vec<Text> {
    let c: Vec<char> = source.chars().collect();
    let (mut out, mut calls, mut word) = (vec![], vec![], String::new());
    let (mut i, mut line, mut fixed) = (0, 1, None);
    // A name directly before a bracket is the call. `!` and spaces between them do not matter.
    let (mut name, mut dot) = (String::new(), false);
    while i < c.len() {
        let next = c.get(i + 1).copied().unwrap_or(' ');
        if c[i] == '/' && next == '/' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        let raw = c[i] == 'r' && word.is_empty() && matches!(next, '"' | '#');
        if raw || c[i] == '"' {
            let start = i + usize::from(raw);
            let marks = c[start..].iter().take_while(|c| **c == '#').count();
            if c.get(start + marks) == Some(&'"') {
                let at = line;
                let mut text = String::new();
                i = start + marks + 1;
                while i < c.len() {
                    if !raw && c[i] == '\\' {
                        match c.get(i + 1) {
                            Some('\n') => {
                                line += 1;
                                i += 2;
                                while c.get(i).is_some_and(|c| *c == ' ') {
                                    i += 1;
                                }
                                continue;
                            }
                            Some('n') => text.push('\n'),
                            Some(other) => text.push(*other),
                            None => {}
                        }
                        i += 2;
                        continue;
                    }
                    if c[i] == '"' && c[i + 1..].iter().take_while(|c| **c == '#').count() >= marks
                    {
                        i += 1 + marks;
                        break;
                    }
                    line += usize::from(c[i] == '\n');
                    text.push(c[i]);
                    i += 1;
                }
                let call = calls.last().cloned().unwrap_or_default();
                let fixed = fixed.is_some();
                out.push(Text {
                    line: at,
                    call,
                    fixed,
                    text,
                });
                word.clear();
                continue;
            }
        }
        // A character, not a lifetime.
        if c[i] == '\'' && (next == '\\' || c.get(i + 2) == Some(&'\'')) {
            i += if next == '\\' { 3 } else { 2 };
            while c.get(i).is_some_and(|c| *c != '\'') {
                i += 1;
            }
            i += 1;
            continue;
        }
        if c[i].is_alphanumeric() || c[i] == '_' {
            word.push(c[i]);
            i += 1;
            continue;
        }
        if !word.is_empty() {
            if matches!(&*word, "const" | "static") && fixed.is_none() {
                fixed = Some(calls.len());
            }
            name = std::mem::take(&mut word);
            if std::mem::take(&mut dot) {
                name.insert(0, '.');
            }
        }
        match c[i] {
            '(' | '[' | '{' => calls.push(std::mem::take(&mut name)),
            ')' | ']' | '}' => {
                calls.pop();
                // `const fn` ends without a semicolon.
                fixed = fixed
                    .filter(|depth| *depth < calls.len() || c[i] != '}' || *depth == calls.len());
            }
            ';' if fixed == Some(calls.len()) => fixed = None,
            '\n' => line += 1,
            '!' | ' ' | ';' => {}
            other => {
                dot = other == '.';
                name.clear();
            }
        }
        i += 1;
    }
    out
}
/// What is left of a text without its places, tags and code.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let (mut place, mut tag, mut last) = (0, false, String::new());
    for c in text.chars() {
        match c {
            '{' => place += 1,
            '}' => place -= 1,
            _ if place > 0 => {}
            '<' => {
                tag = true;
                last.clear();
            }
            '>' if tag => {
                tag = false;
                out.push(' ');
            }
            _ if tag => last.push(c),
            _ if last.starts_with("code")
                || last.starts_with("pre")
                || last.starts_with("style")
                || last.starts_with("script") => {}
            _ => out.push(c),
        }
    }
    out
}
/// A sentence or a title: two words, or one with a capital.
fn spoken(text: &str) -> bool {
    let sql = [
        "SELECT ",
        "WHERE ",
        "UPDATE ",
        "INSERT ",
        "DELETE ",
        "FROM ",
        "JOIN ",
        " AND ",
        "ALTER ",
        "CREATE ",
        "default-src ",
        "worker-src ",
    ];
    // `{:?}` is for developers, the setup is for a terminal and an agent.
    let machine = [
        ":?}",
        "/install.sh | sh",
        "cargo install ",
        "# Set up Zack",
        "zack: ",
        "Error: ",
        "worker-src ",
        // Written into the record of a decision, in English for everybody.
        "Everyone here may ask for the folder ",
    ];
    if NAMES.contains(&text) || machine.iter().any(|m| text.contains(m)) {
        return false;
    }
    if sql.iter().any(|s| text.contains(s)) {
        return false;
    }
    let plain = plain(text);
    let words = plain
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()));
    let words: Vec<&str> = words
        .filter(|w| *w != "Slack" && w.chars().filter(|c| c.is_alphabetic()).count() > 1)
        .filter(|w| {
            w.chars()
                .all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'))
        })
        .collect();
    // Attributes, rules of a style and paths are no words.
    if plain.contains("=\"")
        || plain.contains(":\"")
        || plain.contains("; ") && plain.contains(": ")
    {
        return false;
    }
    let title =
        |w: &str| w.starts_with(char::is_uppercase) && w.chars().skip(1).all(|c| !c.is_uppercase());
    // "{n} waiting" is a sentence too, "item-{id}" is not.
    let beside = !text.contains('<') && (text.contains("} ") || text.contains(" {"));
    match words.as_slice() {
        [] => false,
        _ if beside => true,
        [one] => title(one) && plain.trim().trim_end_matches(['.', '?', '…', ':']) == *one,
        [first, ..] => title(first) || plain.contains(". ") || words.len() > 3,
    }
}
/// `.key("…")` names a part of the view. A function `key` can draw its text.
fn passes(call: &str) -> bool {
    CALLS.contains(&call) || CALLS.contains(&call.trim_start_matches('.'))
}
fn known(text: &str) -> bool {
    let json = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    CATALOG.contains(&format!("\": \"{json}\""))
}
fn sources(at: &Path, out: &mut Vec<PathBuf>) {
    if at.is_dir() {
        for e in std::fs::read_dir(at).unwrap() {
            sources(&e.unwrap().path(), out);
        }
        return;
    }
    let name = at.file_name().unwrap().to_string_lossy();
    let test = name.contains("test")
        || at
            .components()
            .any(|c| c.as_os_str() == "tests" || c.as_os_str() == "scenes");
    if name.ends_with(".rs") && !test && !FILES.contains(&&*name) {
        out.push(at.into());
    }
}

#[test]
fn every_sentence_has_its_german() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    for place in PLACES {
        sources(&crates.join(place), &mut files);
    }
    files.sort();
    assert!(files.len() > 40, "the sources moved");
    let mut found = vec![];
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        // Tests stand at the end of a file.
        let end = ["\n#[cfg(test)]\nmod ", "\n#[cfg(all(test"].map(|t| source.find(t));
        let source = &source[..end.into_iter().flatten().min().unwrap_or(source.len())];
        let file = file.strip_prefix(&crates).unwrap().display().to_string();
        for t in texts(source) {
            let looked_up = passes(&t.call) || t.fixed && known(&t.text);
            if !looked_up && spoken(&t.text) {
                found.push(format!("crates/{file}:{} {:?}", t.line, t.text));
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} texts have no German. Add them to crates/zack-i18n/locales/all/*.json and use t!:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn a_text_by_hand_is_seen() {
    let seen = |source: &str| {
        let all = texts(source).into_iter();
        all.filter(|t| !passes(&t.call) && spoken(&t.text)).count()
    };
    for source in [
        r#"txt("Written by hand", BODY)"#,
        r#"format!("{n} left. Try again", n = 1)"#,
        r#"key(icon, "Issue due")"#,
        r#"format!("<h1>Handwritten</h1>")"#,
        "let x = \"In two \\\n    lines\";",
    ] {
        assert_eq!(seen(source), 1, "{source}");
    }
    for source in [
        r#"t!("inbox.all_answered")"#,
        r#"el().key("Some key")"#,
        r#"format!("item-{id}")"#,
        r#"// "Only a comment""#,
        r#"query("SELECT a FROM b")"#,
        r#"let c = '"'; tracing::warn!("Not for people")"#,
        r#"format!("<p class=\"fine\">{text}</p>")"#,
    ] {
        assert_eq!(seen(source), 0, "{source}");
    }
}
