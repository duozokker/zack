//! Sign-in from inside the app. One approval in the browser covers this window and, through the
//! `zack` command next to it, every agent client on this computer. The person's own sign-in lives
//! in a file of its own, so no agent profile is ever opened as a person.
mod credentials;

use crate::sync::{Login, canonical_origin, http_client};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{Signer, SigningKey};
use rune_update::feed::compare_semver;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use tokio::sync::mpsc as chan;
use zack_proto::{fork, loopback::Loopback, proof};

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
        // Some shells on Windows set a HOME of their own, and other programs do not see it.
        .or_else(|| dir("HOME", ".config/zack").filter(|_| !cfg!(windows)))
        .or_else(|| dir("APPDATA", "zack"))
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
fn had_agents(root: &Path) -> bool {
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
    /// Explicit permission to keep credentials in the private profile.
    pub file_store: bool,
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
    let linked = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/bin/zack"));
    cli_beside(&exe).or_else(|| linked().filter(|p| p.is_file()))
}
/// The command in the same package. Another one belongs to another Zack.
pub fn cli_beside(exe: &Path) -> Option<PathBuf> {
    let here = exe.parent()?;
    let name = format!("zack{}", std::env::consts::EXE_SUFFIX);
    let beside = [here.join(name), here.join("../Resources/bin/zack")];
    beside.into_iter().find(|path| path.is_file())
}
/// The command that the agents get. An AppImage takes its own along when its window closes, so a copy
/// goes where the install line puts it, and on the same list. One that is as new stays, and one that
/// is a link gets its updates from the app behind it. The error is for the person.
fn lasting(cli: &Path, root: &Path) -> Result<PathBuf, String> {
    let dir = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let image = dir("APPDIR").and_then(|at| PathBuf::from(at).canonicalize().ok());
    if !image.is_some_and(|at| cli.canonicalize().is_ok_and(|cli| cli.starts_with(at))) {
        return Ok(cli.into());
    }
    let home = PathBuf::from(dir("HOME").ok_or(t!("signin.there_is_no_home_folder"))?);
    let bin = home.join(".local/bin");
    let there = bin.join("zack");
    let run = |command: &mut Command| {
        let done = fork::patiently(|| command.stdin(Stdio::null()).output());
        let done = done.map_err(|e| format!("{e}"))?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        match done.status.success() {
            true => Ok(text(&done.stdout)),
            false => Err(text(&done.stderr)),
        }
    };
    let said = run(Command::new(&there).arg("--version")).unwrap_or_default();
    let new_enough = said.strip_prefix("zack ").is_some_and(|version| {
        let order = compare_semver(version, crate::platform::VERSION);
        there.is_symlink() || order.is_some_and(Ordering::is_ge)
    });
    if !new_enough {
        let mut install = Command::new(cli);
        install.args(["setup", "install"]).arg(cli);
        install.arg("--bin").arg(&bin);
        install.arg("--apps").arg(home.join("Applications"));
        install.arg("--shell").arg(home.join(".profile"));
        run(install.env("ZACK_HOME", root))?;
    }
    Ok(there)
}

/// An agent from another computer that works on this one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Visitor {
    /// The computer it comes from.
    pub name: String,
    /// The sign-in on this computer that let it in.
    pub profile: String,
}
/// The agents that work on this computer now. Files of the listener say whether to ask at all, because this is looked
/// at all the time.
pub fn agents_at_work(root: &Path) -> Vec<Visitor> {
    let profiles = std::fs::read_dir(root.join("profiles"));
    let told = profiles.into_iter().flatten().flatten().any(|dir| {
        let file = std::fs::read(dir.path().join("road-here.json")).ok();
        let file = file.and_then(|file| serde_json::from_slice::<Value>(&file).ok());
        let all = file.as_ref().and_then(|file| file["visitors"].as_object());
        all.is_some_and(|all| all.values().any(|one| one["agent"] == true))
    });
    let ask = || {
        let mut zack = behind(cli()?);
        zack.args(["computer", "here"]).env("ZACK_HOME", root);
        let done = fork::patiently(|| zack.stdin(Stdio::null()).output()).ok()?;
        serde_json::from_slice(&done.stdout).ok()
    };
    told.then(ask).flatten().unwrap_or_default()
}
/// Ends what agents do on this computer and lets none in any more.
pub fn stop_agents(root: &Path, profile: &str) -> bool {
    let done = || {
        let mut zack = behind(cli()?);
        zack.args(["--profile", profile, "computer", "agents", "off"]);
        zack.env("ZACK_HOME", root);
        fork::patiently(|| zack.stdin(Stdio::null()).output()).ok()
    };
    done().is_some_and(|done| done.status.success())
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
        if options.file_store {
            command.env("ZACK_CREDENTIAL_STORE", "file");
        }
        command
            .args(["connect", "--json", "--url", &options.origin])
            .env("ZACK_HOME", &options.root)
            .env(fork::HELD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let failed =
            |e: std::io::Error| t!("signin.does_not_start", display = cli.display(), e = e);
        let mut child = fork::patiently(|| command.spawn()).map_err(failed)?;
        let out = child
            .stdout
            .take()
            .ok_or(t!("signin.the_command_has_no_output"))?;
        let mut err = child
            .stderr
            .take()
            .ok_or(t!("signin.the_command_has_no_output"))?;
        let (tx, lines) = chan::unbounded_channel();
        let why = std::thread::spawn(move || {
            let mut said = vec![];
            let _ = err.read_to_end(&mut said);
            String::from_utf8_lossy(&said).into_owned()
        });
        std::thread::spawn(move || {
            let mut told = false;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str::<Value>(&line) {
                    told |= event["event"] == "done" || event["event"] == "problem";
                    if tx.send(event).is_err() {
                        return;
                    }
                }
            }
            // One that fails before it gets to its events says why where a terminal shows it. What
            // follows an empty line there is help for somebody who types.
            let why = why.join().unwrap_or_default();
            let why = why.trim().split("\n\n").next().unwrap_or_default();
            if !told && !why.is_empty() {
                let _ = tx.send(json!({"event":"problem","text":why}));
            }
        });
        Ok(Self { child, lines })
    }
    /// The command compares this person with the one that its agents act for. When they stay as they
    /// are, it has no other way to hear what the person ticked.
    fn tell(&mut self, person: &str, chosen: &Value) {
        if let Some(mut input) = self.child.stdin.take() {
            let said = json!({ "person": person, "chosen": chosen });
            let _ = writeln!(input, "{said}");
        }
    }
    async fn next(&mut self, limit: Wait) -> Option<Value> {
        tokio::time::timeout(limit, self.lines.recv()).await.ok()?
    }
}

async fn sign_in(options: &Options, tell: &impl Fn(News)) -> Result<(), String> {
    zack_credentials::check(options.file_store)?;
    let origin = &options.origin;
    let http = http_client(origin)?;
    let had = had_agents(&options.root);
    let mut problems = vec![];
    let agents = options.cli.as_ref();
    let agents = agents.map(|cli| Agents::start(&lasting(cli, &options.root)?, options));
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
        "macos" => t!("signin.mac"),
        "windows" => t!("signin.windows"),
        _ => t!("signin.linux"),
    };
    let label = t!("signin.zack_for", system = system);
    let host = zack_proto::place::computer().unwrap_or("unknown".into());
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
        .ok_or(t!("signin.the_server_sent_a_sign"))?;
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
            .ok_or(t!("signin.the_server_did_not_say"))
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
    let saved = |e: std::io::Error| {
        t!(
            "signin.the_sign_in_was_not",
            display = path.display(),
            e = e
        )
    };
    // Until the command has said how it ended, this is all that is known. A window that closes
    // now finds it at the next start.
    let mut done = options.cli.is_none() && !had;
    if !done {
        let text = if had { UNKNOWN } else { UNFINISHED };
        save(&question(&path), &json!({"text":text})).map_err(saved)?;
    }
    credentials::install(&path, profile, options.file_store)?;
    let login = Login::from_profile(&path)?;

    let person = login.profile.as_ref().map(|p| p.actor_id.to_string());
    let person = person.unwrap_or_default();
    let same = before.as_ref().is_some_and(|e| e["person"] == *person);
    let mixed = before.filter(|_| !same);
    let whose = |e: &Value, k: &str| match e[k].as_str() {
        Some(name) if !name.trim().is_empty() => name.trim().to_owned(),
        _ => t!("signin.somebody_else").to_owned(),
    };
    let (mut found, mut line) = (vec![], None);
    if let Some(agents) = &mut agents {
        agents.tell(&person, &token["chosen"]);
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
                    line = Some(t!("signin.your_agents_act_for_you", name = name));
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
        Some(e) if done && line.is_none() => Some(t!(
            "signin.the_agents_on_this_computer",
            e = whose(e, "name")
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
        "access_denied" => t!("signin.you_declined_this_sign_in").into(),
        "expired_token" | "expired" => t!("signin.the_code_expired_before_it").into(),
        "slow_down" | "rate_limited" => t!("signin.too_many_sign_ins_in").into(),
        _ => t!("signin.the_server_refused_this_sign").into(),
    }
}
fn offline(origin: &str) -> String {
    t!("signin.does_not_answer_check_your", origin = origin)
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
    let text = proof::message("POST", path, body.as_bytes(), token, &at, &nonce);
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
/// the server just refused. Does nothing for a profile that belongs to the CLI. A sign-in that
/// ended stays in its store without a refresh token.
pub async fn renew(http: &reqwest::Client, path: &Path, stale: Option<&str>) {
    if path.parent().and_then(Path::file_name) != Some("app".as_ref()) {
        return;
    }
    let read = || credentials::read(path);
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
    if v["credential_store"].is_null()
        && let Err(e) = credentials::persist(path, &mut v)
    {
        tracing::warn!("sign-in not moved: {e}");
        return;
    }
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
                if let Err(e) = credentials::persist(path, &mut v) {
                    tracing::warn!("sign-in not saved: {e}");
                }
                return;
            }
            Posted::Refused(e) if e == "invalid_grant" => {
                v["refresh_token"] = "".into();
                let _ = credentials::persist(path, &mut v);
                return;
            }
            Posted::Refused(_) | Posted::Lost { sent: false } => return,
            Posted::Lost { sent: true } => {
                if open(&v).is_none() {
                    v["refresh_unknown_since"] = began.into();
                    let _ = credentials::persist(path, &mut v);
                }
            }
        }
        tokio::time::sleep(Wait::from_millis(400 << attempt)).await;
    }
    if over(&v) {
        v["refresh_token"] = "".into();
        let _ = credentials::persist(path, &mut v);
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
            file_store: true,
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
        // One that fails says why, once, and without the help for somebody who types.
        let event = "echo '{\"event\":\"problem\",\"text\":\"No room.\"}'";
        for (says, want) in [
            (
                "printf 'Zack cannot\\nwrite there.\\n\\nUsage: zack\\n' >&2",
                "Zack cannot write there.",
            ),
            (&*format!("{event}; echo 'No room.' >&2"), "No room."),
        ] {
            std::fs::write(&cli, format!("#!/bin/sh\n{says}\nexit 1\n")).unwrap();
            let mut agents = Agents::start(&cli, &options).unwrap_or_else(|why| panic!("{why}"));
            let said = agents.next(Wait::from_secs(20)).await;
            assert_eq!(said.as_ref().and_then(problem).as_deref(), Some(want));
            assert_eq!(agents.next(Wait::from_secs(20)).await, None);
        }
        mode(0o600);
        let why = Agents::start(&cli, &options).err().unwrap();
        assert!(why.contains("command does not start: Permission"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// The agents keep their sign-in when the same person comes again, so they fetch no answer of
    /// their own. The app passes on what the person ticked.
    #[tokio::test]
    async fn the_command_hears_who_signed_in_and_what_was_ticked() {
        approval(true).await;
    }

    #[tokio::test]
    #[ignore = "scripts/test-keyring.sh"]
    async fn keyring_desktop_approval() {
        assert_eq!(
            std::env::var("ZACK_TEST_PRIVATE_KEYRING").as_deref(),
            Ok("1")
        );
        approval(false).await;
    }

    #[tokio::test]
    #[ignore = "scripts/test-keyring.sh"]
    async fn legacy_desktop_refreshes_without_a_bus() {
        assert!(!zack_credentials::file_requested());
        assert!(zack_credentials::check(false).is_err());
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = file(&root);
        let person = "00000000-0000-0000-0000-000000000002";
        let origin = approval_server(person, Value::Null);
        let legacy = json!({
            "profile_id":"test-01234567", "origin":origin, "actor_id":person,
            "connection_id":person, "workspace_id":person, "access_token":"old",
            "refresh_token":"first", "token_expires_at":"2020-01-01T00:00:00Z",
            "proof_private_key_b64":URL_SAFE_NO_PAD.encode([7;32]), "proof_public_key_b64":"public"
        });
        assert!(credentials::install(&path, legacy.clone(), false).is_err());
        assert!(!path.exists());
        save(&path, &legacy).unwrap();
        renew(&http_client(&origin).unwrap(), &path, None).await;
        let saved = credentials::read(&path).unwrap();
        assert_eq!(saved["refresh_token"], "r");
        assert_eq!(saved["profile_id"], legacy["profile_id"]);
        assert!(saved.get("credential_store").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn approval_server(person: &'static str, ticked: Value) -> String {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let own = origin.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let (mut head, mut byte) = (vec![], [0]);
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8(head).unwrap().to_lowercase();
                let length = head.split("content-length: ").nth(1).unwrap();
                let length = length.lines().next().unwrap().parse().unwrap();
                stream.read_exact(&mut vec![0; length]).unwrap();
                let body = match head.starts_with("post /oauth/token") {
                    true => json!({"access_token":"a","refresh_token":"r","expires_in":900,
                        "connection_id":person,"actor_id":person,"workspace_id":person,
                        "chosen":ticked}),
                    false => json!({"device_code":"app","user_code":"BCDF-1234","linked":true,
                        "verification_uri_complete":format!("{own}/connect/1"),"expires_in":60}),
                };
                let body = body.to_string();
                let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json";
                write!(
                    stream,
                    "{head}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        origin
    }

    async fn approval(file_store: bool) {
        let dir = std::env::temp_dir().join(format!("zack-signin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let person = "00000000-0000-0000-0000-000000000002";
        let chosen = json!({"t3":false,"accounts":[1]});
        let origin = approval_server(person, chosen.clone());
        let (cli, said) = (dir.join("command"), dir.join("said"));
        let waits = json!({"event":"waiting","device_code":"agents","person":person,"name":"Ada"});
        let script = format!(
            "#!/bin/sh\necho '{waits}'\nread -r line\nprintf %s \"$line\" > '{}'\necho '{{\"event\":\"done\"}}'\n",
            said.display()
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let options = Options {
            origin,
            root: dir.join("zack"),
            cli: Some(cli),
            browser: false,
            file_store,
            second: Wait::from_millis(100),
        };
        sign_in(&options, &|_| {}).await.unwrap();
        let path = file(&options.root);
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        if file_store {
            assert_eq!(saved["credential_store"], "file");
        } else {
            assert!(saved["credential_store"]["keyring"].is_string());
            for key in ["access_token", "refresh_token", "proof_private_key_b64"] {
                assert!(saved.get(key).is_none());
            }
            assert_eq!(Login::from_profile(&path).unwrap().token, "a");

            // Older commands wrote a generated profile id for the app, too.
            let mut legacy = credentials::read(&path).unwrap();
            zack_credentials::retire(&legacy, &Value::Null).unwrap();
            legacy.as_object_mut().unwrap().remove("credential_store");
            legacy["profile_id"] = "test-01234567".into();
            legacy["access_token"] = "stale".into();
            save(&path, &legacy).unwrap();
            renew(&http_client(&options.origin).unwrap(), &path, Some("stale")).await;
            let moved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(moved["profile_id"], "app");
            assert_eq!(moved["credential_store"], saved["credential_store"]);
            for key in ["access_token", "refresh_token", "proof_private_key_b64"] {
                assert!(moved.get(key).is_none());
            }
            assert_eq!(Login::from_profile(&path).unwrap().token, "a");
        }
        let said = std::fs::read(&said).unwrap();
        let said: Value = serde_json::from_slice(&said).unwrap();
        assert_eq!(said, json!({"person":person,"chosen":chosen}));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
