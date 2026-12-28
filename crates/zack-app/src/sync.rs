//! Live mode. One worker thread owns SQLite and the network: it hydrates from `GET /api/v1/sync`, follows the
//! `GET /api/v1/stream` hints, and sends local writes in order with an idempotency key. The UI thread only
//! exchanges messages with it and never waits.
use crate::model::*;
use crate::state::Snooze;
use crate::store::{self, Delta, Identity, Legacy, Pending, Row, Store};
use crate::theme::Bead;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, mpsc};
use tokio::sync::{Notify, mpsc as chan, watch};
mod pages;
pub(crate) use pages::united;
pub use pages::{Kept, PageCmd, Text};
use zack_proto::{ErrorCode, Id, Seq};

mod suggestion;
const CHANGED_DECISION: &str =
    "This changed before your decision arrived. Check it and decide again if needed.";
const CHANGED_PROPOSAL: &str = "This proposal changed. Read it again before you decide.";

/// Worker to UI.
pub enum News {
    Unreadable(Legacy),
    Db(Box<Db>),
    VaultUnavailable(bool),
    Link {
        offline: bool,
        queued: usize,
        unconfirmed: bool,
    },
    Retired(String),
    UnknownDelivery {
        write: Pending,
        undo: bool,
        original: Option<String>,
    },
    Rejected {
        write: Pending,
        before: Option<Value>,
        stale: bool,
        restored: bool,
        text: String,
    },
    /// An edit of a page that waits for a person.
    Kept(Kept),
    /// Nothing of this page waits for a person any more.
    Settled(String),
    /// Somebody changed a page that was to be archived. It stays, and this is what the person saw.
    Archive {
        page: String,
        seen: Text,
    },
    /// Versions of a page, newest first, as `page.history` returns them.
    History {
        page: String,
        found: Result<Value, String>,
    },
    Say(String),
    /// What stands behind the issue with this id. None if it could not be asked for.
    Proof(String, Option<Option<Proof>>),
    /// The disk did not take an undo, a retry or a choice. Unlike text, nothing of it comes back.
    Refused(String),
    /// Text the last window of this login left behind, right after the first list.
    Drafts(Option<Value>),
    /// The credentials are not those of this workspace identity. Nothing of it may stay on screen.
    Locked(String),
}
enum Cmd {
    Vault(bool),
    Write(Pending, Option<String>, Seen),
    Retry(String, String, Option<Value>),
    Keep(String, bool),
    Undo(Vec<String>),
    /// The proof of an issue is not part of the replica.
    Look(String),
    Page(PageCmd),
    /// Typed text no queue has. Takes the place of what was there.
    Drafts(Option<Value>),
    /// Answers once everything before it is in the store, or with the reason it is not.
    Settle(mpsc::SyncSender<Result<(), String>>),
}

impl Cmd {
    /// Nothing for the server.
    fn stays_here(&self) -> bool {
        matches!(self, Self::Drafts(_) | Self::Settle(_))
    }
}

/// How often a window without work looks for what another one wrote.
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);
const UNSAVED: &str = "Not saved. Check disk space and try again.";
/// How long a window may wait for its own disk before it says so.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(4);

/// Only editable rows travel back with their projection. Editors keep the
/// exact row they opened, even after its pending overlay is acknowledged.
#[derive(Default)]
struct Frame {
    confirmed: bool,
    rows: Vec<Arc<Row>>,
    restores: Option<String>,
}
impl Frame {
    fn row(&self, id: &str) -> Option<&Arc<Row>> {
        self.rows.iter().find(|r| r.id == id)
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    row: Option<Arc<Row>>,
    restores: Option<String>,
    /// The change waited in a closed dialog, so our own writes since then are not part of it.
    waited: bool,
}

impl Seen {
    /// For a change that waits on the disk.
    pub(crate) fn written(&self) -> Value {
        json!({"row": self.row.as_deref(), "restores": self.restores})
    }
    pub(crate) fn waited(v: &Value) -> Self {
        Self {
            row: serde_json::from_value(v["row"].clone()).ok().map(Arc::new),
            restores: v["restores"].as_str().map(String::from),
            waited: true,
        }
    }
    /// Keep the revision from the start of typing, but follow every other
    /// field the editor has just displayed. A later edit may touch both.
    pub(crate) fn follow<const N: usize>(
        &mut self,
        latest: &Self,
        fields: [&str; N],
        typing: [bool; N],
    ) {
        if !typing.contains(&true) {
            self.clone_from(latest);
            return;
        }
        if let (Some(old), Some(new)) = (&mut self.row, &latest.row)
            && old.id == new.id
        {
            for (field, busy) in fields.into_iter().zip(typing) {
                if !busy && old.data[field] != new.data[field] {
                    Arc::make_mut(old).data[field] = new.data[field].clone();
                }
            }
        }
    }
}

/// An edit that still waits for the disk, the edit it replaces, and what its editor showed.
type Unstored = (Pending, Option<String>, Seen);

/// The UI's end of the worker.
pub struct Handle {
    pub origin: String,
    /// Older caches next to the replica that still hold unsent edits.
    pub legacy: Vec<Legacy>,
    /// What the last sign-in left open about the agents on this computer.
    pub agents: Option<String>,
    tx: chan::UnboundedSender<Cmd>,
    /// Tells the worker, which may be waiting for an answer, that there is something for the disk.
    hurry: Arc<Notify>,
    rx: mpsc::Receiver<(u64, News, Frame)>,
    /// Writes handed over. A snapshot that has not seen all of them is stale and skipped.
    sent: u64,
    // The last replica actually delivered to this window.
    frame: Frame,
    reported_stop: bool,
}
impl Handle {
    /// One whose worker is gone.
    #[cfg(test)]
    pub(crate) fn ended() -> Self {
        let (tx, _) = chan::unbounded_channel();
        Self {
            origin: String::new(),
            legacy: vec![],
            agents: None,
            tx,
            hurry: Arc::new(Notify::new()),
            rx: mpsc::channel().1,
            sent: 0,
            frame: Frame::default(),
            reported_stop: false,
        }
    }
    pub(crate) fn current(&self, p: &Pending) -> Option<&Value> {
        let row = self.frame.row(p.subject())?;
        (p.decision_kind().or_else(|| store::replacement(&p.op)) == Some(row.kind.as_str()))
            .then_some(&row.data)
    }

    /// Approval applies the proposal as submitted. Retrying cannot change
    /// its frozen base if the issue or page has moved on.
    pub(crate) fn changed_target(&self, proposal: &Value) -> bool {
        let input = &proposal["input"];
        self.frame.confirmed
            && input["expected"].is_string()
            && input["id"]
                .as_str()
                .and_then(|id| self.frame.row(id))
                .is_some_and(|target| input["expected"] != target.rev)
    }

    pub(crate) fn confirmed(&self) -> bool {
        self.frame.confirmed
    }

    fn submit(&mut self, cmd: Cmd) {
        let urgent = matches!(
            &cmd,
            Cmd::Write(..) | Cmd::Retry(..) | Cmd::Keep(..) | Cmd::Undo(..) | Cmd::Page(..)
        );
        if self.tx.send(cmd).is_ok() {
            self.frame.confirmed = false;
            self.sent += 1;
            if urgent {
                self.hurry.notify_one();
            }
        } else {
            self.reported_stop = false;
        }
    }
    /// Waits until every edit handed over is on this disk. Never waits for the network. Before a
    /// window goes: what only the memory of this process holds goes with it.
    pub fn settle(&mut self) -> Result<(), String> {
        let (answer, done) = mpsc::sync_channel(1);
        if self.tx.send(Cmd::Settle(answer)).is_err() {
            return Err("Sync stopped. Your last change may not be saved.".into());
        }
        self.hurry.notify_one();
        done.recv_timeout(SETTLE)
            .unwrap_or_else(|_| Err("Zack is still saving your last change.".into()))
    }
    /// Not a write: nobody but this disk hears of it.
    pub fn drafts(&mut self, drafts: Option<Value>) {
        if self.tx.send(Cmd::Drafts(drafts)).is_ok() {
            self.hurry.notify_one();
        }
    }
    /// The worker ended, so waiting any longer saves nothing.
    pub fn gone(&self) -> bool {
        self.tx.is_closed()
    }
    pub fn send(&mut self, op: &str, base_rev: String, input: Value) -> String {
        self.send_replacing(op, base_rev, input, None)
    }
    pub fn send_replacing(
        &mut self,
        op: &str,
        base_rev: String,
        input: Value,
        replaces: Option<String>,
    ) -> String {
        self.send_seen(op, base_rev, input, replaces, None)
    }
    pub(crate) fn seen(&self, id: &str) -> Seen {
        Seen {
            row: self.frame.row(id).cloned(),
            restores: self.frame.restores.clone(),
            waited: false,
        }
    }
    pub(crate) fn send_seen(
        &mut self,
        op: &str,
        mut base_rev: String,
        mut input: Value,
        replaces: Option<String>,
        seen: Option<Seen>,
    ) -> String {
        let id = input["id"].as_str().unwrap_or_default();
        let mut seen = seen.unwrap_or_else(|| self.seen(id));
        seen.row = seen
            .row
            .filter(|r| r.id == id && Some(r.kind.as_str()) == store::replacement(op));
        if let Some(row) = &seen.row
            && row.rev.parse::<u64>().ok() < base_rev.parse::<u64>().ok()
        {
            base_rev.clone_from(&row.rev);
            input["expected"] = json!(base_rev);
        }
        let key = uuid::Uuid::new_v4().to_string();
        let write = Pending {
            key: key.clone(),
            op: op.into(),
            input,
            base_rev,
        };
        // Another editor may open before the worker publishes the queued overlay.
        if let Some(fields) = write.patch()
            && let mut rows = self.frame.rows.iter_mut()
            && let Some(row) = rows.find(|r| r.id == write.subject())
        {
            let row = Arc::make_mut(row);
            for (name, value) in fields {
                row.data[name] = value;
            }
        }
        self.submit(Cmd::Write(write, replaces, seen));
        key
    }
    pub fn retry(&mut self, key: String) -> String {
        self.retry_reviewed(key, None)
    }
    pub(crate) fn retry_reviewed(&mut self, key: String, reviewed: Option<Value>) -> String {
        let new_key = uuid::Uuid::new_v4().to_string();
        self.submit(Cmd::Retry(key, new_key.clone(), reviewed));
        new_key
    }
    pub fn keep(&mut self, key: String, kept: bool) {
        self.submit(Cmd::Keep(key, kept));
    }
    pub fn vault(&mut self, open: bool) {
        self.submit(Cmd::Vault(open));
    }
    /// Answered by [`News::Proof`].
    pub fn look(&mut self, issue: String) {
        self.submit(Cmd::Look(issue));
    }
    pub fn page(&mut self, ask: PageCmd) {
        self.submit(Cmd::Page(ask));
    }
    /// Show what the replica has, without what the window changed on its own.
    pub fn refresh(&mut self) {
        self.page(PageCmd::Refresh);
    }
    pub fn undo(&mut self, keys: Vec<String>) {
        self.submit(Cmd::Undo(keys));
    }
    pub fn drain(&mut self) -> Vec<News> {
        if self.tx.is_closed() {
            if self.reported_stop {
                return vec![];
            }
            self.reported_stop = true;
            self.frame = Frame::default();
            return vec![News::Locked(
                "Sync stopped. Restart Zack and check your last change before retrying.".into(),
            )];
        }
        let sent = self.sent;
        self.rx
            .try_iter()
            .filter_map(|(seen, n, frame)| {
                if matches!(n, News::Db(_)) {
                    if seen < sent {
                        return None;
                    }
                    self.frame = frame;
                } else if matches!(n, News::Locked(_)) {
                    self.frame = Frame::default();
                }
                Some(n)
            })
            .collect()
    }
}

pub const MISMATCH: &str =
    "Credentials do not match this workspace identity — reconnect or restart Zack";
pub const SIGNED_OUT: &str = "Your sign-in has ended. What you changed waits on this device.";
pub const UNCONFIRMED: &str = "The server did not confirm this sign-in.";

/// What a proof in the store stands for: whoami named exactly this workspace, actor and connection,
/// and a complete, checked snapshot replaced whatever rows were there before.
///
/// Older proofs count for nothing. `whoami-v2:` was also written after an empty answer or a delta,
/// over rows that had been served to another installation. Those without a version only stood for an
/// actor whose directory listed the connection.
const PROOF: &str = "whoami-v3:";

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}
/// Scheme, host and port only, by the same rules as `normalize_origin` in the CLI: HTTPS, or plain
/// HTTP on this machine.
pub fn canonical_origin(url: &str) -> Result<String, String> {
    let url = url.trim();
    let parsed = if url.contains("://") {
        Url::parse(url)
    } else {
        Url::parse(url).or_else(|_| Url::parse(&format!("https://{url}")))
    }
    .ok();
    // Only scheme and host are repeated. Anything else in the input may be a password.
    let shown = parsed
        .as_ref()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map_or_else(|| "this".into(), |u| u.origin().ascii_serialization());
    let bad = |why: &str| format!("Cannot use {shown} as the Zack URL. {why}");
    let example = "Example: https://zack.example.com";
    let parsed = parsed.ok_or_else(|| bad(example))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(bad("Leave out user name and password."));
    }
    match parsed.scheme() {
        "https" if parsed.host_str().is_some() => {}
        "http" if is_loopback(&parsed) => {}
        "http" => return Err(bad("Use https outside this machine.")),
        _ => return Err(bad(example)),
    }
    Ok(parsed.origin().ascii_serialization())
}
/// Never follows a redirect, and speaks plain HTTP to this machine only.
pub fn http_client(origin: &str) -> Result<reqwest::Client, String> {
    let url = Url::parse(origin).map_err(|e| e.to_string())?;
    let builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10));
    let builder = if is_loopback(&url) {
        // A configured proxy must never see plaintext loopback traffic.
        builder.no_proxy()
    } else {
        builder.https_only(true)
    };
    builder.build().map_err(|e| e.to_string())
}

/// The file a login came from, and whom it named when it was read.
#[derive(Clone)]
pub struct Profile {
    pub path: std::path::PathBuf,
    pub workspace_id: Id,
    pub actor_id: Id,
    pub connection_id: Id,
}

/// Who we are to the server: a bearer token, and for bound profiles the installation key.
#[derive(Clone)]
pub struct Login {
    pub origin: String,
    pub token: String,
    pub key: Option<SigningKey>,
    /// Where token and key came from. The CLI renews the token there every few minutes.
    pub profile: Option<Profile>,
}
impl Login {
    /// A profile file: the person's own, which `signin` writes and renews, or one named by a flag,
    /// which belongs to the CLI and is only read here.
    pub fn from_profile(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let field = |k: &str| {
            v[k].as_str()
                .map(str::to_string)
                .ok_or(format!("{}: no {k}", path.display()))
        };
        let id = |k: &str| {
            field(k)?
                .parse::<Id>()
                .map_err(|_| format!("{}: invalid {k}", path.display()))
        };
        let key = match v["proof_private_key_b64"].as_str() {
            None | Some("") => None,
            Some(k) => Some(
                URL_SAFE_NO_PAD
                    .decode(k)
                    .ok()
                    .and_then(|b| <[u8; 32]>::try_from(b).ok())
                    .ok_or(format!("{}: invalid installation key", path.display()))?,
            ),
        };
        Ok(Self {
            origin: canonical_origin(&field("origin")?)
                .map_err(|e| format!("{}: {e}", path.display()))?,
            token: field("access_token")?,
            key: key.map(|k| SigningKey::from_bytes(&k)),
            profile: Some(Profile {
                path: path.into(),
                workspace_id: id("workspace_id")?,
                actor_id: id("actor_id")?,
                connection_id: id("connection_id")?,
            }),
        })
    }
    /// Whose replica this login may open.
    pub fn identity(&self) -> Identity {
        let origin = self.origin.clone();
        match &self.profile {
            Some(p) => Identity {
                origin,
                workspace_id: p.workspace_id.to_string(),
                actor_id: p.actor_id.to_string(),
                connection_id: p.connection_id.to_string(),
            },
            // A bare token names nobody, so every token gets a replica of its own.
            None => Identity {
                origin,
                workspace_id: String::new(),
                actor_id: String::new(),
                connection_id: format!("token-{}", store::hex(format!("zack-app\n{}", self.token))),
            },
        }
    }
    /// The login as its file has it now, still to be confirmed by the server. An unreadable file
    /// keeps the one we have, but only while that is in use: `strict` when it was given up, because
    /// then the file may be the one of somebody else that is just being written. None when the file names another server, workspace, actor or
    /// connection, or its token was issued to another one than it says.
    fn renewed(&self, strict: bool) -> Res<Option<Self>> {
        let file = self.profile.as_ref().map(|p| Self::from_profile(&p.path));
        let new = match file {
            Some(Ok(new)) => new,
            Some(Err(e)) if strict => return Err(Fail::Later(e)),
            _ => self.clone(),
        };
        Ok((new.identity() == self.identity() && new.token_fits()).then_some(new))
    }
    fn reload(&self) -> Option<Self> {
        self.renewed(false).ok().flatten()
    }
    fn same_credentials(&self, other: &Self) -> bool {
        let key = |l: &Self| l.key.as_ref().map(SigningKey::to_bytes);
        self.token == other.token && key(self) == key(other)
    }
    /// False when the token says itself that it is for another workspace or connection.
    fn token_fits(&self) -> bool {
        match (&self.profile, claims(&self.token)) {
            (Some(p), Some(told)) => told == (p.workspace_id, p.connection_id),
            _ => true,
        }
    }
    /// What the store remembers of a confirmed login. The installation key outlives the token, which
    /// is renewed every few minutes. A login that cannot be tied to its connection without the
    /// server counts for exactly one token.
    fn installation(&self) -> String {
        let hash = match (&self.key, claims(&self.token)) {
            (Some(key), Some(_)) => store::hex(key.verifying_key().as_bytes()),
            _ => store::hex(format!("zack-app\n{}", self.token)),
        };
        format!("{PROOF}{hash}")
    }
    /// Ask the server whose credentials these are. Return the actor when it names exactly the workspace, actor and
    /// connection of the profile. The actor alone is not enough: one person can have several live
    /// installations, and what is queued here belongs to one of them.
    async fn confirm(&self, http: &reqwest::Client) -> Res<Option<Id>> {
        if !self.token_fits() {
            return Ok(None);
        }
        let target = "/api/v1/whoami";
        let r = http.get(self.url(target).map_err(Fail::Later)?);
        let r = self.sign(r, "GET", target, b"");
        let me = reply(r.timeout(std::time::Duration::from_secs(30))).await?;
        let id = |k: &str| me[k].as_str()?.parse::<Id>().ok();
        let (Some(workspace), Some(actor), Some(connection)) =
            (id("workspace"), id("actor"), id("connection"))
        else {
            return Ok(None);
        };
        // A bare token claims to be nobody, and its replica is bound to the token itself.
        Ok(self
            .profile
            .as_ref()
            .is_none_or(|p| {
                (workspace, actor, connection) == (p.workspace_id, p.actor_id, p.connection_id)
            })
            .then_some(actor))
    }
    async fn post(
        &self,
        http: &reqwest::Client,
        op: &str,
        key: Option<&str>,
        restores: Option<&str>,
        body: Vec<u8>,
    ) -> Res<Value> {
        let target = format!("/api/v1/op/{op}");
        let r = http.post(self.url(&target).map_err(Fail::Later)?);
        let mut r = self
            .sign(r, "POST", &target, &body)
            .header("Content-Type", "application/json")
            .timeout(std::time::Duration::from_secs(30));
        if let Some(key) = key {
            r = r.header("Idempotency-Key", key);
        }
        if let Some(restores) = restores {
            r = r.header("If-Zack-Restore", restores);
        }
        response(r.body(body), Some(op)).await
    }
    /// The only way to an address for a request, so none leaves for an origin we may not use.
    fn url(&self, target: &str) -> Result<String, String> {
        Ok(format!("{}{target}", canonical_origin(&self.origin)?))
    }
    fn sign(
        &self,
        r: reqwest::RequestBuilder,
        method: &str,
        target: &str,
        body: &[u8],
    ) -> reqwest::RequestBuilder {
        let r = r.bearer_auth(&self.token);
        let Some(key) = &self.key else { return r };
        let (at, nonce) = (
            Utc::now().timestamp().to_string(),
            uuid::Uuid::new_v4().simple().to_string(),
        );
        let text = [
            method,
            target,
            &store::hex(body),
            &store::hex(&self.token),
            &at,
            &nonce,
        ]
        .join("\n");
        r.header("X-Zack-Timestamp", at)
            .header("X-Zack-Nonce", nonce)
            .header(
                "X-Zack-Proof",
                URL_SAFE_NO_PAD.encode(key.sign(text.as_bytes()).to_bytes()),
            )
    }
}

/// Workspace and connection an access token was issued to. The layout is `access_token` in the
/// server: workspace, family, connection, expiry, then the server's signature. Only the server can
/// check that, so this alone proves nothing. None for other kinds of token.
fn claims(token: &str) -> Option<(Id, Id)> {
    let bytes = URL_SAFE_NO_PAD
        .decode(token.strip_prefix("zack_at_")?)
        .ok()
        .filter(|b| b.len() == 88)?;
    let id = |at: usize| Id::from_slice(&bytes[at..at + 16]).ok();
    Some((id(0)?, id(32)?))
}

/// Start the worker. `wake` runs after every message. Refuses an origin we may not use and a replica
/// of another login, before anything is shown or sent.
pub fn start(
    login: Login,
    path: Option<std::path::PathBuf>,
    wake: impl Fn() + Send + 'static,
) -> Result<Handle, String> {
    let login = Login {
        origin: canonical_origin(&login.origin)?,
        ..login
    };
    let http = http_client(&login.origin)?;
    let broken = |e| format!("local replica: {e}");
    let mut store = Store::open(path.as_deref()).map_err(broken)?;
    let file = path.unwrap_or_default();
    if !store.bind(&login.identity()).map_err(broken)?
        && !store.same_person(&login.identity()).map_err(broken)?
    {
        return Err(format!("{} belongs to another login", file.display()));
    }
    let legacy = file.parent().map(|dir| store::legacy(dir, &file));
    let profile = login.profile.as_ref();
    let agents = profile.and_then(|p| crate::signin::still_open(&p.path));
    let (tx, cmds) = chan::unbounded_channel();
    let (out, rx) = mpsc::channel();
    let origin = login.origin.clone();
    let hurry = Arc::new(Notify::new());
    let hurried = hurry.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("zack-sync".into())
        .spawn(move || {
            let mut w = Worker::new(login, http, store, out, Box::new(wake), cmds, hurried);
            rt.block_on(w.run());
            w.store.close();
        })
        .map_err(|e| e.to_string())?;
    Ok(Handle {
        origin,
        legacy: legacy.unwrap_or_default(),
        agents,
        tx,
        hurry,
        rx,
        sent: 0,
        frame: Frame::default(),
        reported_stop: false,
    })
}

struct Worker {
    /// Nothing is sent with it before `proven`.
    login: Login,
    http: reqwest::Client,
    store: Store,
    out: mpsc::Sender<(u64, News, Frame)>,
    wake: Box<dyn Fn() + Send>,
    seen: u64,
    cmds: chan::UnboundedReceiver<Cmd>,
    hurry: Arc<Notify>,
    /// Issues whose proof the window waits for. A round asks for them at its end.
    looks: Vec<String>,
    rejected: Vec<News>,
    /// Edits the disk did not take. They stay on screen, and every round tries again.
    unstored: Vec<Unstored>,
    /// The same for edits of a page that wait for a person.
    unkept: Vec<Kept>,
    /// Queued writes that no request has carried yet, so they may still change.
    unsent: HashSet<String>,
    /// Pages whose versions somebody wants to see, and from where on.
    asks: Vec<(String, Option<String>)>,
    /// Pages we archived, as the server put them away. It shows them to nobody.
    away: HashMap<String, Value>,
    /// Pages with a question from before a restore. It is asked once the restored rows are here.
    held: std::collections::BTreeSet<String>,
    /// Which edit of a page the window was last told to ask about, and whether it is being saved.
    told: std::collections::BTreeMap<String, (String, bool)>,
    /// Server receipts keyed by the exact local write that produced them.
    done: HashMap<String, store::UndoReceipt>,
    uncertain: HashSet<String>,
    // A second command can arrive while the first is already in flight.
    own_revs: HashMap<String, (Vec<String>, String)>,
    // Live metadata from key.list. Never persisted in the replica.
    leases: HashMap<String, Value>,
    vault_open: bool,
    leases_dirty: bool,
    offline: bool,
    unconfirmed: bool,
    /// The server confirmed that `login` is the identity the store is bound to.
    proven: bool,
    resumed: bool,
    actor: Option<Id>,
    /// What the window was last given, so the next time only what changed is built.
    built: Built,
    /// The rows may be on screen.
    shown: bool,
    /// The credentials were refused or are somebody else's. Until a pull works again, no row is
    /// shown.
    locked: bool,
    /// Locked only because nobody answered. A definite answer may still replace the reason.
    unanswered: bool,
    /// The same for typed text.
    undrafted: Option<Option<Value>>,
    seen_drafts: Option<Value>,
    /// Why an edit that went back to the person is in no queue.
    unsaved: Option<String>,
    /// The last flush changed something the window has not been told yet.
    stale: bool,
    /// `Store::others` when the window was last told.
    others: i64,
    /// The confirmed login, for the hint stream.
    logins: watch::Sender<Option<Login>>,
}

/// Why a request did not work.
enum Fail {
    Uncertain,
    /// No answer or a temporary one. Keep the write and try again.
    Later(String),
    /// The server said no.
    No(Value),
    /// The server refused a request and then, asked again, who we are. With the reason for the person.
    Lost(&'static str),
    /// The replica must start over.
    Reset,
}
type Res<T> = Result<T, Fail>;
/// The server refused who we are, not only what we asked for.
fn signed_out(e: &Value) -> bool {
    matches!(e["code"].as_str(), Some("unauthenticated" | "forbidden"))
}
/// Why a sign-in was not admitted, for the person.
fn refusal<T>(admitted: &Res<T>) -> &'static str {
    match admitted {
        Ok(_) => MISMATCH,
        Err(Fail::No(e)) if signed_out(e) => SIGNED_OUT,
        Err(_) => UNCONFIRMED,
    }
}
fn sql(e: rusqlite::Error) -> Fail {
    Fail::Later(format!("local replica: {e}"))
}

impl Worker {
    fn new(
        login: Login,
        http: reqwest::Client,
        store: Store,
        out: mpsc::Sender<(u64, News, Frame)>,
        wake: Box<dyn Fn() + Send>,
        cmds: chan::UnboundedReceiver<Cmd>,
        hurry: Arc<Notify>,
    ) -> Self {
        let actor = login.profile.as_ref().map(|p| p.actor_id);
        Self {
            login,
            http,
            store,
            out,
            wake,
            hurry,
            unstored: vec![],
            unkept: vec![],
            undrafted: None,
            seen_drafts: None,
            unsaved: None,
            seen: 0,
            cmds,
            looks: Vec::new(),
            rejected: Vec::new(),
            unsent: HashSet::new(),
            asks: Vec::new(),
            away: HashMap::new(),
            held: Default::default(),
            told: Default::default(),
            done: HashMap::new(),
            uncertain: HashSet::new(),
            own_revs: HashMap::new(),
            leases: HashMap::new(),
            vault_open: false,
            leases_dirty: true,
            offline: false,
            unconfirmed: false,
            proven: false,
            resumed: false,
            actor,
            built: Built::default(),
            shown: false,
            locked: false,
            unanswered: false,
            stale: false,
            others: 0,
            logins: watch::Sender::new(None),
        }
    }
    fn tell(&self, n: News) {
        self.tell_at(n, Frame::default());
    }
    fn tell_at(&self, n: News, frame: Frame) {
        if self.out.send((self.seen, n, frame)).is_ok() {
            (self.wake)();
        }
    }
    fn link(&self) {
        if !self.owned() {
            return;
        }
        let Ok(pending) = self.store.pending() else {
            return self.tell(News::Say(
                "Cannot read the queue. Check disk space and restart Zack.".into(),
            ));
        };
        let queued = pending.len() + self.unstored.len();
        self.tell(News::Link {
            offline: self.offline,
            queued,
            unconfirmed: self.unconfirmed,
        });
    }
    fn owned(&self) -> bool {
        let owned = self.store.belongs_to(&self.login.identity());
        let owned = owned.unwrap_or(false);
        if !owned {
            tracing::warn!("the local replica belongs to another login");
        }
        owned
    }
    /// Take over what the profile file has now, once the server confirmed whose it is. Every request
    /// comes after this. False when the credentials are not those of this replica. Shows nothing yet.
    async fn admit(&mut self) -> Res<bool> {
        let file = self.login.profile.as_ref().map(|p| p.path.clone());
        if let Some(file) = &file {
            let http = self.http.clone();
            self.receiving(crate::signin::renew(&http, file, None))
                .await;
        }
        let Some(new) = self
            .login
            .renewed(self.locked)?
            .filter(|_| !self.resumed || self.owned())
        else {
            return Ok(false);
        };
        if !self.proven || !new.same_credentials(&self.login) {
            let http = self.http.clone();
            let mut new = new;
            let mut confirmed = self.receiving(new.confirm(&http)).await;
            // The clock may be wrong, or the server ended this token early.
            if matches!(&confirmed, Err(Fail::No(e)) if signed_out(e))
                && let Some(file) = &file
            {
                self.receiving(crate::signin::renew(&http, file, Some(&new.token)))
                    .await;
                let next = self.login.renewed(self.locked)?;
                if let Some(next) = next.filter(|n| n.token != new.token) {
                    new = next;
                    confirmed = self.receiving(new.confirm(&http)).await;
                }
            }
            if matches!(confirmed, Ok(None) | Err(Fail::No(_))) {
                self.disprove(&new);
            }
            let Some(actor) = confirmed? else {
                return Ok(false);
            };
            if !self.resumed {
                if new.reload().is_none() || !self.store.resume(&new.identity()).map_err(sql)? {
                    return Ok(false);
                }
                self.resumed_work();
            }
            self.stale |= self.actor != Some(actor);
            self.actor = Some(actor);
            self.login = new;
            self.proven = true;
        }
        self.logins.send_if_modified(|l| {
            let new = !l.as_ref().is_some_and(|l| l.same_credentials(&self.login));
            if new {
                *l = Some(self.login.clone());
            }
            new
        });
        Ok(true)
    }
    /// The server refused this login. The next start may not show rows for it either before the
    /// server confirms it again.
    fn disprove(&mut self, login: &Login) {
        // A full disk is no reason to keep the window open.
        if let Err(e) = self.store.disprove(&login.installation()) {
            tracing::warn!("local replica: {e}");
        }
    }
    /// Open the window. Only after a pull: the server can know a login and still give it nothing, and
    /// rows without a proof are only ours once a complete snapshot has replaced them.
    fn show(&mut self) {
        let installation = self.login.installation();
        if !self.store.is_proven(&installation).unwrap_or(false)
            && let Err(e) = self.store.prove(&installation)
        {
            tracing::warn!("local replica: {e}");
        }
        (self.locked, self.unanswered) = (false, false);
        if !std::mem::replace(&mut self.shown, true) {
            self.tell_kept();
            self.publish();
            self.restore_conflicts();
        }
    }

    fn restore_conflicts(&mut self) {
        if !self.shown || !self.owned() {
            return;
        }
        let Ok(rows) = self.store.conflicts() else {
            return self.tell(News::Say(
                "Cannot read unsaved edits. Check disk space and restart Zack.".into(),
            ));
        };
        for (key, local, error) in rows {
            let input = &local["input"];
            let op = local["op"].as_str().unwrap_or_default();
            let stale = error["code"] == "stale_revision";
            let write = Pending {
                key,
                op: op.into(),
                input: input.clone(),
                base_rev: input["expected"].as_str().unwrap_or("0").into(),
            };
            if error["code"] == "delivery_unknown" {
                self.tell(News::UnknownDelivery {
                    write,
                    undo: local["undo"] == true,
                    original: local["undo_text"].as_str().map(String::from),
                });
                continue;
            }
            // Edits of a page are shown in the page.
            if pages::kept(&write, &error).is_some() {
                continue;
            }
            let restored = error["code"] == "cursor_expired";
            let decision = stale && write.is_decision();
            // The form with the evidence says nothing about what was wrong with it.
            let why = error["message"].as_str();
            let why = why.filter(|_| input["evidence"].is_object());
            let why = why.map(|why| format!("Not saved: {why}"));
            if restored || write.reviewable(stale) {
                let rejection = News::Rejected {
                    write,
                    before: local.get("before").filter(|b| b.is_object()).cloned(),
                    stale,
                    restored,
                    text: if decision {
                        CHANGED_DECISION
                    } else if restored {
                        "Workspace changed. Review your unsaved edit before retrying."
                    } else {
                        why.as_deref().unwrap_or("Not saved. Review your edit.")
                    }
                    .into(),
                };
                // On restart the refusal can already be on disk while the
                // replica still belongs to the previous restore generation.
                if restored {
                    self.stale = true;
                    self.rejected.push(rejection);
                } else {
                    self.tell(rejection);
                }
            }
        }
        match self.store.drafts() {
            Ok(d) => {
                self.seen_drafts = d.clone();
                self.tell(News::Drafts(d));
            }
            Err(e) => tracing::warn!("drafts not read: {e}"),
        }
    }
    /// Clear the screen and keep the queue where it is. Whatever comes next has to be confirmed anew,
    /// the credentials used so far included.
    fn lock(&mut self, text: String) {
        (self.locked, self.shown, self.proven) = (true, false, false);
        self.unanswered = false;
        self.logins.send_replace(None);
        self.tell(News::Locked(text));
    }
    /// Lock for a reason the server gave, unless the window already shows one.
    fn refuse(&mut self, text: &str) {
        if !self.locked || self.unanswered {
            self.lock(text.into());
        }
    }
    /// Whether the store has rows that this login was never confirmed for.
    fn withheld(&self) -> bool {
        !self.shown && self.store.rows().is_ok_and(|r| !r.is_empty())
    }
    /// The server refused one request. Ask it again whose login this is: only when it still names
    /// this identity was the refusal about the request alone.
    async fn recheck(&mut self) -> Res<()> {
        let (login, http) = (self.login.clone(), self.http.clone());
        match self.receiving(login.confirm(&http)).await {
            Ok(Some(actor)) if self.actor == Some(actor) => Ok(()),
            Err(e @ (Fail::Later(_) | Fail::Reset)) => Err(e),
            refused => Err(Fail::Lost(refusal(&refused))),
        }
    }
    /// Whether another window of the same person changed the disk since the last look.
    fn written_elsewhere(&mut self) -> bool {
        let now = self.store.others().unwrap_or(self.others);
        std::mem::replace(&mut self.others, now) != now
    }
    fn publish(&mut self) {
        if !self.shown || !self.owned() {
            return;
        }
        self.stale = false;
        self.written_elsewhere();
        let Ok(store::View {
            mut rows,
            mut pending,
            restores,
        }) = self.store.view()
        else {
            self.stale = true;
            return self.tell(News::Say(
                "Cannot read local changes. Check disk space and restart Zack.".into(),
            ));
        };
        pending.extend(self.unstored.iter().map(|w| w.0.clone()));
        for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
            if let Some(leases) = self.leases.get(&r.id) {
                Arc::make_mut(r).data["leases"] = leases.clone();
            }
        }
        let mut rows = overlay(rows, &pending);
        let today = Local::now().date_naive();
        let db = project_rows(&rows, today, self.actor, &mut self.built);
        // Never report a queued, optimistic answer as the server's decision.
        let waiting: HashSet<_> = pending.iter().map(Pending::subject).collect();
        rows.retain(|r| {
            store::REPLACEMENTS.iter().any(|&(_, kind)| r.kind == kind)
                || matches!(r.kind.as_str(), "request" | "proposal")
                    && !waiting.contains(r.id.as_str())
        });
        // An optimistic value never grants consent to a newer revision underneath it.
        for p in &pending {
            if store::replacement(&p.op).is_some()
                && p.input.get("evidence").is_none()
                && let Some(row) = rows.iter_mut().find(|r| r.id == p.subject())
                && p.base_rev.parse::<u64>().ok() < row.rev.parse::<u64>().ok()
            {
                Arc::make_mut(row).rev.clone_from(&p.base_rev);
            }
        }
        self.tell_at(
            News::Db(Box::new(db)),
            Frame {
                confirmed: pending.is_empty(),
                rows,
                restores,
            },
        );
        self.tell_elsewhere();
    }

    // Keep the request alive. Cancelling a POST loses its receipt, and
    // publishing during a pull can show rows before access is confirmed.
    async fn receiving<T>(&mut self, reply: impl Future<Output = T>) -> T {
        tokio::pin!(reply);
        loop {
            tokio::select! {
                biased;
                result = &mut reply => return result,
                () = self.hurry.notified() => {
                    // All of them, whatever is on screen by now: nobody tells us about them again.
                    while let Ok(c) = self.cmds.try_recv() {
                        self.meanwhile(c);
                    }
                }
            }
        }
    }
    /// A command that arrives while a request is on its way. It is on the disk at once, and the round
    /// after this one asks the server.
    fn meanwhile(&mut self, c: Cmd) {
        if self.note(c) && self.shown {
            self.stay_open(&Ok(self.login.reload().is_some()));
            self.stale = true;
        }
    }

    fn resumed_work(&mut self) {
        self.resumed = true;
        for file in std::mem::take(&mut self.store.unreadable) {
            self.tell(News::Unreadable(file));
        }
    }

    async fn run(&mut self) {
        // Import before the first Drafts message. The editor must never be replaced
        // after the person starts typing. Recheck the proof under the import lock.
        if let Some(known) = self.login.reload()
            && self.owned()
        {
            let proof = known.installation();
            match self.store.is_proven(&proof).and_then(|confirmed| {
                if confirmed {
                    self.store.resume_for(&known.identity(), Some(&proof))
                } else {
                    Ok(false)
                }
            }) {
                Ok(true) => {
                    self.resumed_work();
                    self.shown = true;
                    self.tell_kept();
                }
                Ok(false) => {}
                Err(e) => {
                    self.failed(sql(e));
                }
            }
        }
        self.publish();
        self.restore_conflicts();
        let (hint, mut hints) = chan::channel::<()>(1);
        // Subscribe before the first pull, so nothing falls in between.
        tokio::spawn(stream(self.logins.subscribe(), self.http.clone(), hint));
        let mut wait = 1;
        loop {
            self.unconfirmed = false;
            let seen = self.seen;
            let ok = self.round().await;
            self.offline = !ok;
            // Deliver the comparison after the refreshed projection. A locked
            // window will recover it from SQLite only after readmission.
            for rejection in std::mem::take(&mut self.rejected) {
                if !self.shown {
                    continue;
                }
                // Retry copies the restore counter from the replica. Let
                // the person review the replacement only once it arrived.
                if !ok && matches!(rejection, News::Rejected { restored: true, .. }) {
                    self.rejected.push(rejection);
                } else {
                    self.tell(rejection);
                }
            }
            self.link();
            // After the link: that lets the window ask again for what could not be loaded.
            for issue in std::mem::take(&mut self.looks) {
                let found = if ok { self.proof(&issue).await } else { None };
                self.tell(News::Proof(issue, found));
            }
            // What was asked during a round that went well is answered in the next one, right below.
            if !ok {
                self.answer(false).await;
            }
            // A round that failed has shown nothing of what was done meanwhile, here or in another
            // window, and the next one may fail as well.
            if self.written_elsewhere() || (!ok && self.seen != seen) {
                self.publish();
            }
            // An edit may have arrived after the last flush, during the pull.
            if self.seen != seen {
                continue;
            }
            // A closed window should not stay closed for a minute after the CLI renewed the token.
            wait = if ok { 1 } else { (wait * 2).min(60) };
            let pause = if ok { 60 } else { wait };
            let pause = tokio::time::sleep(std::time::Duration::from_secs(pause));
            tokio::pin!(pause);
            loop {
                tokio::select! {
                    c = self.cmds.recv() => {
                        let Some(c) = c else { return };
                        let late = !self.unstored.is_empty();
                        let mut news = !c.stays_here();
                        self.take(c).await;
                        while let Ok(c) = self.cmds.try_recv() {
                            news |= !c.stays_here();
                            self.take(c).await;
                        }
                        // What only concerns this disk is no reason to ask the server, and must not
                        // make the pause after a failed round any longer.
                        if news || (late && self.unstored.is_empty()) {
                            self.publish();
                            break;
                        }
                    }
                    Some(()) = hints.recv() => break,
                    () = &mut pause => break,
                    () = tokio::time::sleep(LOOK) => {
                        if self.written_elsewhere() {
                            self.publish();
                            self.link();
                        }
                    }
                }
            }
        }
    }

    /// Send what is queued, then pull. False when the server cannot be reached.
    async fn round(&mut self) -> bool {
        match self.admit().await {
            Ok(true) => {}
            // No answer says nothing about who we are. An open window stays open.
            Err(e @ (Fail::Later(_) | Fail::Reset)) => return self.failed(e),
            refused => {
                self.refuse(refusal(&refused));
                return false;
            }
        }
        self.store_rest();
        let who = self.login.identity();
        match self.store.needs_recovery(&who.connection_id) {
            Ok(true) => {
                if let Err(e) = self.pull_all().await {
                    return self.failed(e);
                }
                if let Err(e) = self.store.reconcile(&who) {
                    return self.failed(sql(e));
                }
                self.stale = true;
            }
            Ok(false) => {}
            Err(e) => return self.failed(sql(e)),
        }
        let flushed = match self.flush().await {
            Err(e @ (Fail::No(_) | Fail::Lost(_))) => return self.failed(e),
            done => done,
        };
        self.answer(true).await;
        let pulled = self.pull_all().await;
        // Nothing is shown before the pull worked, not even what the flush just changed: the pull
        // may be what tells us that this workspace is closed to us.
        if let Ok(changed) = pulled {
            self.unconfirmed = matches!(flushed, Err(Fail::Uncertain));
            if self.vault_open || self.leases_dirty {
                self.leases_dirty = false;
                // Access to this optional read says nothing about workspace access.
                let result = self.live_leases().await;
                self.tell(News::VaultUnavailable(result.is_err()));
                let leases = result.unwrap_or_default();
                self.stale |= self.leases != leases;
                self.leases = leases;
            }
            // Locked by a command since `admit`: this round may not open the window again.
            if !self.proven || !self.owned() {
                return false;
            }
            self.show();
            if changed || self.stale {
                self.publish();
            }
            self.tell_held();
        }
        // The pull first: that a write has to wait must not hide that we are signed out.
        for step in [pulled.map(drop), flushed] {
            if let Err(e) = step {
                return self.failed(e);
            }
        }
        true
    }
    /// Says what the person can do about it, and closes the workspace when the server no longer
    /// accepts the login. Always false, for `round`.
    fn failed(&mut self, e: Fail) -> bool {
        let closed = match e {
            Fail::No(e) => {
                let why = e["message"].as_str().unwrap_or("no reason given");
                tracing::warn!("sync refused: {why}");
                if signed_out(&e) {
                    return self.failed(Fail::Lost(SIGNED_OUT));
                }
                let text = format!("Sync refused: {why}");
                self.tell(News::Say(text.clone()));
                text
            }
            Fail::Lost(why) => {
                self.disprove(&self.login.clone());
                self.refuse(why);
                return false;
            }
            Fail::Later(e) => {
                if e.starts_with("local replica:") {
                    self.tell(News::Say(
                        "Cannot sync local changes. Check disk space and retry.".into(),
                    ));
                }
                tracing::info!("offline: {e}");
                UNCONFIRMED.into()
            }
            Fail::Reset | Fail::Uncertain => UNCONFIRMED.into(),
        };
        // An empty window would look like an empty workspace, and take edits for it.
        if !self.locked && self.withheld() {
            self.lock(closed);
            self.unanswered = true;
        }
        false
    }

    /// One edit into the queue on this disk. False when the disk does not take it.
    fn enqueue(&mut self, (p, replaces, seen): &mut Unstored) -> bool {
        let given = p.input.clone();
        let whole = matches!(p.op.as_str(), "page.save" | "project.save");
        let mut old = seen.row.clone();
        if old.is_none() && whole {
            let Ok(rows) = self.store.rows() else {
                return false;
            };
            old = rows.into_iter().find(|r| p.input["id"] == *r.id);
        }
        let old = old.as_deref().filter(|r| p.input["id"] == *r.id);
        complete(p, old);
        if pages::is_save(p) {
            pages::complete_base(p, &given, old);
            let queued = self.queue_page(p, replaces.as_deref(), seen);
            if let Err(e) = &queued {
                tracing::warn!("local queue: {e}");
            }
            return queued.is_ok();
        }
        // Moved to our newest revision, a change that waited would undo what we sent since then.
        if !seen.waited
            && let Some(id) = p.input["id"].as_str()
            && let Some((from, to)) = self.own_revs.get(id)
            && from.iter().any(|rev| p.input["expected"] == *rev)
        {
            p.input["expected"] = json!(to);
            p.base_rev = to.clone();
        }
        let (restores, row) = (seen.restores.as_deref(), seen.row.as_deref());
        let push = self.store.push_seen(p, replaces.as_deref(), restores, row);
        if let Err(e) = &push {
            tracing::warn!("local queue: {e}");
            return false;
        }
        if let Some(d) = &mut self.seen_drafts {
            store::left_field(d, p);
        }
        self.unsent.insert(p.key.clone())
    }
    fn write_down(&mut self, p: Pending, replaces: Option<String>, seen: Seen) {
        // Text from a dialog goes back into it. Everything else waits here for the disk.
        let returns = matches!(p.op.as_str(), "issue.create" | "issue.comment")
            || p.input.get("evidence").is_some() && !pages::is_save(&p);
        let mut one = (p, replaces, seen);
        if !returns {
            self.unstored.push(one);
            if !self.store_rest() {
                self.tell(News::Say(UNSAVED.into()));
            }
        } else if !self.enqueue(&mut one) {
            self.unsaved = Some(UNSAVED.into());
            self.tell(News::Rejected {
                write: one.0,
                before: None,
                text: UNSAVED.into(),
                stale: false,
                restored: false,
            });
        }
    }
    /// What still waits for the disk, in its order. True when nothing does any more.
    fn store_rest(&mut self) -> bool {
        while !self.unstored.is_empty() {
            let mut next = self.unstored.remove(0);
            if !self.enqueue(&mut next) {
                self.unstored.insert(0, next);
                return false;
            }
        }
        while let Some(k) = self.unkept.first().cloned() {
            if let Err(e) = self.store_kept(&k) {
                tracing::warn!("kept edit: {e}");
                return false;
            }
            self.unkept.remove(0);
        }
        if let Some(d) = &self.undrafted
            && self
                .store
                .save_drafts(d.as_ref(), self.seen_drafts.as_ref())
                .is_ok()
        {
            self.seen_drafts = self.undrafted.take().flatten();
        }
        self.undrafted.is_none()
    }

    /// What a command changes is on the disk before this returns, and the next command waits until
    /// then. The store belongs to whoever did it, also after the login ended, and nothing leaves it
    /// before the server confirmed that login. So nobody is asked first, and no command waits in the
    /// memory of this process for an answer. False if there is nothing for the server in it.
    fn note(&mut self, c: Cmd) -> bool {
        match c {
            Cmd::Drafts(d) => {
                self.undrafted = Some(d);
                self.store_rest();
                return false;
            }
            // That asks the server, and the end of the round does.
            Cmd::Look(issue) => self.looks.push(issue),
            Cmd::Settle(answer) => {
                let stored = self.store_rest();
                let why = self.unsaved.take();
                let _ = answer.send(match why {
                    None if stored => Ok(()),
                    why => Err(why.unwrap_or_else(|| UNSAVED.into())),
                });
                return false;
            }
            Cmd::Vault(open) => self.vault_open = open,
            Cmd::Write(p, replaces, seen) => self.write_down(p, replaces, seen),
            Cmd::Page(ask) => self.asked(ask),
            Cmd::Undo(keys) => self.undo(keys),
            Cmd::Retry(key, new_key, reviewed) => {
                let done = self.store.retry_reviewed(&key, &new_key, reviewed.as_ref());
                if matches!(done, Err(rusqlite::Error::QueryReturnedNoRows)) {
                    self.publish();
                    self.restore_conflicts();
                    self.tell(News::Say(
                        "This changed again. Check the latest version.".into(),
                    ));
                } else {
                    self.noted(done);
                }
            }
            // Text the disk refused was never there. Then there is nothing to take away either.
            Cmd::Keep(key, kept) => {
                let done = self.store.keep(&key, kept).map(|found| found || kept);
                self.noted(done);
            }
        }
        self.seen += 1;
        true
    }
    fn noted(&mut self, done: rusqlite::Result<bool>) {
        match done {
            Err(_) => self.refused(UNSAVED),
            Ok(false) => self.tell(News::Say(
                "That edit is no longer waiting for retry.".into(),
            )),
            Ok(true) => {}
        }
    }
    /// The disk did not take it. Whoever leaves now hears it before the window is gone.
    fn refused(&mut self, why: &str) {
        self.unsaved = Some(why.into());
        self.tell(News::Refused(why.into()));
    }
    fn undo(&mut self, mut keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        keys.retain(|k| {
            let at = self.unstored.iter().position(|(p, ..)| p.key == *k);
            at.map(|n| self.unstored.remove(n)).is_none()
        });
        if keys.is_empty() {
            return self.tell(News::Say("Unsent changes cancelled".into()));
        }
        let msg = match self.store.undo(&keys, &self.done, &self.uncertain) {
            Ok(true) => "Undo queued",
            Ok(false) => "Unsent changes cancelled",
            Err(rusqlite::Error::QueryReturnedNoRows) => "This action has no further undo.",
            Err(_) => return self.refused("Undo failed. Check disk space and try again."),
        };
        self.tell(News::Say(msg.into()));
    }
    async fn take(&mut self, c: Cmd) {
        if !self.note(c) {
            return;
        }
        // A locked window first needs the right login back. Otherwise the next round asks the server.
        let admitted = if self.locked {
            self.admit().await
        } else {
            Ok(self.login.reload().is_some())
        };
        self.stay_open(&admitted);
    }
    /// Closes the window unless this login may have it.
    fn stay_open(&mut self, admitted: &Res<bool>) {
        if !matches!(admitted, Ok(true)) {
            self.lock(refusal(admitted).into());
            self.unanswered = matches!(admitted, Err(Fail::Later(_) | Fail::Reset));
        }
    }

    async fn flush(&mut self) -> Res<()> {
        let mut saved: HashMap<String, Value> = HashMap::new();
        // A receipt can atomically enqueue an inverse. Drain it now, even
        // when there is no stream hint to wake another round.
        let mut blocked = HashSet::new();
        // A command taken during a request can lock the window. Then nothing more is sent.
        while self.proven
            && let Some(store::Delivery {
                write: mut p,
                attempt,
                restores,
            }) = self.store.next_write(&blocked).map_err(sql)?
        {
            let page = pages::is_save(&p);
            let id = p.input["id"].as_str().unwrap_or_default().to_string();
            let id = id.as_str();
            if page && self.fold(id)? {
                continue;
            }
            let connection = self.login.identity().connection_id;
            let Some(first) = self.mark(&p, &attempt)? else {
                continue;
            };
            let new = self.unsent.remove(&p.key);
            self.uncertain.insert(p.key.clone());
            let mut sent = pages::Attempt {
                key: attempt,
                restores: restores.clone(),
                first,
                marked: true,
            };
            let response = if page {
                self.save_page(&mut p, &mut sent, &mut saved).await
            } else {
                self.call(&p, &sent.key, restores.as_deref()).await
            };
            if !self.owned() {
                return Err(Fail::Lost(MISMATCH));
            }
            if matches!(response, Err(Fail::Later(_) | Fail::No(_))) {
                self.uncertain.remove(&p.key);
                // Only the mark this request set itself.
                if sent.marked
                    && self
                        .store
                        .not_sent(&p.key, &sent.key, &connection)
                        .map_err(sql)?
                    && matches!(response, Err(Fail::Later(_)))
                {
                    self.publish();
                    self.tell(News::Say("Unsent changes cancelled".into()));
                }
            }
            match response {
                Ok(v) => {
                    self.stale = true;
                    if let Some((at, _)) = self.store.checkpoint(store::MAIN).map_err(sql)?
                        && let Some(seq) = v["seq"].as_str().and_then(|v| v.parse::<Seq>().ok())
                        && at.parse::<Seq>().is_ok_and(|at| seq <= at)
                    {
                        self.store.refresh_snapshot().map_err(sql)?;
                    }
                    // What follows a page is merged with the reply, not only told its revision: it
                    // can hold words of somebody else.
                    let rev = own_revision(&p, &v).filter(|_| !page);
                    let advance = rev.as_deref().map(|to| (id, p.base_rev.as_str(), to));
                    self.leases_dirty |= p.op.starts_with("key.");
                    let undoable = !p.op.starts_with("key.") && p.op != "event.undo";
                    if let (true, Some(e)) = (undoable, v["event_id"].as_str()) {
                        self.done.insert(
                            p.key.clone(),
                            store::UndoReceipt {
                                event: e.into(),
                                text: p.draft_text(),
                                restores,
                            },
                        );
                    }
                    self.uncertain.remove(&p.key);
                    let event = v["event_id"].as_str();
                    let inverse = if page {
                        self.settle_page(&p, &v)?
                    } else {
                        self.store.settle(&p.key, event, advance).map_err(sql)?
                    };
                    if let Some(to) = rev {
                        // A window can still show the start of several of our own
                        // writes. A gap means somebody else's change intervened.
                        let own = self.own_revs.entry(id.into()).or_default();
                        if own.1 != p.base_rev {
                            own.0.clear();
                        }
                        own.0.push(p.base_rev.clone());
                        own.1 = to;
                    }
                    if inverse && event.is_none() {
                        self.tell(News::Say(
                            "No undo available. Check the original change.".into(),
                        ));
                    }
                    if staged(&p.op, &v["data"]) {
                        self.tell(News::Say("Sent for review".into()));
                    } else if p.input.get("evidence").is_some() {
                        self.tell(News::Say("Saved".into()));
                    }
                    if p.op == "event.undo" {
                        self.tell(News::Say("Undone".into()));
                    }
                }
                // Not about this write. It stays queued until somebody signs in again.
                Err(Fail::No(e)) if e["code"] == "unauthenticated" => return Err(Fail::No(e)),
                Err(Fail::No(mut e)) => {
                    if e["code"] == "forbidden"
                        && let Err(lost) = self.recheck().await
                    {
                        // Not settled: it may be the login that was refused, not this write.
                        if matches!(lost, Fail::Later(_)) {
                            self.tell(News::Say(format!("Not sent yet. {UNCONFIRMED}")));
                        }
                        return Err(lost);
                    }
                    self.stale = true;
                    if e["code"] == "cursor_expired" {
                        self.store.refresh_snapshot().map_err(sql)?;
                        self.own_revs.clear();
                        self.away.clear();
                        if page {
                            e["restores"] = json!(restores);
                        }
                    }
                    let rev = e["current_rev"].as_str().filter(|r| {
                        e["code"] == "stale_revision"
                            && *r != p.base_rev
                            && store::replacement(&p.op).is_some()
                    });
                    if rev.is_some() {
                        self.pull_all().await?;
                    }
                    match self.store.resolve(&p, rev).map_err(sql)? {
                        store::Resolution::Done(successor) => {
                            self.store.retire(&p, successor).map_err(sql)?;
                            self.uncertain.remove(&p.key);
                            self.tell(News::Retired(p.key));
                            continue;
                        }
                        store::Resolution::Rebase { input, before } => {
                            self.store
                                .rebase(&p, rev.unwrap(), &input, &before)
                                .map_err(sql)?;
                            continue;
                        }
                        store::Resolution::Compare if page && self.keep(&p, &e)? => {
                            self.uncertain.remove(&p.key);
                            continue;
                        }
                        store::Resolution::Compare => {}
                    }
                    let why = match e["code"].as_str() {
                        // The server knows what still works instead.
                        Some("invalid_transition") if p.op == "event.undo" => e["message"]
                            .as_str()
                            .unwrap_or("Could not undo.")
                            .to_string(),
                        _ if p.op == "event.undo" => {
                            "Could not undo. Check the latest changes.".to_string()
                        }
                        // Only the suggestion itself moved on. The server says that for a program.
                        Some("stale_revision")
                            if p.op == "proposal.resolve"
                                && e["next_step"] == ErrorCode::StaleRevision.next_step() =>
                        {
                            CHANGED_PROPOSAL.into()
                        }
                        // It names the next step for this suggestion.
                        _ if p.op == "proposal.resolve" => {
                            let part = |k: &str| e[k].as_str().unwrap_or_default().to_owned();
                            format!("{} {}", part("message"), part("next_step"))
                        }
                        Some("cursor_expired") => {
                            "Workspace changed. Review your unsaved edit before retrying.".into()
                        }
                        Some("stale_revision") if p.is_decision() => CHANGED_DECISION.into(),
                        Some("stale_revision") => {
                            "Someone changed this first, your edit was taken back.".to_string()
                        }
                        _ => format!(
                            "Not saved: {}",
                            e["message"].as_str().unwrap_or("the server refused it")
                        ),
                    };
                    let before = self.store.conflict(&p, &e).map_err(sql)?;
                    self.uncertain.remove(&p.key);
                    if self.shown {
                        self.rejected.push(News::Rejected {
                            write: p,
                            before,
                            stale: e["code"] == "stale_revision",
                            restored: e["code"] == "cursor_expired",
                            text: why,
                        });
                    }
                }
                Err(Fail::Uncertain) => {
                    blocked.insert(p.subject().to_owned());
                    if let Some(id) = p.input["id"].as_str() {
                        blocked.insert(id.into());
                    }
                }
                Err(e) => {
                    // It never left, so it may still change.
                    if new && matches!(e, Fail::Later(_)) {
                        self.unsent.insert(p.key.clone());
                        self.join_next(&p);
                    }
                    return Err(e);
                }
            }
        }
        if blocked.is_empty() {
            Ok(())
        } else {
            Err(Fail::Uncertain)
        }
    }

    async fn proof(&mut self, issue: &str) -> Option<Option<Proof>> {
        let body = json!({"ref": format!("issue:{issue}"), "limit": 1});
        let body = body.to_string().into_bytes();
        let (login, http) = (self.login.clone(), self.http.clone());
        let reply = self.receiving(login.post(&http, "issue.get", None, None, body));
        let reply = reply.await;
        // A command that came in meanwhile can have locked the window.
        if !self.shown {
            return None;
        }
        let rows = self.store.rows().ok()?;
        Some(suggestion::proof(&rows, &reply.ok()?["data"]["proof"]))
    }

    async fn live_leases(&mut self) -> Res<HashMap<String, Value>> {
        let mut leases = HashMap::new();
        if !self.store.has_collections().map_err(sql)? {
            return Ok(leases);
        }
        let mut cursor = None;
        loop {
            let input = zack_proto::KeyListInput {
                collection: None,
                query: None,
                limit: Some(100),
                cursor,
            };
            let body =
                serde_json::to_vec(&input).map_err(|_| Fail::Later("invalid key list".into()))?;
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self
                .receiving(login.post(&http, "key.list", None, None, body))
                .await?;
            let data = &reply["data"];
            for item in data["items"].as_array().into_iter().flatten() {
                if let Some(id) = item["id"].as_str() {
                    leases.insert(id.to_owned(), item["leases"].clone());
                }
            }
            cursor = data["cursor"].as_str().map(String::from);
            if cursor.is_none() {
                return Ok(leases);
            }
        }
    }

    /// Notes on the disk that this request goes out now, in which case it may have arrived whatever
    /// happens next. `None` when the queue has it no longer, or not like this.
    fn mark(&mut self, p: &Pending, attempt: &str) -> Res<Option<bool>> {
        let connection = self.login.identity().connection_id;
        let first = self.store.sending(p, attempt, &connection).map_err(sql)?;
        if first.is_none() {
            if !self.owned() {
                return Err(Fail::Lost(MISMATCH));
            }
            // Another window may have imported a queue between recovery and flush.
            if self.store.needs_recovery(&connection).map_err(sql)? {
                return Err(Fail::Uncertain);
            }
        }
        Ok(first)
    }
    async fn call(&mut self, p: &Pending, attempt: &str, restores: Option<&str>) -> Res<Value> {
        let input = &p.input;
        let body = input.to_string().into_bytes();
        // Check the final bytes after completion and rebasing, including old offline edits.
        if !zack_proto::operation(&p.op).is_some_and(|op| op.parse(&body, false).is_ok()) {
            let fields = &input["fields"];
            let message = if fields["title"]
                .as_str()
                .is_some_and(|s| s.chars().count() > 180)
            {
                "Shorten the title to 180 characters or fewer."
            } else if fields["body"]
                .as_str()
                .is_some_and(|s| s.chars().count() > 4000)
            {
                "Shorten the description to 4,000 characters or fewer."
            } else {
                "Check the fields and submit again."
            };
            return Err(Fail::No(json!({"code":"invalid_input","message":message})));
        }
        let (login, http) = (self.login.clone(), self.http.clone());
        self.receiving(login.post(&http, &p.op, Some(attempt), restores, body))
            .await
    }

    /// Whether the server confirmed this login for the rows the store has.
    fn confirmed(&self) -> Res<bool> {
        let proven = self.store.is_proven(&self.login.installation());
        proven.map_err(sql)
    }

    /// Recovery needs the same fallback as an ordinary sync. Keep the old
    /// rows until the entire replacement snapshot has arrived.
    async fn pull_all(&mut self) -> Res<bool> {
        match self.pull().await {
            Err(Fail::Reset) => {
                if self.confirmed()? {
                    self.own_revs.clear();
                    self.away.clear();
                    self.store.refresh_snapshot().map_err(sql)?;
                }
                self.pull().await
            }
            done => done,
        }
    }

    /// True when rows changed. For a store this login is not confirmed for, `Ok` always means that a
    /// complete snapshot has replaced it: `show` relies on that.
    async fn pull(&mut self) -> Res<bool> {
        const WS: &str = store::MAIN;
        let invalid = || Fail::Later("invalid sync response".into());
        let saved = self.store.checkpoint(WS).map_err(sql)?;
        let (mut since, mut epoch) = saved
            .and_then(|(seq, epoch)| Some((seq.parse().ok()?, epoch.parse().ok()?)))
            .unwrap_or((Seq::ZERO, Seq::ZERO));
        // Rows nobody confirmed may have been served to another installation. They are replaced as a
        // whole, not continued.
        if !self.confirmed()? {
            since = Seq::ZERO;
        }
        let full = since == Seq::ZERO;
        let mut cursor: Option<String> = None;
        // The snapshot so far, with the epoch and commit all of its pages have to be from. The store
        // only sees it when it is complete.
        let mut staged: Option<(Seq, Seq, Vec<Row>)> = None;
        // The commit that all pages of a delta lead up to.
        let mut pinned: Option<Seq> = None;
        let saved_restores = self.store.restore_counter().map_err(sql)?;
        let mut page_restores = None;
        let mut changed = false;
        loop {
            let mut target = format!("/api/v1/sync?since={since}&limit=500");
            if since != Seq::ZERO {
                target += &format!("&epoch={epoch}");
            }
            if let Some(c) = &cursor {
                target += &format!("&cursor={}", escape(c));
            }
            let r = self.http.get(self.login.url(&target).map_err(Fail::Later)?);
            let r = self
                .login
                .sign(r, "GET", &target, b"")
                .timeout(std::time::Duration::from_secs(60));
            let v = match self.receiving(reply(r)).await {
                Err(Fail::No(e))
                    if e["code"] == "cursor_expired"
                        && (since != Seq::ZERO || cursor.is_some()) =>
                {
                    return Err(Fail::Reset);
                }
                x => x?,
            };
            if !self.owned() {
                return Err(Fail::Lost(MISMATCH));
            }
            let page = SyncPage::parse(&v, since).ok_or_else(invalid)?;
            if page_restores.get_or_insert_with(|| page.restores.clone()) != &page.restores {
                return Err(invalid());
            }
            // The same place again would never end.
            if page.next.is_some() && page.next == cursor {
                return Err(invalid());
            }
            match page.body {
                // The rest of a snapshot whose start we never saw.
                Body::Snapshot(_) if pinned.is_some() => return Err(invalid()),
                Body::Snapshot(rows) => {
                    let (of, at, all) = staged.get_or_insert((page.epoch, page.high_water, vec![]));
                    if (*of, *at) != (page.epoch, page.high_water) {
                        return Err(invalid());
                    }
                    all.extend(rows);
                    if page.next.is_none() {
                        let (through, epoch) = (page.through.to_string(), page.epoch.to_string());
                        if saved_restores != page.restores {
                            self.own_revs.clear();
                            self.away.clear();
                        }
                        self.store
                            .replace_from(WS, all, &through, &epoch, page.restores.as_deref())
                            .map_err(sql)?;
                        self.leases_dirty = true;
                        return Ok(true);
                    }
                    epoch = page.epoch;
                }
                // Changes to rows we do not have, or do not trust.
                Body::Delta(_) if full || staged.is_some() => return Err(invalid()),
                Body::Delta(deltas) => {
                    let end = *pinned.get_or_insert(page.high_water);
                    if (page.epoch, page.high_water) != (epoch, end) {
                        return Err(invalid());
                    }
                    self.leases_dirty |= deltas.iter().any(|d| match d {
                        // A release in the browser changes the request only.
                        Delta::Upsert(row) => {
                            row.kind == "key_collection"
                                || row.kind == "request" && row.data["kind"] == "key"
                        }
                        Delta::Remove { kind, .. } => kind == "key_collection",
                    });
                    if saved_restores.is_some() && page.restores != saved_restores {
                        return Err(Fail::Reset);
                    }
                    // A server upgrade can introduce the counter on an empty delta.
                    changed |= !deltas.is_empty() || page.restores != saved_restores;
                    since = page.through;
                    self.store
                        .apply_from(
                            WS,
                            &deltas,
                            &since.to_string(),
                            &epoch.to_string(),
                            page.restores.as_deref(),
                        )
                        .map_err(sql)?;
                    // The next page may fail, and the next pull starts after this one.
                    self.stale |= changed;
                    if page.next.is_none() {
                        return Ok(changed);
                    }
                }
            }
            cursor = page.next;
        }
    }
}

/// Check commit boundaries and envelope fields, leaving the row payload extensible.
struct SyncPage {
    epoch: Seq,
    restores: Option<String>,
    through: Seq,
    high_water: Seq,
    /// Where the listing continues. None on its last page, and only there.
    next: Option<String>,
    body: Body,
}
enum Body {
    Snapshot(Vec<Row>),
    Delta(Vec<Delta>),
}
impl SyncPage {
    /// `since` is what was asked for. A delta has to continue from exactly there.
    fn parse(v: &Value, since: Seq) -> Option<Self> {
        let seq = |v: &Value, k: &str| v.get(k)?.as_str()?.parse::<Seq>().ok();
        let list = |v: &Value, k: &str| v.get(k)?.as_array().cloned();
        let given = |k: &str| v.get(k).filter(|x| !x.is_null());
        let (through, high_water) = (seq(v, "through")?, seq(v, "high_water")?);
        // Future kinds need not use our ID or revision format. A missing or
        // empty discriminator is still a broken page, never a future kind.
        let unknown = |row: &Value| {
            row["kind"]
                .as_str()
                .is_some_and(|k| !k.is_empty() && !store::known_kind(k))
        };
        let body = match v.get("mode")?.as_str()? {
            // A page with the content of both modes would lose one of them.
            "snapshot" if given("frames").is_none() => {
                let rows = list(v, "objects")?;
                Body::Snapshot(
                    rows.iter()
                        .filter(|row| !unknown(row))
                        .map(Row::parse)
                        .collect::<Option<_>>()?,
                )
            }
            "delta" if given("objects").is_none() => {
                let mut deltas = vec![];
                // Whole commits in order. Gaps are commits this login may not see.
                let mut last = since;
                for frame in list(v, "frames")? {
                    let at = seq(&frame, "seq")?;
                    if at <= last || at > through {
                        return None;
                    }
                    last = at;
                    for change in list(&frame, "changes")? {
                        let row = match change["type"].as_str()? {
                            "upsert" => change.get("row")?,
                            "remove" => &change,
                            "" => return None,
                            _ => continue,
                        };
                        if !unknown(row) {
                            deltas.push(Delta::parse(&change)?);
                        }
                    }
                }
                Body::Delta(deltas)
            }
            _ => return None,
        };
        let next = match (v.get("more")?.as_bool()?, given("cursor")) {
            (true, Some(c)) => Some(c.as_str().filter(|c| !c.is_empty())?.into()),
            (false, None) => None,
            _ => return None,
        };
        // The last page arrives at the pinned commit. Until then a snapshot stands at zero, and a
        // delta has moved on, or it would never end.
        let fits = match (&body, &next) {
            (Body::Snapshot(_), None) => through == high_water,
            (Body::Snapshot(_), Some(_)) => through == Seq::ZERO,
            (Body::Delta(_), None) => since <= through && through == high_water,
            (Body::Delta(_), Some(_)) => since < through && through < high_water,
        };
        let page = Self {
            epoch: seq(v, "epoch")?,
            restores: match given("restores") {
                Some(_) => Some(seq(v, "restores")?.to_string()),
                None => None,
            },
            through,
            high_water,
            next,
            body,
        };
        fits.then_some(page)
    }
}

/// The status decides first. A proxy may refuse us with an empty body or a page of its own.
async fn reply(r: reqwest::RequestBuilder) -> Res<Value> {
    response(r, None).await
}
async fn response(r: reqwest::RequestBuilder, op: Option<&str>) -> Res<Value> {
    let res = r.send().await.map_err(|e| {
        if op.is_some() && !e.is_connect() {
            Fail::Uncertain
        } else {
            Fail::Later(e.without_url().to_string())
        }
    })?;
    let status = res.status();
    // Busy, restarting or not ready yet: the write stays queued.
    if status.is_server_error() && op.is_some() {
        // The gateway can fail after the server committed the request.
        return Err(Fail::Uncertain);
    }
    if status.is_server_error() {
        return Err(Fail::Later(format!("server: {status}")));
    }
    let body = res.json::<Value>().await;
    // A gateway page on a retry says nothing about a previous commit. Check
    // Zack's code before refused() can synthesize one from the HTTP status.
    if status.is_client_error()
        && op.is_some()
        && body
            .as_ref()
            .ok()
            .and_then(|v| v["error"]["code"].as_str())
            .is_none_or(|code| code.trim().is_empty())
    {
        return Err(Fail::Uncertain);
    }
    if status.as_u16() == 429 {
        return Err(Fail::Later(format!("server: {status}")));
    }
    if !status.is_client_error() {
        let v = body.map_err(|e| {
            if op.is_some() {
                Fail::Uncertain
            } else {
                Fail::Later(format!("{status}: {}", e.without_url()))
            }
        })?;
        return match v.get("error") {
            _ if status.is_success() && (v.get("error").is_none() || v.get("data").is_some()) => {
                if let Some(name) = op {
                    // Receipt first. New fields or variants do not undo a commit.
                    if v.get("data").is_none()
                        || v["seq"]
                            .as_str()
                            .and_then(|s| s.parse::<Seq>().ok())
                            .is_none()
                    {
                        tracing::warn!(operation = name, "missing write receipt");
                        return Err(Fail::Uncertain);
                    }
                    // Full DTO checks are diagnostic only. Do not decode a newer
                    // server's result into the installed client's closed schema.
                    if cfg!(debug_assertions) || tracing::enabled!(tracing::Level::DEBUG) {
                        let valid = if status == reqwest::StatusCode::ACCEPTED {
                            matches!(
                                zack_proto::ApiReply::<zack_proto::Card>::deserialize(&v),
                                Ok(zack_proto::ApiReply::Success { .. })
                            )
                        } else {
                            zack_proto::operation(name).is_some_and(|op| (op.accepts_reply)(&v))
                        };
                        if !valid {
                            tracing::warn!(
                                operation = name,
                                "reply differs from the installed contract"
                            );
                        }
                    }
                }
                Ok(v)
            }
            Some(_) => Err(Fail::No(refused(status, Some(v)))),
            None => Err(Fail::No(refused(status, None))),
        };
    }
    Err(Fail::No(refused(status, body.ok())))
}
/// The error of a refusal, with or without a readable one in its body. For 401 and 403 the status
/// has the last word on the code.
fn refused(status: reqwest::StatusCode, body: Option<Value>) -> Value {
    let told = body.and_then(|mut v| v.get_mut("error").map(Value::take));
    let mut e = told
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "message": format!("server answered {status}") }));
    e["status"] = json!(status.as_u16());
    match status.as_u16() {
        401 => e["code"] = json!("unauthenticated"),
        403 => e["code"] = json!("forbidden"),
        _ => {}
    }
    e
}

/// Keep the hint stream open, with a confirmed login only. Any hint only means "pull", so bursts
/// collapse into one.
async fn stream(
    mut logins: watch::Receiver<Option<Login>>,
    http: reqwest::Client,
    hint: chan::Sender<()>,
) {
    use std::time::Duration;
    let mut wait = 1;
    loop {
        let target = "/api/v1/stream";
        let login = match logins.wait_for(Option::is_some).await {
            Ok(login) => login.clone(),
            Err(_) => return,
        };
        if let Some(login) = login
            && let Ok(url) = login.url(target)
            && let r = login.sign(http.get(url), "GET", target, b"")
            && let Ok(mut res) = r.header("Accept", "text/event-stream").send().await
            && res.status().is_success()
        {
            wait = 1;
            let mut buf = Sse::default();
            // The server sends a keepalive every 20 s. Three missing ones mean the line is dead.
            while let Ok(Ok(Some(chunk))) =
                tokio::time::timeout(Duration::from_secs(60), res.chunk()).await
            {
                if buf.feed(&chunk)
                    && matches!(
                        hint.try_send(()),
                        Err(chan::error::TrySendError::Closed(()))
                    )
                {
                    return;
                }
            }
            let _ = hint.try_send(());
        }
        if hint.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(60);
    }
}

/// Just enough of `text/event-stream`: did a `change` event end in this chunk?
#[derive(Default)]
struct Sse {
    line: Vec<u8>,
    change: bool,
}
impl Sse {
    fn feed(&mut self, chunk: &[u8]) -> bool {
        let mut hit = false;
        for b in chunk {
            if *b != b'\n' {
                self.line.push(*b);
                continue;
            }
            let line = String::from_utf8_lossy(&self.line)
                .trim_end_matches('\r')
                .to_string();
            self.line.clear();
            if line.is_empty() {
                hit |= std::mem::take(&mut self.change);
            } else if let Some(e) = line.strip_prefix("event:") {
                self.change = e.trim() == "change";
            }
        }
        hit
    }
}

fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
/// The write became a suggestion that somebody has to accept. Nothing is saved yet.
fn staged(op: &str, data: &Value) -> bool {
    serde_json::from_value::<zack_proto::ProposalOp>(json!(op)).is_ok()
        && (data["type"] == "proposal" || data.get("recipient").is_some())
}
/// Only an exact successor can lend its revision to edits still based on
/// our old screen. A merge, even a successful one, needs a fresh comparison.
fn own_revision(p: &Pending, reply: &Value) -> Option<String> {
    let data = &reply["data"];
    let row = data.get("value").unwrap_or(data);
    let to = row["rev"].as_str()?;
    if row["id"].as_str()? != p.input["id"].as_str()?
        || p.base_rev.parse::<u64>().ok()?.checked_add(1)? != to.parse::<u64>().ok()?
        || staged(&p.op, data)
        || [reply, data, row].iter().any(|v| v["merged"] == true)
        || p.patch()
            .is_some_and(|fields| fields.iter().any(|(key, value)| row[key] != *value))
    {
        return None;
    }
    Some(to.into())
}

fn slug(s: &str) -> String {
    let s: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    s.split('-')
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// `project.save` and `page.save` replace the whole object. Fill what the UI did not touch from the replica.
fn complete(p: &mut Pending, old: Option<&Row>) {
    let fields = store::full_fields(&p.op);
    if fields.is_empty() {
        return;
    }
    let old = old.map(|r| r.data.clone()).unwrap_or_default();
    let name = p.input["title"]
        .as_str()
        .or(p.input["name"].as_str())
        .unwrap_or("untitled")
        .to_string();
    let fresh = json!({"slug": slug(&name), "tier": "firma", "health": "unknown", "archived": false,
        "purpose": "knowledge", "scope": "workspace"});
    for f in fields {
        if p.input.get(*f).is_none_or(Value::is_null) {
            let v = old
                .get(*f)
                .or(fresh.get(*f))
                .cloned()
                .unwrap_or(Value::Null);
            match v {
                Value::Null => p.input.as_object_mut().and_then(|o| o.remove(*f)),
                v => p
                    .input
                    .as_object_mut()
                    .and_then(|o| o.insert((*f).into(), v)),
            };
        }
    }
    if p.input.get("id").is_none() {
        p.input["id"] = json!(uuid::Uuid::new_v4());
        p.input["expected"] = json!("0");
    }
}

pub fn snooze_time(z: Snooze) -> String {
    let now = Local::now();
    let days = match z {
        Snooze::Hour => return (now + Duration::hours(1)).to_utc().to_rfc3339(),
        Snooze::Tomorrow => 1,
        Snooze::Monday => 7 - u64::from(now.weekday().num_days_from_monday()),
    };
    let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default();
    let day = now
        .date_naive()
        .checked_add_days(Days::new(days))
        .unwrap_or_default()
        .and_time(nine);
    Local
        .from_local_datetime(&day)
        .earliest()
        .unwrap_or(now)
        .to_utc()
        .to_rfc3339()
}

pub fn view_input(name: &str, f: &Filter, board: bool, db: &Db) -> Value {
    let mut q = json!({});
    if let Some(s) = f.st.and_then(St::writes) {
        q["status"] = json!([s.wire()]);
    }
    if let Some(p) = f
        .project
        .as_ref()
        .and_then(|p| db.project(p))
        .and_then(|p| p.remote.as_ref())
    {
        q["project"] = json!(p.id);
    }
    if let Some(id) = f.label.as_ref().and_then(|l| db.label_ids.get(l)) {
        q["labels"] = json!([id]);
    }
    if let Some(a) = f.agent {
        q["assignee_kind"] = json!(if a { "agent" } else { "human" });
    }
    if f.draft {
        q["include_drafts"] = json!(true);
    }
    if f.high {
        q["priority"] = json!(["high", "urgent"]);
    }
    json!({"id": uuid::Uuid::new_v4(), "expected": "0", "name": name, "filter": q,
        "layout": if board { "board" } else { "list" }, "visibility": "workspace"})
}

/// Replica rows with the writes that are still on their way, so a restart or a pull never loses an edit.
pub fn overlay(mut rows: Vec<Arc<Row>>, pending: &[Pending]) -> Vec<Arc<Row>> {
    for p in pending {
        // Until acknowledged, this could be a suggestion awaiting review.
        if p.input.get("evidence").is_some() {
            continue;
        }
        let id = p.input["id"].as_str().unwrap_or_default();
        let at = rows.iter().position(|r| r.id == id);
        let set = |rows: &mut Vec<Arc<Row>>, k: &str, v: Value| {
            if let Some(n) = at {
                Arc::make_mut(&mut rows[n]).data[k] = v;
            }
        };
        let add = |rows: &mut Vec<Arc<Row>>, kind: &str, data| {
            rows.push(Arc::new(Row {
                kind: kind.into(),
                id: id.into(),
                rev: "0".into(),
                data,
            }));
        };
        match p.op.as_str() {
            "issue.update" => {
                for (k, v) in p.input["patch"].as_object().into_iter().flatten() {
                    set(&mut rows, k, v.clone());
                }
            }
            "issue.transition" => set(&mut rows, "status", p.input["status"].clone()),
            "page.save" if p.input["archived"] == true => rows.retain(|r| r.id != id),
            "contact.save" | "note.save" | "project.save" if at.is_none() => {
                let mut data = p.input.clone();
                if p.op == "note.save" && data["at"].is_null() {
                    data["at"] = json!(Utc::now().to_rfc3339());
                }
                let kind = store::replacement(&p.op).unwrap_or_default();
                add(&mut rows, kind, data);
            }
            "project.save" | "page.save" | "contact.save" | "note.save" if at.is_some() => {
                for (k, v) in p.input.as_object().into_iter().flatten().filter(|x| {
                    !["id", "expected", "base", "own", "archived"].contains(&x.0.as_str())
                }) {
                    set(&mut rows, k, v.clone());
                }
            }
            "page.save" => add(&mut rows, "page", pages::row(p)),
            // A pull can already contain the new row while the receipt is missing.
            "issue.create" if at.is_none() => {
                let mut data = p.input["fields"].clone();
                data["id"] = json!(id);
                data["status"] = json!("triage");
                add(&mut rows, "issue", data);
            }
            "issue.comment" if at.is_none() => {
                let data = json!({"id": id, "issue": p.input["issue"], "body": p.input["body"], "at": Utc::now().to_rfc3339()});
                add(&mut rows, "comment", data);
            }
            "request.answer" | "key.grant" => set(&mut rows, "state", json!("answered")),
            "proposal.resolve" => set(&mut rows, "state", json!("accepted")),
            "key.revoke" => {
                for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
                    if let Some(l) = Arc::make_mut(r).data["leases"].as_array_mut() {
                        l.retain(|l| l["id"] != id);
                    }
                }
            }
            _ => {}
        }
    }
    rows
}

fn date(s: &str) -> Option<NaiveDate> {
    s.get(..10).and_then(|d| d.parse().ok())
}
fn short(d: NaiveDate) -> String {
    d.format("%b %-d").to_string()
}
/// "4m", "3h", "2d". The sample has only these words and no times.
pub fn ago(at: &str) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(at) else {
        return at.into();
    };
    match (Utc::now() - t.to_utc()).num_minutes() {
        ..1 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

/// The sessions worth a line: everything that is going on, and the last sign of each machine.
/// A program starts a new session every time, so there are many old ones.
fn present<'a>(rows: impl Iterator<Item = &'a Row>) -> Vec<&'a Row> {
    let seen = |r: &Row| DateTime::parse_from_rfc3339(r.data["last_seen"].as_str()?).ok();
    let mut rows: Vec<&Row> = rows.collect();
    rows.sort_by_key(|r| std::cmp::Reverse(seen(r)));
    let mut machines = HashSet::new();
    rows.retain(|r| {
        let latest = machines.insert(r.data["connection"].to_string());
        let fresh = seen(r).is_some_and(|t| Utc::now() - t.to_utc() < Duration::seconds(90));
        latest || fresh && r.data["state"] != "idle"
    });
    rows
}
/// Silence is a fact. That somebody is stuck would be a guess.
fn no_sign(seen: &str) -> String {
    match seen {
        "" | "now" => "At its next start".into(),
        seen => format!("No sign for {seen}"),
    }
}
/// An open request that somebody addressed: who waits, for whom, and its id.
fn waiting_agent(r: &Row) -> Option<(&Value, &Value, &str)> {
    let open = matches!(r.data["state"].as_str(), Some("pending" | "open"));
    let to = [&r.data["to"], &r.data["body"]["target"]];
    let to = to.into_iter().find(|v| v.is_string())?;
    open.then_some((&r.data["from"], to, r.id.as_str()))
}
/// Answered requests of the last day whose sessions told what became of the answer.
fn handled<'a>(
    requests: impl Iterator<Item = &'a Row>,
    sessions: impl Iterator<Item = &'a Row>,
    names: impl Fn(&Value, &Value) -> (String, String, String),
) -> Vec<Quiet> {
    let requests: HashMap<&str, &Value> = requests.map(|r| (r.id.as_str(), &r.data)).collect();
    let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut found: Vec<(DateTime<Utc>, Quiet)> = vec![];
    for session in sessions {
        for receipt in session.data["receipts"].as_array().into_iter().flatten() {
            let request = receipt["request"].as_str().unwrap_or_default();
            let Some(data) = requests.get(request) else {
                continue;
            };
            // An answer after the fallback can come days after the receipt, and counts from then.
            let late = receipt["fallback"] == true && data["state"] == "answered";
            let answered = Some(word(&data["late_at"])).filter(|at| late && !at.is_empty());
            let at = answered.unwrap_or_else(|| word(&receipt["at"]));
            let Ok(time) = DateTime::parse_from_rfc3339(&at) else {
                continue;
            };
            // The one who asked, or for released work the one who took it over. The server takes a
            // receipt only from exactly that connection.
            let theirs = session.data["actor"] == data["from"] || data["kind"] == "handoff";
            let days = if late { 7 } else { 1 };
            if !theirs || Utc::now() - time.to_utc() > Duration::days(days) {
                continue;
            }
            let (from, machine, issue) = names(data, &session.data);
            let first =
                |a: &Value, b: &Value| Some(word(a)).filter(|a| !a.is_empty()).unwrap_or(word(b));
            // Whoever dismisses the card about the fallback has not seen the one about the answer.
            let kind = if data["state"] == "fallback" {
                "f"
            } else {
                "d"
            };
            let quiet = Quiet {
                id: format!("{kind}-{request}"),
                from,
                at: ago(&at),
                q: first(&data["body"]["question"], &data["card"]["summary"]),
                text: first(&data["outcome"]["text"], &data["state"]),
                went: match late {
                    true => too_late(receipt, &machine, &word(&data["body"]["fallback"])),
                    false => went(receipt, &machine, &issue),
                },
                line: match (late, waits_for_a_person(receipt)) {
                    (true, _) => format!(
                        "Zack: request {request} was answered after you went on with its fallback. Read it with request.list, then change what the answer changes."
                    ),
                    (_, true) => format!(
                        "Zack: request {request} changed. Read it with request.list, then continue the work that waited for it."
                    ),
                    _ => String::new(),
                },
                issue,
                receipt: Receipt::None,
                made: None,
            };
            found.push((time.to_utc(), quiet));
        }
    }
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, quiet)| quiet).collect()
}
/// The session did not read the answer, and nothing brings it there any more.
fn waits_for_a_person(receipt: &Value) -> bool {
    receipt["state"] == "open_session" && !receipt["working_at"].is_string()
}
/// A time that is still to come, for a person.
pub(crate) fn ahead(at: &Value) -> Option<String> {
    let time = DateTime::parse_from_rfc3339(at.as_str()?).ok()?;
    clock(at).filter(|_| time > Utc::now())
}
fn clock(at: &Value) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(at.as_str()?).ok()?;
    let at = at.with_timezone(&Local);
    let today = at.date_naive() == Local::now().date_naive();
    let form = if today { "%H:%M" } else { "%H:%M on %b %-d" };
    Some(at.format(form).to_string())
}
/// The words for the clients are ours.
fn client(receipt: &Value) -> &'static str {
    match receipt["client"].as_str() {
        Some("claude") => "Claude Code",
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        _ => "The agent",
    }
}
/// The session of a receipt, as a person finds it among several windows.
fn window(receipt: &Value, machine: &str) -> String {
    let client = client(receipt);
    let plain = |s: &&str| s.len() <= 8 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let name = receipt["session"].as_str().filter(plain);
    let session = match (receipt["client"].is_string(), name) {
        (true, Some(name)) => format!("{client} session {name}"),
        (true, None) => format!("{client} session"),
        _ => "session".into(),
    };
    match machine {
        "" => session,
        machine => format!("{session} on {machine}"),
    }
}
/// For an answer that came after the session had read the fallback. Nothing brings it there.
fn too_late(receipt: &Value, machine: &str, fallback: &str) -> String {
    let at = clock(&receipt["working_at"]).unwrap_or_default();
    format!(
        "This answer came too late. The {} went on with “{fallback}” at {at}, and Zack does not bring it the answer.",
        window(receipt, machine)
    )
}
/// What the card says about the way of an answer: only what happened, with its time, so that it
/// stays true.
fn went(receipt: &Value, machine: &str, issue: &str) -> String {
    let client = client(receipt);
    let who = match machine {
        "" => client.to_owned(),
        machine => format!("{client} on {machine}"),
    };
    if let Some(read) = clock(&receipt["working_at"]).filter(|_| receipt["fallback"] == true) {
        return format!("{who} went on without an answer at {read}.");
    }
    let at = clock(&receipt["at"]).unwrap_or_default();
    match (receipt["state"].as_str(), clock(&receipt["working_at"])) {
        (Some("resumed"), Some(read)) => {
            format!("{who} was started again at {at} and read the answer at {read}.")
        }
        (_, Some(read)) => format!("{who} read the answer at {read}."),
        (Some("working"), None) => format!("{who} read the answer at {at}."),
        (Some("delivered"), None) => format!("{who} was told at {at}."),
        (Some("resumed"), None) => format!("{who} was started again at {at}."),
        _ if receipt["why"] == "unclear" => format!(
            "Open the {}. Zack could not confirm that this session read the answer. Look at the session before you go on.",
            window(receipt, machine)
        ),
        _ => {
            let to = match issue {
                "" => String::new(),
                issue => format!(" to {issue}"),
            };
            let why = match receipt["why"].as_str() {
                Some("settings") => {
                    " Zack did not start it, because it ran with settings that Zack cannot repeat."
                }
                Some("hosted") => " Zack did not start it, because another app runs it.",
                Some("stopped") => " Zack did not start it, because its owner said Stop.",
                Some("unread") => " It was told and ended before it read the answer.",
                _ => "",
            };
            format!(
                "Open the {}. The answer{to} is waiting there.{why}",
                window(receipt, machine)
            )
        }
    }
}

/// Build the workspace the views read from replica rows.
pub fn project(rows: Vec<impl Into<Arc<Row>>>, today: NaiveDate, actor: Option<Id>) -> Db {
    let rows: Vec<_> = rows.into_iter().map(Into::into).collect();
    project_rows(&rows, today, actor, &mut Built::default())
}
/// The finished issues, each under a hash of everything it is made of. A row counts by its address,
/// and the rows stay here, so that no address is given out twice.
#[derive(Default)]
struct Built {
    rows: Vec<Arc<Row>>,
    issues: HashMap<u64, Arc<Issue>>,
}
/// Takes from `built` what is still made of the same, and leaves there what came out this time.
fn project_rows(rows: &[Arc<Row>], today: NaiveDate, actor: Option<Id>, built: &mut Built) -> Db {
    let mut db = Db::empty();
    let mut by: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for r in rows {
        by.entry(r.kind.as_str()).or_default().push(r);
    }
    let all = |k: &str| by.get(k).into_iter().flatten().copied();
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let remote = |r: &Row| {
        Some(Remote {
            id: r.id.clone(),
            rev: r.rev.clone(),
        })
    };

    let mut who: HashMap<String, String> = HashMap::new();
    let mut shorts: HashSet<String> = HashSet::new();
    for r in all("actor") {
        let (name, handle) = (s(&r.data["name"]), s(&r.data["handle"]));
        let human = r.data["kind"] == "human";
        let id = if handle.is_empty() {
            name.clone()
        } else {
            handle
        };
        let letters: Vec<char> = id.chars().filter(|c| c.is_alphanumeric()).collect();
        let short = if human {
            name.chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string()
        } else {
            // Two letters that nobody else has, starting with the first two.
            let first = letters.first().copied().unwrap_or('a');
            let pick = letters
                .iter()
                .skip(1)
                .map(|c| format!("{first}{c}"))
                .find(|c| !shorts.contains(c));
            pick.unwrap_or_else(|| first.to_string())
        };
        shorts.insert(short.clone());
        who.insert(r.id.clone(), id.clone());
        db.who.push(Who {
            id,
            name,
            human,
            boss: String::new(),
            short,
            remote: remote(r),
        });
    }
    for (n, r) in all("actor").enumerate() {
        let boss = r.data["owner"].as_str().and_then(|i| who.get(i));
        db.who[n].boss = boss.cloned().unwrap_or_default();
    }
    let person = |v: &Value| {
        v.as_str()
            .and_then(|i| who.get(i))
            .cloned()
            .unwrap_or_default()
    };

    let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
        .and_then(|d| d.checked_sub_months(chrono::Months::new(1)))
        .unwrap_or(today);
    let day = |d: NaiveDate| (d - start).num_days() as i32;
    let month = |n| {
        start
            .checked_add_months(chrono::Months::new(n))
            .unwrap_or(start)
    };
    db.timeline = Timeline {
        months: (0..5)
            .map(|n| (month(n).format("%b").to_string(), day(month(n))))
            .collect(),
        span: day(month(5)),
        today: day(today),
        today_label: short(today),
    };

    let mut projects: HashMap<String, String> = HashMap::new();
    for (n, r) in all("project")
        .filter(|r| r.data["archived"] != true)
        .enumerate()
    {
        let d = &r.data;
        // A new one has no short name before the server gave it one.
        let id = d["slug"].as_str().unwrap_or(&r.id).to_string();
        projects.insert(r.id.clone(), id.clone());
        let target = d["target_date"].as_str().and_then(date);
        let mut ms: Vec<(NaiveDate, String)> = all("milestone")
            .filter(|m| m.data["project"] == r.id.as_str())
            .filter_map(|m| Some((date(m.data["due_on"].as_str()?)?, s(&m.data["name"]))))
            .collect();
        ms.sort();
        db.projects.push(Project {
            id,
            name: s(&d["name"]),
            bead: Bead::ALL[n % 8],
            health: Health::SET
                .into_iter()
                .find(|h| d["health"] == h.wire())
                .unwrap_or(Health::Unknown),
            lead: person(&d["lead_id"]),
            target: target
                .map(|d| d.format("%b %-d %Y").to_string())
                .unwrap_or_default(),
            goal: s(&d["goal"]),
            product: d["tier"] == "produkt",
            from: d["start_date"]
                .as_str()
                .and_then(date)
                .map_or(day(today), day)
                .max(0),
            to: target.map_or(0, day).clamp(0, db.timeline.span),
            ms: ms
                .into_iter()
                .map(|(at, name)| Milestone {
                    name,
                    date: short(at),
                    day: day(at),
                })
                .collect(),
            remote: remote(r),
        });
    }
    let due = |v: &Value| {
        v.as_str().and_then(date).map(|d| Due {
            label: short(d),
            day: day(d),
        })
    };
    let labels: HashMap<&str, String> = all("label")
        .map(|r| (r.id.as_str(), s(&r.data["name"])))
        .collect();

    db.label_ids = labels
        .iter()
        .map(|(id, name)| (name.clone(), (*id).to_owned()))
        .collect();
    let numbered = |r: &Row| match r.data["number"].as_u64() {
        Some(n) => format!("Z-{n}"),
        None => r.id.clone(),
    };
    let ids: HashMap<&str, &Row> = all("issue").map(|r| (r.id.as_str(), r)).collect();
    let number = |v: &Value| {
        let row = v.as_str().and_then(|id| ids.get(id));
        row.map_or_else(String::new, |r| numbered(r))
    };
    let mut parts: HashMap<&str, Vec<&Row>> = HashMap::new();
    for (kind, of) in [
        ("issue", "parent"),
        ("issue_relation", "from"),
        ("comment", "issue"),
    ] {
        for r in all(kind) {
            let of = r.data[of].as_str().unwrap_or_default();
            parts.entry(of).or_default().push(r);
        }
    }
    // What every issue takes its names from.
    let mut names = DefaultHasher::new();
    today.hash(&mut names);
    for r in ["actor", "project", "label"].into_iter().flat_map(all) {
        std::ptr::hash(r, &mut names);
    }
    let mut made: HashMap<&str, u64> = HashMap::new();
    let fill = |d: &Value, i: &mut Issue| {
        i.desc = s(&d["body"]);
        i.project = d["project"]
            .as_str()
            .and_then(|p| projects.get(p))
            .cloned()
            .unwrap_or_default();
        i.prio = PRIORITY_WIRE
            .iter()
            .position(|p| d["priority"] == *p)
            .unwrap_or(0) as u8;
        i.who = person(&d["assignee"]);
        i.due = due(&d["due_on"]);
        i.side = if d["side"] == "sales" {
            Side::Sales
        } else {
            Side::Product
        };
        i.labels = d["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| labels.get(l.as_str()?).cloned())
            .collect();
        i.stand = d["stand"].as_object().map(|t| Stand {
            by: i.who.clone(),
            at: i.up.clone(),
            done: s(&t["done"]),
            next: s(&t["next"]),
            needs: s(&t["open"]),
            at_place: s(&t["where"]),
            goal: s(&t["goal"]),
        });
    };
    let cycle = all("cycle").find(|c| {
        let at = |k: &str| c.data[k].as_str().and_then(date);
        at("start").is_some_and(|d| d <= today) && at("end").is_some_and(|d| d >= today)
    });
    if let Some(c) = cycle {
        let at = |k: &str| c.data[k].as_str().and_then(date).unwrap_or(today);
        let left = (at("end") - today).num_days();
        db.cycle = Some(Cycle {
            name: s(&c.data["name"]),
            dates: format!("{} to {}", short(at("start")), short(at("end"))),
            note: format!("{left} days left"),
        });
    }
    for r in all("issue") {
        let d = &r.data;
        if cycle.is_some_and(|c| d["cycle"] == c.id.as_str()) {
            db.in_cycle.insert(numbered(r));
        }
        let (mut subs, mut blocks, mut said) = (vec![], vec![], vec![]);
        for p in parts.remove(r.id.as_str()).unwrap_or_default() {
            match p.kind.as_str() {
                "issue" => subs.push(numbered(p)),
                "comment" => said.push(p),
                _ if p.data["relation"] == "blocks" && p.data["removed"] != true => {
                    blocks.push(number(&p.data["to"]));
                }
                _ => {}
            }
        }
        let mut of = names.clone();
        (std::ptr::from_ref(r), &subs, &blocks).hash(&mut of);
        said.iter().for_each(|c| std::ptr::hash(*c, &mut of));
        let of = of.finish();
        made.insert(&r.id, of);
        if let Some(same) = built.issues.get(&of) {
            db.issues.push(same.clone());
            continue;
        }
        let mut i = Issue::new(
            &numbered(r),
            &s(&d["title"]),
            d["status"]
                .as_str()
                .and_then(Stored::parse)
                .unwrap_or(Stored::Triage),
        );
        i.up = s(&d["updated_at"]);
        fill(d, &mut i);
        i.remote = remote(r);
        (i.subs, i.blocks) = (subs, blocks);
        // Newest first.
        said.sort_by_key(|c| c.data["at"].as_str());
        let said = said.into_iter().rev().map(|c| Activity {
            who: person(&c.data["author"]),
            text: s(&c.data["body"]),
            at: s(&c.data["at"]),
            say: true,
            ..Activity::default()
        });
        i.act = said.collect();
        db.issues.push(i.into());
    }
    for r in
        all("proposal").filter(|r| r.data["state"] == "pending" && r.data["op"] == "issue.create")
    {
        let input = &r.data["input"];
        let fields = [&input["input"]["fields"], &input["fields"]]
            .into_iter()
            .find(|f| f.is_object())
            .unwrap_or(input);
        let mut i = Issue::new(
            &format!("draft-{}", r.id),
            &s(&fields["title"]),
            Stored::Todo,
        );
        fill(fields, &mut i);
        i.draft = true;
        i.becomes = [&input["input"]["id"], &input["id"]]
            .into_iter()
            .find_map(Value::as_str)
            .unwrap_or_default()
            .into();
        i.who = person(&r.data["author"]);
        i.remote = remote(r);
        db.issues.push(i.into());
    }
    db.issues.sort_by_cached_key(|i| {
        (
            std::cmp::Reverse(i.prio),
            i.id.trim_start_matches("Z-").parse::<u32>().unwrap_or(0),
        )
    });

    let mut said: HashMap<&str, Vec<&Row>> = HashMap::new();
    for r in all("contact_note").filter(|r| r.data["archived"] != true) {
        said.entry(r.data["contact"].as_str().unwrap_or_default())
            .or_default()
            .push(r);
    }
    for r in all("contact").filter(|r| r.data["archived"] != true) {
        let d = &r.data;
        let Some(project) = d["project"].as_str().and_then(|p| projects.get(p)) else {
            continue;
        };
        let mut notes = said.remove(r.id.as_str()).unwrap_or_default();
        let at = |r: &Row| DateTime::parse_from_rfc3339(r.data["at"].as_str().unwrap_or("")).ok();
        notes.sort_by_key(|n| std::cmp::Reverse(at(n)));
        db.contacts.push(Arc::new(Contact {
            id: r.id.clone(),
            project: project.clone(),
            name: s(&d["name"]),
            company: s(&d["company"]),
            email: s(&d["email"]),
            phone: s(&d["phone"]),
            stage: Stage::ALL
                .into_iter()
                .find(|x| d["stage"] == x.wire())
                .unwrap_or(Stage::Lead),
            owner: person(&d["owner"]),
            creator: person(&d["creator"]),
            next: number(&d["next"]),
            private: d["scope"] == "private",
            up: notes
                .first()
                .map(|n| ago(n.data["at"].as_str().unwrap_or_default()))
                .unwrap_or_default(),
            notes: notes
                .into_iter()
                .map(|n| Note {
                    id: n.id.clone(),
                    rev: n.rev.clone(),
                    meeting: n.data["kind"] == "meeting",
                    at: at(n).map_or_else(String::new, |t| {
                        let d = t.with_timezone(&Local).date_naive();
                        if d.year() == today.year() {
                            short(d)
                        } else {
                            d.format("%b %-d, %Y").to_string()
                        }
                    }),
                    text: s(&n.data["text"]),
                    with: n.data["attendees"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(&s)
                        .collect(),
                    who: person(&n.data["author"]),
                })
                .collect(),
            remote: remote(r),
        }));
    }

    for r in present(all("agent_session")) {
        let id = person(&r.data["actor"]);
        let state = match r.data["state"].as_str() {
            Some("working") => AgentState::Working,
            Some("waiting_for_human") => AgentState::Waiting,
            Some("handing_off") => AgentState::HandingOff,
            _ => AgentState::Idle,
        };
        let seen = ago(r.data["last_seen"].as_str().unwrap_or_default());
        let listener = r.data["listener"] == true;
        let actor = all("actor").find(|a| r.data["actor"] == a.id.as_str());
        let caps: Vec<String> = actor
            .and_then(|a| a.data["capabilities"].as_array())
            .into_iter()
            .flatten()
            .map(&s)
            .collect();
        let target = actor
            .and_then(|a| a.data["targets"].as_array())
            .and_then(|t| t.iter().find(|t| t["connection"] == r.data["connection"]))
            .and_then(|t| t["device_label"].as_str());
        db.agents.push(Agent {
            id,
            state,
            on: number(&r.data["issue"]),
            machine: target.unwrap_or("Unknown").into(),
            wake: if listener {
                "Instantly".into()
            } else {
                no_sign(&seen)
            },
            access: caps.join(", "),
            target: Some(json!({"actor": r.data["actor"], "connection": r.data["connection"]})),
        });
    }
    // `zack connect` is enough to stand here and to be given an issue. The first session may start
    // much later.
    for a in all("actor").filter(|a| a.data["kind"] == "agent" && a.data["enabled"] == true) {
        let id = person(&json!(a.id));
        let newest = a.data["targets"].as_array().and_then(|t| t.last());
        let Some(target) = newest.filter(|_| db.agent(&id).is_none()) else {
            continue;
        };
        let asks = all("request").find(|r| {
            let open = matches!(
                r.data["state"].as_str(),
                Some("pending" | "pending_release")
            );
            // Without a card nobody here can answer it.
            open && r.data["card"].is_object() && r.data["from"] == a.id.as_str()
        });
        let caps = a.data["capabilities"].as_array().into_iter().flatten();
        db.agents.push(Agent {
            id,
            state: asks.map_or(AgentState::Idle, |_| AgentState::Waiting),
            on: asks.map_or_else(String::new, |r| number(&r.data["issue"])),
            machine: target["device_label"].as_str().unwrap_or("Unknown").into(),
            wake: no_sign(""),
            access: caps.map(&s).collect::<Vec<_>>().join(", "),
            target: Some(json!({"actor": a.id, "connection": target["connection"]})),
        });
    }

    // A card can be addressed to somebody other than the authenticated actor.
    let open: Vec<&Row> = all("request")
        .filter(|r| {
            let d = &r.data;
            matches!(
                d["state"].as_str(),
                Some("pending" | "pending_release" | "fallback")
            ) && matches!(
                d["kind"].as_str(),
                Some("ask" | "handoff" | "key" | "takeover")
            ) && d["card"].is_object()
        })
        .collect();
    db.me = actor
        .and_then(|id| who.get(&id.to_string()).cloned())
        .unwrap_or_default();
    // What still waits here has no author yet.
    for c in db.contacts.iter_mut().map(Arc::make_mut) {
        let notes = c.notes.iter_mut().map(|n| &mut n.who);
        for who in notes.chain([&mut c.creator]).filter(|w| w.is_empty()) {
            who.clone_from(&db.me);
        }
    }
    // Only the session itself knows that it read the fallback.
    let went_on: HashMap<&str, String> = all("agent_session")
        .flat_map(|s| s.data["receipts"].as_array().into_iter().flatten())
        .filter(|receipt| receipt["fallback"] == true)
        .filter_map(|r| Some((r["request"].as_str()?, clock(&r["working_at"])?)))
        .collect();
    let mut asks: Vec<(String, Ask, bool)> = vec![];
    for r in open {
        let (d, b, card) = (&r.data, &r.data["body"], &r.data["card"]);
        let kind = match d["kind"].as_str() {
            Some("handoff" | "takeover") => AskKind::Handoff,
            Some("key") => AskKind::Keys,
            _ if b["notice"] == true => AskKind::Notice,
            _ => AskKind::Single,
        };
        let from = person(&d["from"]);
        let to = [&card["target"]["actor"], &b["target"], &d["to"]]
            .into_iter()
            .map(&person)
            .find(|x| !x.is_empty())
            .unwrap_or_default();
        let opt = |label: String, note: &str| Opt {
            label,
            note: note.into(),
            on: false,
            does: Does::Answer,
        };
        let access = card["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["field"] == "access")
            .map_or(&Value::Null, |c| &c["after"]);
        let refs = || {
            access["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["ref"].as_str())
        };
        // The page in the browser cuts long texts and sends here for the rest of them.
        let work = || {
            let done = b["success"]
                .as_str()
                .map(|text| format!("Finished when: {text}"));
            [s(&b["need"]), s(&b["reason"]), done.unwrap_or_default()]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let (q, cx, opts, keys) = match kind {
            AskKind::Handoff if refs().next().is_none() => (
                s(&card["summary"]),
                work(),
                vec![opt("Approve".into(), ""), opt("Decline".into(), "")],
                vec![],
            ),
            AskKind::Handoff => (
                s(&card["summary"]),
                work(),
                vec![
                    opt("Release with key".into(), &format!("{to} starts now")),
                    opt("Release without key".into(), "Work only, no access"),
                    opt(format!("Keep it with {from}"), ""),
                ],
                vec![],
            ),
            AskKind::Keys => {
                let keys = refs()
                    .map(|k| KeyAsk {
                        name: k.rsplit('/').next().unwrap_or(k).into(),
                        right: k.into(),
                        on: true,
                    })
                    .collect();
                (
                    s(&card["summary"]),
                    format!("{to} {}.", zack_proto::receives(refs().count())),
                    vec![
                        opt("Approve".into(), ""),
                        opt("Decline".into(), "The issue stays blocked"),
                    ],
                    keys,
                )
            }
            _ => {
                let mut o: Vec<Opt> = b["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| opt(s(x), ""))
                    .collect();
                // The recommended answer comes first, so Enter takes it.
                if let Some(n) = o.iter().position(|x| b["recommended"] == x.label.as_str()) {
                    let x = o.remove(n);
                    o.insert(0, x);
                }
                let note = b["fallback"]
                    .as_str()
                    .map(|f| match (d["state"] == "fallback", went_on.get(r.id.as_str())) {
                        (true, Some(at)) => format!(
                            "The agent already went on with “{f}” at {at}. An answer now does not reach it by itself. Handled then shows how to tell it."
                        ),
                        (true, None) => {
                            format!("The deadline has passed, so the agent goes on with: {f}")
                        }
                        _ => format!("Without an answer it continues with: {f}"),
                    })
                    .unwrap_or_default();
                (s(&b["question"]), note, o, vec![])
            }
        };
        let snoozed = ahead(&d["snoozed_until"]).is_some();
        let ask = Ask {
            id: r.id.clone(),
            issue: number(&d["issue"]),
            kind,
            from,
            to,
            asked: person(&card["recipient"]),
            // The contract sends no creation time for requests.
            at: String::new(),
            q,
            cx,
            key: refs().collect::<Vec<_>>().join(", "),
            minutes: access["minutes"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok()),
            collection: s(&b["domain"]),
            opts,
            suggested: None,
            keys,
            remote: remote(r),
            target: card.get("target").filter(|t| t.is_object()).cloned(),
        };
        asks.push((s(&d["deadline"]), ask, snoozed));
    }
    for r in all("proposal") {
        if let Some(ask) = suggestion::card(r, &by, actor, person) {
            asks.push((s(&r.data["expires_at"]), ask, false));
        }
    }
    // Nearest deadline first, open-ended questions last.
    asks.sort_by(|a, b| (a.0.is_empty(), &a.0).cmp(&(b.0.is_empty(), &b.0)));
    for (_, a, snoozed) in asks {
        if snoozed {
            db.snoozed.push(a)
        } else {
            db.inbox.push(a)
        }
    }

    let mut seen_leases = HashSet::new();
    // Whoever waits for an agent that waits for a person waits for that person.
    for (from, to, id) in all("request").filter_map(waiting_agent) {
        let (from, to) = (person(from), person(to));
        let cards = db.inbox.iter_mut().chain(&mut db.snoozed);
        for card in cards.filter(|c| c.from == to && c.id != id && to != from) {
            let also = format!("{from} waits for {to}.");
            if !card.cx.contains(&also) {
                let gap = if card.cx.is_empty() { "" } else { " " };
                card.cx = format!("{}{gap}{also}", card.cx);
            }
        }
    }
    let requests = all("request").filter(|r| r.data["outcome"].is_object());
    db.quiet = handled(requests, all("agent_session"), |request, session| {
        let actor = all("actor").find(|a| session["actor"] == a.id.as_str());
        let targets = actor.and_then(|a| a.data["targets"].as_array());
        let mut targets = targets.into_iter().flatten();
        let target = targets.find(|t| t["connection"] == session["connection"]);
        let machine = target.map(|t| s(&t["device_label"])).unwrap_or_default();
        (person(&request["from"]), machine, number(&request["issue"]))
    });

    for r in all("key_collection") {
        let keys: Vec<String> = r.data["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                Some(
                    k["key_ref"]["ref"]
                        .as_str()?
                        .rsplit('/')
                        .next()?
                        .to_string(),
                )
            })
            .collect();
        for l in r.data["leases"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["state"] == "active" && seen_leases.insert(s(&l["id"])))
        {
            let end = l["expires_at"]
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok());
            let min = end.map_or(0, |t| (t.to_utc() - Utc::now()).num_minutes().max(0));
            let who = person(&l["target"]["actor"]);
            let machine = db
                .agent(&who)
                .map(|a| a.machine.clone())
                .unwrap_or_default();
            let refs: Vec<&str> = l["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k["ref"].as_str())
                .collect();
            db.leases.push(Lease {
                id: s(&l["id"]),
                key: refs
                    .iter()
                    .map(|k| k.rsplit('/').next().unwrap_or(k))
                    .collect::<Vec<_>>()
                    .join(", "),
                who,
                machine,
                min,
                all: l["root_id"] != l["id"],
                remote: Some(Remote {
                    id: s(&l["id"]),
                    rev: s(&l["rev"]),
                }),
            });
        }
        let name = s(&r.data["slug"]);
        let mut letters = name.chars();
        let name = letters
            .next()
            .map(|c| c.to_uppercase().collect::<String>() + letters.as_str())
            .unwrap_or_default();
        db.vault.push(Collection {
            name,
            keys: keys.into_iter().map(|k| (k, String::new())).collect(),
            last: String::new(),
        });
    }

    // Somebody's private page and a shared one can have the same address. Here each has a name of its
    // own: no address contains a `~`.
    let mut slugs: HashMap<&str, String> = HashMap::new();
    let mut pages: Vec<&Row> = all("page").collect();
    pages.sort_by(|a, b| a.id.cmp(&b.id));
    let mut taken = HashSet::new();
    for r in pages {
        let slug = s(&r.data["slug"]);
        let name = if taken.insert(slug.clone()) {
            slug
        } else {
            format!("{slug}~{}", r.id)
        };
        slugs.insert(&r.id, name);
    }
    for r in all("page") {
        let d = &r.data;
        let mut facts: Vec<(String, Fact)> = all("fact")
            .filter(|f| f.data["page"] == r.id.as_str())
            .map(|f| {
                let at = s(&f.data["valid_from"]);
                let day = |v: &Value| v.as_str().and_then(date).map(short);
                let fact = Fact {
                    date: day(&f.data["valid_from"]).unwrap_or_default(),
                    text: s(&f.data["text"]),
                    source: person(&f.data["author"]),
                    superseded: day(&f.data["valid_until"]),
                };
                (at, fact)
            })
            .collect();
        facts.sort_by(|a, b| b.0.cmp(&a.0));
        let slug = slugs[r.id.as_str()].clone();
        let back = d["backlinks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                let id = b
                    .pointer("/object/id")
                    .or(b.get("id"))
                    .or(b.pointer("/wiki"))
                    .unwrap_or(b)
                    .as_str()?;
                Some(
                    slugs
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.trim_start_matches("wiki:").to_string()),
                )
            })
            .filter(|b| slugs.values().any(|x| x == b))
            .collect();
        db.pages.push(Arc::new(Page {
            parent: slug
                .rsplit_once('/')
                .map(|p| p.0.to_string())
                .filter(|p| slugs.values().any(|x| x == p)),
            id: slug,
            name: s(&d["title"]),
            editor: format!(
                "{}, {}",
                db.name(&person(&d["author"])),
                ago(d["updated_at"].as_str().unwrap_or_default())
            ),
            md: s(&d["markdown"]),
            facts: facts.into_iter().map(|f| f.1).collect(),
            back,
            remote: remote(r),
        }));
    }
    for r in all("saved_view") {
        let f = &r.data["filter"];
        let list = |k: &str| f[k].as_array().cloned().unwrap_or_default();
        let filter = Filter {
            st: list("status")
                .first()
                .and_then(Value::as_str)
                .and_then(Stored::parse)
                .map(Stored::plain),
            project: f["project"].as_str().and_then(|p| projects.get(p)).cloned(),
            agent: f["assignee_kind"].as_str().map(|k| k == "agent"),
            label: list("labels")
                .first()
                .and_then(|l| labels.get(l.as_str()?).cloned()),
            draft: f["include_drafts"] == true,
            high: list("priority").iter().any(|p| p == "high"),
        };
        db.views.push(SavedView {
            board: r.data["layout"] == "board",
            name: s(&r.data["name"]),
            filter,
            caption: String::new(),
        });
    }
    db.derive();
    let done = db.issues.iter().filter(|i| !i.draft);
    let done = done.filter_map(|i| Some((made[&*i.remote.as_ref()?.id], i.clone())));
    (built.issues, built.rows) = (done.collect(), rows.to_vec());
    db
}

#[cfg(test)]
mod tests;
