//! Private key path: hidden input, lease redemption and injection into one child process.
use crate::{
    client::Client,
    error::{Context, Error, Result},
    os::{self, Stop, Terminal},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{IsTerminal, Read},
    process::Stdio,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zack_proto::{
    Collection, KeyMeta, KeyName, KeyRedeemInput, KeyRef, KeySetInput, Lease, LeaseState, List,
    Rev, Secret, SecretMap,
};
use zeroize::Zeroizing;

const MAX_SECRET: usize = 8192;
const REDACTED: &[u8] = b"[REDACTED]";

/// Names that change how a process loads or runs code, or that impersonate Zack itself.
pub fn dangerous_env(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "PATH",
        "IFS",
        "ENV",
        "BASH_ENV",
        "BASHOPTS",
        "SHELLOPTS",
        "SHELL",
        "PS4",
        "HOME",
        "CDPATH",
        "PROMPT_COMMAND",
        "NODE_OPTIONS",
        "NODE_PATH",
        "PYTHONPATH",
        "PYTHONHOME",
        "PYTHONSTARTUP",
        "PERL5LIB",
        "PERL5OPT",
        "RUBYLIB",
        "RUBYOPT",
        "JAVA_TOOL_OPTIONS",
        "_JAVA_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "GCONV_PATH",
        "PERL5DB",
        "GOFLAGS",
        "RUSTFLAGS",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_PROXY_COMMAND",
        "GIT_ASKPASS",
        "SSH_ASKPASS",
        "GIT_EXEC_PATH",
        "GIT_TEMPLATE_DIR",
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_EXTERNAL_DIFF",
        "GIT_EDITOR",
        "GIT_SEQUENCE_EDITOR",
        "GIT_PAGER",
        "XDG_CONFIG_HOME",
        "EDITOR",
        "VISUAL",
        "PAGER",
        "MANPAGER",
        "LESSOPEN",
        "LESSCLOSE",
        "BROWSER",
    ];
    let is = |known: &&str| os::same_name(known, name);
    EXACT.iter().any(is)
        || os::DANGEROUS.iter().any(is)
        // GIT_CONFIG itself, its _GLOBAL, _SYSTEM and _PARAMETERS forms, and numbered pairs.
        || ["LD_", "DYLD_", "ZACK_", "GIT_CONFIG"]
            .iter()
            .any(|p| os::name_begins(name, p))
}
fn check_names(keys: &[KeyName]) -> Result<()> {
    let mut seen = BTreeMap::new();
    for key in keys {
        let name = key.parts().1;
        if dangerous_env(name) {
            return Err(Error::invalid(format!(
                "{key} would set {name}, which can change how programs run. Store it under another name."
            )));
        }
        if let Some(other) = seen.insert(name, key) {
            return Err(Error::invalid(format!(
                "{other} and {key} both set {name}."
            )));
        }
    }
    Ok(())
}

/// Serializes into a buffer sized up front, so growth leaves no stray copies behind.
pub fn private_json<T: Serialize>(value: &T) -> Result<Zeroizing<Vec<u8>>> {
    let mut body = Zeroizing::new(Vec::with_capacity(6 * MAX_SECRET + 16 * 1024));
    serde_json::to_writer(&mut *body, value).map_err(|_| Error::invalid("invalid input"))?;
    Ok(body)
}

/// Reads one secret from a hidden terminal prompt or from piped stdin.
pub async fn read_secret(prompt: &str) -> Result<Secret> {
    let bytes = if std::io::stdin().is_terminal() {
        read_tty(prompt).await?
    } else {
        read_pipe(std::io::stdin().lock())?
    };
    let text =
        std::str::from_utf8(&bytes).map_err(|_| Error::invalid("The value must be UTF-8 text."))?;
    if text.is_empty() {
        return Err(Error::invalid("No value was entered."));
    }
    Secret::new(text.to_owned())
        .map_err(|_| Error::invalid("The value may have up to 8,192 bytes and no NUL."))
}
/// Drops the line break that `echo` adds to a single line. Multi-line values keep theirs.
pub fn read_pipe(input: impl Read) -> Result<Zeroizing<Vec<u8>>> {
    let limit = MAX_SECRET + 3;
    let mut bytes = Zeroizing::new(Vec::with_capacity(limit + 1));
    input
        .take(limit as u64)
        .read_to_end(&mut bytes)
        .at("stdin")?;
    // PowerShell can put this mark before everything that it hands to a program.
    if cfg!(windows) && bytes.starts_with("\u{feff}".as_bytes()) {
        bytes.drain(..3);
    }
    if bytes.iter().filter(|b| **b == b'\n').count() == 1 && bytes.ends_with(b"\n") {
        bytes.pop();
        if bytes.ends_with(b"\r") {
            bytes.pop();
        }
    }
    Ok(bytes)
}
async fn read_tty(prompt: &str) -> Result<Zeroizing<Vec<u8>>> {
    let terminal = Terminal::hide()?;
    eprint!("{prompt}: ");
    let mut tty = terminal.typed()?;
    let read = tokio::task::spawn_blocking(move || {
        let mut line = Zeroizing::new(Vec::with_capacity(MAX_SECRET + 1));
        let mut byte = Zeroizing::new([0u8]);
        while line.len() <= MAX_SECRET && tty.read(&mut *byte)? == 1 {
            match byte[0] {
                b'\r' | b'\n' | 4 => break,
                8 | 127 => while line.pop().is_some_and(|b| b & 0xC0 == 0x80) {},
                b => line.push(b),
            }
        }
        Ok(line)
    });
    let mut stops = os::Stops::new(false)?;
    tokio::select! {
        line = read => line.map_err(|_| Error::invalid("input failed"))?.at("terminal"),
        _ = stops.next() => {
            drop(terminal);
            // The blocked read would otherwise keep the runtime alive.
            std::process::exit(130)
        }
    }
}

pub async fn set(
    client: &Client,
    key: KeyName,
    expected: Rev,
    idem: Option<&str>,
) -> Result<Value> {
    let secret = read_secret(&format!("Value for {key}")).await?;
    store_secret(client, key, expected, secret, idem).await
}
pub async fn store_secret(
    client: &Client,
    key: KeyName,
    expected: Rev,
    value: Secret,
    idem: Option<&str>,
) -> Result<Value> {
    let input = KeySetInput {
        r#ref: key.clone(),
        expected,
        value,
    };
    let body = private_json(&input)?;
    drop(input);
    let stored: KeyRef = match client.call_private("key.set", &body, idem).await {
        Err(Error::Api(mut e)) if e.code == zack_proto::ErrorCode::StaleRevision => {
            if let Some(rev) = e.current_rev {
                e.next_step = format!("To replace it, run zack keys set {key} --expected {rev}");
            }
            return Err(Error::Api(e));
        }
        r => r?,
    };
    Ok(json!({"ref":stored.r#ref,"version":stored.version}))
}

/// Current versions plus active leases held by exactly this installation.
async fn resolve(client: &Client, keys: &[KeyName]) -> Result<KeyRedeemInput> {
    let (actor, connection) = {
        let p = client.profile();
        (p.actor_id, p.connection_id)
    };
    let slugs: BTreeSet<&str> = keys.iter().map(|k| k.parts().0).collect();
    let mut metas: Vec<KeyMeta> = vec![];
    let mut leases: Vec<Lease> = vec![];
    for slug in slugs {
        let mut cursor: Option<String> = None;
        loop {
            let mut input = json!({"collection":slug,"limit":100});
            if let Some(cursor) = &cursor {
                input["cursor"] = json!(cursor);
            }
            let page: List<Collection> = client.call_op("key.list", &input, None).await?.parse()?;
            for collection in page.items {
                metas.extend(collection.keys);
                leases.extend(collection.leases);
            }
            match page.cursor {
                Some(next) if cursor.as_ref() != Some(&next) => cursor = Some(next),
                _ => break,
            }
        }
    }
    let now = crate::now();
    leases.retain(|l| {
        l.state == LeaseState::Active
            && l.expires_at > now
            && l.target.actor == actor
            && l.target.connection == connection
    });
    let mut input = KeyRedeemInput {
        refs: vec![],
        leases: vec![],
    };
    let (mut unknown, mut locked) = (vec![], vec![]);
    for key in keys {
        let Some(meta) = metas.iter().find(|m| m.key_ref.r#ref == *key) else {
            unknown.push(key.to_string());
            continue;
        };
        let lease = leases
            .iter()
            .filter(|l| l.refs.contains(&meta.key_ref))
            .max_by_key(|l| l.expires_at);
        match lease {
            Some(lease) => {
                if !input.leases.contains(&lease.id) {
                    input.leases.push(lease.id);
                }
                input.refs.push(meta.key_ref.clone());
            }
            None => locked.push(key.to_string()),
        }
    }
    if !unknown.is_empty() {
        return Err(Error::invalid(format!(
            "No visible key {}. Run zack keys list.",
            unknown.join(", ")
        )));
    }
    if !locked.is_empty() {
        let keys = locked.join(" ");
        return Err(Error::invalid(format!(
            "This installation has no active access to the current version of {keys}. Run:\nzack keys request {keys} --minutes 30 --reason \"...\""
        )));
    }
    Ok(input)
}

pub async fn run(client: &Client, keys: &[KeyName], command: &[String]) -> Result<u8> {
    check_names(keys)?;
    let input = resolve(client, keys).await?;
    let body = private_json(&input)?;
    let values: SecretMap = client.call_private("key.redeem", &body, None).await?;
    let expected: BTreeSet<&str> = keys.iter().map(|k| k.parts().1).collect();
    if !values.keys().map(String::as_str).eq(expected) {
        return Err(Error::Network(
            "The server returned other keys than requested.".into(),
        ));
    }
    run_child(command, values).await
}

fn check_env(name: &str) -> Result<()> {
    if dangerous_env(name) {
        return Err(Error::invalid(format!(
            "{name} can change how programs run. Use another name."
        )));
    }
    Ok(())
}
/// Runs an argv vector directly. The values exist only in the child's environment.
pub async fn run_child(command: &[String], values: SecretMap) -> Result<u8> {
    values.keys().try_for_each(|name| check_env(name))?;
    let (program, args) = command
        .split_first()
        .ok_or_else(|| Error::invalid("Name a command after --"))?;
    let mut cmd = tokio::process::Command::new(os::program(program));
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    strip_credentials(&mut cmd);
    for (name, value) in &values {
        cmd.env(name, value.expose());
    }
    let scrubbers = [Scrubber::new(&values), Scrubber::new(&values)];
    drop(values);
    let child = cmd.spawn();
    drop(cmd);
    let mut child = child.at(program)?;
    let _tied = os::tie(&child);
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::invalid("child output is unavailable"));
    };
    let [a, b] = scrubbers;
    let out = tokio::spawn(pump(out, tokio::io::stdout(), a));
    let err = tokio::spawn(pump(err, tokio::io::stderr(), b));
    let mut stops = os::Stops::new(true)?;
    // Ctrl-C in a terminal already reaches the whole foreground group.
    let forward_int = !std::io::stdin().is_terminal();
    let status = loop {
        let stop = tokio::select! {
            status = child.wait() => break status.at(program)?,
            stop = stops.next() => stop,
        };
        if stop == Stop::Interrupt && !forward_int {
            continue;
        }
        if let Some(pid) = child.id() {
            os::pass_on(stop, pid).await;
        }
    };
    let _ = tokio::join!(out, err);
    Ok(os::exit_code(status))
}
/// Children never inherit Zack's own settings or credentials.
pub fn strip_credentials(cmd: &mut tokio::process::Command) {
    for (name, _) in std::env::vars_os() {
        if os::name_begins(&name.to_string_lossy(), "ZACK_") {
            cmd.env_remove(name);
        }
    }
}
async fn pump(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    mut scrubber: Scrubber,
) -> std::io::Result<()> {
    let mut chunk = Zeroizing::new(vec![0u8; 8192]);
    loop {
        let n = from.read(&mut chunk).await?;
        let clean = if n == 0 {
            scrubber.finish()
        } else {
            scrubber.push(&chunk[..n])
        };
        to.write_all(&clean).await?;
        to.flush().await?;
        if n == 0 {
            return Ok(());
        }
    }
}

/// Replaces every exact occurrence of a secret, wherever the reads happen to split it.
/// Overlapping occurrences are covered by one marker.
pub struct Scrubber {
    secrets: Vec<Zeroizing<Vec<u8>>>,
    /// Unreleased bytes: the start of a possible match.
    held: Zeroizing<Vec<u8>>,
    /// How many bytes at the front of `held` belong to a match that already has its marker.
    covered: usize,
}
impl Scrubber {
    pub fn new(values: &SecretMap) -> Self {
        let secrets: Vec<_> = values
            .values()
            .map(|v| Zeroizing::new(v.expose().as_bytes().to_vec()))
            .filter(|v| !v.is_empty())
            .collect();
        Self {
            secrets,
            held: Zeroizing::new(Vec::with_capacity(MAX_SECRET * 4)),
            covered: 0,
        }
    }
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(chunk);
        self.release(false)
    }
    pub fn finish(&mut self) -> Vec<u8> {
        self.release(true)
    }
    fn release(&mut self, end: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.held.len());
        let mut at = 0;
        while at < self.held.len() {
            let rest = &self.held[at..];
            let mut matched = 0;
            let mut undecided = false;
            for secret in &self.secrets {
                if rest.starts_with(secret) {
                    matched = matched.max(secret.len());
                } else if !end && secret.starts_with(rest) {
                    undecided = true;
                }
            }
            if undecided {
                break;
            }
            if matched > 0 {
                if self.covered == 0 {
                    out.extend_from_slice(REDACTED);
                }
                self.covered = self.covered.max(matched);
            }
            if self.covered > 0 {
                self.covered -= 1;
            } else {
                out.push(rest[0]);
            }
            at += 1;
        }
        // Moves the undecided tail to the front and clears the bytes behind it.
        let len = self.held.len();
        self.held.copy_within(at.., 0);
        self.held[len - at..].fill(0);
        self.held.truncate(len - at);
        out
    }
}

/// Consumes a one-use credential into one command, or onto stdout.
pub async fn receive(
    client: &Client,
    id: zack_proto::Id,
    expected: Rev,
    env: Option<String>,
    command: &[String],
) -> Result<u8> {
    // Checked first, because the value can be read only once.
    env.as_deref().map_or(Ok(()), check_env)?;
    let body = private_json(&json!({"id":id,"expected":expected}))?;
    let value: Secret = client.call_private("key.receive", &body, None).await?;
    if let Some(name) = env {
        return run_child(command, SecretMap::from([(name, value)])).await;
    }
    let mut out = std::io::stdout().lock();
    std::io::Write::write_all(&mut out, value.expose().as_bytes()).at("stdout")?;
    std::io::Write::flush(&mut out).at("stdout")?;
    Ok(0)
}
