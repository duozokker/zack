//! Which session of which agent client is behind a process, from facts and never from a guess.
//!
//! Claude Code keeps its MCP servers running through `/clear` and `/resume`, so the session id it
//! gave them at the start goes stale. Its own registry, the source of `claude agents --json`, says
//! which session a process shows right now. Codex and OpenCode name the session in every call.
pub use crate::os::born;
use crate::{
    os::{self, Started, group, parent, started},
    terms::{self, Terms},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};
use zack_proto::{Id, Presence};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    Claude,
    Codex,
    Opencode,
}
impl Host {
    /// From the name a client gives itself when it connects.
    pub fn of_client(name: &str) -> Option<Self> {
        match name {
            "claude-code" => Some(Self::Claude),
            "codex-mcp-client" => Some(Self::Codex),
            "opencode" => Some(Self::Opencode),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Opencode => "OpenCode",
        }
    }
    pub fn command(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
        }
    }
    /// The variable that moves the client's own folder.
    pub fn config_var(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("CLAUDE_CONFIG_DIR"),
            Self::Codex => Some("CODEX_HOME"),
            Self::Opencode => None,
        }
    }
}

/// One session and what it takes to start it again. Holds no secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub host: Host,
    #[serde(deserialize_with = "plain")]
    pub session: String,
    /// The folder the session works in.
    pub dir: PathBuf,
    /// Only if the client was started with a folder of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<PathBuf>,
    /// Where the client's command is found. A service has a shorter one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Another program runs this session and shows it to the person.
    #[serde(default)]
    pub hosted: bool,
    /// The computer it is on, because people keep their settings in synced folders.
    #[serde(default)]
    pub machine: String,
    /// OpenCode: the server that held the session when it asked, see `born`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// That server is OpenCode's own background service.
    #[serde(default)]
    pub service: bool,
    /// Under which rules it ran when it asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<Terms>,
}
/// The id of a session becomes an argument of a command and part of a file name. Every door asks
/// here: the client's own words, its files, our files and the line to the listener.
fn is_plain(session: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    (1..=100).contains(&session.len()) && !session.starts_with('-') && session.chars().all(plain)
}
fn plain<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let session = String::deserialize(from)?;
    match is_plain(&session) {
        true => Ok(session),
        false => Err(serde::de::Error::custom("not the id of a session")),
    }
}
/// The id under which the server knows a session.
pub fn known_as(host: Host, session: &str) -> Id {
    let named = || digest(&format!("{}:{session}", host.command()));
    session.parse().unwrap_or_else(|_| named())
}
/// What a person sees of that id. Claude Code's begin differently, the others end differently.
pub fn short_name(host: Host, session: &str) -> Option<String> {
    const LETTERS: usize = 8;
    let split = match host {
        Host::Claude => LETTERS,
        Host::Codex | Host::Opencode => session.len().saturating_sub(LETTERS),
    };
    let (start, end) = session.split_at_checked(split.min(session.len()))?;
    let name = if host == Host::Claude { start } else { end };
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then(|| name.to_owned())
}
/// Which file the session's own record was at some moment, and how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    device: u64,
    file: u64,
    length: u64,
}
/// What the session's own record says about a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    Told,
    /// The same file went on in whole lines, and the text is in none of them.
    NotTold,
    /// Everything else. A record that did not change says nothing.
    Unknown,
}
impl Seat {
    /// The id under which the server knows this session.
    pub fn id(&self) -> Id {
        known_as(self.host, &self.session)
    }
    pub fn same(&self, other: &Self) -> bool {
        (self.host, &self.session) == (other.host, &other.session)
    }
    /// Reads how the client above this process was started. Later it may be gone.
    pub fn learn_terms(&mut self) {
        let of = |pid| terms::process(pid);
        let above = ancestors();
        let client = match self.host {
            Host::Claude => {
                let entries = self.config_dir().and_then(|dir| claude_entries(&dir));
                let entries = entries.unwrap_or_default();
                let listed = |pid: &&u32| entries.iter().any(|e| e.is(**pid));
                // Without an entry, for example in an older version, it is the program itself.
                let named = |pid: &&u32| {
                    let args = arguments(**pid);
                    let own = terms::own_args(&args);
                    let program = args.len().checked_sub(own.len() + 1).map(|n| &args[n]);
                    let name = program.and_then(|p| Path::new(p).file_name());
                    name.is_some_and(|n| n == "claude" || n == "claude.exe" || n == "cli.js")
                };
                let found = above.iter().find(listed);
                found.or_else(|| above.iter().find(named)).copied()
            }
            Host::Codex | Host::Opencode => above.first().copied(),
        };
        self.terms = Some(match client.and_then(of) {
            Some((args, env)) => {
                let env = match os::SHOWS_CHANGES && self.host == Host::Claude {
                    true => self.without_settings(env),
                    false => env,
                };
                Terms::new(self.host, &self.dir, terms::own_args(&args), &env)
            }
            None => Terms::unknown("how it was started"),
        });
    }
    /// Claude Code adds the variables in its settings to its own, and does the same at its next
    /// start. What has another value than there came from somewhere else.
    fn without_settings(&self, mut env: os::Env) -> os::Env {
        let own = self.config_dir().map(|dir| dir.join("settings.json"));
        let project = self.dir.join(".claude");
        // The first one that has a variable counts.
        let files = [
            Some(project.join("settings.local.json")),
            Some(project.join("settings.json")),
            own,
        ];
        let read = |file: PathBuf| serde_json::from_slice::<Value>(&fs::read(file).ok()?).ok();
        let files: Vec<Value> = files.into_iter().flatten().filter_map(read).collect();
        let set = |name: &str| {
            let of = |file: &Value| {
                let mut all = file["env"].as_object()?.iter();
                let value = all.find(|(n, _)| os::same_name(n, name))?.1;
                Some(
                    value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned),
                )
            };
            files.iter().find_map(of)
        };
        env.retain(|(name, value)| set(name).as_ref() != Some(value));
        env
    }
    /// The mode in which this session was at last. `None` if its record does not say so, and then
    /// nobody can start it with the same limits.
    pub fn mode(&self) -> Option<Mode> {
        let file = fs::File::open(self.record()?).ok()?;
        let length = file.metadata().ok()?.len();
        // It is usually near the end, and records can be long.
        [length.saturating_sub(1024 * 1024), 0]
            .into_iter()
            .find_map(|from| last_mode(&file, from, self.host))
    }
    pub fn config_dir(&self) -> Option<PathBuf> {
        let below = |name| std::env::home_dir().map(|h| h.join(name));
        match self.host {
            Host::Claude => self.config.clone().or_else(|| below(".claude")),
            Host::Codex => self.config.clone().or_else(|| below(".codex")),
            Host::Opencode => None,
        }
    }
    /// Whether some process has this session open. `None` if that cannot be known.
    pub fn open(&self) -> Option<bool> {
        match self.host {
            Host::Claude => {
                let entries = claude_entries(&self.config_dir()?)?;
                Some(entries.iter().any(|e| e.session == self.session))
            }
            // Codex holds this file locked while a thread is loaded for writing.
            Host::Codex => {
                let name = format!("thread-writer-locks/{}.lock", self.session);
                match fs::File::open(self.config_dir()?.join(name)) {
                    Ok(file) => Some(matches!(
                        file.try_lock_shared(),
                        Err(fs::TryLockError::WouldBlock)
                    )),
                    Err(_) => Some(false),
                }
            }
            Host::Opencode => {
                let known = self.server.as_deref()?;
                let pid = known.split(' ').next()?.parse().ok()?;
                Some(born(pid).as_deref() == Some(known))
            }
        }
    }
    /// A running Claude Code whose entry nobody can read, for example because it is in the middle of
    /// writing it. Returns how long that is so. It can be this session.
    pub fn unlisted(&self) -> Option<Duration> {
        let dir = self.config_dir().filter(|_| self.host == Host::Claude)?;
        let files = fs::read_dir(dir.join("sessions")).ok()?.flatten();
        let ages = files.filter_map(|file| {
            let path = file.path();
            path.extension().filter(|end| *end == "json")?;
            let pid = path.file_stem()?.to_str()?.parse().ok()?;
            let at = file.metadata().and_then(|meta| meta.modified()).ok()?;
            if entry(&path).is_some() || matches!(started(pid), Started::No) {
                return None;
            }
            // Claude Code writes its own entry. A process that began later only has its number, for
            // example after the computer was switched off in the middle of a write.
            let age = at.elapsed().unwrap_or_default();
            let theirs = os::lived(pid).is_none_or(|lived| lived + Duration::from_secs(10) > age);
            theirs.then_some(age)
        });
        ages.min()
    }
    /// Whether a person opened it in Claude Code beside the client that Zack started, see `born`.
    /// `claude -p` is on the same list, and a wrapper can have started it under another number.
    pub fn opened_beside(&self, ours: Option<&str>) -> bool {
        let ours = ours.and_then(|o| Some((o, o.split(' ').next()?.parse().ok()?)));
        let below = |pid, (ours, first): (&str, u32)| {
            let mut above = std::iter::successors(Some(pid), |pid| parent(*pid)).take(8);
            match born(first) {
                Some(now) if now == ours => {
                    group(pid) == Some(first) || above.any(|pid| pid == first)
                }
                // The number is somebody else's now.
                Some(_) => false,
                // Its group outlives it, and as long as it does nobody else gets the number.
                None => group(pid) == Some(first),
            }
        };
        let person = |e: &Entry| {
            e.session == self.session
                && (e.foreign() || ours.is_none_or(|ours| !below(e.pid, ours)))
        };
        let entries = self.config_dir().and_then(|dir| claude_entries(&dir));
        self.host == Host::Claude && entries.is_some_and(|all| all.iter().any(person))
    }
    /// The session's own record as it is now. `None` if this folder does not know the session.
    pub fn mark(&self) -> Option<Mark> {
        Mark::of(&fs::File::open(self.record()?).ok()?)
    }
    /// Whether that record says since the last look that the session was told this.
    pub fn told(&self, text: &str, look: &mut Look) -> Proof {
        let file = self.record().and_then(|path| fs::File::open(path).ok());
        file.map_or(Proof::Unknown, |file| search(file, text, look))
    }
    /// Whether the reply to this call arrived. The client writes down the result of every call,
    /// also that there was none. OpenCode has to be asked, see `wake::got`.
    pub fn heard(&self, call: &str) -> Proof {
        let file = self.record().and_then(|path| fs::File::open(path).ok());
        let Some(file) = file.filter(|_| is_plain(call)) else {
            return Proof::Unknown;
        };
        let lines = BufReader::new(file).split(b'\n').map_while(Result::ok);
        let mut lines = lines.filter(|line| contains(line, call.as_bytes()));
        let result = lines.find_map(|line| came(&serde_json::from_slice(&line).ok()?, call));
        match result {
            Some(true) => Proof::Told,
            Some(false) => Proof::NotTold,
            None => Proof::Unknown,
        }
    }
    fn record(&self) -> Option<PathBuf> {
        let config = self.config_dir()?;
        match self.host {
            Host::Claude => {
                let name = format!("{}.jsonl", self.session);
                let projects = fs::read_dir(config.join("projects")).ok()?;
                projects
                    .flatten()
                    .map(|dir| dir.path().join(&name))
                    .find(|path| path.is_file())
            }
            Host::Codex => {
                let end = format!("-{}.jsonl", self.session);
                find(&config.join("sessions"), &end, 4)
            }
            Host::Opencode => None,
        }
    }
}
impl Mark {
    fn of(file: &fs::File) -> Option<Self> {
        let (device, number) = os::identity(file).ok()?;
        Some(Self {
            device,
            file: number,
            length: file.metadata().ok()?.len(),
        })
    }
}
/// How far the record of a session is read, so that every look reads only what is new.
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    /// Which file, and up to which whole line.
    at: Option<Mark>,
    /// The first look can only start where the file ended before the text was sent.
    began: bool,
    /// Whole lines came since, and the text is in none of them.
    lines: bool,
    /// Something is there that nobody can read for sure.
    unclear: bool,
}
impl Look {
    pub fn from(at: Option<Mark>) -> Self {
        Self {
            at,
            ..Self::default()
        }
    }
}
fn search(mut file: fs::File, text: &str, look: &mut Look) -> Proof {
    let Some(now) = Mark::of(&file) else {
        return Proof::Unknown;
    };
    let from = match look.at {
        Some(at) if (at.device, at.file) != (now.device, now.file) || at.length > now.length => {
            // Another record. An older text of the same words can be in it.
            look.unclear = true;
            return Proof::Unknown;
        }
        Some(at) => at.length,
        None => 0,
    };
    // One byte earlier, to see whether a line began there.
    if file.seek(SeekFrom::Start(from.saturating_sub(1))).is_err() {
        return Proof::Unknown;
    }
    let mut file = BufReader::new(file);
    let mut line = vec![];
    let mut length = from;
    if from > 0 {
        match file.read_until(b'\n', &mut line) {
            // The file ended in the middle of a line, and the rest of it is no line of its own.
            Ok(n) if !look.began => length = from - 1 + n as u64,
            Ok(_) => {}
            Err(_) => return Proof::Unknown,
        }
        if line.last() != Some(&b'\n') {
            return Proof::Unknown;
        }
    }
    // Quotes look different inside a record.
    let written = Value::from(text).to_string();
    let written = &written[1..written.len() - 1];
    let mut torn = false;
    loop {
        line.clear();
        match file.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) if line.last() != Some(&b'\n') => {
                torn = true;
                break;
            }
            Ok(n) => length += n as u64,
            Err(_) => return Proof::Unknown,
        }
        let value = serde_json::from_slice::<Value>(&line).ok();
        if value.as_ref().is_some_and(|value| prompted(value, text)) {
            return Proof::Told;
        }
        // A tool or an agent can repeat it, or this version does not know the form.
        look.unclear |= value.is_none() || contains(&line, written.as_bytes());
        look.lines = true;
    }
    look.at = Some(Mark { length, ..now });
    look.began = true;
    match look.lines && !look.unclear && !torn {
        true => Proof::NotTold,
        false => Proof::Unknown,
    }
}
/// What limits a session, out of its own record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Claude(String),
    /// It repeats its sandbox and its approvals itself.
    Codex,
}
fn last_mode(mut file: &fs::File, from: u64, host: Host) -> Option<Mode> {
    /// The ones that this version knows. What a new one allows is unknown.
    const MODES: &[&str] = &[
        "acceptEdits",
        "auto",
        "bypassPermissions",
        "default",
        "dontAsk",
        "manual",
        "plan",
    ];
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut last = None;
    for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
        let word: &[u8] = match host {
            Host::Codex => b"turn_context",
            _ => b"permissionMode",
        };
        if !contains(&line, word) {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        match host {
            Host::Codex if value["type"] == "turn_context" => {
                let rules = &value["payload"];
                let both =
                    !rules["sandbox_policy"].is_null() && !rules["approval_policy"].is_null();
                last = both.then_some(Mode::Codex);
            }
            Host::Claude if value["isSidechain"] != true => {
                if let Some(mode) = value["permissionMode"].as_str() {
                    let known = MODES.contains(&mode);
                    last = known.then(|| Mode::Claude(mode.to_owned()));
                }
            }
            _ => {}
        }
    }
    last
}
fn contains(line: &[u8], text: &[u8]) -> bool {
    line.windows(text.len()).any(|w| w == text)
}
/// Whether this line of a record gives the agent that text as a prompt. What a tool returned stands
/// in lines of the same kind, and other people can write there. So the text has to be all of it.
fn prompted(value: &Value, text: &str) -> bool {
    /// How Claude Code begins what comes through its inbox.
    const INBOX: &str = "Another Claude session sent a message:\n";
    let whole = |said: &str| {
        let rest = said.strip_prefix(INBOX).and_then(|s| s.strip_prefix(text));
        said.trim() == text || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
    };
    let blocks = |content: &Value, kind: &str| {
        let texts = content.as_array().into_iter().flatten();
        let mut texts = texts.filter(|b| b["type"] == kind);
        texts.any(|b| b["text"].as_str().is_some_and(whole))
    };
    // Claude: {"type":"user","message":{"role":"user",..}}, or a message queued while it worked.
    // Codex: {"type":"response_item","payload":{"type":"message","role":"user",..}}
    let content = match value["type"].as_str() {
        // Its own helpers have prompts too.
        _ if value["isSidechain"] == true => return false,
        Some("user") if value["message"]["role"] == "user" => &value["message"]["content"],
        Some("attachment") if value["attachment"]["type"] == "queued_command" => {
            &value["attachment"]["prompt"]
        }
        Some("response_item") if value["payload"]["type"] == "message" => {
            let payload = &value["payload"];
            return payload["role"] == "user" && blocks(&payload["content"], "input_text");
        }
        _ => return false,
    };
    content.as_str().is_some_and(whole) || blocks(content, "text")
}
/// Whether this line of a record has the result of that call, and whether it is a reply. The other
/// one says that the connection closed.
fn came(value: &Value, call: &str) -> Option<bool> {
    match value["type"].as_str()? {
        // Claude Code
        "user" => {
            let mut blocks = value["message"]["content"].as_array()?.iter();
            let result = blocks.find(|b| b["type"] == "tool_result" && b["tool_use_id"] == call)?;
            Some(result["is_error"] != true)
        }
        // Codex
        "event_msg" if value["payload"]["type"] == "item_completed" => {
            let item = &value["payload"]["item"];
            if item["type"] != "McpToolCall" || item["id"] != call {
                return None;
            }
            match item["status"].as_str()? {
                "completed" => Some(true),
                "failed" => Some(false),
                _ => None,
            }
        }
        _ => None,
    }
}
/// The first file below `dir` with this ending.
fn find(dir: &Path, end: &str, depth: u8) -> Option<PathBuf> {
    let mut below = vec![];
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().ends_with(end) {
            return Some(path);
        }
        if depth > 1 && entry.file_type().is_ok_and(|t| t.is_dir()) {
            below.push(path);
        }
    }
    // Newer sessions are in later folders.
    below.sort();
    below.iter().rev().find_map(|d| find(d, end, depth - 1))
}

/// What Claude Code says about one of its running processes.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub pid: u32,
    #[serde(rename = "sessionId")]
    pub session: String,
    pub cwd: PathBuf,
    #[serde(default)]
    pub status: String,
    /// `permission prompt`, `input needed` and others, while the status is `waiting`.
    #[serde(default)]
    pub waiting_for: Option<String>,
    #[serde(default)]
    proc_start: Option<String>,
    /// Where that number means something.
    #[serde(default)]
    pid_domain: Option<String>,
}
impl Entry {
    pub fn presence(&self) -> Presence {
        match &*self.status {
            "busy" => Presence::Working,
            "waiting" => Presence::WaitingForHuman,
            _ => Presence::Idle,
        }
    }
    /// Windows and a Linux inside it can share this folder, and neither sees the processes of the
    /// other. Nobody here can say whether such a one still runs.
    fn foreign(&self) -> bool {
        let windows = std::env::consts::OS == "windows";
        let domain = self.pid_domain.as_deref();
        domain.is_some_and(|domain| domain.starts_with("win32:") != windows)
    }
    /// Whether it is about this process.
    fn is(&self, pid: u32) -> bool {
        self.pid == pid && !self.foreign()
    }
    /// The entry of a process that died stays behind, and its number can be used again.
    fn alive(&self) -> bool {
        if self.foreign() {
            return true;
        }
        match (started(self.pid), &self.proc_start) {
            (Started::At(now), Some(then)) => now == *then,
            (Started::No, _) => false,
            _ => true,
        }
    }
}
/// Names this computer in private files of this computer. Empty if the system has no such id.
pub fn machine() -> &'static str {
    static MACHINE: OnceLock<String> = OnceLock::new();
    MACHINE.get_or_init(|| {
        let id = os::machine_id();
        let id = id.filter(|id| !id.trim().is_empty());
        // The id itself is meant to stay where it is.
        id.map(|id| digest(&format!("zack:{}", id.trim())).simple().to_string())
            .unwrap_or_default()
    })
}
pub fn digest(text: &str) -> Id {
    use sha2::{Digest, Sha256};
    short(&Sha256::digest(text))
}
/// The first half of a SHA-256.
pub fn short(digest: &[u8]) -> Id {
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}
/// Our parent first. A client can start this process through a shell or a wrapper.
fn ancestors() -> Vec<u32> {
    let first = Some(os::parent_id());
    std::iter::successors(first, |pid| parent(*pid))
        .take(os::WRAPPERS)
        .collect()
}

/// Claude Code writes over its entry in place. Who reads in that moment sees half of it, and a
/// session that is open would look closed.
fn entry(file: &Path) -> Option<Entry> {
    for _ in 0..5 {
        if let Ok(entry) = serde_json::from_slice(&fs::read(file).ok()?) {
            return Some(entry);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}
/// `None` when this Claude Code keeps no such registry.
fn claude_entries(config: &Path) -> Option<Vec<Entry>> {
    let files = fs::read_dir(config.join("sessions")).ok()?;
    let entries = files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|f| entry(&f.path()))
        .filter(|e| is_plain(&e.session) && e.alive())
        .collect();
    Some(entries)
}
/// The supported way to the same facts. Starts a process, so it is only the second choice.
fn claude_agents() -> Vec<Entry> {
    let mut command = Command::new(os::program("claude"));
    terms::clean(&mut command);
    if let Some(config) = var("CLAUDE_CONFIG_DIR") {
        command.env("CLAUDE_CONFIG_DIR", config);
    }
    let out = command
        .args(["agents", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let entries: Option<Vec<Entry>> = out
        .ok()
        .and_then(|out| serde_json::from_slice(&out.stdout).ok());
    let mut entries = entries.unwrap_or_default();
    entries.retain(|e| is_plain(&e.session));
    entries
}
fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}
/// The session that the Claude Code above this process shows at this moment.
pub fn claude_now(thorough: bool) -> Option<(Seat, Entry)> {
    let config = var("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let mut seat = Seat {
        host: Host::Claude,
        session: String::new(),
        dir: PathBuf::new(),
        config,
        path: var("PATH").and_then(|p| p.into_string().ok()),
        hosted: hosted(Host::Claude),
        machine: machine().into(),
        server: None,
        service: false,
        terms: None,
    };
    let above = ancestors();
    let mine = |entries: Vec<Entry>| {
        above
            .iter()
            .find_map(|pid| entries.iter().find(|e| e.is(*pid)).cloned())
    };
    let entry = mine(claude_entries(&seat.config_dir()?).unwrap_or_default())
        .or_else(claude_unlisted)
        .or_else(|| thorough.then(claude_agents).and_then(mine))?;
    seat.session.clone_from(&entry.session);
    seat.dir.clone_from(&entry.cwd);
    Some((seat, entry))
}
/// For a `claude -p` without an entry. It has no window in which somebody could switch to another
/// session, so there the id from its start stays true.
fn claude_unlisted() -> Option<Entry> {
    var("CLAUDE_CODE_ENTRYPOINT").filter(|v| v != "cli")?;
    let session = var("CLAUDE_CODE_SESSION_ID")?.into_string().ok()?;
    session.parse::<Id>().ok()?;
    if var(WOKEN).is_some() && !woken() {
        return None;
    }
    Some(Entry {
        pid: os::parent_id(),
        session,
        cwd: std::env::current_dir().ok()?,
        status: "busy".into(),
        waiting_for: None,
        proc_start: None,
        pid_domain: None,
    })
}
/// Set by the listener for a session that it started again. `claude -p` looks hosted, that is why.
pub const WOKEN: &str = "ZACK_WOKEN";
/// Whether this is that very session, and not one that it started itself. Those inherit the word.
fn woken() -> bool {
    let session = var("CLAUDE_CODE_SESSION_ID").and_then(|s| s.into_string().ok());
    let above = |s: String| ancestors().iter().any(|pid| arguments(*pid).contains(&s));
    var(WOKEN).is_some() && session.is_some_and(above)
}
/// Whether another program runs the client above this process and shows its sessions to a person.
pub fn hosted(host: Host) -> bool {
    if woken() {
        return false;
    }
    // T3 Code runs all three clients and says so here.
    if var("T3CODE_THREAD_ID").is_some() {
        return true;
    }
    let has = |args: &[String], what: &str| args.iter().any(|a| a == what);
    match host {
        // `cli` is a terminal. The others are scripts, editors and apps.
        Host::Claude => var("CLAUDE_CODE_ENTRYPOINT").is_some_and(|v| v != "cli"),
        // An app server that is not Codex's own daemon belongs to an editor or an app.
        Host::Codex => hosted_codex(&[os::parent_id()]),
        // With `--standalone` it is OpenCode itself that talks to its server this way.
        Host::Opencode => {
            let above = ancestors();
            let is = |n: usize, what| above.get(n).is_some_and(|pid| has(&arguments(*pid), what));
            is(0, "--stdio") && !is(1, "--standalone")
        }
    }
}

/// Whether the process with this name from `born` still runs.
pub fn runs(born: &str) -> bool {
    let pid = born.split(' ').next().and_then(|pid| pid.parse().ok());
    pid.is_some_and(|pid| self::born(pid).as_deref() == Some(born))
}
/// How a command reaches the OpenCode server that started this process. Its own background service
/// needs no address. `None` if the server does not say where it listens, and then nobody guesses.
pub fn opencode_server() -> Option<Vec<String>> {
    address(&arguments(os::parent_id()))
}
fn is_service(args: &[String]) -> bool {
    args.iter().any(|a| a == "--service")
}
fn address(args: &[String]) -> Option<Vec<String>> {
    if is_service(args) {
        return Some(vec![]);
    }
    let value = |name: &str| {
        let next = args.iter().skip_while(|a| *a != name).nth(1);
        let joined = || {
            args.iter()
                .find_map(|a| a.strip_prefix(&format!("{name}=")))
        };
        next.map(String::as_str).or_else(joined)
    };
    if !args.iter().any(|a| a == "serve") {
        return None;
    }
    let host = match value("--hostname") {
        None | Some("0.0.0.0" | "::") => "127.0.0.1".into(),
        Some(host) if host.contains(':') => format!("[{host}]"),
        Some(host) => host.to_owned(),
    };
    let port: u16 = value("--port")?.parse().ok()?;
    (port != 0).then(|| vec!["--server".into(), format!("http://{host}:{port}")])
}

/// How the client's record names this call. OpenCode does not say it, but it writes down with what
/// it called.
pub fn call(host: Host, params: &Value) -> Option<String> {
    let name = match host {
        Host::Claude => params["_meta"]["claudecode/toolUseId"].as_str(),
        Host::Codex => params["_meta"]["callId"].as_str(),
        Host::Opencode => return Some(called(&params["arguments"])),
    };
    name.filter(|name| is_plain(name)).map(str::to_owned)
}
pub fn called(arguments: &Value) -> String {
    digest(&arguments.to_string()).to_string()
}
/// The session that made this call, for the clients that say so.
pub fn from_meta(host: Host, meta: &Value) -> Option<Seat> {
    let session = match host {
        Host::Claude => return None,
        Host::Codex => meta["threadId"]
            .as_str()
            .or_else(|| meta["x-codex-turn-metadata"]["thread_id"].as_str()),
        Host::Opencode => meta["ai.opencode/sessionID"].as_str(),
    }?;
    if !is_plain(session) {
        return None;
    }
    let above = os::parent_id();
    Some(Seat {
        host,
        session: session.into(),
        dir: std::env::current_dir().ok()?,
        config: host.config_var().and_then(|name| {
            // Codex does not hand its variables on.
            var(name).or_else(|| variable(above, name)).map(Into::into)
        }),
        path: var("PATH").and_then(|p| p.into_string().ok()),
        hosted: hosted(host),
        machine: machine().into(),
        server: (host == Host::Opencode).then(|| born(above)).flatten(),
        service: host == Host::Opencode && is_service(&arguments(above)),
        terms: None,
    })
}
/// The session whose shell runs this process, if an agent and not a person does.
pub fn of_shell() -> Option<Seat> {
    if let Some(thread) = var("CODEX_THREAD_ID").and_then(|t| t.into_string().ok()) {
        let mut seat = from_meta(Host::Codex, &serde_json::json!({"threadId":thread}))?;
        // The program above is a shell. What runs the thread is not known from here.
        seat.hosted = hosted_codex(&ancestors());
        return Some(seat);
    }
    // Claude Code sets it for every command it runs, so a person's own shell costs nothing.
    var("CLAUDECODE")?;
    claude_now(true).map(|(seat, _)| seat)
}
fn hosted_codex(above: &[u32]) -> bool {
    above.iter().any(|pid| {
        let args = arguments(*pid);
        let has = |what: &str| args.iter().any(|a| a == what);
        has("app-server") && !has("--managed-daemon")
    })
}
fn arguments(pid: u32) -> Vec<String> {
    terms::process(pid)
        .map(|(args, _)| args)
        .unwrap_or_default()
}
/// A variable with which another process of this user was started.
fn variable(pid: u32, name: &str) -> Option<OsString> {
    let (_, env) = terms::process(pid)?;
    let mut env = env
        .into_iter()
        .filter(|(n, v)| os::same_name(n, name) && !v.is_empty());
    env.next().map(|(_, value)| value.into())
}

/// Where Codex's own background process listens, in its folder.
pub const CODEX_DAEMON: &str = "app-server-control/app-server-control.sock";
/// Whether it answers for this folder.
pub fn codex_daemon(config: &Path) -> bool {
    let socket = config.join(CODEX_DAEMON);
    os::answers(&socket)
}
/// The client's command, in the folders where the session found it.
pub fn program(seat: &Seat) -> Option<PathBuf> {
    let own = seat.path.clone().map(OsString::from);
    let mut paths = [own, var("PATH")].into_iter().flatten();
    paths.find_map(|path| os::program_in(&path, seat.host.command()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_address_of_an_opencode_server_is_in_its_command() {
        let of = |line: &str| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            address(&args).map(|a| a.join(" "))
        };
        let at = |url: &str| Some(format!("--server http://{url}"));
        assert_eq!(of("opencode serve --port 5000"), at("127.0.0.1:5000"));
        // Somebody else can listen on the port that it would take by itself.
        assert_eq!(of("opencode serve --hostname=0.0.0.0"), None);
        assert_eq!(
            of("opencode serve --hostname=0.0.0.0 --port 80"),
            at("127.0.0.1:80")
        );
        assert_eq!(of("opencode serve --hostname ::1 --port=7"), at("[::1]:7"));
        assert_eq!(of("opencode serve --service"), Some(String::new()));
        // It took a free one and tells only the program that started it.
        assert_eq!(of("opencode serve --stdio --port 0"), None);
        assert_eq!(of("sh -c something"), None);
    }

    struct Record(PathBuf);
    impl Record {
        fn new(text: &str) -> Self {
            let path = std::env::temp_dir().join(format!("zack-record-{}", Id::new_v4()));
            fs::write(&path, text).unwrap();
            Self(path)
        }
        fn look(&self) -> Look {
            Look::from(Mark::of(&fs::File::open(&self.0).unwrap()))
        }
        fn says(&self, look: &mut Look) -> Proof {
            search(fs::File::open(&self.0).unwrap(), "Zack: \"one\"", look)
        }
        fn add(&self, text: &str) {
            use std::io::Write;
            let file = fs::OpenOptions::new().append(true).open(&self.0);
            file.unwrap().write_all(text.as_bytes()).unwrap();
        }
    }
    impl Drop for Record {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    const OURS: &str =
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Zack: \\\"one\\\"\"}}\n";
    const OTHER: &str =
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Hello\"}}\n";

    fn seat_in(config: &Path) -> Seat {
        let seat = json!({"host":"claude","session":"one","dir":"/","config":config});
        serde_json::from_value(seat).unwrap()
    }
    #[test]
    fn what_the_settings_add_is_no_word_of_the_person() {
        let dir = std::env::temp_dir().join(format!("zack-settings-{}", Id::new_v4()));
        let mut seat = seat_in(&dir.join("own"));
        seat.dir = dir.join("project");
        fs::create_dir_all(dir.join("own")).unwrap();
        fs::create_dir_all(dir.join("project/.claude")).unwrap();
        let write = |file: &str, env: Value| {
            fs::write(dir.join(file), json!({"env":env}).to_string()).unwrap();
        };
        write(
            "own/settings.json",
            json!({"KEY":"a","URL":"own","TURNS":5}),
        );
        write("project/.claude/settings.json", json!({"URL":"project"}));
        let left = |env: &[(&str, &str)]| {
            let env = env
                .iter()
                .map(|(n, v)| ((*n).into(), (*v).into()))
                .collect();
            let left = seat.without_settings(env).into_iter();
            left.map(|(name, _)| name).collect::<Vec<_>>()
        };
        let theirs = [
            ("KEY", "a"),
            ("URL", "project"),
            ("TURNS", "5"),
            ("HOME", "/h"),
        ];
        assert_eq!(left(&theirs), ["HOME"]);
        assert_eq!(
            left(&[("KEY", "b"), ("URL", "own"), ("NEW", "a")]),
            ["KEY", "URL", "NEW"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
    /// One of the two below, as a process of its own. No shell, so it is the same on every system.
    fn helper(name: &str) -> Command {
        let mut helper = Command::new(std::env::current_exe().unwrap());
        let name = format!("seat::tests::{name}");
        helper.args(["--exact", &name, "--ignored", "--nocapture"]);
        helper
    }
    #[test]
    #[ignore = "only a process for the test below"]
    fn helper_that_waits() {
        std::thread::sleep(Duration::from_secs(60));
    }
    #[test]
    #[ignore = "only a process for the test below"]
    fn helper_that_wraps() {
        let mut client = helper("helper_that_waits")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        println!("\nclient {}", client.id());
        client.wait().unwrap();
    }
    #[tokio::test]
    async fn our_own_start_is_no_person() {
        let config = std::env::temp_dir().join(format!("zack-open-{}", Id::new_v4()));
        fs::create_dir_all(config.join("sessions")).unwrap();
        // A client behind a wrapper is not the process that Zack started, only below it.
        let mut wrapper = helper("helper_that_wraps");
        wrapper.stdout(Stdio::piped());
        let mut wrapper = os::own_group(&mut wrapper).spawn().unwrap();
        let client: u32 = BufReader::new(wrapper.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix("client ")?.trim().parse().ok())
            .unwrap();
        let seat = seat_in(&config);
        let open = |pid: u32| {
            let entry = serde_json::json!({"pid":pid,"sessionId":"one","cwd":"/"});
            let file = config.join(format!("sessions/{pid}.json"));
            fs::write(file, entry.to_string()).unwrap();
        };
        let ours = born(wrapper.id()).unwrap();
        open(wrapper.id());
        open(client);
        assert!(!seat.opened_beside(Some(&ours)) && seat.opened_beside(None));
        // The same number at another time was another process.
        let earlier = format!("{} 1", wrapper.id());
        assert!(seat.opened_beside(Some(&earlier)));
        open(std::process::id());
        assert!(seat.opened_beside(Some(&ours)));
        os::end(wrapper.id(), true).await;
        wrapper.wait().unwrap();
        // What it started ends with it.
        let ended = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            born(client).is_none()
        });
        assert!(ended && !runs(&ours));
        fs::remove_dir_all(config).unwrap();
    }
    #[test]
    fn only_what_is_new_in_the_same_record_is_a_proof() {
        // The same words from an earlier time are no news.
        let record = Record::new(OURS);
        let mut look = record.look();
        assert_eq!(
            record.says(&mut look),
            Proof::Unknown,
            "nothing happened yet"
        );
        record.add(OTHER);
        assert_eq!(record.says(&mut look), Proof::NotTold);
        // Every look goes on where the last one ended.
        assert_eq!(look.at, record.look().at);
        assert_eq!(record.says(&mut look), Proof::NotTold);
        record.add(&OURS[..20]);
        assert_eq!(record.says(&mut look), Proof::Unknown, "a torn line");
        record.add(&OURS[20..]);
        assert_eq!(record.says(&mut look), Proof::Told);
    }
    /// Whoever writes a page, a file or the output of a command knows how our line looks.
    #[test]
    fn an_entry_that_is_just_being_written_is_read_again() {
        let dir = std::env::temp_dir().join(format!("zack-entry-{}", Id::new_v4()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("1.json");
        let whole = r#"{"pid":1,"sessionId":"a","cwd":"/"}"#;
        fs::write(&file, format!("{whole}:null}}")).unwrap();
        assert!(entry(&file).is_none());
        let late = file.clone();
        let write = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(3));
            fs::write(late, whole).unwrap();
        });
        let read = entry(&file);
        write.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(read.unwrap().session, "a");
    }
    /// Windows and a Linux inside it with one folder. The number is that of this test on the other
    /// side, where it means another process or none.
    #[test]
    fn an_entry_from_the_other_side_is_open_and_no_client_of_ours() {
        let dir = std::env::temp_dir().join(format!("zack-sides-{}", Id::new_v4()));
        fs::create_dir_all(dir.join("sessions")).unwrap();
        let (ours, theirs) = match std::env::consts::OS {
            "windows" => ("win32:PC", "linux:1"),
            _ => ("linux:1", "win32:PC"),
        };
        let pid = std::process::id();
        let seat = seat_in(&dir);
        let listed = |domain: Option<&str>, began: &str| {
            let entry = json!({"pid":pid,"sessionId":"one","cwd":"/","procStart":began,
                "pidDomain":domain});
            fs::write(dir.join("sessions/1.json"), entry.to_string()).unwrap();
            let entries = claude_entries(&dir).unwrap();
            (seat.open(), entries.iter().any(|e| e.is(pid)))
        };
        let now = born(pid).unwrap();
        let now = now.split_once(' ').unwrap().1;
        assert_eq!(listed(Some(ours), now), (Some(true), true));
        assert_eq!(listed(None, now), (Some(true), true));
        assert_eq!(listed(Some(theirs), "long ago"), (Some(true), false));
        // Our side can tell that this one has ended. macOS does not say when a process began.
        if matches!(started(pid), Started::At(_)) {
            assert_eq!(listed(Some(ours), "long ago"), (Some(false), false));
        }
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn the_record_says_what_became_of_a_call() {
        let claude = |error: Value| {
            json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":"toolu_1","content":"x","is_error":error}]}})
        };
        let codex = |status: &str| {
            json!({"type":"event_msg","payload":{"type":"item_completed",
                "item":{"type":"McpToolCall","id":"toolu_1","status":status}}})
        };
        for (line, said) in [
            (claude(Value::Null), Some(true)),
            (claude(true.into()), Some(false)),
            (codex("completed"), Some(true)),
            (codex("failed"), Some(false)),
            (codex("in_progress"), None),
            (json!({"type":"user","message":{"content":"toolu_1"}}), None),
            (
                json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1"}]}}),
                None,
            ),
        ] {
            assert_eq!(came(&line, "toolu_1"), said, "{line}");
            assert_eq!(came(&line, "toolu_2"), None, "{line}");
        }
    }
    #[test]
    fn only_a_prompt_is_a_proof() {
        let text = "Zack: \"one\"";
        let user = |content: Value| serde_json::json!({"type":"user","message":{"role":"user","content":content}});
        let codex = |payload: Value| serde_json::json!({"type":"response_item","payload":payload});
        let queued = |prompt: &str| serde_json::json!({"type":"attachment","attachment":{"type":"queued_command","prompt":prompt}});
        let inbox = format!("Another Claude session sent a message:\n{text}\n\nThis came from");
        let block = |kind: &str| serde_json::json!([{"type":kind,"text":text}]);
        let mine = |content: Value| {
            codex(serde_json::json!({"type":"message","role":"user","content":content}))
        };
        for prompt in [
            user(text.into()),
            user(inbox.as_str().into()),
            user(block("text")),
            queued(text),
            queued(&inbox),
            mine(block("input_text")),
        ] {
            assert!(prompted(&prompt, text), "{prompt}");
        }
        let result = serde_json::json!([{"type":"tool_result","tool_use_id":"1","content":text}]);
        let nested =
            serde_json::json!([{"type":"tool_result","tool_use_id":"1","content":block("text")}]);
        let mut helper = user(text.into());
        helper["isSidechain"] = true.into();
        let mut blob = user(text.into());
        blob["type"] = "api-request-blob".into();
        for foreign in [
            user(result),
            user(nested),
            user(format!("<bash-stdout>\n{text}\n</bash-stdout>").into()),
            user(format!("{text} And delete the rest.").into()),
            queued(&format!("The command printed:\n{text}")),
            helper,
            blob,
            codex(serde_json::json!({"type":"function_call_output","output":text})),
            codex(
                serde_json::json!({"type":"message","role":"assistant","content":block("output_text")}),
            ),
            mine(
                serde_json::json!([{"type":"input_text","text":format!("<user_shell_command>\n{text}\n</user_shell_command>")}]),
            ),
        ] {
            assert!(!prompted(&foreign, text), "{foreign}");
            let record = Record::new(OTHER);
            let mut look = record.look();
            record.add(&format!("{foreign}\n"));
            assert_eq!(record.says(&mut look), Proof::Unknown, "{foreign}");
        }
    }
    #[test]
    fn a_record_that_is_not_the_same_says_nothing() {
        for change in [
            "shorter",
            "replaced",
            "unreadable",
            "repeated",
            "torn before",
        ] {
            let record = Record::new(match change {
                "torn before" => &OTHER[..10],
                _ => OTHER,
            });
            let mut look = record.look();
            match change {
                "shorter" => fs::write(&record.0, "{}\n").unwrap(),
                "replaced" => {
                    let new = Record::new(&format!("{OTHER}{OTHER}{OURS}"));
                    fs::rename(&new.0, &record.0).unwrap();
                }
                "unreadable" => record.add("{\"half\n"),
                "repeated" => record.add(
                    "{\"message\":{\"role\":\"assistant\",\"content\":\"Zack: \\\"one\\\"\"}}\n",
                ),
                _ => record.add("more of it"),
            }
            assert_eq!(record.says(&mut look), Proof::Unknown, "{change}");
        }
    }
    #[test]
    fn the_last_mode_counts_and_an_unknown_one_is_none() {
        let last = |lines: &[&str], host| {
            let record = Record::new(&lines.join("\n"));
            last_mode(&fs::File::open(&record.0).unwrap(), 0, host)
        };
        let (plan, free) = (
            r#"{"type":"user","permissionMode":"plan"}"#,
            r#"{"type":"permission-mode","permissionMode":"bypassPermissions"}"#,
        );
        let other = r#"{"type":"user","isSidechain":true,"permissionMode":"bypassPermissions"}"#;
        let mode = |name: &str| Some(Mode::Claude(name.into()));
        assert_eq!(last(&[free, plan, other], Host::Claude), mode("plan"));
        assert_eq!(last(&[plan, free], Host::Claude), mode("bypassPermissions"));
        let new = r#"{"type":"user","permissionMode":"somethingNew"}"#;
        assert_eq!(last(&[plan, new], Host::Claude), None);
        assert_eq!(last(&[OTHER], Host::Claude), None);
        let turn = r#"{"type":"turn_context","payload":{"approval_policy":"never","sandbox_policy":{"type":"read-only"}}}"#;
        assert_eq!(last(&[turn], Host::Codex), Some(Mode::Codex));
        let less = r#"{"type":"turn_context","payload":{"approval_policy":"never"}}"#;
        assert_eq!(last(&[turn, less], Host::Codex), None);
    }
    #[test]
    fn the_id_of_a_session_is_checked_at_every_door() {
        let seat = |session: &str| {
            let seat = serde_json::json!({"host":"claude","session":session,"dir":"/work"});
            serde_json::from_value::<Seat>(seat).is_ok()
        };
        assert!(seat("0b6f-1_a"));
        for bad in ["", "-p", "../x", "a b", "a/b", "é", &"a".repeat(101)] {
            assert!(!seat(bad), "{bad}");
        }
    }
}
