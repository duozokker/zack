//! Sign-in from inside the app. One approval in the browser covers this window and, through the
//! `zack` command next to it, every agent client on this computer. The person's own sign-in lives
//! in a file of its own, so no agent profile is ever opened as a person.
use crate::store::hex;
use crate::sync::{Login, canonical_origin, http_client};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use tokio::sync::mpsc as chan;
use zack_proto::{fork, loopback::Loopback};

const CLIENT: &str = "zack-app";
type Wait = std::time::Duration;

/// Where this device keeps its Zack files, in the same order as the CLI.
pub fn root(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let dir = |k: &str, tail: &str| {
        env(k)
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(v).join(tail))
    };
    dir("ZACK_HOME", "")
        .or_else(|| dir("XDG_CONFIG_HOME", "zack"))
        .or_else(|| match cfg!(windows) {
            // Some shells there set a HOME of their own, and other programs do not see it.
            true => dir("APPDATA", "zack"),
            false => dir("HOME", ".config/zack"),
        })
}
pub fn file(root: &Path) -> PathBuf {
    root.join("app").join("profile.json")
}

/// Nobody can say for whom the agents act. That is not the same as nobody.
const UNKNOWN: &str = "The agents on this computer may still belong to somebody else.";
const UNFINISHED: &str = "The agents on this computer are not connected yet.";
fn question(profile: &Path) -> PathBuf {
    profile.with_file_name("agents.json")
}
/// What is still open about the agents since the person's own sign-in in this file. It stays
/// until a later sign-in settles it.
pub fn still_open(profile: &Path) -> Option<String> {
    if profile.parent().and_then(Path::file_name) != Some("app".as_ref()) {
        return None;
    }
    let text = match std::fs::read(question(profile)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        file => file.ok(),
    };
    let text = text.and_then(|t| serde_json::from_slice::<Value>(&t).ok());
    let text = text.and_then(|v| Some(v["text"].as_str()?.to_owned()));
    Some(text.unwrap_or_else(|| UNKNOWN.into()))
}
/// Whether agents may have a sign-in here already.
fn agents_here(root: &Path) -> bool {
    match std::fs::read_dir(root.join("profiles")) {
        Ok(mut entries) => entries.next().is_some(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// An agent client on this computer and what happened to it, in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub name: String,
    pub text: String,
    pub ok: bool,
}
/// What the first screen shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Ready,
    Asking,
    /// The browser has the page. It asks for the code when it cannot come back to this window.
    Approve {
        link: String,
        code: String,
    },
    /// Signed in. The agent clients found so far, and whose agents they were before.
    Agents(Vec<Agent>, Option<String>),
    Failed(String),
}
pub enum News {
    Step(Step),
    /// The third is for the person: whose agents these were before, and what is still open.
    Done(Box<Login>, Vec<Agent>, Option<String>),
}
/// A sign-in on its way. Dropping it cancels.
pub struct Handle {
    rx: mpsc::Receiver<News>,
    _stop: chan::Sender<()>,
}
impl Handle {
    pub fn drain(&self) -> Vec<News> {
        self.rx.try_iter().collect()
    }
}
/// What a sign-in needs from this device.
pub struct Options {
    pub origin: String,
    pub root: PathBuf,
    /// The `zack` command that connects the agents, where there is one.
    pub cli: Option<PathBuf>,
    /// A browser of this computer shows the page, so it can come back to this window.
    pub browser: bool,
    /// Length of one protocol second. Tests shorten it.
    pub second: Wait,
}

/// The server that `install.sh` came from, else the one that a release was built for. The public
/// release and a build from source have none. The CLI reads the same.
pub fn server(root: &Path) -> Option<String> {
    let named = std::fs::read_to_string(root.join("server")).ok();
    let named = named.and_then(|text| canonical_origin(&text).ok());
    named.or_else(|| canonical_origin(option_env!("ZACK_DEFAULT_ORIGIN")?).ok())
}
/// The command that came with this app, else the one the installer linked.
pub fn cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    if cfg!(windows) {
        return Some(here.join("zack.exe")).filter(|p| p.is_file());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    [
        Some(here.join("zack")),
        Some(here.join("../Resources/bin/zack")),
        home.map(|h| h.join(".local/bin/zack")),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

/// A command that runs behind the window. Windows would open a black one for it.
pub(crate) fn behind(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub fn start(options: Options, wake: impl Fn() + Send + 'static) -> Result<Handle, String> {
    let options = Options {
        origin: canonical_origin(&options.origin)?,
        ..options
    };
    let (out, rx) = mpsc::channel();
    let (stop, mut stopped) = chan::channel::<()>(1);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("zack-signin".into())
        .spawn(move || {
            let tell = |news| {
                let _ = out.send(news);
                wake();
            };
            rt.block_on(async {
                tokio::select! {
                    result = sign_in(&options, &tell) => {
                        if let Err(why) = result {
                            tell(News::Step(Step::Failed(why)));
                        }
                    }
                    _ = stopped.recv() => {}
                }
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(Handle { rx, _stop: stop })
}

/// The `zack` command while it connects the agents. It ends with this value.
struct Agents {
    child: std::process::Child,
    lines: chan::UnboundedReceiver<Value>,
}
impl Drop for Agents {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Agents {
    /// The command may be new here, put there by an installer or an update a moment ago. The error is
    /// for the person.
    fn start(cli: &Path, options: &Options) -> Result<Self, String> {
        let mut command = behind(cli);
        command
            .args(["connect", "--json", "--url", &options.origin])
            .env("ZACK_HOME", &options.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let failed = |e: std::io::Error| format!("{} does not start: {e}.", cli.display());
        let mut child = fork::patiently(|| command.spawn()).map_err(failed)?;
        let out = child.stdout.take().ok_or("The command has no output.")?;
        let (tx, lines) = chan::unbounded_channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str(&line)
                    && tx.send(event).is_err()
                {
                    return;
                }
            }
        });
        Ok(Self { child, lines })
    }
    /// The command compares this person with the one that its agents act for.
    fn tell(&mut self, person: &str) {
        if let Some(mut input) = self.child.stdin.take() {
            let _ = writeln!(input, "{}", json!({ "person": person }));
        }
    }
    async fn next(&mut self, limit: Wait) -> Option<Value> {
        tokio::time::timeout(limit, self.lines.recv()).await.ok()?
    }
}

async fn sign_in(options: &Options, tell: &impl Fn(News)) -> Result<(), String> {
    let origin = &options.origin;
    let http = http_client(origin)?;
    let had = agents_here(&options.root);
    let mut problems = vec![];
    let agents = options.cli.as_ref().map(|cli| Agents::start(cli, options));
    let mut agents = agents.and_then(|started| started.map_err(|why| problems.push(why)).ok());
    // The agents ask first. The person's request names theirs, and one approval decides both.
    let first = match &mut agents {
        Some(a) => a.next(options.second * 20).await,
        None => None,
    };
    let with = first
        .as_ref()
        .and_then(|e| e["device_code"].as_str().map(str::to_owned));
    problems.extend(first.as_ref().and_then(problem));
    // For whom the agents act until now, when they already have a sign-in.
    let before = first.filter(|e| e.get("person").is_some());

    let key = SigningKey::from_bytes(&random());
    let verifier = URL_SAFE_NO_PAD.encode(random());
    let public = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let system = match std::env::consts::OS {
        "macos" => "Mac",
        "windows" => "Windows",
        _ => "Linux",
    };
    let label = format!("Zack for {system}");
    let host = host();
    let mut pairs = vec![
        ("client_id", CLIENT),
        ("label", &*label),
        ("host", &*host),
        ("proof_public_key", &*public),
        ("code_challenge", &*challenge),
        ("code_challenge_method", "S256"),
    ];
    pairs.extend(with.as_deref().map(|w| ("with", w)));
    let (found, mut arrived) = chan::unbounded_channel();
    let back = options.browser.then(|| {
        let state = URL_SAFE_NO_PAD.encode(random());
        Loopback::open(state, move |a| {
            let _ = found.send(a);
        })
    });
    let mut back = back.flatten();
    pairs.extend(back.iter().flat_map(Loopback::fields));
    let device = match post(&http, origin, "/oauth/device/code", &pairs, &key, "").await {
        Posted::Ok(v) => v,
        Posted::Refused(code) => return Err(refused(&code)),
        Posted::Lost { .. } => return Err(offline(origin)),
    };
    if with.is_some() && device["linked"] != true {
        // An older server would ask for each on its own. The app comes first.
        agents = None;
    }
    let text = |k: &str| device[k].as_str().unwrap_or_default().to_owned();
    let link = own_link(&text("verification_uri_complete"), origin)
        .ok_or("The server sent a sign-in link that is not its own.")?;
    let mut code = text("user_code");
    code.retain(|c| !c.is_control());
    let page = link.clone();
    tell(News::Step(Step::Approve { link, code }));

    let seconds = |k: &str, d: u64| options.second * device[k].as_u64().unwrap_or(d) as u32;
    let deadline = tokio::time::Instant::now() + seconds("expires_in", 600);
    let mut interval = seconds("interval", 5).max(options.second);
    let code = text("device_code");
    let pairs = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", CLIENT),
        ("device_code", &*code),
        ("code_verifier", &*verifier),
    ];
    let token = loop {
        let came = tokio::select! {
            came = arrived.recv(), if back.is_some() => came,
            () = tokio::time::sleep(interval) => None,
        };
        if tokio::time::Instant::now() >= deadline {
            // Too late, and the page says so.
            if let Some(came) = came {
                came.go(&page);
            }
            return Err(refused("expired_token"));
        }
        let mut pairs = pairs.to_vec();
        pairs.extend(came.as_ref().map(|came| ("code", &*came.code)));
        let answer = post(&http, origin, "/oauth/token", &pairs, &key, "").await;
        if let Some(came) = came {
            // The page says how it ended. When it did not work, the typed code is left.
            back = None;
            came.go(&page);
            if matches!(&answer, Posted::Refused(_)) {
                continue;
            }
        }
        match answer {
            Posted::Ok(token) => break token,
            Posted::Refused(e) if e == "authorization_pending" => {}
            Posted::Refused(e) if e == "slow_down" || e == "rate_limited" => {
                interval += options.second * 5;
            }
            Posted::Refused(e) => return Err(refused(&e)),
            // Offline for a moment. The approval waits at the server until the code expires.
            Posted::Lost { .. } => {}
        }
    };
    let id = |k: &str, short: &str| {
        let id = token[k].as_str().or(token[short].as_str());
        id.map(str::to_owned)
            .ok_or("The server did not say who signed in.")
    };
    let profile = json!({
        "profile_id": "app",
        "origin": origin,
        "label": label,
        "workspace_id": id("workspace_id", "workspace")?,
        "actor_id": id("actor_id", "actor")?,
        "connection_id": id("connection_id", "connection")?,
        "access_token": token["access_token"],
        "refresh_token": token["refresh_token"],
        "token_expires_at": expiry(&token),
        "proof_private_key_b64": URL_SAFE_NO_PAD.encode(key.to_bytes()),
        "proof_public_key_b64": public,
        "replica_seq": "0", "briefing_seq": "0", "signal_seq": "0",
    });
    let path = file(&options.root);
    let saved = |e: std::io::Error| format!("The sign-in was not saved. {}: {e}", path.display());
    // Until the command has said how it ended, this is all that is known. A window that closes
    // now finds it at the next start.
    let mut done = options.cli.is_none() && !had;
    if !done {
        let text = if had { UNKNOWN } else { UNFINISHED };
        save(&question(&path), &json!({"text":text})).map_err(saved)?;
    }
    save(&path, &profile).map_err(saved)?;
    let login = Login::from_profile(&path)?;

    let person = login.profile.as_ref().map(|p| p.actor_id.to_string());
    let person = person.unwrap_or_default();
    let same = before.as_ref().is_some_and(|e| e["person"] == *person);
    let mixed = before.filter(|_| !same);
    let whose = |e: &Value, k: &str| match e[k].as_str() {
        Some(name) if !name.trim().is_empty() => name.trim().to_owned(),
        _ => "somebody else".to_owned(),
    };
    let (mut found, mut line) = (vec![], None);
    if let Some(agents) = &mut agents {
        agents.tell(&person);
        tell(News::Step(Step::Agents(vec![], None)));
        // The command says when it is done. If it hangs, the workspace opens anyway.
        let limit = tokio::time::Instant::now() + options.second * 40;
        while let Ok(Some(event)) = tokio::time::timeout_at(limit, agents.lines.recv()).await {
            match event["event"].as_str() {
                Some("client") => {
                    let word = |k: &str| event[k].as_str().unwrap_or_default().to_owned();
                    found.push(Agent {
                        name: word("name"),
                        text: word("text"),
                        ok: event["ok"] == true,
                    });
                    tell(News::Step(Step::Agents(found.clone(), line.clone())));
                }
                Some("switched") => {
                    let name = whose(&event, "before");
                    line = Some(format!(
                        "Your agents act for you now, no longer for {name}."
                    ));
                    tell(News::Step(Step::Agents(vec![], line.clone())));
                }
                Some("done") => {
                    done = true;
                    break;
                }
                _ => problems.extend(problem(&event)),
            }
        }
    }
    let open = match &mixed {
        Some(e) if done && line.is_none() => Some(format!(
            "The agents on this computer still act for {}.",
            whose(e, "name")
        )),
        _ if done => None,
        _ if had && !same && line.is_none() => Some(UNKNOWN.into()),
        _ => Some(UNFINISHED.into()),
    };
    let settled = open.is_none() && problems.is_empty();
    let lines: Vec<String> = line.into_iter().chain(open).chain(problems).collect();
    let note = (!lines.is_empty()).then(|| lines.join(" "));
    let file = question(&path);
    let written = match settled {
        true if file.exists() => std::fs::remove_file(&file),
        true => Ok(()),
        false => save(&file, &json!({"text":note})),
    };
    if let Err(e) = written {
        tracing::warn!("{}: {e}", file.display());
    }
    tell(News::Done(login.into(), found, note));
    Ok(())
}
/// What the command could not do, in one line.
fn problem(event: &Value) -> Option<String> {
    let text = event["text"]
        .as_str()
        .filter(|_| event["event"] == "problem")?;
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}
fn refused(code: &str) -> String {
    match code {
        "access_denied" => "You declined this sign-in. Nothing was connected.".into(),
        "expired_token" | "expired" => "The code expired before it was approved.".into(),
        "slow_down" | "rate_limited" => {
            "Too many sign-ins in a short time. Wait a minute, then try again.".into()
        }
        _ => "The server refused this sign-in.".into(),
    }
}
fn offline(origin: &str) -> String {
    format!("{origin} does not answer. Check your connection, then try again.")
}
/// `/connect/<code>` on the server we asked, and nothing more.
fn own_link(link: &str, origin: &str) -> Option<String> {
    let url = reqwest::Url::parse(link).ok()?;
    let code = url.path().strip_prefix("/connect/")?;
    let plain = url.query().is_none() && url.fragment().is_none() && url.username().is_empty();
    let own = url.origin().ascii_serialization() == origin;
    (own && plain && !code.is_empty() && !code.contains('/')).then(|| url.into())
}
/// 32 bytes from the system's generator, by way of the ids it already makes for us.
/// The name of this computer, for the page where a person approves it. The command has the same.
fn host() -> String {
    let asked = || {
        let output = behind("hostname").output().ok()?;
        String::from_utf8(output.stdout).ok()
    };
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(asked)
        .unwrap_or_default();
    match name.trim() {
        "" => "unknown".into(),
        name => name.chars().take(80).collect(),
    }
}
fn random() -> [u8; 32] {
    let ids = [
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
    ];
    let mut hash = Sha256::new();
    ids.iter().for_each(|id| hash.update(id.as_bytes()));
    hash.finalize().into()
}
fn expiry(token: &Value) -> String {
    let seconds = token["expires_in"].as_i64().unwrap_or(0);
    (Utc::now() + Duration::seconds(seconds)).to_rfc3339()
}

enum Posted {
    Ok(Value),
    /// The error code from the server.
    Refused(String),
    /// No usable answer. `sent` when the server may still have acted.
    Lost {
        sent: bool,
    },
}
/// One signed form post, the same bytes the CLI signs.
async fn post(
    http: &reqwest::Client,
    origin: &str,
    path: &str,
    pairs: &[(&str, &str)],
    key: &SigningKey,
    token: &str,
) -> Posted {
    let body = reqwest::Url::parse_with_params("http://form/", pairs)
        .ok()
        .and_then(|u| u.query().map(str::to_owned))
        .unwrap_or_default();
    let at = Utc::now().timestamp().to_string();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let text = ["POST", path, &hex(&body), &hex(token), &at, &nonce].join("\n");
    let sent = http
        .post(format!("{origin}{path}"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .header("X-Zack-Timestamp", at)
        .header("X-Zack-Nonce", nonce)
        .header(
            "X-Zack-Proof",
            URL_SAFE_NO_PAD.encode(key.sign(text.as_bytes()).to_bytes()),
        )
        .timeout(Wait::from_secs(11))
        .body(body)
        .send()
        .await;
    let reply = match sent {
        Ok(reply) => reply,
        Err(e) => {
            return Posted::Lost {
                sent: !e.is_connect(),
            };
        }
    };
    let status = reply.status().as_u16();
    let value: Option<Value> = reply.json().await.ok();
    match (status, value) {
        (200, Some(v)) => Posted::Ok(v),
        (200 | 408 | 500.., _) => Posted::Lost { sent: true },
        (_, v) => {
            let e = &v.unwrap_or_default()["error"];
            let code = e.as_str().or(e["code"].as_str()).unwrap_or_default();
            Posted::Refused(code.into())
        }
    }
}

/// Writes next to the file and renames, so a crash leaves the old or the new one. Owner only.
fn save(path: &Path, value: &Value) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600);
    }
    builder.create(dir)?;
    let new = dir.join(format!("profile-{}.new", uuid::Uuid::new_v4().simple()));
    let written = options.open(&new).and_then(|mut f| {
        f.write_all(value.to_string().as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&new, path)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(new);
    }
    written
}

/// Opens a file for its owner only, also when an earlier version made it for everybody.
fn private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(file)
}

/// The server replays a lost refresh reply for 30 s. Showing the old token later would end the
/// whole sign-in, so an open question older than this counts as the end.
const REPLAY: i64 = 24;

/// Renews the app's own token when it is about to expire, or at once with `stale`, the token that
/// the server just refused. Does nothing for a profile that belongs to the CLI. Only the network
/// can fail here: a sign-in that ended stays in the file without its token.
pub async fn renew(http: &reqwest::Client, path: &Path, stale: Option<&str>) {
    if path.parent().and_then(Path::file_name) != Some("app".as_ref()) {
        return;
    }
    let read = || -> Option<Value> { serde_json::from_slice(&std::fs::read(path).ok()?).ok() };
    let due = |v: &Value| match stale {
        Some(old) => v["access_token"] == old,
        None => {
            let at = v["token_expires_at"].as_str().unwrap_or_default();
            DateTime::parse_from_rfc3339(at)
                .is_ok_and(|at| at.to_utc() - Utc::now() < Duration::seconds(120))
        }
    };
    if !read().is_some_and(|v| due(&v)) {
        return;
    }
    // A second window must not spend the same token.
    let Ok(lock) = private(&path.with_file_name("profile.lock")).map(fork::Held::new) else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    let Some(mut v) = read().filter(due) else {
        return;
    };
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let refresh = text(&v, "refresh_token");
    let key = URL_SAFE_NO_PAD
        .decode(text(&v, "proof_private_key_b64"))
        .ok();
    let key = key.and_then(|k| <[u8; 32]>::try_from(k).ok());
    let (Some(key), false) = (key, refresh.is_empty()) else {
        return;
    };
    let key = SigningKey::from_bytes(&key);
    let origin = text(&v, "origin");
    let open = |v: &Value| {
        let since = v["refresh_unknown_since"].as_str()?;
        DateTime::parse_from_rfc3339(since).ok()
    };
    let over = |v: &Value| {
        open(v).is_some_and(|at| !(0..REPLAY).contains(&(Utc::now() - at.to_utc()).num_seconds()))
    };
    let pairs = [
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT),
        ("refresh_token", &*refresh),
    ];
    for attempt in 0..3 {
        if over(&v) {
            break;
        }
        let began = Utc::now().to_rfc3339();
        match post(http, &origin, "/oauth/token", &pairs, &key, &refresh).await {
            Posted::Ok(new) => {
                for k in ["access_token", "refresh_token"] {
                    v[k] = new[k].clone();
                }
                v["token_expires_at"] = expiry(&new).into();
                v.as_object_mut().map(|o| o.remove("refresh_unknown_since"));
                if let Err(e) = save(path, &v) {
                    tracing::warn!("sign-in not saved: {e}");
                }
                return;
            }
            Posted::Refused(e) if e == "invalid_grant" => {
                v["refresh_token"] = "".into();
                let _ = save(path, &v);
                return;
            }
            Posted::Refused(_) | Posted::Lost { sent: false } => return,
            Posted::Lost { sent: true } => {
                if open(&v).is_none() {
                    v["refresh_unknown_since"] = began.into();
                    let _ = save(path, &v);
                }
            }
        }
        tokio::time::sleep(Wait::from_millis(400 << attempt)).await;
    }
    if over(&v) {
        v["refresh_token"] = "".into();
        let _ = save(path, &v);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// An installer or an update wrote the command a moment ago. Another thread that starts a program
    /// just then still has it open for writing.
    #[tokio::test]
    async fn a_new_command_starts_and_any_other_one_says_why_not() {
        let dir = std::env::temp_dir().join(format!("zack-signin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let options = Options {
            origin: "http://127.0.0.1:1".into(),
            root: dir.join("zack"),
            cli: None,
            browser: false,
            second: Wait::from_secs(1),
        };
        let cli = dir.join("command");
        let mode = |m| std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(m)).unwrap();
        std::fs::write(&cli, "#!/bin/sh\necho '{\"event\":\"done\"}'\n").unwrap();
        mode(0o700);
        let open = std::fs::OpenOptions::new().append(true).open(&cli).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Wait::from_millis(100));
            drop(open);
        });
        let mut agents = Agents::start(&cli, &options).unwrap_or_else(|why| panic!("{why}"));
        let said = agents.next(Wait::from_secs(20)).await.unwrap();
        assert_eq!(said["event"], "done");
        mode(0o600);
        let why = Agents::start(&cli, &options).err().unwrap();
        assert!(why.contains("command does not start: Permission"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
