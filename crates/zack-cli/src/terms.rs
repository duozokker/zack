//! Under which rules a session runs, so that it goes on under the same ones or not at all.
//!
//! A person starts a client with limits: a read-only mode, tools that are off, a settings file.
//! They are in the arguments and the environment of that process and nowhere else. This keeps them
//! with the question. Whatever this version does not know, and whatever changed since, means that
//! nothing is started and the card asks a person to open the session.
use crate::{
    error::{Error, Result},
    seat::{self, Host, Mode, Seat},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};
use zack_proto::Id;

/// What a program that Zack starts gets to know. A list of what it may have, because a list of what
/// to take away would miss the next token that somebody invents.
const HANDED_ON: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "TERM",
    "TMPDIR",
    "TZ",
    "SSH_AUTH_SOCK",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];
pub fn clean(command: &mut Command) -> &mut Command {
    command.env_clear();
    command.envs(std::env::vars_os().filter(|(name, _)| {
        name.to_str().is_some_and(|name| {
            HANDED_ON.contains(&name) || name.starts_with("LC_") || name.starts_with("XDG_")
        })
    }))
}

/// The client's own command as the session knew it. It gets what `clean` allows, its own folders,
/// and nothing else. This one is for questions to the client. Whatever makes a session work comes
/// from `Allowed`.
pub fn client_command(seat: &Seat) -> Result<tokio::process::Command> {
    client(seat, None)
}
/// `gate` is a line of shell that runs before it.
fn client(seat: &Seat, gate: Option<&str>) -> Result<tokio::process::Command> {
    let program: PathBuf = seat::program(seat).ok_or_else(|| {
        Error::invalid(format!("the command {} was not found", seat.host.command()))
    })?;
    let mut command = match gate {
        None => Command::new(program),
        Some(gate) => {
            let mut shell = Command::new("/bin/sh");
            shell.args(["-c", gate, "zack"]).arg(program);
            shell
        }
    };
    clean(&mut command).current_dir(&seat.dir);
    if let Some(terms) = &seat.terms {
        terms.apply(&mut command);
    }
    if let Some(path) = &seat.path {
        command.env("PATH", path);
    }
    if let (Some(name), Some(config)) = (seat.host.config_var(), &seat.config) {
        command.env(name, config);
    }
    command.env(seat::WOKEN, "1");
    Ok(command.into())
}
/// The only door through which a session starts or goes on without its person. Nobody gets one
/// without a look at the limits that the session had, whatever the way is.
pub struct Allowed {
    seat: Seat,
    args: Vec<String>,
}
impl Allowed {
    /// The error says why nobody can start it without a person.
    pub async fn of(seat: &Seat) -> Result<Self, String> {
        let terms = seat.terms.as_ref().ok_or("nobody noted how it ran")?;
        if let Some(trouble) = terms.trouble() {
            return Err(trouble);
        }
        if seat.host == Host::Codex {
            codex_daemon(seat).await?;
        }
        let args = match seat.host {
            // The session itself keeps its agent and its model.
            Host::Opencode => vec![],
            Host::Claude | Host::Codex => {
                let read = seat.clone();
                let mode = tokio::task::spawn_blocking(move || read.mode()).await;
                let mode = mode.ok().flatten();
                match mode.ok_or("its record does not say in which mode it was")? {
                    Mode::Codex => vec![],
                    Mode::Claude(mode) => ["--permission-mode".to_owned(), mode]
                        .into_iter()
                        .chain(terms.args.iter().cloned())
                        .collect(),
                }
            }
        };
        let seat = seat.clone();
        Ok(Self { seat, args })
    }
    /// What the client is told about the limits.
    pub fn args(&self) -> &[String] {
        &self.args
    }
    pub fn command(&self, gate: Option<&str>) -> Result<tokio::process::Command> {
        client(&self.seat, gate)
    }
}
/// Codex's background process, if there is one, takes the session over with its own settings. They
/// are in its arguments, and it can be another one than at the time of the question.
async fn codex_daemon(seat: &Seat) -> Result<(), String> {
    let socket = seat.config_dir().map(|dir| dir.join(seat::CODEX_DAEMON));
    let Some(Ok(daemon)) = tokio::net::UnixStream::connect(socket.unwrap_or_default())
        .await
        .map(|line| line.peer_cred())
        .ok()
    else {
        return Ok(());
    };
    let pid = daemon.pid().and_then(|pid| u32::try_from(pid).ok());
    let (args, _) = pid
        .and_then(process)
        .ok_or("Codex's background process is unknown")?;
    let mut now = Terms::default();
    now.flags(&seat.dir, own_args(&args), codex_flag);
    now.trouble().map_or(Ok(()), Err)
}

/// How the client of a session was started. Holds no secret: of what looks like one only the name
/// is kept, as something unknown.
///
/// The settings files that a client reads on its own are not compared: they are what the person
/// wants now, and count just the same when they open the session themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terms {
    args: Vec<String>,
    env: BTreeMap<String, String>,
    /// Files with rules, and what they were at that moment.
    files: Vec<(PathBuf, Option<Id>)>,
    unknown: Vec<String>,
}
impl Terms {
    /// `args` without the program itself.
    pub fn new(host: Host, dir: &Path, args: &[String], env: &[(String, String)]) -> Self {
        let mut terms = Self::default();
        // Where the client finds its own files.
        for (name, value) in env {
            if name == "HOME" || name.starts_with("XDG_") {
                terms.env.insert(name.clone(), value.clone());
            }
        }
        if !terms.env.contains_key("HOME") {
            terms.unknown.push("its environment".into());
        }
        match host {
            Host::Claude => {
                terms.flags(dir, args, claude_flag);
                terms.claude_env(env);
            }
            Host::Codex => {
                terms.flags(dir, args, codex_flag);
                terms.codex_env(env);
            }
            Host::Opencode => {
                terms.flags(dir, args, opencode_flag);
                terms.opencode(dir, env);
            }
        }
        terms
    }
    pub fn unknown(what: &str) -> Self {
        Self {
            unknown: vec![what.into()],
            ..Self::default()
        }
    }
    /// Why a session cannot go on under these rules without a person.
    pub fn trouble(&self) -> Option<String> {
        if let Some(name) = self.unknown.first() {
            return Some(format!("Zack does not know how to repeat {name}"));
        }
        let changed = |(path, was): &&(PathBuf, Option<Id>)| digest(path) != *was;
        let changed = self.files.iter().find(changed);
        changed.map(|(path, _)| format!("{} changed since", path.display()))
    }
    /// The same places for the client's files as before, also where it had none.
    fn apply(&self, command: &mut Command) {
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(|n| n.starts_with("XDG_")) {
                command.env_remove(name);
            }
        }
        command.envs(&self.env);
    }

    /// Only what `known` names is harmless or can be repeated. Everything else is unknown.
    fn flags(&mut self, dir: &Path, args: &[String], known: fn(&str) -> Option<Flag>) {
        let mut args = args.iter().peekable();
        while let Some(arg) = args.next() {
            if arg == "--" {
                return;
            }
            if !arg.starts_with('-') {
                // What the person said first.
                continue;
            }
            let (name, joined) = match arg.split_once('=') {
                Some((name, value)) if arg.starts_with("--") => (name, Some(value.to_owned())),
                _ => (arg.as_str(), None),
            };
            let Some(kind) = known(name) else {
                self.unknown.push(name.to_owned());
                continue;
            };
            let (most, keep) = match kind {
                Flag::Gone(n) => (n, Keep::No),
                Flag::Kept(n) => (n, Keep::Text),
                Flag::Paths => (usize::MAX, Keep::Path),
                Flag::File => (1, Keep::File),
                Flag::Files => (usize::MAX, Keep::File),
            };
            let values: Vec<String> = match joined {
                Some(value) => vec![value],
                None => {
                    let mut values = vec![];
                    // A single value belongs to its flag, whatever it looks like.
                    let sure = kind.needs_value();
                    while values.len() < most {
                        let next =
                            args.next_if(|a| sure && values.is_empty() || !a.starts_with('-'));
                        let Some(next) = next else { break };
                        values.push(next.clone());
                    }
                    values
                }
            };
            self.keep(dir, name, values, keep);
        }
    }
    fn keep(&mut self, dir: &Path, name: &str, values: Vec<String>, keep: Keep) {
        let mut kept = vec![];
        for value in values {
            match keep {
                Keep::No => return,
                Keep::Text if secret(&value) => return self.unknown.push(name.into()),
                Keep::Text => kept.push(value),
                Keep::Path => kept.push(dir.join(value).to_string_lossy().into_owned()),
                Keep::File => {
                    let path = dir.join(value);
                    // Rules that are written out there can hold anything.
                    let Some(digest) = digest(&path) else {
                        return self.unknown.push(name.into());
                    };
                    kept.push(path.to_string_lossy().into_owned());
                    self.files.push((path, Some(digest)));
                }
            }
        }
        if !matches!(keep, Keep::No) {
            self.args.push(name.into());
            self.args.extend(kept);
        }
    }
    fn claude_env(&mut self, env: &[(String, String)]) {
        /// It sets these for its own children, or they change nothing about what it may do.
        const FINE: &[&str] = &[
            "CLAUDECODE",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_EXECPATH",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
            "CLAUDE_CODE_PERSONS_COREDUMP_FILTER",
            "CLAUDE_CODE_SSE_PORT",
            "CLAUDE_CODE_TASK_LIST_ID",
            "CLAUDE_CODE_ARTIFACT",
            "CLAUDE_CODE_SESSION_ATTENDED",
            "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
            "CLAUDE_CODE_STARTUP_FAILURE_RESULTS",
            "CLAUDE_AGENT_SDK_VERSION",
            "CLAUDE_PROJECT_DIR",
            "CLAUDE_PID",
            "CLAUDE_EFFORT",
            "CLAUDE_CODE_EFFORT_LEVEL",
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
            "CLAUDE_CODE_DISABLE_TERMINAL_TITLE",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
            "CLAUDE_CODE_ENABLE_TELEMETRY",
            "CLAUDE_CODE_NO_FLICKER",
        ];
        for (name, value) in env {
            let own = name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC_");
            let child = name.starts_with("CLAUDE_CODE_CHILD_");
            if name == "ANTHROPIC_MODEL" && !secret(value) {
                if !self.args.iter().any(|a| a == "--model") {
                    self.args.extend(["--model".into(), value.clone()]);
                }
            } else if own && !child && !FINE.contains(&name.as_str()) {
                self.unknown.push(name.clone());
            }
        }
    }
    /// Its sandbox and its approvals are in the session's own record.
    fn codex_env(&mut self, env: &[(String, String)]) {
        /// Where it lives, and what it says about itself to its children.
        const FINE: &[&str] = &[
            "CODEX_HOME",
            "CODEX_INTERNAL_APP_SERVER_REMOTE_CONTROL_DISABLED",
            "CODEX_MANAGED_BY_BUN",
            "CODEX_MANAGED_BY_NPM",
            "CODEX_MANAGED_PACKAGE_ROOT",
            "CODEX_THREAD_ID",
        ];
        let names = env.iter().map(|(name, _)| name);
        let unknown = names.filter(|n| n.starts_with("CODEX") && !FINE.contains(&n.as_str()));
        self.unknown.extend(unknown.cloned());
    }
    fn opencode(&mut self, dir: &Path, env: &[(String, String)]) {
        const FINE: &[&str] = &[
            "OPENCODE",
            "OPENCODE_PID",
            "OPENCODE_CLIENT",
            "OPENCODE_PASSWORD",
            "OPENCODE_SERVER_PASSWORD",
            "OPENCODE_SERVER_USERNAME",
            "OPENCODE_SESSION_ID",
            "OPENCODE_TERMINAL",
            "OPENCODE_ROUTE",
            "OPENCODE_LOG_LEVEL",
            "OPENCODE_PRINT_LOGS",
            "OPENCODE_EDITOR_SSE_PORT",
            "OPENCODE_DISABLE_AUTOUPDATE",
            "OPENCODE_DISABLE_MODELS_FETCH",
        ];
        for (name, value) in env.iter().filter(|(n, _)| n.starts_with("OPENCODE")) {
            let path = dir.join(value);
            let kept = match name.as_str() {
                "OPENCODE_CONFIG" => {
                    digest(&path).map(|d| self.files.push((path.clone(), Some(d))))
                }
                "OPENCODE_CONFIG_DIR" => {
                    let inside = ["opencode.json", "opencode.jsonc", "config.json"];
                    // It reads all of them, so one that comes later counts too.
                    let files = inside.map(|name| (path.join(name), digest(&path.join(name))));
                    let sure =
                        |(file, digest): &(PathBuf, Option<Id>)| digest.is_some() || absent(file);
                    let found = files.iter().any(|(_, digest)| digest.is_some());
                    (found && files.iter().all(sure)).then(|| self.files.extend(files))
                }
                "OPENCODE_PERMISSION" => (!secret(value)).then_some(()),
                name if FINE.contains(&name) => continue,
                _ => None,
            };
            match kept {
                None => self.unknown.push(name.clone()),
                Some(()) if name == "OPENCODE_PERMISSION" => {
                    self.env.insert(name.clone(), value.clone());
                }
                Some(()) => {
                    let path = path.to_string_lossy().into_owned();
                    self.env.insert(name.clone(), path);
                }
            }
        }
    }
}
#[derive(Clone, Copy)]
enum Keep {
    No,
    Text,
    /// Below the folder of the session, if it does not say more.
    Path,
    File,
}
/// With how many values, and what becomes of it.
#[derive(Clone, Copy)]
enum Flag {
    /// Has nothing to say about a turn that nobody watches.
    Gone(usize),
    Kept(usize),
    Paths,
    File,
    Files,
}
impl Flag {
    fn needs_value(self) -> bool {
        matches!(self, Self::Kept(1) | Self::File)
    }
}
fn claude_flag(name: &str) -> Option<Flag> {
    Some(match name {
        "--allowedTools" | "--allowed-tools" | "--disallowedTools" | "--disallowed-tools"
        | "--tools" | "--betas" => Flag::Kept(usize::MAX),
        "--agent"
        | "--append-system-prompt"
        | "--effort"
        | "--fallback-model"
        | "--model"
        | "--setting-sources"
        | "--system-prompt"
        | "--system-prompt-snapshot" => Flag::Kept(1),
        "--bare"
        | "--disable-slash-commands"
        | "--restricted"
        | "--safe-mode"
        | "--strict-mcp-config" => Flag::Kept(0),
        "--add-dir" => Flag::Paths,
        "--append-system-prompt-file" | "--settings" | "--system-prompt-file" => Flag::File,
        "--mcp-config" => Flag::Files,
        // The session's own record says in which mode it was in the end.
        "--permission-mode" => Flag::Gone(1),
        "--allow-dangerously-skip-permissions" | "--dangerously-skip-permissions" => Flag::Gone(0),
        "--allow-account-switch"
        | "--ax-screen-reader"
        | "--brief"
        | "--chrome"
        | "--continue"
        | "--exclude-dynamic-system-prompt-sections"
        | "--fork-session"
        | "--forward-subagent-text"
        | "--ide"
        | "--include-hook-events"
        | "--include-partial-messages"
        | "--no-chrome"
        | "--print"
        | "--replay-user-messages"
        | "--verbose"
        | "-c"
        | "-p" => Flag::Gone(0),
        "--autocompact"
        | "--debug"
        | "--debug-file"
        | "--from-pr"
        | "--input-format"
        | "--name"
        | "--output-format"
        | "--permission-prompts"
        | "--prompt-suggestions"
        | "--remote-control"
        | "--remote-control-session-name-prefix"
        | "--resume"
        | "--session-id"
        | "--worktree"
        | "-d"
        | "-n"
        | "-r"
        | "-w" => Flag::Gone(1),
        _ => return None,
    })
}
/// What the process that holds a Codex session was started with. Codex itself does not use its
/// background process for a session with other features, a profile or `-c`, so they are always here.
fn codex_flag(name: &str) -> Option<Flag> {
    Some(match name {
        // The session's own record has these.
        "--ask-for-approval" | "--cd" | "--model" | "--sandbox" | "-C" | "-a" | "-m" | "-s" => {
            Flag::Gone(1)
        }
        "--dangerously-bypass-approvals-and-sandbox" => Flag::Gone(0),
        // Without them it may do less, or they are about the screen and the first words.
        "--add-dir"
        | "--color"
        | "--image"
        | "--listen"
        | "--output-last-message"
        | "--output-schema"
        | "--thread-source"
        | "-i"
        | "-o" => Flag::Gone(1),
        "--all"
        | "--analytics-default-enabled"
        | "--ephemeral"
        | "--include-non-interactive"
        | "--json"
        | "--last"
        | "--managed-daemon"
        | "--no-alt-screen"
        | "--no-daemon"
        | "--search"
        | "--skip-git-repo-check"
        | "--strict-config"
        | "--trust"
        | "--worktree" => Flag::Gone(0),
        _ => return None,
    })
}
/// What an OpenCode server was started with. The rules of a session are in its files.
fn opencode_flag(name: &str) -> Option<Flag> {
    Some(match name {
        "--cors" | "--hostname" | "--log-level" | "--port" => Flag::Gone(1),
        "--print-logs" | "--service" | "--stdio" => Flag::Gone(0),
        _ => return None,
    })
}
/// A long mix of letters and digits is a token until somebody proves otherwise.
fn secret(text: &str) -> bool {
    let part = |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '='));
    text.split(part).any(|word| {
        let has = |what: fn(&char) -> bool| word.chars().any(|c| what(&c));
        let mixed = has(char::is_ascii_digit)
            && has(char::is_ascii_uppercase)
            && has(char::is_ascii_lowercase);
        let hex = word.chars().all(|c| c.is_ascii_hexdigit());
        mixed && word.len() >= 20 || hex && word.len() >= 32
    })
}
fn absent(path: &Path) -> bool {
    let found = std::fs::symlink_metadata(path);
    found.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
fn digest(path: &Path) -> Option<Id> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(std::fs::read(path).ok()?);
    Some(seat::short(&digest))
}

/// The arguments and the environment with which a process of this user was started. It may have
/// changed neither, because no system tells that.
pub fn process(pid: u32) -> Option<(Vec<String>, Env)> {
    let (args, env) = raw(pid)?;
    let text = |part: &[u8]| String::from_utf8_lossy(part).into_owned();
    let pair = |part: &[u8]| {
        let part = text(part);
        let (name, value) = part.split_once('=')?;
        Some((name.to_owned(), value.to_owned()))
    };
    Some((
        args.iter().map(|a| text(a)).collect(),
        env.iter().filter_map(|e| pair(e)).collect(),
    ))
}
/// Names and values.
type Env = Vec<(String, String)>;
type Parts = Vec<Vec<u8>>;
#[cfg(not(target_os = "macos"))]
fn raw(pid: u32) -> Option<(Parts, Parts)> {
    let parts = |name: &str| -> Option<Parts> {
        let bytes = std::fs::read(format!("/proc/{pid}/{name}")).ok()?;
        let bytes = bytes.strip_suffix(b"\0").unwrap_or(&bytes);
        let parts = bytes.split(|b| *b == 0).map(<[u8]>::to_vec);
        Some(if bytes.is_empty() {
            vec![]
        } else {
            parts.collect()
        })
    };
    Some((parts("cmdline")?, parts("environ").unwrap_or_default()))
}
#[cfg(target_os = "macos")]
fn raw(pid: u32) -> Option<(Parts, Parts)> {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn sysctl(
            name: *mut c_int,
            count: u32,
            old: *mut c_void,
            old_len: *mut usize,
            new: *mut c_void,
            new_len: usize,
        ) -> c_int;
    }
    const CTL_KERN: c_int = 1;
    const KERN_PROCARGS2: c_int = 49;
    let mut name = [CTL_KERN, KERN_PROCARGS2, c_int::try_from(pid).ok()?];
    // The most that the system lets a process start with.
    let mut bytes = vec![0_u8; 1024 * 1024];
    let mut len = bytes.len();
    // SAFETY: `name` has three parts, and `len` is the size of `bytes`.
    let failed = unsafe {
        sysctl(
            name.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if failed != 0 {
        return None;
    }
    bytes.truncate(len);
    // How many arguments, the path of the program, zeros, the arguments, the environment.
    let (count, rest) = bytes.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path = rest.iter().position(|b| *b == 0)?;
    let rest = &rest[path..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    let mut parts = rest.split(|b| *b == 0).map(<[u8]>::to_vec);
    let args: Parts = parts.by_ref().take(count).collect();
    let env = parts.take_while(|part| !part.is_empty()).collect();
    (args.len() == count).then_some((args, env))
}
/// Without the program, and without the one that runs it if it is a script.
pub fn own_args(args: &[String]) -> &[String] {
    let name = |arg: &String| {
        let name = Path::new(arg).file_name().and_then(OsStr::to_str);
        name.unwrap_or_default().to_owned()
    };
    let script = args.first().map(name);
    let script = script.is_some_and(|n| ["node", "bun", "deno"].contains(&n.as_str()));
    args.get(if script { 2 } else { 1 }..).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(line: &str, more: &[(&str, &str)]) -> Terms {
        let args: Vec<String> = line.split(' ').map(String::from).collect();
        let mut env = vec![("HOME".to_owned(), "/home/ada".to_owned())];
        env.extend(more.iter().map(|(n, v)| ((*n).into(), (*v).into())));
        Terms::new(Host::Claude, Path::new("/work"), &args, &env)
    }

    #[test]
    fn limits_stay_and_everything_else_goes() {
        let terms = claude(
            "--resume abc --permission-mode plan --disallowedTools Bash Edit --tools= --verbose -c --add-dir ../b --model=opus -- --bare",
            &[],
        );
        assert_eq!(terms.trouble(), None);
        let kept = "--disallowedTools Bash Edit --tools  --add-dir /work/../b --model opus";
        assert_eq!(terms.args.join(" "), kept);
        // The first words of the person are none of its limits.
        assert_eq!(
            claude("Hello --strict-mcp-config", &[]).args,
            ["--strict-mcp-config"]
        );
    }
    #[test]
    fn what_nobody_knows_starts_nothing() {
        for line in [
            "--brand-new-flag",
            "--settings {\"permissions\":{}}",
            "--settings /gone/strict.json",
            "--mcp-config /gone/a.json",
            "--append-system-prompt sk-ant-api03-Abcdefghijklmnop123",
            "-xy",
        ] {
            assert!(claude(line, &[]).trouble().is_some(), "{line}");
        }
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
        ] {
            let terms = claude("--verbose", &[(name, "value-of-it")]);
            assert_eq!(terms.unknown, [name]);
            assert!(
                !serde_json::to_string(&terms)
                    .unwrap()
                    .contains("value-of-it")
            );
        }
        assert_eq!(claude("-p", &[("CLAUDECODE", "1")]).trouble(), None);
        let nowhere = Terms::new(Host::Claude, Path::new("/"), &[], &[]);
        assert!(nowhere.trouble().is_some());
    }
    /// Its record keeps the sandbox and the approvals and nothing else.
    #[test]
    fn codex_goes_on_only_after_a_plain_start() {
        let codex = |line: &str, more: &[(&str, &str)]| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            let mut env = vec![("HOME".to_owned(), "/home/ada".to_owned())];
            env.extend(more.iter().map(|(n, v)| ((*n).into(), (*v).into())));
            Terms::new(Host::Codex, Path::new("/work"), &args, &env).trouble()
        };
        for line in [
            "Hello",
            "exec --skip-git-repo-check --json -s read-only -a never -C /work -m gpt -- --disable",
            "resume --last --sandbox=read-only --no-daemon",
            "app-server --listen unix:// --analytics-default-enabled --managed-daemon",
        ] {
            let env = [("CODEX_HOME", "/x"), ("CODEX_MANAGED_BY_NPM", "1")];
            assert_eq!(codex(line, &env), None, "{line}");
        }
        for line in [
            "exec --disable shell_tool Hello",
            "exec --disable=shell_tool Hello",
            "Hello -c features.shell_tool=false",
            "-cfeatures.shell_tool=false",
            "-p strict",
            "--profile strict",
            "--enable x",
            "exec --no-subagents",
            "exec --ignore-user-config",
            "exec --ignore-rules",
            "--dangerously-bypass-hook-trust",
            "--oss",
            "app-server --listen unix:// -c features.shell_tool=false --managed-daemon",
            "--brand-new",
        ] {
            assert!(codex(line, &[]).is_some(), "{line}");
        }
        for name in ["CODEX_SANDBOX", "CODEX_API_KEY", "CODEX_SOMETHING_NEW"] {
            assert!(codex("Hello", &[(name, "1")]).is_some(), "{name}");
        }
    }
    #[test]
    fn every_file_in_an_opencode_folder_counts() {
        let dir = std::env::temp_dir().join(format!("zack-terms-{}", Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let terms = |line: &str| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            let env = [
                ("HOME", "/home/ada"),
                ("OPENCODE_CONFIG_DIR", dir.to_str().unwrap()),
            ];
            let env = env.map(|(n, v)| (n.to_owned(), v.to_owned()));
            Terms::new(Host::Opencode, Path::new("/work"), &args, &env)
        };
        assert!(
            terms("serve --stdio").trouble().is_some(),
            "nothing is there"
        );
        std::fs::write(dir.join("opencode.json"), "{}").unwrap();
        let known = terms("serve --hostname 127.0.0.1 --port=80 --service");
        assert_eq!(known.trouble(), None);
        assert!(terms("serve --something-new").trouble().is_some());
        std::fs::write(dir.join("opencode.jsonc"), "{}").unwrap();
        assert!(known.trouble().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_file_with_rules_has_to_be_the_same() {
        let dir = std::env::temp_dir().join(format!("zack-terms-{}", Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("strict.json");
        std::fs::write(&file, "{\"a\":1}").unwrap();
        let path = file.to_str().unwrap();
        let terms = claude(&format!("--settings {path}"), &[]);
        assert_eq!((terms.trouble(), terms.args.len()), (None, 2));
        let env = [
            ("HOME".into(), "/home/ada".into()),
            ("OPENCODE_CONFIG".into(), path.into()),
            ("OPENCODE_PASSWORD".into(), "hunter2".into()),
        ];
        let open = Terms::new(Host::Opencode, Path::new("/work"), &[], &env);
        assert_eq!(open.trouble(), None);
        assert!(!serde_json::to_string(&open).unwrap().contains("hunter2"));
        std::fs::write(&file, "{\"a\":2}").unwrap();
        assert!(terms.trouble().is_some() && open.trouble().is_some());
        std::fs::remove_file(&file).unwrap();
        assert!(terms.trouble().is_some() && open.trouble().is_some());
        let mut env = env.to_vec();
        env.push(("OPENCODE_CONFIG_CONTENT".into(), "{}".into()));
        let open = Terms::new(Host::Opencode, Path::new("/work"), &[], &env);
        assert!(open.unknown.contains(&"OPENCODE_CONFIG_CONTENT".into()));
        std::fs::remove_dir(&dir).unwrap();
    }
    #[test]
    fn a_process_tells_how_it_was_started() {
        let mut child = Command::new("sleep")
            .arg("60")
            .env("ZACK_TEST_MARK", "a b")
            .spawn()
            .unwrap();
        let found = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            process(child.id()).filter(|(args, _)| args.last().is_some_and(|a| a == "60"))
        });
        child.kill().unwrap();
        child.wait().unwrap();
        let (args, env) = found.unwrap();
        assert_eq!(own_args(&args), ["60"]);
        assert!(env.contains(&("ZACK_TEST_MARK".into(), "a b".into())));
    }
    #[test]
    fn a_child_gets_only_what_it_may_have() {
        let mut command = Command::new("true");
        command.env("SOME_TOKEN", "x");
        let names: Vec<String> = clean(&mut command)
            .get_envs()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"PATH".into()));
        let fine = |n: &String| {
            HANDED_ON.contains(&n.as_str()) || n.starts_with("LC_") || n.starts_with("XDG_")
        };
        assert!(names.iter().all(fine), "{names:?}");
    }
}
