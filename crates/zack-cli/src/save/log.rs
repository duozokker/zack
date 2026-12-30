//! Only speech is eligible. Tool calls and results can identify save chatter to omit.
use crate::error::{Error, Result};
use crate::{adapters::Homes, error::Context};
use regress::Regex;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use zack_i18n::t;

macro_rules! rx {
    ($pat:expr) => {
        rx!($pat, "")
    };
    ($pat:expr,$flags:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::with_flags($pat, $flags).unwrap());
        &*RE
    }};
}

pub(super) struct Log {
    pub session: String,
    pub path: PathBuf,
    pub app: &'static str,
}

fn files(root: &Path, depth: usize, visit: &mut impl FnMut(PathBuf) -> Result<()>) -> Result<()> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other.at(t!("saved.list_error"))?,
    };
    for entry in entries {
        let entry = entry.at(t!("saved.list_error"))?;
        let kind = entry.file_type().at(t!("saved.inspect_error"))?;
        if depth > 0 && (kind.is_dir() || (kind.is_symlink() && entry.path().is_dir())) {
            files(&entry.path(), depth - 1, visit)?;
        } else if depth == 0 && kind.is_file() {
            visit(entry.path())?;
        }
    }
    Ok(())
}

pub(super) fn find(explicit: Option<&str>) -> Result<Log> {
    let homes = Homes::from_env()?;
    let env = |name| std::env::var(name).ok().filter(|id| !id.is_empty());
    let codex = env("CODEX_THREAD_ID");
    let claude = env("CLAUDE_CODE_SESSION_ID");
    if explicit.is_none() && codex.is_some() && claude.is_some() {
        return Err(Error::invalid(t!("saved.both")));
    }
    let id = explicit
        .or(codex.as_deref())
        .or(claude.as_deref())
        .ok_or_else(|| Error::invalid(t!("saved.no_session")))?;
    if rx!(r"^[\w-]{1,180}$").find(id).is_none() {
        return Err(Error::invalid(t!("saved.invalid")));
    }
    let mut found: Option<Log> = None;
    for (app, root, depth) in [
        ("Codex", homes.codex.join("sessions"), 3),
        ("Claude Code", homes.claude.join("projects"), 1),
    ] {
        if explicit.is_none() && (app == "Codex") != codex.is_some() {
            continue;
        }
        let suffix = format!("-{id}.jsonl");
        let exact = format!("{id}.jsonl");
        files(&root, depth, &mut |path| {
            let name = path.file_name().unwrap().to_string_lossy();
            let session =
                if app == "Codex" && name.starts_with("rollout-") && name.ends_with(&suffix) {
                    rx!(
                        r"-([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})\.jsonl$",
                        "i"
                    )
                    .find(&name)
                    .map_or(id, |m| &name[m.group(1).unwrap()])
                } else if app == "Claude Code" && name == exact {
                    id
                } else {
                    return Ok(());
                };
            if let Some(previous) = &found {
                if previous.path.canonicalize().at(t!("saved.resolve_error"))?
                    == path.canonicalize().at(t!("saved.resolve_error"))?
                {
                    return Ok(());
                }
                return Err(Error::invalid(t!("saved.multiple")));
            }
            found = Some(Log {
                session: session.to_owned(),
                path,
                app,
            });
            Ok(())
        })?;
    }
    found.ok_or_else(|| Error::invalid(t!("saved.no_log")))
}

pub(super) struct Speech {
    pub role: &'static str,
    pub id: String,
    pub time: String,
    pub text: String,
    pub note: Option<String>,
    pub skip: bool,
}

#[derive(Default)]
pub(super) struct Chat {
    pub messages: Vec<Speech>,
    pub title: String,
    pub folder: String,
    printed: Option<Vec<String>>,
}

fn words(content: &Value) -> Vec<&str> {
    if let Some(text) = content.as_str() {
        return vec![text];
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match b["type"].as_str()? {
            "text" | "input_text" | "output_text" => b["text"].as_str(),
            _ => None,
        })
        .collect()
}

fn confirmation(text: &str) -> &str {
    static CONFIRM: LazyLock<Regex> = LazyLock::new(|| {
        let page = r"https?://[^\s<>()\[\]]+/[0-9a-f-]{36}(?![\w/?#-])";
        let label = r"(?:Saved(?:, urgent)?(?: already(?:, nothing new since)?)?|Gespeichert(?:, dringend)?|Schon gespeichert, seither nichts Neues)";
        let pattern = format!(
            r"^[*_`]*(?:{label}[*_`]*:[*_`]*\s+[*_`]*(?:\[[^\]\n]*\]\(<?{page}>?\)|<?{page}>?)|\[[*_`]*{label}[*_`]*(?::\s+{page})?[*_`]*\]\(<?{page}>?\)|{label}\.?[*_`]*\s+Source:?\s+[*_`]*[0-9a-f-]{{36}}[*_`]*(?: \(\d[^()\n]* s\))?|(?:Not )?saved(?=[.*_`\s]*$))[*_`]*\.?\s*"
        );
        Regex::with_flags(&pattern, "i").unwrap()
    });
    CONFIRM.find(text).map_or(text, |m| &text[m.end()..])
}

impl Chat {
    fn push(
        &mut self,
        role: &'static str,
        id: &str,
        time: &str,
        text: String,
        note: Option<String>,
    ) {
        if !text.is_empty() {
            self.messages.push(Speech {
                role,
                id: id.into(),
                time: time.into(),
                text,
                note,
                skip: false,
            });
        }
    }

    fn announcement(&mut self) {
        let saving = rx!(
            r"^(?:(?:ok|okay|now|first|i'll|i will|let me|i'm|i am)[,.]? )*(?:sav(?:e|ing)|сохраняю)(?: (?:the|this|whole|current|full|chat|session|conversation|to|in|zack|now|it|чат))*[.!:… ]*$",
            "i"
        );
        if let Some(last) = self.messages.last_mut()
            && last.role == "Assistant"
            && saving.find(&last.text).is_some()
        {
            last.skip = true;
        }
    }

    fn tool(&mut self, call: String) {
        if !call.contains("--dry-run")
            && rx!(
                r"(?:\bzack(?:\.exe)?(?:\s+--profile(?:=|\s+)\S+)?\s+save\b)",
                "i"
            )
            .find(&call)
            .is_some()
        {
            self.printed = Some(Vec::new());
            self.announcement();
        }
    }

    fn result(&mut self, content: &Value) {
        if let Some(printed) = &mut self.printed {
            let output = words(content).join("\n").replace("\\n", "\n");
            printed.extend(
                output
                    .lines()
                    .filter(|s| {
                        s.starts_with("NOT SAVED: ")
                            || s.starts_with("NICHT GESPEICHERT: ")
                            || *s == t!("saved.read_only")
                            || s.starts_with("Not remembered: ")
                            || *s == "The interrupted save changed. Some messages may appear twice."
                    })
                    .map(str::to_owned),
            );
        }
    }

    fn assistant(&mut self, raw: &str, time: &str, id: &str) {
        let mut text = raw.trim();
        if let Some(printed) = &self.printed {
            text = confirmation(text);
            for line in printed {
                if let Some(rest) = text.trim_start_matches(['*', '_', '`']).strip_prefix(line) {
                    text =
                        rest.trim_start_matches(|c: char| c.is_whitespace() || "*_`".contains(c));
                }
            }
        }
        self.push("Assistant", id, time, text.into(), None);
    }

    fn user(&mut self, content: &Value, time: &str, id: &str) {
        let role = "User";
        let mut parts = Vec::new();
        for raw in words(content) {
            let clean = rx!(r"<system-reminder>[\s\S]*?</system-reminder>\s*").replace_all(raw, "");
            let mut text = clean.trim();
            if text.starts_with("Zack chat save request.\n")
                && let Some(m) = rx!(r"\n(?=/save(?:-asap)?(?:\s|$))").find(text)
            {
                text = &text[m.end()..];
            }
            // A shell result can itself contain command markup.
            if rx!(r"^<(?:user_shell_command|subagent_notification|agent_message_board_notification|codex_internal_context|goal_context|recommended_plugins|external_[^>\s]+|hook_prompt)(?:\s|>)")
                .find(text)
                .is_some()
            {
                continue;
            }
            if let Some(command) = rx!(r"<command-name>/?([^<\s]+)</command-name>").find(text) {
                let args = rx!(r"<command-args>([\s\S]*?)</command-args>")
                    .find(text)
                    .map_or("", |m| &text[m.group(1).unwrap()]);
                parts.push(
                    format!("/{} {args}", &text[command.group(1).unwrap()])
                        .trim()
                        .to_owned(),
                );
                continue;
            }
            let injected = rx!(
                r"^(?:<local-command-|<bash-std(?:out|err)>|<task-notification>|<environment_context>|<user_instructions>|<turn_aborted>|<skill>|# AGENTS\.md instructions|Base directory for this skill:|\[Request interrupted by user|Caveat: The messages below were generated)"
            );
            if !text.is_empty() && injected.find(text).is_none() {
                parts.push(text.to_owned());
            }
        }
        if parts.is_empty() {
            return;
        }
        self.printed = None;
        let text = parts.join("\n\n");
        let command = rx!(
            r"^\[?[/$](?:[\w-]+:)*(?:mcp__[\w.-]+__)?(?:save-asap|save)(?![\w-])(?:\]\([^)\n]*\))?"
        );
        let note = command
            .find(&text)
            .map(|m| text[m.end()..].trim().to_owned());
        self.push(role, id, time, text, note);
    }
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn human(v: &Value) -> bool {
    matches!(string(&v["origin"]["kind"]), "" | "human")
}

fn row(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok().or_else(|| {
        // JSON.stringify can emit a lone UTF-16 surrogate. Preserve all other speech.
        if !line.contains("\\u") {return None;}
        let surrogate = rx!(r"\\\\|\\u[dD][89aAbB][\da-fA-F]{2}\\u[dD][c-fC-F][\da-fA-F]{2}|\\u[dD][89a-fA-F][\da-fA-F]{2}");
        let fixed = surrogate.replace_all_with(line, |m| {
            if m.range.len()==6 {"�".to_owned()} else {m.as_str(line).to_owned()}
        });
        serde_json::from_str(&fixed).ok()
    })
}

impl Log {
    pub fn read(&self, bytes: u64) -> Result<Chat> {
        let mut chat = Chat::default();
        let mut seen = HashSet::new();
        let codex = self.app == "Codex";
        let file = fs::File::open(&self.path).at(t!("saved.open_error"))?;
        let reader = BufReader::new(file.take(bytes));
        // Keep only the parent links to find the active Claude branch, never the tool output.
        let mut links = vec![];
        for (n, line) in reader.split(b'\n').enumerate() {
            let line = line.at(t!("saved.read_error"))?;
            let Some(row) = row(&String::from_utf8_lossy(&line)) else {
                continue;
            };
            if row["isSidechain"] == true {
                continue;
            }
            let kind = string(&row["type"]);
            if !codex && (row["uuid"].is_string() || kind == "last-prompt") {
                links.push(serde_json::json!({"type":kind,"uuid":row["uuid"],"parentUuid":row["parentUuid"],
                "logicalParentUuid":row["logicalParentUuid"],"timestamp":row["timestamp"],"leafUuid":row["leafUuid"]}));
            }
            let item = if codex { &row["payload"] } else { &row };
            let time = string(&row["timestamp"]);
            if chat.folder.is_empty()
                && (codex && kind == "session_meta"
                    || !codex && matches!(kind, "user" | "assistant" | "attachment"))
            {
                chat.folder = string(&item["cwd"])
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("")
                    .to_owned();
            }
            if !codex && matches!(kind, "custom-title" | "ai-title") {
                let name = row["customTitle"]
                    .as_str()
                    .unwrap_or_else(|| string(&row["aiTitle"]));
                if !name.is_empty() && rx!(r"^@\d{1,2}:\d{2}\b").find(name).is_none() {
                    chat.title = name.into();
                }
                continue;
            }
            if codex {
                if kind == "event_msg" && item["type"] == "thread_rolled_back" {
                    for _ in 0..item["num_turns"].as_u64().unwrap_or(0) {
                        let Some(i) = chat.messages.iter().rposition(|m| m.role == "User") else {
                            break;
                        };
                        chat.messages.truncate(i);
                    }
                }
                if kind != "response_item" {
                    continue;
                }
                match string(&item["type"]) {
                    "function_call" | "custom_tool_call" | "local_shell_call" => chat.tool(
                        serde_json::json!([item["arguments"], item["input"], item["action"]])
                            .to_string(),
                    ),
                    "function_call_output" | "custom_tool_call_output" => {
                        chat.result(&item["output"])
                    }
                    "message" => (),
                    _ => continue,
                }
                if item["type"] != "message" {
                    continue;
                }
            } else if !matches!(kind, "user" | "assistant" | "attachment") {
                continue;
            }
            let id = &item[if codex { "id" } else { "uuid" }];
            let key = match id {
                Value::String(s) if !s.is_empty() => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => format!("line-{n}"),
            };
            if !seen.insert(key.clone()) {
                continue;
            }
            let (role, content) = if codex {
                let Some((speaker, content)) = crate::talk::codex_message(item) else {
                    continue;
                };
                let role = if speaker == zack_proto::StepKind::Person {
                    "user"
                } else {
                    "assistant"
                };
                (role, content)
            } else {
                (kind, &row["message"]["content"])
            };
            match role {
                "attachment" if !codex => {
                    let q = &row["attachment"];
                    if q["type"] == "queued_command" && q["commandMode"] == "prompt" && human(q) {
                        chat.user(&q["prompt"], q["timestamp"].as_str().unwrap_or(time), &key);
                    }
                }
                "assistant" if row["isApiErrorMessage"] != true => {
                    if codex || content.is_string() {
                        chat.assistant(&words(content).join("\n\n"), time, &key);
                    } else {
                        for b in content.as_array().into_iter().flatten() {
                            match string(&b["type"]) {
                                "text" => chat.assistant(string(&b["text"]), time, &key),
                                "tool_use" => chat.tool(b["input"].to_string()),
                                _ => (),
                            }
                        }
                    }
                }
                "user"
                    if row["isMeta"] != true
                        && row["isCompactSummary"] != true
                        && row["isVisibleInTranscriptOnly"] != true
                        && human(&row) =>
                {
                    for b in content
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b["type"] == "tool_result")
                    {
                        chat.result(&b["content"]);
                    }
                    if row["toolUseResult"].is_null() {
                        chat.user(content, time, &key);
                    }
                }
                _ => (),
            }
        }
        if links
            .iter()
            .any(|v| v["parentUuid"].is_string() || v["logicalParentUuid"].is_string())
        {
            let active: HashSet<_> = crate::talk::active(&links)
                .into_iter()
                .filter_map(|v| v["uuid"].as_str())
                .collect();
            chat.messages
                .retain(|m| active.contains(m.id.as_str()) || m.id.starts_with("line-"));
        }
        chat.announcement();
        if chat.title.is_empty()
            && let Some(first) = chat
                .messages
                .iter()
                .find(|m| m.role == "User" && m.note.is_none())
        {
            chat.title = first.text.lines().next().unwrap_or("").to_owned();
        }
        Ok(chat)
    }
}
