//! The built-in key store (`key.*`), as the web's Schlüssel page reads and writes it.
//!
//! A value only ever travels as a [`Secret`]: typed into a masked field, moved into the write
//! and borrowed for the request body, or returned once by `key.reveal` for the one person who
//! asked. Nothing here derives a printable form of it, and no reply body reaches an error.
use crate::i18n::messages;
use super::*;
use crate::requests::Secret;

/// What `key.overview` returns: the visible collections with their keys and live grants, the
/// people and groups access can be given to. Names only, never values. The same shape before
/// and after keys were named per collection.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Overview {
    pub people: Vec<Who>,
    pub groups: Vec<Group>,
    pub bundles: Vec<Bundle>,
    pub extension_targets: Vec<ExtensionTarget>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ExtensionTarget {
    pub handle: String,
    pub id: String,
    pub machine: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Who {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Group {
    pub name: String,
    /// Handles.
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Bundle {
    pub name: String,
    /// A person's own keys rather than a shared collection.
    pub personal: bool,
    pub purpose: String,
    pub owner: Who,
    pub mine: bool,
    /// The viewer may reveal and copy here without a request.
    pub usable: bool,
    pub always_ask: bool,
    pub access: Access,
    pub keys: Vec<KeyRow>,
    pub grants: Vec<Grant>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Access {
    pub people: Vec<Who>,
    pub roles: Vec<String>,
    pub groups: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyRow {
    pub name: String,
    /// Service aliases that point at this key.
    pub services: Vec<String>,
    /// 0 while no value was saved.
    pub version: u32,
    pub changed_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Grant {
    pub id: String,
    pub to: Who,
    pub person: Who,
    pub names: Vec<String>,
    pub fetched: Vec<String>,
    pub until: Option<String>,
    /// Given by a pre-approval rule, without a request.
    pub automatic: bool,
    pub machine: Option<String>,
    pub connection_id: Option<String>,
    pub can_extend: bool,
    pub extension_target_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Version {
    pub version: u32,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeysPage {
    Overview,
    /// A key's retained values (numbers and times only), by collection and name.
    Versions { bundle: String, name: String },
}

#[derive(Clone, Debug)]
pub enum KeysData {
    Overview(Overview),
    Versions(Vec<Version>),
}

/// Whom standing access is given to or taken from: one person, a role or a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Person(String),
    Role(String),
    Group(String),
}

impl Subject {
    fn into_body(self, bundle: &str) -> Value {
        match self {
            Self::Person(handle) => json!({ "bundle": bundle, "person": handle }),
            Self::Role(role) => json!({ "bundle": bundle, "role": role }),
            Self::Group(group) => json!({ "bundle": bundle, "group": group }),
        }
    }
}

/// A write on the key store. Values ride along as [`Secret`]s; `Debug` never shows them.
#[derive(Clone, Debug)]
pub enum KeysEdit {
    /// A new shared collection for the given names.
    Create { bundle: String, purpose: String, variables: Vec<String> },
    /// One value, new or replacing the current one (which stays as a version).
    Set { bundle: String, name: String, value: Secret },
    /// Several values at once, from a pasted `.env` block; `overwrite` replaces existing names.
    Import { bundle: String, entries: Vec<(String, Secret)>, overwrite: bool },
    Grant { bundle: String, to: Subject },
    Revoke { bundle: String, from: Subject },
    Purpose { bundle: String, purpose: String },
    AlwaysAsk { bundle: String, on: bool },
    Move { bundle: String, name: String, to: String },
    Erase { bundle: String, name: String },
    Restore { bundle: String, name: String, version: u32 },
    /// End a running grant early.
    End { id: String },
    Extend { id: String, connection: String },
    /// Fetch one value for the person who asked: shown (`copy: false`) or straight to the
    /// clipboard. Recorded on the server either way.
    Reveal { bundle: String, name: String, copy: bool },
}

/// "SPEECH_KEY", "SPEECH_KEY und SEARCH_KEY", "A, B und C".
pub fn list_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => messages::desktop_keys_and_last(rest.join(", "), last),
    }
}

/// "Wechsle X beim Anbieter …" after something that ends access (the web's `rotateHint`).
pub fn rotate_hint(names: &[String]) -> String {
    if names.is_empty() {
        messages::desktop_keys_none_retrieved().into()
    } else {
        messages::desktop_keys_rotate_hint(list_names(names))
    }
}

/// The longest key name, a format: `^[A-Z][A-Z0-9_]{0,79}$`.
pub const NAME_MAX: usize = 80;

/// A name as the server stores it: `SPEECH_KEY`.
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= NAME_MAX
        && bytes[0].is_ascii_uppercase()
        && bytes.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// What a person types as a name, the way it is stored: "speech api key" → `SPEECH_API_KEY`.
pub fn normalize_name(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.trim().to_uppercase().chars() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    let out = out.trim_start_matches('_').to_string();
    out.chars().take(80).collect()
}

/// A collection name from words: "Staging Server" → `staging-server`.
pub fn bundle_slug(text: &str) -> String {
    let lower = text.trim().to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss");
    let mut out = String::new();
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(60).collect::<String>().trim_end_matches('-').to_string()
}

/// A pasted `.env` block: the names with their values (as secrets, for the one save that
/// follows), the names whose value ended up empty, and the names the server would refuse.
/// Nothing here renders a value.
#[derive(Debug, Default)]
pub struct EnvBlock {
    pub entries: Vec<(String, Secret)>,
    pub invalid: Vec<String>,
    pub empty: Vec<String>,
}

fn strip_unquoted_comment(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return String::new();
    }
    // An unquoted value ends at `#` preceded by whitespace; `#` inside a token stays.
    let cut = trimmed
        .char_indices()
        .find(|&(idx, c)| {
            c == '#'
                && idx > 0
                && trimmed[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace)
        })
        .map(|(idx, _)| trimmed[..idx].trim_end())
        .unwrap_or(trimmed);
    cut.to_string()
}

fn unquote_closing(body: &str, quote: char) -> Option<&str> {
    let mut chars = body.char_indices();
    while let Some((idx, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
            continue;
        }
        if c == quote {
            let rest = body[idx + c.len_utf8()..].trim();
            if rest.is_empty() || rest.starts_with('#') {
                return Some(&body[..idx]);
            }
        }
    }
    None
}

/// Reads `NAME=value` lines: optional `export`, quotes (a quoted value may run over several
/// lines), comments and blank lines, as the web's `parseEnvBlock`. An unquoted value starting
/// with `#` or followed by whitespace + `#` ends there; `#` inside a token or inside quotes
/// stays. Lines whose value ends up empty go into `empty` and are never stored. Later lines win.
pub fn parse_env_block(text: &str) -> EnvBlock {
    let mut block = EnvBlock::default();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        i += 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export")
            .filter(|rest| rest.chars().next().is_some_and(char::is_whitespace))
            .map_or(line, str::trim_start);
        let Some((name, rest)) = line.split_once('=') else { continue };
        let name = name.trim_end();
        let name_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        if !name_ok {
            continue;
        }
        let rest = rest.trim_start();
        let value = match rest.chars().next() {
            Some(quote @ ('"' | '\'' | '`')) => {
                let mut body = rest[1..].to_string();
                let mut closed = unquote_closing(&body, quote).map(str::to_string);
                while closed.is_none() && i < lines.len() {
                    body.push('\n');
                    body.push_str(lines[i]);
                    i += 1;
                    closed = unquote_closing(&body, quote).map(str::to_string);
                }
                let raw = closed.unwrap_or(body);
                if quote == '"' { raw.replace("\\n", "\n") } else { raw }
            }
            _ => strip_unquoted_comment(rest),
        };
        if !valid_name(name) {
            if !block.invalid.iter().any(|n| n == name) {
                block.invalid.push(name.to_string());
            }
            continue;
        }
        block.entries.retain(|(n, _)| n != name);
        block.empty.retain(|n| n != name);
        if value.is_empty() {
            block.empty.push(name.to_string());
        } else {
            block.entries.push((name.to_string(), Secret::new(value)));
        }
    }
    block
}

/// Whether pasted text is a block of several variables rather than one value.
pub fn is_env_block(text: &str) -> bool {
    let parsed = parse_env_block(text);
    let found = parsed.entries.len() + parsed.invalid.len() + parsed.empty.len();
    if found > 1 || text.trim().contains('\n') {
        return found > 0;
    }
    let line = text.trim();
    let line = line
        .strip_prefix("export")
        .filter(|rest| rest.chars().next().is_some_and(char::is_whitespace))
        .map_or(line, str::trim_start);
    line.split_once('=').is_some_and(|(name, _)| valid_name(name))
}

/// The body of a write that carries values, borrowed from the secrets: no copy is made.
#[derive(Serialize)]
struct Entry<'a> {
    name: &'a str,
    credential: &'a str,
}

impl Http {
    pub(super) fn load_keys(&self, page: &KeysPage) -> Result<KeysData> {
        Ok(match page {
            KeysPage::Overview => KeysData::Overview(self.call("key.overview", json!({}))?),
            KeysPage::Versions { bundle, name } => {
                KeysData::Versions(self.call("key.versions", json!({ "name": name, "bundle": bundle }))?)
            }
        })
    }

    pub(super) fn edit_keys(&self, edit: KeysEdit) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        match edit {
            KeysEdit::Create { bundle, purpose, variables } => {
                self.write("key.create", json!({ "bundle": bundle, "purpose": purpose, "variables": variables }))?;
            }
            KeysEdit::Set { bundle, name, value } => {
                #[derive(Serialize)]
                struct Set<'a> {
                    name: &'a str,
                    bundle: &'a str,
                    credential: &'a str,
                }
                let saved: Value = self.call("key.set", Set { name: &name, bundle: &bundle, credential: value.expose() })?;
                outcome.notice = Some(if saved.get("version").and_then(Value::as_u64).is_some_and(|v| v > 1) {
                    messages::desktop_keys_value_saved(name)
                } else {
                    messages::desktop_keys_key_saved(name)
                });
            }
            KeysEdit::Import { bundle, entries, overwrite } => {
                #[derive(Serialize)]
                struct Import<'a> {
                    entries: Vec<Entry<'a>>,
                    bundle: &'a str,
                    overwrite: bool,
                }
                let body = Import {
                    entries: entries.iter().map(|(name, value)| Entry { name, credential: value.expose() }).collect(),
                    bundle: &bundle,
                    overwrite,
                };
                let _: Value = self.call("key.import", body)?;
                let names: Vec<String> = entries.iter().map(|(name, _)| name.clone()).collect();
                outcome.notice = Some(messages::desktop_keys_keys_saved(list_names(&names)));
            }
            KeysEdit::Grant { bundle, to } => {
                self.write("key.grant", to.into_body(&bundle))?;
            }
            KeysEdit::Revoke { bundle, from } => {
                let result = self.write("key.revoke", from.into_body(&bundle))?;
                let names = |field: &str| -> Vec<String> {
                    result.get(field).and_then(Value::as_array).into_iter().flatten()
                        .filter_map(Value::as_str).map(String::from).collect()
                };
                let still: Vec<String> = result.get("remainingAccess").and_then(Value::as_array).into_iter().flatten()
                    .filter(|p| p.get("via").and_then(Value::as_array).is_some_and(|via| !via.is_empty()))
                    .filter_map(|p| p.get("person").and_then(Value::as_str).map(|h| format!("@{h}")))
                    .collect();
                let still = if still.is_empty() { String::new() } else { messages::desktop_keys_other_access(still.join(", ")) };
                outcome.notice = Some(messages::desktop_keys_access_removed(bundle, rotate_hint(&names("rotate")), still));
            }
            KeysEdit::Purpose { bundle, purpose } => {
                self.write("key.update", json!({ "bundle": bundle, "purpose": purpose }))?;
            }
            KeysEdit::AlwaysAsk { bundle, on } => {
                self.write("key.update", json!({ "bundle": bundle, "alwaysAsk": on }))?;
            }
            KeysEdit::Move { bundle, name, to } => {
                self.write("key.move", json!({ "name": name, "bundle": bundle, "to": to }))?;
            }
            KeysEdit::Erase { bundle, name } => {
                self.write("key.erase", json!({ "name": name, "bundle": bundle }))?;
                outcome.notice = Some(messages::desktop_keys_erased(name));
            }
            KeysEdit::Restore { bundle, name, version } => {
                self.write("key.restore", json!({ "name": name, "bundle": bundle, "version": version }))?;
                outcome.notice = Some(messages::desktop_keys_restored(name, version));
            }
            KeysEdit::Extend { id, connection } => {
                self.write("key.extend", json!({ "id": id, "connection": connection }))?;
                outcome.notice = Some(crate::i18n::messages::key_extensions_extended().into());
            }
            KeysEdit::End { id } => {
                let ended = self.write("key.end", json!({ "id": id }))?;
                let rotate: Vec<String> = ended.get("rotate").and_then(Value::as_array).into_iter().flatten()
                    .filter_map(Value::as_str).map(String::from).collect();
                outcome.notice = Some(messages::desktop_keys_approval_ended(rotate_hint(&rotate)));
            }
            KeysEdit::Reveal { bundle, name, copy } => {
                /// Read once; the value moves into a `Secret` and nothing else keeps it.
                #[derive(Deserialize)]
                struct Revealed {
                    value: Option<String>,
                }
                let reply: Revealed = self.call(
                    "key.reveal",
                    json!({ "name": name, "bundle": bundle, "intent": if copy { "copy" } else { "reveal" } }),
                )?;
                outcome.revealed = reply.value.map(Secret::new);
            }
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_env_block_gives_names_and_hides_values() {
        let block = parse_env_block(
            "# Testumgebung\nexport LANTERN_TOKEN=abc123 # Kommentar\nlantern_lower=x\nQUOTED=\"zwei\\nZeilen\"\nMULTI='eins\nzwei'\n\nLANTERN_TOKEN=neu\n",
        );
        let names: Vec<&str> = block.entries.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["QUOTED", "MULTI", "LANTERN_TOKEN"]);
        assert_eq!(block.invalid, ["lantern_lower"]);
        let value = |name: &str| block.entries.iter().find(|(n, _)| n == name).unwrap().1.expose().to_string();
        assert_eq!(value("LANTERN_TOKEN"), "neu");
        assert_eq!(value("QUOTED"), "zwei\nZeilen");
        assert_eq!(value("MULTI"), "eins\nzwei");
        // The debug view of a block shows names only.
        let shown = format!("{block:?}");
        assert!(!shown.contains("abc123") && !shown.contains("neu\"") && shown.contains("LANTERN_TOKEN"), "{shown}");
        assert!(is_env_block("A=1\nB=2"));
        assert!(is_env_block("SPEECH_KEY=x"));
        assert!(is_env_block("STRIPE_KEY=   # add before launch"));
        assert!(!is_env_block("nur ein wert"));
    }

    #[test]
    fn shared_env_cases_agree_with_web_and_cli() {
        #[derive(Deserialize)]
        struct Case {
            name: String,
            input: String,
            entries: Vec<[String; 2]>,
            empty: Vec<String>,
            invalid: Vec<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../packages/core/test/env-cases.json"
        ))
        .expect("shared env fixture table");
        assert!(!cases.is_empty());
        for case in cases {
            let parsed = parse_env_block(&case.input);
            let actual: Vec<[String; 2]> = parsed
                .entries
                .iter()
                .map(|(k, v)| [k.clone(), v.expose().to_string()])
                .collect();
            assert_eq!(actual, case.entries, "entries for: {}", case.name);
            assert_eq!(parsed.empty, case.empty, "empty for: {}", case.name);
            assert_eq!(parsed.invalid, case.invalid, "invalid for: {}", case.name);
        }
    }

    #[test]
    fn names_and_collections_are_written_the_way_the_server_stores_them() {
        assert_eq!(normalize_name(" speech api key "), "SPEECH_API_KEY");
        assert_eq!(normalize_name("lantern-token"), "LANTERN_TOKEN");
        assert!(valid_name("SPEECH_KEY") && !valid_name("speech") && !valid_name("1KEY"));
        assert_eq!(bundle_slug("Staging Server"), "staging-server");
        assert_eq!(bundle_slug("  Prüfstand Ölmühle! "), "pruefstand-oelmuehle");
        assert_eq!(list_names(&["A".into(), "B".into(), "C".into()]), "A, B und C");
    }

    #[test]
    fn a_value_goes_to_the_server_only_and_a_reveal_comes_back_as_a_secret() {
        use std::io::{BufRead, BufReader, Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for reply in [r#"{"ok":true,"data":{"name":"LANTERN_TOKEN","version":2}}"#, r#"{"ok":true,"data":{"value":"value-only-for-the-person"}}"#] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                bodies.push(serde_json::from_slice::<Value>(&body).unwrap());
                let mut stream = reader.into_inner();
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{reply}", reply.len()).unwrap();
            }
            bodies
        });
        let config = Config { url, token: "test-token".into(), id: "me".into(), app: false };
        let api = Http::new(config).unwrap();
        let set = KeysEdit::Set { bundle: "lantern-test".into(), name: "LANTERN_TOKEN".into(), value: Secret::new("typed-value".into()) };
        assert!(!format!("{set:?}").contains("typed-value"));
        let saved = api.edit_keys(set).unwrap();
        assert_eq!(saved.notice.as_deref(), Some("Neuer Wert für LANTERN_TOKEN gespeichert. Programme bekommen ihn beim nächsten Start."));
        let revealed = api.edit_keys(KeysEdit::Reveal { bundle: "lantern-test".into(), name: "LANTERN_TOKEN".into(), copy: false }).unwrap();
        let secret = revealed.revealed.as_ref().unwrap();
        assert_eq!(secret.expose(), "value-only-for-the-person");
        assert!(!format!("{secret:?}").contains("value-only"));
        let bodies = server.join().unwrap();
        assert_eq!(bodies[0], json!({ "name": "LANTERN_TOKEN", "bundle": "lantern-test", "credential": "typed-value" }));
        assert_eq!(bodies[1], json!({ "name": "LANTERN_TOKEN", "bundle": "lantern-test", "intent": "reveal" }));
    }
}
