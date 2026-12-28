//! Finds and removes what version 1 of `zack connect` left in the files of agent clients. Its
//! hooks start a Node program that no longer answers. Only what has the exact shape that version 1
//! wrote, at the exact place where it wrote it, counts. Everything else keeps its bytes.
use crate::{
    adapters::{Homes, Launch, Outcome},
    dir::{Dir, effective_uid},
    door::{Edit, Form, Ours, Rules, Spot, edit_file, is_there, put, take},
    error::{Context, Error, Result},
    jsonc,
    receipt::{Receipt, digest},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// What happened to the old entries of one client.
#[derive(Debug)]
pub struct Cleaned {
    pub name: &'static str,
    pub removed: usize,
    /// One sentence for each thing that stayed although it is old.
    pub kept: Vec<String>,
}

/// What follows `node …/zack`, the way version 1 started itself.
fn started<'a, 'b>(line: &'b [&'a str]) -> Option<&'b [&'a str]> {
    let name = |path: &'a str| path.rsplit('/').next().unwrap_or_default();
    let [runtime, script, rest @ ..] = line else {
        return None;
    };
    (matches!(name(runtime), "node" | "bun") && matches!(name(script), "zack" | "zack.mjs"))
        .then_some(rest)
}
pub fn is_server(launch: &Launch) -> bool {
    let mut line = vec![&*launch.command];
    line.extend(launch.args.iter().map(String::as_str));
    matches!(
        started(&line),
        Some(
            ["mcp"]
                | ["mcp", "--code"]
                | ["mcp", "--profile", _]
                | ["mcp", "--code", "--profile", _]
        )
    )
}
/// Splits a plain command. Anything a shell would interpret is not from version 1.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words: Vec<String> = vec![];
    let (mut quoted, mut open) = (false, false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        if !quoted && c == ' ' {
            open = false;
            continue;
        }
        if !open {
            words.push(String::new());
            open = true;
        }
        let word = words.last_mut()?;
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => word.push(c),
            '\\' => word.push(chars.next()?),
            _ if c.is_ascii_alphanumeric() || "/._-=:@+,".contains(c) => word.push(c),
            _ => return None,
        }
    }
    (!quoted).then_some(words)
}
/// A client's name, its names in the arguments, and what version 1 ran on which event there.
type Hooks = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);
const HOOKS: [Hooks; 5] = [
    (
        "Claude Code",
        &["claude-code", "claude"],
        &[
            ("SessionStart", "session-start"),
            ("UserPromptSubmit", "prompt"),
            ("Stop", "stop"),
            ("PreCompact", "pre-compact"),
            ("SessionEnd", "session-end"),
            ("SubagentStart", "subagent-start"),
            ("PreToolUse", REQUEST),
            ("PermissionRequest", REQUEST),
            ("Notification", REQUEST),
            ("Stop", IDLE),
        ],
    ),
    (
        "Codex",
        &["codex"],
        &[
            ("SessionStart", "session-start"),
            ("UserPromptSubmit", "prompt"),
            ("Stop", "stop"),
            ("SubagentStart", "subagent-start"),
            ("PermissionRequest", REQUEST),
        ],
    ),
    (
        "Gemini CLI",
        &["gemini"],
        &[
            ("SessionStart", "session-start"),
            ("BeforeAgent", "prompt"),
            ("SessionEnd", "session-end"),
            ("AfterAgent", "stop"),
            ("Notification", REQUEST),
        ],
    ),
    (
        "Antigravity",
        &["antigravity"],
        &[
            ("SessionStart", "session-start"),
            ("PreInvocation", "prompt"),
            ("Stop", "stop"),
        ],
    ),
    (
        "Cursor",
        &["cursor"],
        &[
            ("sessionStart", "session-start"),
            ("beforeSubmitPrompt", "prompt"),
            ("stop", "stop"),
        ],
    ),
];
const REQUEST: &str = "__zack-request-hook";
const IDLE: &str = "__zack-idle-claude";
/// Every field that version 1 gave to a hook.
const FIELDS: [&str; 7] = [
    "type",
    "command",
    "args",
    "timeout",
    "name",
    "asyncRewake",
    "loop_limit",
];

/// Whether version 1 wrote this handler for this event.
fn is_hook((_, names, events): &Hooks, event: &str, value: &Value) -> bool {
    let known = |(key, _): (&String, _)| FIELDS.contains(&key.as_str());
    if !value.as_object().is_some_and(|v| v.iter().all(known)) {
        return false;
    }
    if !matches!(value["type"].as_str(), None | Some("command")) {
        return false;
    }
    let Some(command) = value["command"].as_str() else {
        return false;
    };
    let line = match &value["args"] {
        Value::Null => words(command),
        args => serde_json::from_value::<Vec<String>>(args.clone())
            .ok()
            .map(|args| std::iter::once(command.to_owned()).chain(args).collect()),
    };
    let line = line.unwrap_or_default();
    let line: Vec<&str> = line.iter().map(String::as_str).collect();
    let Some(rest) = started(&line) else {
        return false;
    };
    let runs = |verb: &str| events.contains(&(event, verb));
    match rest {
        ["hook", verb, name] | ["hook", verb, name, "--profile", _] => {
            runs(verb) && names.contains(name)
        }
        [REQUEST, name] | [REQUEST, name, _] | [REQUEST, name, _, "connect"] => {
            runs(REQUEST) && names.contains(name)
        }
        [IDLE] | [IDLE, "--profile", _] => runs(IDLE),
        _ => false,
    }
}
/// The places where version 1 put hooks into the file of this client.
pub fn old_hooks(client: &str) -> impl Fn(&[&str], &Value) -> bool {
    let hooks = HOOKS.iter().find(|(name, ..)| *name == client);
    let hooks = hooks.expect("a client of version 1");
    let named = client == "Antigravity";
    move |path, value| match path {
        ["hooks", event, "[]"] if client_is_flat(hooks) => is_hook(hooks, event, value),
        ["hooks", event, "[]", "hooks", "[]"] if !named && !client_is_flat(hooks) => {
            is_hook(hooks, event, value)
        }
        // A named set per tool. It goes as a whole when all of it is ours.
        ["zack"] if named => {
            let mut rest = value.clone();
            let ours = |at: &[&str], value: &Value| match at {
                ["enabled"] => value.is_boolean(),
                [event, "[]", "hooks", "[]"] => is_hook(hooks, event, value),
                _ => false,
            };
            let sets = value.as_object().map_or(0, serde_json::Map::len);
            sets > 1 && jsonc::prune_value(&mut rest, &mut vec![], &ours)
        }
        ["zack", event, "[]", "hooks", "[]"] if named => is_hook(hooks, event, value),
        _ => false,
    }
}
/// Cursor has its handlers directly below the event.
fn client_is_flat(hooks: &Hooks) -> bool {
    hooks.0 == "Cursor"
}

/// What version 1 put in front of its block in the rule file for Cursor.
const RULE: &str = "---\ndescription: Zack workspace instructions\nalwaysApply: true\n---\n\n";
/// The digests of the blocks that version 1 wrote, from its own list.
fn written(home: &Dir) -> BTreeSet<String> {
    let list = home.read_private("connect-install.json").ok();
    let list = list.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let list = list.unwrap_or_default();
    let entries = list["entries"].as_array().into_iter().flatten();
    entries
        .filter(|e| e["id"] == "standing block")
        .filter_map(|e| Some(e["hash"].as_str()?.to_owned()))
        .collect()
}
/// Removes the standing instructions between version 1's markers. Also returns how many there
/// were, and whether all of them are as version 1 wrote them.
fn without_blocks(text: &str, written: &BTreeSet<String>) -> (String, usize, bool) {
    let begins = |line: &str| {
        let version = line.strip_prefix("<!-- zack:begin v");
        let version = version.and_then(|v| v.strip_suffix(" -->"));
        version.is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    };
    let (mut out, mut count, mut known) = (text.to_owned(), 0, true);
    let mut from = 0;
    while let Some(start) = line_start(&out, from, begins) {
        let body = start + out[start..].find('\n').map_or(0, |n| n + 1);
        let end = line_start(&out, body, |l| l == "<!-- zack:end -->");
        let next = line_start(&out, body, |l| l.starts_with("<!-- zack:begin"));
        let Some(end) = end.filter(|end| next.is_none_or(|next| next > *end)) else {
            from = start + 1;
            continue;
        };
        let after = out[end..].find('\n').map_or(out.len(), |n| end + n + 1);
        let start = if out[..start] == *RULE { 0 } else { start };
        // Version 1 put a line feed behind it when something followed.
        let wide = after + usize::from(out[after..].starts_with('\n'));
        let mut ways = [after, wide].into_iter();
        known &= ways.any(|to| written.contains(&digest(&out.as_bytes()[start..to])));
        // The blank line in front separated the block.
        let gap = out[..start].ends_with("\n\n")
            && (out[after..].is_empty() || out[after..].starts_with('\n'));
        // At the top of the file the one behind it did.
        let after = if start == 0 { wide } else { after };
        out.replace_range(start - usize::from(gap)..after, "");
        count += 1;
        from = start - usize::from(gap);
    }
    (out, count, known)
}
/// Saves a whole file beside itself, for the person. Zack never touches that copy again.
fn save_beside(receipt: &Receipt, path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    for n in 1.. {
        let more = if n == 1 {
            String::new()
        } else {
            format!(".{n}")
        };
        let free = path.with_file_name(format!("{name}.zack-old{more}"));
        if free.symlink_metadata().is_err() {
            put(receipt, &free, bytes, 0o600, || Ok(()))?;
            return Ok(free);
        }
    }
    Err(Error::invalid("there is no free name for a copy"))
}
fn line_start(text: &str, from: usize, is: impl Fn(&str) -> bool) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if at >= from && is(line.trim_end()) {
            return Some(at);
        }
        at += line.len();
    }
    None
}

#[derive(Deserialize)]
struct Ledger {
    skills: BTreeMap<String, BTreeMap<PathBuf, String>>,
}
const LEDGER: &str = ".zack-skills-ledger.json";
/// Every file below, relative to `dir`. `None` when there is anything but files and folders.
fn files_below(dir: &Path) -> Option<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).ok()? {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            if kind.is_dir() {
                open.push(entry.path());
            } else if kind.is_file() {
                found.insert(entry.path().strip_prefix(dir).ok()?.to_owned());
            } else {
                return None;
            }
        }
    }
    Some(found)
}
/// Removes a folder in which there are only folders.
fn clear_folders(dir: &Path) -> bool {
    let mut inner = fs::read_dir(dir).into_iter().flatten().flatten();
    inner.all(|entry| clear_folders(&entry.path())) && take(dir, Ours::Empty).is_ok_and(|gone| gone)
}
/// Removes skills that still are what version 1 downloaded. An edited one belongs to the user.
fn clean_skills(root: &Path, cleaned: &mut Cleaned) {
    for ledger in [root.join(LEDGER), root.join("zack").join(LEDGER)] {
        let Some(old) = fs::read(&ledger)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Ledger>(&bytes).ok())
        else {
            continue;
        };
        let mut all = true;
        for (name, files) in &old.skills {
            let dir = root.join(name);
            let named = matches!(
                Path::new(name).components().collect::<Vec<_>>()[..],
                [Component::Normal(_)]
            );
            if !named || !(name == "zack" || name.starts_with("zack-")) {
                all = false;
                continue;
            }
            if fs::symlink_metadata(&dir).is_err() {
                continue;
            }
            let real = fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
            let own = |file: &PathBuf| {
                file == Path::new(LEDGER)
                    || file == Path::new(".zack-skill.json")
                    || files.get(file).is_some_and(|hash| {
                        fs::read(dir.join(file)).is_ok_and(|bytes| digest(&bytes) == *hash)
                    })
            };
            // Checked as a whole and then once more for each file, at the door.
            let found = files_below(&dir).filter(|found| real && found.iter().all(own));
            let gone = found.is_some_and(|found| {
                let mut files = found.iter();
                files.all(|file| take(&dir.join(file), Ours::File(&|_| own(file))).is_ok_and(|g| g))
                    && clear_folders(&dir)
            });
            if gone {
                cleaned.removed += 1;
            } else {
                all = false;
                cleaned.kept.push(format!(
                    "The old skill {} was changed, so it stayed",
                    dir.display()
                ));
            }
        }
        if all {
            let same = |bytes: &[u8]| serde_json::from_slice::<Ledger>(bytes).is_ok();
            if let Err(e) = take(&ledger, Ours::File(&same)) {
                cleaned
                    .kept
                    .push(format!("{} stayed: {e}", ledger.display()));
            }
        }
    }
}

/// Where version 1 wrote for one client.
struct Place {
    name: &'static str,
    files: Vec<(PathBuf, Form)>,
    skills: Vec<PathBuf>,
}
fn places(homes: &Homes) -> [Place; 5] {
    let gemini = homes.home.join(".gemini");
    let cursor = homes.home.join(".cursor");
    [
        Place {
            name: "Claude Code",
            files: vec![
                (homes.claude.join("settings.json"), Form::Json),
                (homes.claude.join("CLAUDE.md"), Form::Text),
            ],
            skills: vec![homes.claude.join("skills")],
        },
        Place {
            name: "Codex",
            files: vec![
                (homes.codex.join("hooks.json"), Form::Json),
                (homes.codex.join("AGENTS.md"), Form::Text),
                (homes.codex.join("AGENTS.override.md"), Form::Text),
            ],
            skills: vec![
                homes.codex.join("skills"),
                homes.home.join(".agents/skills"),
            ],
        },
        Place {
            name: "Cursor",
            files: vec![
                (cursor.join("hooks.json"), Form::Json),
                (cursor.join("rules/zack.mdc"), Form::Text),
            ],
            skills: vec![cursor.join("skills")],
        },
        Place {
            name: "Antigravity",
            files: vec![(gemini.join("config/hooks.json"), Form::Json)],
            skills: vec![gemini.join("config/skills")],
        },
        Place {
            name: "Gemini CLI",
            files: vec![
                (gemini.join("settings.json"), Form::Json),
                (gemini.join("GEMINI.md"), Form::Text),
            ],
            skills: vec![gemini.join("skills")],
        },
    ]
}
/// Callers hold the `lock_clients` lock. Lists only clients that had something old.
pub fn clean(homes: &Homes, receipt: &Receipt) -> Vec<Cleaned> {
    let mut all = vec![];
    let written = written(receipt.home());
    for Place {
        name,
        files,
        skills,
    } in places(homes)
    {
        let mut cleaned = Cleaned {
            name,
            removed: 0,
            kept: vec![],
        };
        for (path, form) in files {
            if !is_there(&path) {
                continue;
            }
            let spot = match Spot::of(&path) {
                Ok(spot) => spot,
                Err(e) => {
                    let text = format!("{} was not checked: {e}", path.display());
                    cleaned.kept.push(text);
                    continue;
                }
            };
            let count = Cell::new(0);
            let known = Cell::new(true);
            let saved = RefCell::new(None);
            let hooks = old_hooks(name);
            let rules = Rules {
                form,
                without: &|data| {
                    if jsonc::prune_value(data, &mut vec![], &hooks) {
                        *data = Value::Null;
                    }
                },
                ready: &|text| {
                    let bytes = text.unwrap_or_default().as_bytes();
                    if known.get() {
                        return receipt.copy(spot.place(), bytes);
                    }
                    if saved.borrow().is_none() {
                        saved.replace(Some(save_beside(receipt, spot.place(), bytes)?));
                    }
                    Ok(())
                },
            };
            let edited = edit_file(receipt, &spot, &rules, |text, _| {
                let (text, n, as_written) = match form {
                    Form::Text => without_blocks(text, &written),
                    _ => {
                        let (mut text, n) = jsonc::prune(text, &hooks)?;
                        if n > 0 && text.trim().is_empty() {
                            // Its tool may not read a file with nothing in it.
                            text = "{}\n".into();
                        }
                        (text, n, true)
                    }
                };
                count.set(n);
                known.set(as_written);
                Ok(Edit::Write(text, Outcome::Updated))
            });
            match edited {
                Ok(Outcome::Updated) => {
                    cleaned.removed += count.get();
                    // This one has the name of version 1. Of the others nobody knows who made
                    // them, so they stay, also with nothing in them.
                    let real = |to: &Path| Some(fs::canonicalize(&homes.home).ok()?.join(to));
                    let below = path.strip_prefix(&homes.home).ok().and_then(real);
                    let own =
                        path.ends_with("rules/zack.mdc") && below.as_deref() == Some(spot.place());
                    let empty = |b: &[u8]| own && b.trim_ascii().is_empty();
                    if let Err(e) = take(&path, Ours::File(&empty)) {
                        cleaned.kept.push(format!("{} stayed: {e}", path.display()));
                    }
                    if let Some(copy) = saved.take() {
                        cleaned.kept.push(format!(
                            "The old Zack instructions in {} were changed. They are out, and the file as it was is {}",
                            path.display(),
                            copy.display()
                        ));
                    }
                }
                Ok(_) => {}
                Err(e) => cleaned
                    .kept
                    .push(format!("{} was not checked: {e}", path.display())),
            }
        }
        for root in skills {
            clean_skills(&root, &mut cleaned);
        }
        if cleaned.removed > 0 || !cleaned.kept.is_empty() {
            all.push(cleaned);
        }
    }
    all
}

/// Holds what `retire` took away. Only the person ever deletes it.
pub const KEPT: &str = "v1-backup";

/// Ends the background runner of version 1 and moves its files, and version 1's caches in
/// `home`, to a private folder there. One sentence for the person, or nothing to say.
pub fn retire(homes: &Homes, home: &Dir) -> Option<std::result::Result<String, String>> {
    let place = home.path().join(KEPT);
    let mut ended = 0;
    for (path, service) in runners(homes) {
        if let Err(e) = end(&path, &service, homes, home) {
            return Some(Err(format!(
                "The background runner of version 1 is still set up in {}. {e}",
                path.display()
            )));
        }
        ended += 1;
    }
    let moved = match move_caches(home) {
        Ok(n) => n,
        Err(e) => return Some(Err(format!("Old files of version 1 were not moved. {e}"))),
    };
    match (ended, moved) {
        (0, 0) => None,
        (0, _) => Some(Ok(format!(
            "Old files of version 1 moved to {}",
            place.display()
        ))),
        _ => Some(Ok(format!(
            "The background runner of version 1 is stopped and removed. Its files are in {}",
            place.display()
        ))),
    }
}
/// The services that version 1 wrote, by name and by content, with their service names.
fn runners(homes: &Homes) -> Vec<(PathBuf, String)> {
    let units = homes.home.join(".config/systemd/user");
    let agents = homes.home.join("Library/LaunchAgents");
    let unit = |text: &str| {
        text.contains("\nDescription=Zack background runner\n")
            && text.contains("\nExecStart=:")
            && text.contains(r#" "runner" "start""#)
    };
    let agent = |text: &str| {
        text.contains("<key>Label</key><string>com.zack.runner.")
            && text.contains("<string>runner</string><string>start</string>")
    };
    let mut found = vec![];
    for (dir, prefix, suffix, ours) in [
        (
            units,
            "zack-runner-",
            ".service",
            &unit as &dyn Fn(&str) -> bool,
        ),
        (agents, "com.zack.runner.", ".plist", &agent),
    ] {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let plain = entry.file_type().is_ok_and(|t| t.is_file());
            if plain
                && name.starts_with(prefix)
                && name.ends_with(suffix)
                && fs::read_to_string(entry.path()).is_ok_and(|text| ours(&text))
            {
                let service = name.trim_end_matches(".plist").to_owned();
                found.push((entry.path(), service));
            }
        }
    }
    found.sort();
    found
}
fn end(path: &Path, service: &str, homes: &Homes, home: &Dir) -> Result<()> {
    let bytes = fs::read(path).at(path.display())?;
    keep(home, path, &bytes)?;
    let call = |program: &str, args: &[&str]| -> Result<()> {
        let output = Command::new(program).args(args).output().at(program)?;
        if output.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(Error::invalid(format!(
            "{program} {} failed: {why}",
            args.join(" ")
        )))
    };
    let unit = service.ends_with(".service");
    if !homes.isolated {
        if unit {
            call("systemctl", &["--user", "disable", "--now", service])?;
        } else {
            let target = format!("gui/{}/{service}", effective_uid());
            if call("launchctl", &["print", &target]).is_ok() {
                call("launchctl", &["bootout", &target])?;
            }
        }
    }
    if !take(path, Ours::File(&|now| now == bytes)).at(path.display())? {
        return Err(Error::invalid("The file was changed just now."));
    }
    if unit && !homes.isolated {
        // It is stopped and disabled already. This only forgets its name.
        let _ = call("systemctl", &["--user", "daemon-reload"]);
    }
    Ok(())
}
/// Copies a file into the private folder. Whatever is there already stays.
fn keep(home: &Dir, path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let dir = home.private_child(KEPT)?;
    dir.keep(&name, bytes, |_| Ok(())).map(drop)
}
/// `ops-<key>.json` and `version-<key>-<day>`, where a key is 24 hex digits.
fn is_cache(name: &str) -> bool {
    let hex = |s: &str| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let ops = name.strip_prefix("ops-");
    let version = name.strip_prefix("version-");
    ops.and_then(|n| n.strip_suffix(".json")).is_some_and(hex)
        || version
            .and_then(|n| n.split_once('-'))
            .is_some_and(|(key, day)| {
                hex(key) && !day.is_empty() && day.bytes().all(|b| b.is_ascii_digit())
            })
}
fn move_caches(home: &Dir) -> Result<usize> {
    let mut moved = 0;
    for name in home.names()? {
        let path = home.path().join(&name);
        let plain = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        if plain && name.to_str().is_some_and(is_cache) {
            let bytes = fs::read(&path).at(path.display())?;
            keep(home, &path, &bytes)?;
            if take(&path, Ours::File(&|now| now == bytes)).at(path.display())? {
                moved += 1;
            }
        }
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn knows_only_what_version_one_wrote_at_its_place() {
        let ours = |client: &str, path: &[&str], hook: &Value| old_hooks(client)(path, hook);
        let stop = ["hooks", "Stop", "[]", "hooks", "[]"];
        for (command, is_ours) in [
            ("'/a b/node' '/x/bin/zack' 'hook' 'stop' 'claude'", true),
            ("/usr/bin/bun /x/zack.mjs hook stop claude", true),
            ("/n/node /x/zack __zack-idle-claude", true),
            // Another event, another client, more or fewer words, another program.
            ("/n/node /x/zack hook session-end claude", false),
            ("/n/node /x/zack hook stop codex", false),
            ("/n/node /x/zack hook stop claude now", false),
            ("/n/node /x/zack hook stop", false),
            ("/n/node /x/zack mcp", false),
            ("/n/node /x/zack hook stop claude; rm x", false),
            ("/n/node /x/zack hook \"$HOME\"", false),
            ("/n/node /x/zack-notes hook stop claude", false),
            ("zack hook stop claude", false),
        ] {
            let hook = json!({"type":"command","command":command});
            assert_eq!(ours("Claude Code", &stop, &hook), is_ours, "{command}");
        }
        let hook = json!({"command":"/n/node","args":["/x/zack","__zack-idle-claude"]});
        assert!(ours("Claude Code", &stop, &hook));
        let mut more = hook.clone();
        more["note"] = json!("mine");
        assert!(
            !ours("Claude Code", &stop, &more),
            "a field that is not ours"
        );
        for path in [
            &["mine", "Stop", "[]", "hooks", "[]"][..],
            &["hooks", "Stop", "[]"],
            &["a", "hooks", "Stop", "[]", "hooks", "[]"],
        ] {
            assert!(!ours("Claude Code", path, &hook), "{path:?}");
        }
        let hook = json!({"command":"/n/node /x/zack hook stop cursor"});
        assert!(ours("Cursor", &["hooks", "stop", "[]"], &hook));
        assert!(!ours("Cursor", &stop, &hook));
        let hook = json!({"command":"/n/node /x/zack hook stop antigravity"});
        let set = json!({"enabled":true,"Stop":[{"hooks":[hook]}]});
        assert!(ours("Antigravity", &["zack"], &set));
        assert!(!ours("Antigravity", &["mine"], &set));
    }
    #[test]
    fn blocks_go_and_neighbours_stay() {
        let block = "<!-- zack:begin v4 -->\nx\n<!-- zack:end -->\n";
        let known = [digest(block.as_bytes())].into();
        for (before, after, count) in [
            (format!("a\n\n{block}\nb\n"), "a\n\nb\n".to_owned(), 1),
            (format!("a\n\n{block}"), "a\n".into(), 1),
            (format!("{block}{block}"), String::new(), 2),
            (format!("a\n{block}b\n"), "a\nb\n".into(), 1),
            // Without its end nobody knows how far it reaches.
            (
                "a\n<!-- zack:begin v8 -->\nmine\n".into(),
                "a\n<!-- zack:begin v8 -->\nmine\n".into(),
                0,
            ),
        ] {
            assert_eq!(without_blocks(&before, &known), (after, count, true));
        }
    }
}
