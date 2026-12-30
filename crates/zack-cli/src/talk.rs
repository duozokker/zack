//! What was said and done in the session of an agent, in words that any other agent and any person can
//! read: what the person said, what the agent said, which commands ran, which files changed. No
//! thinking, nothing that a client put in by itself, and no keys. Reading it must never stop a
//! handover: without a course that is whole the notes and the files go alone, and the issue says so.
//!
//! The formats are those that transession and session-migrate describe (MIT, see
//! THIRD-PARTY-NOTICES.md), checked with Claude Code 2.1.358, Codex 0.180.0 and OpenCode 2.6.7.
use crate::{
    asks::Span,
    seat::{Host, Seat},
    wake,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
use zack_proto::{
    Time,
    dto::{Step, StepKind},
    secrets,
};

/// Of a longer record only the end is read, and a longer line has nothing that anybody said.
const MOST_FILE: u64 = 64 << 20;
const MOST_LINE: u64 = 4 << 20;
/// What the server takes of one session and of one step, with room for what JSON adds.
const MOST: usize = 900_000;
const MOST_WORDS: usize = 12_000;
/// The verdict of a command is at its end. A report of a helper is longer.
const MOST_OUTPUT: usize = 2_000;
const MOST_REPORT: usize = 8_000;
const MARK: &str = "[key removed]";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Course {
    pub steps: Vec<Step>,
    /// How many keys were taken out.
    pub keys: u32,
}

/// What this session said and did about its issue, as its own client wrote it down. `None`: nothing,
/// or it cannot be read, or its end is in a form that nobody knows here.
pub async fn of(seat: &Seat, span: &Span) -> Option<Course> {
    let raw = if seat.host == Host::Opencode {
        // Without a record there is no place where the issue began.
        if span.record.is_some() {
            return None;
        }
        let mut said = wake::record(seat).await?;
        said.retain(|m| within(span, time(&m["time"]["created"]), true));
        // It says the newest first.
        said.reverse();
        ends_known(&said, Host::Opencode).then(|| opencode(&said))?
    } else {
        let (file, dir, host) = (seat.record()?, seat.dir.clone(), seat.host);
        let span = span.clone();
        let read = move || {
            let lines = part(&file, &span)?;
            ends_known(&lines, host).then(|| match host {
                Host::Claude => claude(&lines, &dir),
                _ => codex(&lines, &dir),
            })
        };
        tokio::task::spawn_blocking(read).await.ok()??
    };
    Some(clean(raw)).filter(|course| !course.steps.is_empty())
}
/// The lines of the record that belong to the issue.
fn part(file: &Path, span: &Span) -> Option<Vec<Value>> {
    let begin = match &span.record {
        // Another file than the one it began in, or written anew: nobody knows where in it.
        Some(place) => place.is_in(file).then_some(place.at)?,
        None => 0,
    };
    let mut all = lines(file, begin).ok()?;
    all.retain(|line| {
        let says = ["user", "assistant", "response_item", "event_msg"];
        let says = line["type"].as_str().is_some_and(|t| says.contains(&t));
        // The client can write a line later than it was said.
        within(span, time(&line["timestamp"]), !says || span.from.is_none())
    });
    Some(all)
}
/// `unknown` counts when nobody noted a time.
fn within(span: &Span, at: Option<Time>, unknown: bool) -> bool {
    let Some(at) = at else {
        return unknown;
    };
    span.from.is_none_or(|from| at >= from) && span.until.is_none_or(|until| at < until)
}
/// Whether nothing that somebody said comes after the last words in a known form. A newer client may
/// write in another one, and then this is not all.
fn ends_known(lines: &[Value], host: Host) -> bool {
    let last = lines.iter().rev().find_map(|line| known(line, host));
    last != Some(false)
}
/// Whether this has words in a form that is known here. `None`: it has no words.
fn known(line: &Value, host: Host) -> Option<bool> {
    let has = |value: &Value| {
        let full = |v: &Value| match v {
            Value::String(text) => !text.is_empty(),
            Value::Array(all) => !all.is_empty(),
            Value::Object(all) => !all.is_empty(),
            _ => false,
        };
        ["text", "content", "message", "parts"]
            .iter()
            .any(|name| full(&value[*name]))
    };
    // One block that can be read is enough. The others are pictures, thoughts and the like.
    let blocks = |content: &Value| match content {
        Value::String(_) => Some(true),
        Value::Array(all) if all.is_empty() => None,
        Value::Array(all) => Some(all.iter().any(|block| {
            let kinds = [
                "tool_use",
                "tool_result",
                "tool",
                "thinking",
                "redacted_thinking",
                "reasoning",
                "image",
                "input_image",
                "document",
            ];
            block["text"].is_string() || block["type"].as_str().is_some_and(|t| kinds.contains(&t))
        })),
        // Somebody said something, and it stands somewhere else.
        _ => Some(false),
    };
    let kind = line["type"].as_str().unwrap_or_default();
    match host {
        Host::Claude => match kind {
            "user" | "assistant" => Some(
                blocks(&line["message"]["content"]) != Some(false) && line["message"].is_object(),
            ),
            "system" | "attachment" | "progress" | "queue-operation" | "summary" => None,
            _ => has(line).then_some(false),
        },
        Host::Codex => {
            let item = &line["payload"];
            match (kind, item["type"].as_str().unwrap_or_default()) {
                ("response_item", "message") => blocks(&item["content"]),
                ("event_msg", "item_completed") => {
                    let kind = item["item"]["type"].as_str().unwrap_or_default();
                    let says = kind.ends_with("Message");
                    says.then(|| blocks(&item["item"]["content"]) == Some(true))
                }
                (
                    "response_item",
                    "function_call"
                    | "custom_tool_call"
                    | "local_shell_call"
                    | "function_call_output"
                    | "custom_tool_call_output",
                ) => Some(true),
                ("event_msg" | "session_meta" | "turn_context" | "compacted", _)
                | (
                    "response_item",
                    "reasoning" | "web_search_call" | "tool_search_call" | "tool_search_output"
                    | "compaction" | "ghost_snapshot",
                ) => None,
                _ => has(item).then_some(false),
            }
        }
        Host::Opencode => match kind {
            "user" => Some(line["text"].is_string()),
            "assistant" => blocks(&line["content"]),
            "synthetic" | "system" | "shell" | "compaction" | "skill" => None,
            _ => has(line).then_some(false),
        },
    }
}
fn lines(path: &Path, from: u64) -> std::io::Result<Vec<Value>> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    if length < from {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    file.seek(SeekFrom::Start(from.max(length.saturating_sub(MOST_FILE))))?;
    let (mut file, mut all, mut line) = (BufReader::new(file), vec![], vec![]);
    loop {
        line.clear();
        if file.by_ref().take(MOST_LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(all);
        }
        // The rest of a line that was too long is no JSON, and neither is one without its begin.
        if let Ok(value) = serde_json::from_slice(&line) {
            all.push(value);
        }
    }
}

/// One step before it is cut and cleaned.
#[derive(Default)]
struct Raw {
    kind: Option<StepKind>,
    /// The words, the command or the names of the files.
    text: String,
    /// What came back, and how much of it counts.
    output: String,
    most: usize,
    at: Option<Time>,
    failed: bool,
}
impl Raw {
    fn new(kind: StepKind, text: impl Into<String>, at: Option<Time>) -> Self {
        Self {
            kind: Some(kind),
            text: text.into(),
            at,
            ..Self::default()
        }
    }
    /// What a tool with this name does with this input. `None`: nothing that somebody has to know.
    fn tool(name: &str, input: &Value, dir: &Path, at: Option<Time>) -> Option<Self> {
        let get = |names: &[&str]| names.iter().find_map(|name| input[*name].as_str());
        let path = get(&["file_path", "filePath", "path", "notebook_path"]);
        let short = |path: &str| {
            let path = Path::new(path);
            let path = path.strip_prefix(dir).unwrap_or(path);
            path.to_string_lossy().into_owned()
        };
        let lower = name.to_lowercase();
        // What is in Zack stands in Zack, for those who may see it there.
        if lower.contains("zack_read") || lower.contains("zack_write") {
            return None;
        }
        let command = |text: String, most| {
            Some(Self {
                most,
                ..Self::new(StepKind::Command, text, at)
            })
        };
        match &*lower {
            "bash" | "shell" | "shell_command" | "exec_command" | "local_shell" => {
                let words = input["command"].as_array().map(|all| {
                    let words = all.iter().filter_map(Value::as_str);
                    words.collect::<Vec<_>>().join(" ")
                });
                let said = words.or_else(|| get(&["command", "cmd"]).map(String::from))?;
                command(format!("$ {said}"), MOST_OUTPUT)
            }
            "write_stdin" => None,
            "edit" | "multiedit" | "write" | "notebookedit" | "patch" | "apply_patch" => {
                let patch = input
                    .as_str()
                    .or_else(|| get(&["patchText", "patch", "input"]));
                let files = match (path, patch) {
                    (Some(path), _) => short(path),
                    (None, Some(patch)) => patched(patch),
                    _ => return None,
                };
                Some(Self::new(StepKind::Files, files, at))
            }
            "read" | "glob" | "grep" | "list" | "ls" => {
                let what = get(&["pattern", "query"]).into_iter().map(String::from);
                let what: Vec<String> = what.chain(path.map(short)).collect();
                command(format!("{name} {}", what.join(" in ")), 0)
            }
            // A helper: what it was asked for, and its report.
            "task" | "agent" | "subagent" => {
                let what = get(&["prompt", "description"]).unwrap_or_default();
                command(format!("{name}: {}", head(what, MOST_OUTPUT)), MOST_REPORT)
            }
            "todowrite" | "todo_write" | "update_plan" | "toolsearch" | "tool_search" => None,
            // OpenCode runs several calls as one program.
            "execute" if get(&["code"]).is_some_and(|code| code.contains("tools.zack")) => None,
            _ => {
                let said = match input {
                    Value::Null => String::new(),
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                command(format!("{name} {}", head(&said, 500)), MOST_OUTPUT)
            }
        }
    }
    fn ends(&mut self, output: String, failed: bool) {
        (self.output, self.failed) = (output, failed);
    }
}
/// The names out of a patch of Codex.
fn patched(patch: &str) -> String {
    let begins = ["*** Add File: ", "*** Update File: ", "*** Delete File: "];
    let names = patch.lines().filter_map(|line| {
        let name = begins.iter().find_map(|begin| line.strip_prefix(begin))?;
        let gone = line.starts_with(begins[2]);
        Some(format!("{name}{}", if gone { " (deleted)" } else { "" }))
    });
    names.collect::<Vec<_>>().join("\n")
}
/// Words of a person or of an agent, and nothing that a client or Zack put there.
fn words(kind: StepKind, text: &str, at: Option<Time>) -> Option<Raw> {
    let text = text.trim();
    let theirs = [
        "<",
        "Zack: ",
        "Another Claude session sent",
        "[Request interrupted",
        "# AGENTS.md instructions for ",
    ];
    let person = kind != StepKind::Person || !theirs.iter().any(|begin| text.starts_with(begin));
    (person && !text.is_empty()).then(|| Raw::new(kind, text, at))
}
fn time(value: &Value) -> Option<Time> {
    match value {
        Value::String(text) => text.parse().ok(),
        ms => chrono::DateTime::from_timestamp_millis(ms.as_i64()?),
    }
}
/// All text of something that is text, or a list of blocks with text in them.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(all) => {
            let all = all.iter().filter_map(|one| one["text"].as_str());
            all.collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}
/// Which step waits for the result of which call.
#[derive(Default)]
struct Steps {
    all: Vec<Raw>,
    calls: HashMap<String, usize>,
}
impl Steps {
    fn call(&mut self, id: &Value, step: Option<Raw>) {
        if let Some(step) = step {
            let id = id.as_str().unwrap_or_default().to_owned();
            self.calls.insert(id, self.all.len());
            self.all.push(step);
        }
    }
    fn result(&mut self, id: &Value, output: String, failed: bool) {
        let step = id.as_str().and_then(|id| self.calls.get(id));
        if let Some(step) = step.and_then(|n| self.all.get_mut(*n)) {
            step.ends(output, failed);
        }
    }
}

// ---- Claude Code ----

fn claude(lines: &[Value], dir: &Path) -> Vec<Raw> {
    let mut steps = Steps::default();
    for line in active(lines) {
        let at = time(&line["timestamp"]);
        let kind = match line["type"].as_str() {
            Some("user") => StepKind::Person,
            Some("assistant") => StepKind::Agent,
            _ => continue,
        };
        let is = |name: &str| line[name] == true;
        let content = &line["message"]["content"];
        if let Value::String(text) = content {
            // A summary repeats what stands above it.
            if !is("isMeta") && !is("isCompactSummary") {
                steps.all.extend(words(kind, text, at));
            }
            continue;
        }
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") if !is("isMeta") && !is("isCompactSummary") => {
                    let text = block["text"].as_str().unwrap_or_default();
                    steps.all.extend(words(kind, text, at));
                }
                Some("tool_use") => {
                    let name = block["name"].as_str().unwrap_or_default();
                    let step = Raw::tool(name, &block["input"], dir, at);
                    steps.call(&block["id"], step);
                }
                Some("tool_result") => {
                    let failed = block["is_error"] == true;
                    steps.result(&block["tool_use_id"], text(&block["content"]), failed);
                }
                _ => {}
            }
        }
    }
    steps.all
}
/// The branch of the conversation that counts. Whoever goes back in Claude Code and says something
/// else leaves the rest in the same file. By `_active_conversation_records` of session-migrate.
pub(crate) fn active(lines: &[Value]) -> Vec<&Value> {
    let said = |line: &&Value| {
        matches!(line["type"].as_str(), Some("user" | "assistant")) && line["isSidechain"] != true
    };
    let by_id: HashMap<&str, &Value> = lines
        .iter()
        .filter_map(|line| Some((line["uuid"].as_str()?, line)))
        .collect();
    let named = |line: &&Value| said(line) && line["uuid"].is_string();
    let last = lines.iter().rfind(named);
    let noted = lines
        .iter()
        .rev()
        .find(|line| line["type"] == "last-prompt");
    let noted = noted.and_then(|line| line["leafUuid"].as_str());
    // What came after the note goes on from there.
    let later = last.and_then(|line| line["uuid"].as_str());
    let from = |leaf: Option<&str>| {
        let (mut seen, mut path) = (HashSet::new(), vec![]);
        let mut next = leaf.and_then(|id| by_id.get(id)).copied();
        while let Some(line) = next.filter(|line| seen.insert(line["uuid"].as_str())) {
            path.push(line);
            let parent = line["parentUuid"].as_str();
            // After a summary the chain begins anew, and names what was before it.
            let parent = parent.or_else(|| line["logicalParentUuid"].as_str());
            next = parent.and_then(|id| by_id.get(id)).copied();
        }
        path.reverse();
        path
    };
    let (late, old) = (from(later), from(noted));
    let goes_on = old
        .last()
        .is_none_or(|leaf| late.iter().any(|line| std::ptr::eq(*line, *leaf)));
    let after = |a: &[&Value], b: &[&Value]| {
        let at = |path: &[&Value]| path.last().and_then(|line| time(&line["timestamp"]));
        at(a) > at(b)
    };
    match goes_on || after(&late, &old) {
        // A version that names no line says all of it in order.
        true if late.is_empty() => lines.iter().filter(said).collect(),
        true => late,
        false => old,
    }
}

// ---- Codex ----

/// Openers of a result that failed. Codex has no flag for it. From transession, which looked at the
/// results of 2,400 sessions.
const FAILED: [&str; 15] = [
    "apply_patch verification failed:",
    "collab spawn failed:",
    "Script terminated",
    "execution error:",
    "aborted by user after",
    "timeout_ms must be at least",
    "failed to parse function arguments:",
    "collab tool failed:",
    "Internal Error",
    "resources/read failed:",
    "unable to locate image at",
    "unable to process image at",
    "invalid agent id",
    "<tool_use_error>",
    "Script failed",
];
fn failed(output: &str) -> bool {
    if output.trim_start().starts_with('{')
        && let Ok(all) = serde_json::from_str::<Value>(output)
        && let Some(code) = all["metadata"]["exit_code"].as_i64()
    {
        return code != 0;
    }
    let code = output.lines().take(6).find_map(|line| {
        let rest = ["Exit code", "Process exited with code"];
        let rest = rest
            .iter()
            .find_map(|begin| line.trim().strip_prefix(begin))?;
        rest.trim_start_matches(':').trim().parse::<i64>().ok()
    });
    let first = output.lines().next().unwrap_or_default().trim();
    code.map_or_else(
        || FAILED.iter().any(|begin| first.starts_with(begin)),
        |code| code != 0,
    )
}
/// A newer Codex writes each message in two forms, one right after the other, and an older one only in
/// the first. The second form comes without what Codex put around the words.
#[derive(Default)]
struct Twice {
    kind: Option<StepKind>,
    /// Messages in one row, which form each came in, and whether its other half is there.
    row: Vec<(usize, bool, bool)>,
}
impl Twice {
    fn say(&mut self, steps: &mut Vec<Raw>, said: Option<Raw>, plain: bool) {
        let Some(said) = said else { return };
        if self.kind != said.kind {
            (self.kind, self.row) = (said.kind, vec![]);
        }
        let half = self.row.iter_mut().rev().find(|(at, form, both)| {
            let old = &steps[*at].text;
            let (whole, inner) = match plain {
                true => (old, &said.text),
                false => (&said.text, old),
            };
            !*both && *form != plain && (whole == inner || whole.contains(&**inner))
        });
        match half {
            Some((at, _, both)) => {
                *both = true;
                if plain {
                    steps[*at].text = said.text;
                }
            }
            None => {
                self.row.push((steps.len(), plain, false));
                steps.push(said);
            }
        }
    }
}
/// Only the two speakers. Calls, tool output, instructions and reasoning have other forms.
pub(crate) fn codex_message(item: &Value) -> Option<(StepKind, &Value)> {
    let kind = match item["role"].as_str() {
        Some("user") => StepKind::Person,
        Some("assistant") => StepKind::Agent,
        _ => return None,
    };
    Some((kind, &item["content"]))
}
fn codex(lines: &[Value], dir: &Path) -> Vec<Raw> {
    let of = |line: &Value, kind: &str| line["payload"]["item"]["type"] == kind;
    let (mut steps, mut twice) = (Steps::default(), Twice::default());
    let mut dir = dir.to_string_lossy().into_owned();
    for line in lines {
        let (at, item) = (time(&line["timestamp"]), &line["payload"]);
        match (line["type"].as_str(), item["type"].as_str()) {
            (Some("session_meta" | "turn_context"), _) => {
                dir = item["cwd"].as_str().map_or(dir, String::from);
            }
            (Some("event_msg"), Some("item_completed")) if of(line, "UserMessage") => {
                let said = words(StepKind::Person, &text(&item["item"]["content"]), at);
                twice.say(&mut steps.all, said, true);
            }
            (Some("event_msg"), Some("item_completed")) if of(line, "AgentMessage") => {
                let said = words(StepKind::Agent, &text(&item["item"]["content"]), at);
                twice.say(&mut steps.all, said, true);
            }
            // The person went back so many turns.
            (Some("event_msg"), Some("thread_rolled_back")) => {
                twice = Twice::default();
                for _ in 0..item["num_turns"].as_u64().unwrap_or(0) {
                    let is = |step: &Raw| step.kind == Some(StepKind::Person);
                    let Some(at) = steps.all.iter().rposition(is) else {
                        break;
                    };
                    steps.all.truncate(at);
                    steps.calls.retain(|_, n| *n < at);
                }
            }
            (Some("response_item"), Some("message")) => {
                let Some((kind, content)) = codex_message(item) else {
                    continue;
                };
                // Codex puts blocks of its own beside the words.
                let blocks = content.as_array().into_iter().flatten();
                let blocks = blocks.filter_map(|b| words(kind, b["text"].as_str()?, at));
                let blocks: Vec<String> = blocks.map(|b| b.text).collect();
                twice.say(&mut steps.all, words(kind, &blocks.join("\n"), at), false);
            }
            (Some("response_item"), Some("function_call" | "custom_tool_call")) => {
                twice = Twice::default();
                let input = [&item["arguments"], &item["input"]];
                let input = input
                    .into_iter()
                    .find(|v| !v.is_null())
                    .unwrap_or(&Value::Null);
                let inner = input
                    .as_str()
                    .and_then(|text| serde_json::from_str(text).ok());
                let input = inner.as_ref().unwrap_or(input);
                // The tools of a server have their name beside it.
                let name = item["name"].as_str().unwrap_or_default();
                let step = Raw::tool(name, input, Path::new(&dir), at);
                steps.call(&item["call_id"], step);
            }
            (Some("response_item"), Some("local_shell_call")) => {
                twice = Twice::default();
                let step = Raw::tool("shell", &item["action"], Path::new(&dir), at);
                steps.call(&item["call_id"], step);
            }
            (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
                let output = text(&item["output"]);
                let bad = failed(&output);
                steps.result(&item["call_id"], output, bad);
            }
            _ => {}
        }
    }
    steps.all
}

// ---- OpenCode ----

fn opencode(said: &[Value]) -> Vec<Raw> {
    let mut all = vec![];
    for message in said {
        let at = time(&message["time"]["created"]);
        let say = |kind, value: &Value| words(kind, value.as_str().unwrap_or_default(), at);
        if message["type"] == "user" {
            all.extend(say(StepKind::Person, &message["text"]));
        }
        if message["type"] != "assistant" {
            continue;
        }
        for block in message["content"].as_array().into_iter().flatten() {
            if block["type"] == "text" {
                all.extend(say(StepKind::Agent, &block["text"]));
            }
            if block["type"] != "tool" {
                continue;
            }
            let state = &block["state"];
            let name = block["name"].as_str().unwrap_or_default();
            let step = Raw::tool(name, &state["input"], Path::new(""), at);
            all.extend(step.map(|mut step| {
                let bad = state["status"] == "error";
                let output = match bad {
                    true => state["error"]["message"]
                        .as_str()
                        .or(state["error"].as_str()),
                    false => state["output"].as_str(),
                };
                let output = output.map_or_else(|| text(&state["content"]), String::from);
                step.ends(output, bad);
                step
            }));
        }
    }
    all
}

// ---- before it leaves this computer ----

fn head(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}
fn tail(text: &str, most: usize) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(most))..]
}
/// The value beside a name like `DB_PASSWORD` or `password`. A form that nobody knows is not found by
/// its form, and `env` prints all of them.
fn named(text: &str) -> (String, u64) {
    const NAMES: [&str; 8] = [
        "password",
        "passwort",
        "passwd",
        "secret",
        "token",
        "api_key",
        "access_key",
        "private_key",
    ];
    let (mut out, mut found, mut rest) = (String::with_capacity(text.len()), 0, text);
    while let Some(at) = rest.find(['=', ':']) {
        let (before, after) = rest.split_at(at);
        let name = before.trim_end_matches(['"', '\'']);
        let other = |c: char| !c.is_ascii_alphanumeric() && !"_-".contains(c);
        let name = name.rsplit(other).next().unwrap_or_default();
        let is = |name: &str| NAMES.iter().any(|n| name.contains(n));
        // As in `env`. In a program `token: String` is no key, so there the value has to look like one.
        let shouts = name.contains('_') || name.len() > 4;
        let shouts = shouts && !name.contains(|c: char| c.is_ascii_lowercase());
        let value = after[1..].trim_start_matches([' ', '"', '\'']);
        let end = after.len() - value.len();
        let ends = |c: char| c.is_whitespace() || "\"'`,;)".contains(c);
        let value = &value[..value.find(ends).unwrap_or(value.len())];
        let plain = value.is_empty() || value.starts_with(['$', '{', '<', '*', '[', '/']);
        let plain = plain || value.contains(['(', '<']) || value.contains("::");
        let digit = value.len() >= 6 && value.contains(|c: char| c.is_ascii_digit());
        out.push_str(before);
        if is(&name.to_lowercase()) && !plain && (shouts && after.starts_with('=') || digit) {
            out.push_str(&after[..end]);
            out.push_str(MARK);
            found += 1;
            rest = &after[end + value.len()..];
        } else {
            out.push_str(&after[..1]);
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    (out, found)
}
pub(crate) fn censor(text: &str) -> (String, u64) {
    let (text, found) = secrets::censor(text, MARK);
    let (text, more) = named(&text);
    (text, found + more)
}
/// Takes the keys out, then cuts. The other way round a cut could leave half of one.
fn clean(raw: Vec<Raw>) -> Course {
    let mut keys = 0;
    let mut censor = |text: &str| {
        let (text, found) = censor(text);
        keys += found;
        text
    };
    let mut steps = vec![];
    for raw in raw {
        let Some(kind) = raw.kind else { continue };
        let said = censor(&raw.text);
        let mut text = match said.len() > MOST_WORDS {
            // The order is at the begin of it and the question at its end.
            true => {
                let half = MOST_WORDS / 2;
                format!("{}\n[…]\n{}", head(&said, half), tail(&said, half))
            }
            false => said,
        };
        // Such a file has passwords of any form in it.
        let names = raw
            .text
            .split(|c: char| c.is_whitespace() || "\"'=<>|;&()".contains(c));
        let holds = kind == StepKind::Command && names.into_iter().any(secrets::is_key_file);
        let output = raw.output.trim();
        let most = if raw.failed {
            raw.most.max(500)
        } else {
            raw.most
        };
        if holds && !output.is_empty() && raw.most > 0 {
            text += "\n[not shown: a file that holds keys]";
        } else if most > 0 && !output.is_empty() {
            let output = censor(output);
            let cut = tail(&output, most);
            let more = if cut.len() < output.len() {
                "[…] "
            } else {
                ""
            };
            text += &format!("\n{more}{cut}");
        }
        steps.push(Step {
            kind,
            text,
            at: raw.at,
            failed: raw.failed.then_some(true),
        });
    }
    let keys = u32::try_from(keys).unwrap_or(u32::MAX);
    Course {
        steps: fit(steps),
        keys,
    }
}
/// What was said counts most: first the oldest output goes, then the oldest commands, then the rest.
fn fit(mut steps: Vec<Step>) -> Vec<Step> {
    let size = |step: &Step| serde_json::to_string(step).map_or(0, |text| text.len() + 1);
    let mut all: usize = steps.iter().map(size).sum();
    for step in &mut steps {
        if all <= MOST {
            return steps;
        }
        if step.kind == StepKind::Command {
            let before = size(step);
            let first = step.text.lines().next().unwrap_or_default();
            step.text = head(first, 200).to_owned();
            all -= before - size(step).min(before);
        }
    }
    let spoken = |step: &Step| matches!(step.kind, StepKind::Person | StepKind::Agent);
    let first = steps.iter().position(|step| step.kind == StepKind::Person);
    for talks in [false, true] {
        let mut n = 0;
        steps.retain(|step| {
            let goes = all > MOST && spoken(step) == talks && Some(n) != first;
            if goes {
                all -= size(step);
            }
            n += 1;
            !goes
        });
        if all <= MOST {
            break;
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asks::Place;
    use serde_json::json;

    fn said(course: &Course) -> Vec<(StepKind, &str)> {
        let all = course.steps.iter();
        all.map(|step| (step.kind, &*step.text)).collect()
    }
    use StepKind::{Agent, Command, Files, Person};

    #[test]
    fn claude_says_what_counts() {
        let mut lines = vec![];
        let mut line = |id: &str, parent: Value, kind: &str, content: Value, more: Value| {
            let mut all = json!({"uuid":id,"parentUuid":parent,"type":kind,"timestamp":"2026-01-02T03:04:05Z",
                "isSidechain":false,"message":{"role":kind,"content":content}});
            for (name, value) in more.as_object().unwrap() {
                all[name] = value.clone();
            }
            lines.push(all);
        };
        let none = json!({});
        line(
            "a",
            Value::Null,
            "user",
            json!("The colour is called Lachs"),
            none.clone(),
        );
        line(
            "b",
            json!("a"),
            "assistant",
            json!([{"type":"thinking","thinking":"hm"},{"type":"text","text":"Good"},
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make"}},
            {"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":"/work/till.rs","old_string":"a"}},
            {"type":"tool_use","id":"t3","name":"mcp__zack__zack_read","input":{"op":"issue.get"}}]),
            none.clone(),
        );
        line(
            "c",
            json!("b"),
            "user",
            json!([{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"no rule"}]},
            {"type":"tool_result","tool_use_id":"t3","content":"private"}]),
            none.clone(),
        );
        // Somebody went back and said something else. A helper talked to itself.
        line("x", json!("c"), "user", json!("Wrong way"), none.clone());
        line(
            "h",
            json!("c"),
            "user",
            json!("Helper"),
            json!({"isSidechain":true}),
        );
        // After a summary the chain begins anew.
        line(
            "s",
            Value::Null,
            "system",
            Value::Null,
            json!({"logicalParentUuid":"c","subtype":"compact_boundary"}),
        );
        line(
            "t",
            json!("s"),
            "user",
            json!("Summary of before"),
            json!({"isCompactSummary":true}),
        );
        line(
            "m",
            json!("t"),
            "user",
            json!("Caveat"),
            json!({"isMeta":true}),
        );
        line(
            "w",
            json!("m"),
            "user",
            json!("Zack: request 1 changed. Read it."),
            none.clone(),
        );
        line(
            "d",
            json!("w"),
            "user",
            json!([{"type":"text","text":"<system-reminder>x</system-reminder>"},{"type":"text","text":"Now the receipt"}]),
            none,
        );
        lines.push(json!({"type":"last-prompt","leafUuid":"d"}));
        lines.push(json!({"type":"something new"}));
        let course = clean(claude(&lines, Path::new("/work")));
        let all = [
            (Person, "The colour is called Lachs"),
            (Agent, "Good"),
            (Command, "$ make\nno rule"),
            (Files, "till.rs"),
            (Person, "Now the receipt"),
        ];
        assert_eq!(said(&course), all);
        assert_eq!(course.steps[2].failed, Some(true));
        assert!(course.steps.iter().all(|step| step.at.is_some()));
        assert!(clean(claude(&[], Path::new("/"))).steps.is_empty());
    }

    #[test]
    fn codex_says_the_same_in_both_forms() {
        let item = |item: Value| json!({"timestamp":"2026-01-02T03:04:05Z","type":"response_item","payload":item});
        let event = |item: Value| json!({"timestamp":"2026-01-02T03:04:05Z","type":"event_msg","payload":item});
        let says = |role: &str, text: &str| {
            item(
                json!({"type":"message","role":role,"content":[{"type":"input_text","text":text}]}),
            )
        };
        let person = |text: &str| {
            event(
                json!({"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":text}]}}),
            )
        };
        for new in [false, true] {
            let mut lines = vec![
                says("developer", "Skills"),
                says("user", "<environment_context>x</environment_context>"),
            ];
            let order = |lines: &mut Vec<Value>, text: &str| {
                lines.push(says("user", text));
                lines.extend(new.then(|| person(text)));
            };
            order(&mut lines, "The colour is called Lachs");
            lines.push(item(json!({"type":"function_call","name":"exec_command","call_id":"1","arguments":"{\"cmd\":\"make\"}"})));
            lines.push(item(json!({"type":"function_call_output","call_id":"1","output":"Wall time: 1\nProcess exited with code 2\nno rule"})));
            lines.push(item(json!({"type":"custom_tool_call","name":"apply_patch","call_id":"2",
                "input":"*** Begin Patch\n*** Update File: till.rs\n@@\n-a\n+b\n*** Delete File: old.rs\n*** End Patch"})));
            lines.push(item(
                json!({"type":"custom_tool_call_output","call_id":"2","output":"Success"}),
            ));
            lines.push(item(
                json!({"type":"function_call","name":"zack_read","call_id":"3","arguments":"{}"}),
            ));
            lines.push(says("assistant", "Done"));
            order(&mut lines, "Wrong way");
            lines.push(says("assistant", "Sure"));
            lines.push(event(json!({"type":"thread_rolled_back","num_turns":1})));
            order(&mut lines, "Now the receipt");
            let course = clean(codex(&lines, Path::new("")));
            let all = [
                (Person, "The colour is called Lachs"),
                (
                    Command,
                    "$ make\nWall time: 1\nProcess exited with code 2\nno rule",
                ),
                (Files, "till.rs\nold.rs (deleted)"),
                (Agent, "Done"),
                (Person, "Now the receipt"),
            ];
            assert_eq!(said(&course), all, "{new}");
            assert_eq!(course.steps[1].failed, Some(true));
        }
    }

    #[test]
    fn opencode_says_what_counts() {
        let mut said_ = json!([
            {"type":"assistant","time":{"created":3},"content":[{"type":"reasoning","text":"hm"},{"type":"text","text":"Done"},
                {"type":"tool","name":"bash","state":{"status":"error","input":{"command":"make"},"error":{"message":"refused"}}},
                {"type":"tool","name":"execute","state":{"status":"completed","input":{"code":"await tools.zack.zack_read()"},"content":[]}},
                {"type":"tool","name":"edit","state":{"status":"completed","input":{"filePath":"till.rs"},"content":[{"type":"text","text":"ok"}]}}]},
            {"type":"synthetic","text":"reminder","time":{"created":2}},
            {"type":"user","text":"The colour is called Lachs","time":{"created":1_767_323_045_000_i64}},
        ]);
        let said_ = said_.as_array_mut().unwrap();
        said_.reverse();
        assert!(ends_known(said_, Host::Opencode));
        let course = clean(opencode(said_));
        let all = [
            (Person, "The colour is called Lachs"),
            (Agent, "Done"),
            (Command, "$ make\nrefused"),
            (Files, "till.rs"),
        ];
        assert_eq!(said(&course), all);
        assert_eq!(
            course.steps[0].at.unwrap().to_rfc3339(),
            "2026-01-02T03:04:05+00:00"
        );
    }

    fn codex_line(at: u32, kind: &str, item: Value) -> Value {
        json!({"timestamp":format!("2026-01-02T03:04:{at:02}Z"),"type":kind,"payload":item})
    }
    fn old(at: u32, role: &str, text: &str) -> Value {
        let content = json!([{"type":"input_text","text":text}]);
        let item = json!({"type":"message","role":role,"content":content});
        codex_line(at, "response_item", item)
    }
    fn new(at: u32, kind: &str, text: &str) -> Value {
        let item = json!({"type":kind,"content":[{"type":"text","text":text}]});
        let item = json!({"type":"item_completed","item":item});
        codex_line(at, "event_msg", item)
    }

    /// A session that an older Codex began and a newer one goes on with.
    #[test]
    fn a_new_form_of_codex_takes_nothing_away_and_repeats_nothing() {
        let read = |lines: &[Value]| {
            let course = clean(codex(lines, Path::new("")));
            let all = course.steps.into_iter();
            all.map(|step| step.text).collect::<Vec<_>>()
        };
        let mut lines = vec![old(1, "user", "A")];
        assert_eq!(read(&lines), ["A"]);
        // With and without an answer in between, and with what Codex puts around the words.
        let context = old(2, "user", "# AGENTS.md instructions for /work\n\nBe kind");
        lines.extend([
            context,
            old(3, "user", "Context\nB"),
            new(3, "UserMessage", "B"),
        ]);
        assert_eq!(read(&lines), ["A", "B"]);
        lines.extend([new(4, "AgentMessage", "Yes"), old(4, "assistant", "Yes")]);
        // The same words once more are a message of their own, in whatever form.
        lines.extend([old(5, "user", "B"), new(5, "UserMessage", "B")]);
        lines.extend([old(6, "assistant", "Yes"), old(7, "user", "B")]);
        lines.extend([new(8, "AgentMessage", "Yes"), new(9, "UserMessage", "C")]);
        let all = ["A", "B", "Yes", "B", "Yes", "B", "Yes", "C"];
        assert_eq!(read(&lines), all);
        assert_eq!(read(&lines), all);
        // Back by one turn takes one away, not two.
        lines.push(codex_line(
            10,
            "event_msg",
            json!({"type":"thread_rolled_back","num_turns":1}),
        ));
        assert_eq!(read(&lines), all[..7]);
    }

    /// In one window: first something else, then the issue, then another one.
    #[test]
    fn only_what_is_about_the_issue_goes() {
        let file = std::env::temp_dir().join(format!("zack-course-{}", zack_proto::Id::new_v4()));
        let at = |n: u32| format!("2026-01-02T03:04:{n:02}Z").parse::<Time>().unwrap();
        let claude_line = |n: u32, text: &str| {
            json!({"uuid":format!("u{n}"),"parentUuid":(n > 0).then(|| format!("u{}", n - 1)),
                "type":"user","timestamp":at(n),"message":{"role":"user","content":text}})
        };
        let texts = ["Private", "Late", "The issue", "Its end", "Another issue"];
        for host in [Host::Claude, Host::Codex] {
            let line = |n: usize| {
                let n32 = n as u32;
                let line = match host {
                    Host::Claude => claude_line(n32, texts[n]),
                    _ => old(n32, "user", texts[n]),
                };
                format!("{line}\n")
            };
            fs::write(&file, line(0)).unwrap();
            // "Late" was said before the session took the issue, and is written after that.
            let place = Place::end(file.clone()).unwrap();
            let all: String = (0..5).map(line).collect();
            fs::write(&file, &all).unwrap();
            let read = |span: &Span| {
                let lines = part(&file, span)?;
                let raw = match host {
                    Host::Claude => claude(&lines, Path::new("")),
                    _ => codex(&lines, Path::new("")),
                };
                let steps = clean(raw).steps.into_iter();
                Some(steps.map(|step| step.text).collect::<Vec<_>>())
            };
            let mut span = Span {
                record: Some(place),
                rev: None,
                from: Some(at(2)),
                until: None,
            };
            assert_eq!(read(&span).unwrap(), &texts[2..]);
            span.until = Some(at(4));
            assert_eq!(read(&span).unwrap(), &texts[2..4]);
            assert_eq!(read(&Span::default()).unwrap(), texts);
            // Written anew: shorter, then grown until the old place is in the middle of a line, or
            // at the start of another one. Nobody knows where the issue is in it.
            let at = span.record.as_ref().unwrap().at as usize;
            let long = |n: usize| line(4).replace("Another", &"x".repeat(n));
            for new in [
                "\n".into(),
                long(at) + &long(9),
                " ".repeat(at - 1) + "\n" + &line(4),
            ] {
                fs::write(&file, &new).unwrap();
                assert!(read(&span).is_none(), "{new}");
            }
            // A line that is only half there belongs to what comes.
            fs::write(&file, line(0) + "{\"type\"").unwrap();
            let half = Place::end(file.clone()).unwrap();
            assert_eq!(half.at as usize, line(0).len());
            fs::write(&file, "").unwrap();
            assert_eq!(Place::end(file.clone()).unwrap().at, 0);
        }
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn an_end_in_an_unknown_form_is_not_the_whole() {
        let at = "2026-01-02T03:04:05Z";
        let cases = [
            (
                Host::Claude,
                json!({"type":"user","timestamp":at,"message":{"content":"Hello"}}),
                [
                    json!({"type":"turn","timestamp":at,"message":{"parts":["Hello"]}}),
                    json!({"type":"assistant","timestamp":at,"message":{"content":[{"type":"speech","words":"Hello"}]}}),
                ],
                json!({"type":"file-history-snapshot","snapshot":{}}),
            ),
            (
                Host::Codex,
                old(1, "user", "Hello"),
                [
                    codex_line(
                        2,
                        "response_item",
                        json!({"type":"utterance","content":"Hello"}),
                    ),
                    codex_line(
                        2,
                        "response_item",
                        json!({"type":"message","role":"user","content":[{"type":"speech","words":"Hello"}]}),
                    ),
                ],
                codex_line(3, "event_msg", json!({"type":"token_count"})),
            ),
            (
                Host::Opencode,
                json!({"type":"user","text":"Hello"}),
                [
                    json!({"type":"utterance","text":"Hello"}),
                    json!({"type":"assistant","content":[{"type":"speech","words":"Hello"}]}),
                ],
                json!({"type":"model-switched"}),
            ),
        ];
        // A known role whose words stand somewhere else.
        let moved = [
            json!({"type":"assistant","timestamp":at,"message":{"role":"assistant","parts":[{"text":"Hello"}]}}),
            codex_line(
                2,
                "response_item",
                json!({"type":"message","role":"assistant","parts":[{"text":"Hello"}]}),
            ),
            json!({"type":"assistant","parts":[{"type":"text","text":"Hello"}]}),
        ];
        for ((host, fine, odd, silent), moved) in cases.into_iter().zip(moved) {
            let odd = odd.into_iter().chain([moved]);
            for odd in odd {
                let read = |all: &[&Value]| {
                    let all: Vec<Value> = all.iter().map(|v| (*v).clone()).collect();
                    ends_known(&all, host)
                };
                assert!(read(&[&fine, &silent]) && read(&[&odd, &fine]), "{odd}");
                assert!(!read(&[&fine, &odd, &silent]) && !read(&[&odd]), "{odd}");
            }
        }
    }

    #[test]
    fn a_name_tells_a_password() {
        for (text, clean) in [
            ("DB_PASSWORD=plain\nHOME=/x", "DB_PASSWORD=#\nHOME=/x"),
            ("{\"password\": \"hunter22\"}", "{\"password\": \"#\"}"),
            ("Das Passwort: geheim123, ja", "Das Passwort: #, ja"),
            ("export API_KEY='ab'", "export API_KEY='#'"),
        ] {
            assert_eq!(named(text), (clean.replace('#', MARK), 1));
        }
        for text in [
            "token: String, secret: Option<u8>",
            "PASSWORD=$DB_PASSWORD",
            "let token = next();",
            "at 12:30:45 a::b = ü=",
            "TOKEN=[key removed]",
        ] {
            assert_eq!(named(text), (text.to_owned(), 0));
        }
    }

    #[test]
    fn no_key_leaves_and_a_long_talk_fits() {
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let tool = |command: &str, output: &str| {
            let input = json!({ "command": command });
            let mut step = Raw::tool("Bash", &input, Path::new(""), None).unwrap();
            step.ends(output.into(), false);
            step
        };
        let course = clean(vec![
            Raw::new(Person, format!("Take {token} for it"), None),
            tool("env", &format!("{}\nTOKEN={token}", "x".repeat(5000))),
            tool("cat ./.env", "PASSWORD=plain"),
            tool("psql postgres://me:geheim@db.example.test/x", "ok"),
        ]);
        let all = serde_json::to_string(&course.steps).unwrap();
        assert!(!all.contains(&token[..12]) && !all.contains("plain") && !all.contains("geheim"));
        // The file is not counted: nobody looked into it.
        assert_eq!(course.keys, 3);
        assert!(course.steps[1].text.len() < 2_100 && course.steps[1].text.ends_with(MARK));

        let mut long = vec![Raw::new(Person, "First order", None)];
        for n in 0..3000 {
            long.push(tool(&format!("make {n}"), &"y".repeat(3000)));
            long.push(Raw::new(Agent, format!("Step {n}"), None));
        }
        long.push(Raw::new(Person, "ü".repeat(40_000), None));
        let course = clean(long);
        let size = serde_json::to_string(&course.steps).unwrap().len();
        assert!(size < 1024 * 1024 && course.steps.iter().all(|s| s.text.len() < 16_000));
        assert_eq!(course.steps[0].text, "First order");
        assert_eq!(
            course.steps.iter().filter(|s| s.kind == Agent).count(),
            3000
        );
        assert!(course.steps[5999].text.contains("yyy"));
    }
}
