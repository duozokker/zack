//! No word a person reads is written directly in a view: it comes from the catalog, so it cannot be
//! missing in one language. A converted view is added to `VIEWS`; a new file never needs more than that.

const VIEWS: &[(&str, &str)] = &[("views/inbox.rs", include_str!("../src/views/inbox.rs"))];

/// Literals nobody reads: roles, element keys and key names.
const SILENT: &[&str] = &[
    "article",
    "button",
    "checkbox",
    "heading",
    "listbox",
    "option",
    "status",
    "inbox-list",
    "decision",
    "reply",
    "snooze",
    "cmd",
    "ret",
    "now",
    "card-{key}",
    "item-{id}",
    "option-{}",
];

/// True when the literal is the key of `t!` or `tn!`, not of `format!` or `print!`.
fn from_catalog(before: &str) -> bool {
    let Some(call) = before.trim_end().strip_suffix('(') else {
        return false;
    };
    let name = call.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '!'));
    matches!(name.into_iter().next(), Some("t!" | "tn!"))
}

fn written(source: &str) -> Vec<(usize, String)> {
    // Comments go first. The formatter may break a line between `t!(` and its key, so the whole
    // file is read in one piece.
    let code: String = source
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("//") {
                ""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parts: Vec<&str> = code.split('"').collect();
    let mut found = Vec::new();
    for i in (1..parts.len()).step_by(2) {
        if from_catalog(parts[i - 1]) {
            continue;
        }
        // `{name}` places are filled at run time and carry no words.
        let mut text = String::new();
        let mut depth = 0;
        for c in parts[i].chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                c if depth == 0 => text.push(c),
                _ => {}
            }
        }
        let words = text
            .split(|c: char| !c.is_alphabetic())
            .any(|w| w.chars().count() > 1);
        if words && !SILENT.contains(&parts[i]) {
            let line = parts[..i]
                .iter()
                .map(|p| p.matches('\n').count())
                .sum::<usize>()
                + 1;
            found.push((line, parts[i].to_owned()));
        }
    }
    found
}

#[test]
fn views_take_their_words_from_the_catalog() {
    let all: Vec<String> = VIEWS
        .iter()
        .flat_map(|(file, source)| {
            written(source)
                .into_iter()
                .map(move |(line, text)| format!("{file}:{line} {text:?}"))
        })
        .collect();
    assert!(
        all.is_empty(),
        "move these into crates/zack-i18n/locales:\n{}",
        all.join("\n")
    );
}

#[test]
fn the_check_sees_a_word_written_by_hand() {
    assert_eq!(written(r#"txt("All answered.", BODY)"#).len(), 1);
    assert_eq!(written(r#"format!("{n} waiting")"#).len(), 1);
    assert!(written(r#"txt(t!("inbox.all_answered"), BODY)"#).is_empty());
    assert!(written("txt(t!(\n    \"inbox.all_answered\"\n))").is_empty());
    assert!(written(r#".key(format!("item-{id}")).role("option")"#).is_empty());
}
