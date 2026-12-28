//! Live mode. One worker thread owns SQLite and the network: it hydrates from `GET /api/v1/sync`, follows the
//! `GET /api/v1/stream` hints, and sends local writes in order with an idempotency key. The UI thread only
//! exchanges messages with it and never waits.
use crate::model::*;
use crate::state::{Snooze, Token, lists};
use crate::store::{self, Delta, Identity, Legacy, Pending, Restored, Row, Store, Was};
use crate::theme::Bead;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, mpsc};
use tokio::sync::{Notify, mpsc as chan, watch};
use zack_proto::{Id, KeyName, KeySetInput, Rev, Secret, Seq};

/// Worker to UI.
pub enum News {
    Db(Box<Db>),
    VaultUnavailable(bool),
    Link {
        offline: bool,
        queued: usize,
        unconfirmed: bool,
    },
    Retired(String),
    Rejected {
        write: Pending,
        stale: bool,
        restored: bool,
        text: String,
    },
    Say(String),
    /// The answer to [`Handle::ask`], or why there is none.
    Reply(Token, Result<Value, String>),
    /// Text that was typed before the last restart and never sent.
    Drafts(HashMap<String, String>),
    /// The credentials are not those of this workspace identity. Nothing of it may stay on screen.
    Locked(String),
}
enum Cmd {
    Vault(bool),
    Write(Pending, Option<String>, Seen),
    /// Never queued: a key value goes to the server now or not at all.
    Key(KeyName, Secret),
    Retry(String, String),
    Keep(String, bool),
    Undo(Vec<String>),
    /// A question. Asked now or not at all, and nothing on this device changes.
    Ask(Token, String, Value),
    /// Text somebody has not sent. It stays on this device.
    Draft(String, String),
}

/// Only editable rows travel back with their projection. Editors keep the
/// exact row they opened, even after its pending overlay is acknowledged.
#[derive(Default)]
struct Frame {
    rows: HashMap<String, Arc<Row>>,
    restores: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    row: Option<Arc<Row>>,
    restores: Option<String>,
}

impl Seen {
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

/// The UI's end of the worker.
pub struct Handle {
    pub origin: String,
    /// Requests carry an installation proof, so the server takes key values from us.
    pub bound: bool,
    /// Older caches next to the replica that still hold unsent edits.
    pub legacy: Vec<Legacy>,
    tx: chan::UnboundedSender<Cmd>,
    hurry: Arc<Notify>,
    rx: mpsc::Receiver<(u64, News, Frame)>,
    /// Writes handed over. A snapshot that has not seen all of them is stale and skipped.
    sent: u64,
    // The last replica actually delivered to this window.
    frame: Frame,
    reported_stop: bool,
}
impl Handle {
    fn submit(&mut self, cmd: Cmd) {
        let urgent = matches!(&cmd, Cmd::Write(..) | Cmd::Retry(..) | Cmd::Undo(..));
        if self.tx.send(cmd).is_ok() {
            self.sent += 1;
            if urgent {
                self.hurry.notify_one();
            }
        } else {
            self.reported_stop = false;
        }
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
            row: self.frame.rows.get(id).cloned(),
            restores: self.frame.restores.clone(),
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
            && let Some(row) = self.frame.rows.get_mut(write.subject())
        {
            let row = Arc::make_mut(row);
            for (name, value) in fields {
                row.data[name] = value;
            }
        }
        self.submit(Cmd::Write(write, replaces, seen));
        key
    }
    /// Ask a read operation. False when `op` is none, and then nothing leaves. A question changes
    /// nothing, so it makes no snapshot stale and does not count as sent.
    pub fn ask(&mut self, token: Token, op: &str, input: Value) -> bool {
        // `request.wait` reads as well, and holds the line until somebody answers.
        let read = op != "request.wait"
            && zack_proto::operation(op).is_some_and(|o| o.kind == zack_proto::OpKind::Read);
        if read && self.tx.send(Cmd::Ask(token, op.into(), input)).is_err() {
            self.reported_stop = false;
        }
        read
    }
    /// Keep unsent text over a restart. Like a question, it makes no snapshot stale.
    pub fn draft(&mut self, key: &str, text: &str) {
        if self.tx.send(Cmd::Draft(key.into(), text.into())).is_err() {
            self.reported_stop = false;
        }
    }
    pub fn save_key(&mut self, name: KeyName, value: Secret) {
        self.submit(Cmd::Key(name, value));
    }
    pub fn retry(&mut self, key: String) -> String {
        let new_key = uuid::Uuid::new_v4().to_string();
        self.submit(Cmd::Retry(key, new_key.clone()));
        new_key
    }
    pub fn keep(&mut self, key: String, kept: bool) {
        self.submit(Cmd::Keep(key, kept));
    }
    pub fn vault(&mut self, open: bool) {
        self.submit(Cmd::Vault(open));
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
pub const SIGNED_OUT: &str = "Not signed in. Run zack connect again.";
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
    let example = "Example: https://zack.artesiana.de";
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
fn http_client(origin: &str) -> Result<reqwest::Client, String> {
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
    /// The profile file `zack connect` writes. The app reads it and never writes it.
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
    /// keeps the one we have. None when the file names another server, workspace, actor or
    /// connection, or its token was issued to another one than it says.
    fn reload(&self) -> Option<Self> {
        let file = self.profile.as_ref().map(|p| Self::from_profile(&p.path));
        let new = match file {
            Some(Ok(new)) => new,
            _ => self.clone(),
        };
        (new.identity() == self.identity() && new.token_fits()).then_some(new)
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
    if !store.bind(&login.identity()).map_err(broken)? {
        return Err(format!("{} belongs to another login", file.display()));
    }
    let legacy = file.parent().map(|dir| store::legacy(dir, &file));
    let (tx, cmds) = chan::unbounded_channel();
    let (out, rx) = mpsc::channel();
    let origin = login.origin.clone();
    let bound = login.key.is_some();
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
        bound,
        legacy: legacy.unwrap_or_default(),
        tx,
        rx,
        sent: 0,
        hurry,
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
    deferred: Vec<Cmd>,
    rejected: Vec<News>,
    /// Server receipts keyed by the exact local write that produced them.
    done: HashMap<String, String>,
    /// What each of these events changed, to tell whether an undo has anything left to do.
    was: HashMap<String, Was>,
    uncertain: HashSet<String>,
    // A second command can arrive while the first is already in flight.
    // By object: the revisions our own writes replaced one after the other, and the newest one.
    own_revs: HashMap<String, (Vec<String>, String)>,
    /// What our own undos put back, by object, with the last revision that did not know of it.
    restored: HashMap<String, Vec<(u64, Restored)>>,
    // Live metadata from key.list. Never persisted in the replica.
    leases: HashMap<String, Value>,
    vault_open: bool,
    leases_dirty: bool,
    offline: bool,
    unconfirmed: bool,
    /// The server confirmed that `login` is the identity the store is bound to.
    proven: bool,
    actor: Option<Id>,
    /// The rows may be on screen.
    shown: bool,
    /// The credentials were refused or are somebody else's. Until a pull works again, no row is
    /// shown.
    locked: bool,
    /// Locked only because nobody answered. A definite answer may still replace the reason.
    unanswered: bool,
    /// The last flush changed something the window has not been told yet.
    stale: bool,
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
            seen: 0,
            cmds,
            hurry,
            deferred: Vec::new(),
            rejected: Vec::new(),
            done: HashMap::new(),
            was: HashMap::new(),
            uncertain: HashSet::new(),
            own_revs: HashMap::new(),
            restored: HashMap::new(),
            leases: HashMap::new(),
            vault_open: false,
            leases_dirty: true,
            offline: false,
            unconfirmed: false,
            proven: false,
            actor,
            shown: false,
            locked: false,
            unanswered: false,
            stale: false,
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
        let Ok(pending) = self.store.pending() else {
            return self.tell(News::Say(
                "Cannot read the queue. Check disk space and restart Zack.".into(),
            ));
        };
        let queued = pending.len();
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
        let Some(new) = self.login.reload().filter(|_| self.owned()) else {
            return Ok(false);
        };
        if !self.proven || !new.same_credentials(&self.login) {
            let http = self.http.clone();
            let confirmed = self.receiving(new.confirm(&http)).await;
            if matches!(confirmed, Ok(None) | Err(Fail::No(_))) {
                self.disprove(&new);
            }
            let Some(actor) = confirmed? else {
                return Ok(false);
            };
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
            self.publish();
            self.restore();
        }
    }

    /// Hand back what the last run left behind: unsent text and refused edits.
    fn restore(&self) {
        if !self.shown || !self.owned() {
            return;
        }
        match self.store.drafts() {
            Ok(drafts) if !drafts.is_empty() => self.tell(News::Drafts(drafts)),
            Ok(_) => {}
            Err(e) => tracing::warn!("drafts not read: {e}"),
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
            let restored = error["code"] == "cursor_expired";
            if restored || write.draft_text().is_some() {
                self.tell(News::Rejected {
                    write,
                    stale,
                    restored,
                    text: if restored {
                        "Workspace changed. Review your unsaved edit before retrying."
                    } else {
                        "Not saved. Review your edit."
                    }
                    .into(),
                });
            }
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
    fn publish(&mut self) {
        if !self.shown || !self.owned() {
            return;
        }
        self.stale = false;
        let Ok(store::View {
            mut rows,
            pending,
            restores,
        }) = self.store.view()
        else {
            self.stale = true;
            return self.tell(News::Say(
                "Cannot read local changes. Check disk space and restart Zack.".into(),
            ));
        };
        for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
            if let Some(leases) = self.leases.get(&r.id) {
                r.data["leases"] = leases.clone();
            }
        }
        let rows = overlay(rows, &pending);
        let db = project_rows(&rows, Local::now().date_naive(), self.actor);
        let mut editable: HashMap<_, _> = rows
            .into_iter()
            .filter(|r| store::REPLACEMENTS.iter().any(|&(_, kind)| r.kind == kind))
            .map(|r| (r.id.clone(), Arc::new(r)))
            .collect();
        // An optimistic value never grants consent to a newer revision underneath it.
        for p in &pending {
            if store::replacement(&p.op).is_some()
                && p.input.get("evidence").is_none()
                && let Some(row) = editable.get_mut(p.subject())
                && p.base_rev.parse::<u64>().ok() < row.rev.parse::<u64>().ok()
            {
                Arc::make_mut(row).rev.clone_from(&p.base_rev);
            }
        }
        self.tell_at(
            News::Db(Box::new(db)),
            Frame {
                rows: editable,
                restores,
            },
        );
    }

    // Keep the request alive. Cancelling a POST loses its receipt, and
    // publishing during a pull can show rows before access is confirmed.
    async fn receiving<T>(&mut self, reply: impl Future<Output = T>) -> T {
        tokio::pin!(reply);
        loop {
            tokio::select! {
                biased;
                result = &mut reply => return result,
                () = self.hurry.notified(), if self.shown => {
                    while self.shown && let Ok(c) = self.cmds.try_recv() {
                        // A key needs its own live authorization after this round, and a question
                        // would hold up this reply.
                        if matches!(c, Cmd::Key(..) | Cmd::Ask(..)) {
                            self.deferred.push(c);
                        } else {
                            Box::pin(self.take(c)).await;
                            self.stale = true;
                        }
                    }
                }
            }
        }
    }

    async fn run(&mut self) {
        // Without a connection, only an installation the server confirmed before sees its rows.
        let known = self.login.reload().map(|l| l.installation());
        self.shown = known.is_some_and(|i| self.store.is_proven(&i).unwrap_or(false));
        self.publish();
        self.restore();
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
                if self.shown {
                    self.tell(rejection);
                }
            }
            self.link();
            for cmd in std::mem::take(&mut self.deferred) {
                self.stale |= !matches!(cmd, Cmd::Ask(..));
                self.take(cmd).await;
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
                        // These change nothing the server has to know, so no round follows.
                        if matches!(c, Cmd::Ask(..) | Cmd::Draft(..)) {
                            self.take(c).await;
                            continue;
                        }
                        self.take(c).await;
                        while let Ok(c) = self.cmds.try_recv() {
                            self.take(c).await;
                        }
                        self.publish();
                    }
                    Some(()) = hints.recv() => {}
                    () = &mut pause => {}
                }
                break;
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
        let flushed = match self.flush().await {
            Err(e @ (Fail::No(_) | Fail::Lost(_))) => return self.failed(e),
            done => done,
        };
        let mut pulled = self.pull().await;
        if matches!(pulled, Err(Fail::Reset)) {
            // Start at zero. The old rows stay on screen until the new ones are complete. Rows this
            // login was never confirmed for are not on screen, and stay as they are until then.
            match self.confirmed() {
                Ok(true) => {
                    self.forget_own();
                    if let Err(e) = self.store.refresh_snapshot() {
                        return self.failed(sql(e));
                    }
                }
                Ok(false) => {}
                Err(e) => return self.failed(e),
            }
            pulled = self.pull().await;
        }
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
            if !self.proven {
                return false;
            }
            self.show();
            if changed || self.stale {
                self.publish();
            }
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

    /// Answers a question from the window. Whatever goes wrong is said in the answer: the next round
    /// finds out by itself whether the login still holds.
    async fn look(&mut self, token: Token, op: &str, input: &Value) {
        // The writes stand behind it in the same line.
        let limit = std::time::Duration::from_secs(10);
        let asked = async {
            if !self.admit().await? || self.locked {
                return Err(Fail::Lost(MISMATCH));
            }
            let body = input.to_string().into_bytes();
            self.login.post(&self.http, op, None, None, body).await
        };
        let answer = tokio::time::timeout(limit, asked).await;
        let answer = answer.unwrap_or_else(|_| Err(Fail::Later("no answer in time".into())));
        let answer = match answer {
            Ok(mut v) => Ok(v["data"].take()),
            Err(Fail::No(e)) => Err(e["message"]
                .as_str()
                .unwrap_or("The server refused it")
                .to_string()),
            Err(Fail::Lost(why)) => Err(why.into()),
            // Something came back, or half of it.
            Err(Fail::Uncertain) => Err("The server gave no usable answer".into()),
            Err(Fail::Later(_) | Fail::Reset) => Err("Offline".into()),
        };
        self.tell(News::Reply(token, answer));
    }

    async fn take(&mut self, c: Cmd) {
        let c = match c {
            Cmd::Ask(token, op, input) => return self.look(token, &op, &input).await,
            Cmd::Draft(key, text) => {
                if self.owned()
                    && let Err(e) = self.store.keep_draft(&key, &text)
                {
                    tracing::warn!("draft not kept: {e}");
                }
                return;
            }
            c => c,
        };
        self.seen += 1;
        // A write only joins the queue here, and the next round asks the server before it sends. A
        // key value leaves at once, and a locked window first needs the right login back.
        let now = self.locked || matches!(c, Cmd::Key(..));
        let admitted = if now {
            self.admit().await
        } else {
            Ok(self.login.reload().is_some())
        };
        match (&admitted, &c) {
            (Ok(true), _) => {}
            (Err(Fail::Later(_) | Fail::Reset), Cmd::Key(name, _)) if !self.locked => {
                let why = refusal(&admitted);
                return self.tell(News::Say(format!("{name} was not saved. {why}")));
            }
            _ => {
                self.lock(format!("Not saved. {}", refusal(&admitted)));
                self.unanswered = matches!(admitted, Err(Fail::Later(_) | Fail::Reset));
                return;
            }
        }
        let write = match c {
            Cmd::Vault(open) => {
                self.vault_open = open;
                return;
            }
            Cmd::Key(name, value) => {
                return match self.save_key(name, value).await {
                    Ok(text) => self.tell(News::Say(text)),
                    Err(text) => {
                        self.disprove(&self.login.clone());
                        self.lock(text);
                    }
                };
            }
            Cmd::Write(mut p, replaces, mut seen) => {
                if let Some(row) = &mut seen.row
                    && let Some(back) = self.restored.get(&row.id)
                {
                    put_back(row, back);
                }
                if let Some(row) = seen.row.as_deref() {
                    complete(&mut p, std::slice::from_ref(row));
                } else if store::whole(&p.op).is_some() {
                    let (Ok(rows), Ok(pending)) = (self.store.rows(), self.store.pending()) else {
                        return self.tell(News::Say(
                            "Not saved. Cannot read the local copy. Restart Zack and try again."
                                .into(),
                        ));
                    };
                    // What still waits counts as well, or this edit takes it back.
                    complete(&mut p, &overlay(rows, &pending));
                }
                if let Some(id) = p.input["id"].as_str()
                    && let Some((from, to)) = self.own_revs.get(id)
                    && from.iter().any(|rev| p.input["expected"] == *rev)
                {
                    p.input["expected"] = json!(to);
                    p.base_rev = to.clone();
                }
                if self
                    .store
                    .push_seen(
                        &p,
                        replaces.as_deref(),
                        seen.restores.as_deref(),
                        seen.row.as_deref(),
                    )
                    .is_err()
                {
                    let text = "Not saved. Check disk space and try again.".to_string();
                    if matches!(p.op.as_str(), "issue.create" | "issue.comment")
                        || p.input.get("evidence").is_some()
                    {
                        return self.tell(News::Rejected {
                            write: p,
                            text,
                            stale: false,
                            restored: false,
                        });
                    }
                    return self.tell(News::Say(text));
                }
                Ok(true)
            }
            Cmd::Undo(keys) => {
                if keys.is_empty() {
                    return;
                }
                let msg = match self.store.undo(&keys, &self.done, &self.uncertain) {
                    Ok(true) => "Undo queued",
                    Ok(false) => "Unsent changes cancelled",
                    Err(rusqlite::Error::QueryReturnedNoRows) => "This action has no further undo.",
                    Err(_) => "Undo failed. Check disk space and try again.",
                };
                return self.tell(News::Say(msg.into()));
            }
            Cmd::Ask(..) | Cmd::Draft(..) => return,
            Cmd::Retry(key, new_key) => self.store.retry(&key, &new_key),
            Cmd::Keep(key, kept) => self.store.keep(&key, kept),
        };
        match write {
            Err(_) => self.tell(News::Say(
                "Not saved. Check disk space and try again.".into(),
            )),
            Ok(false) => self.tell(News::Say(
                "That edit is no longer waiting for retry.".into(),
            )),
            Ok(true) => {}
        }
    }

    /// The server starts anew, so its revisions say nothing about ours.
    fn forget_own(&mut self) {
        self.own_revs.clear();
        self.restored.clear();
    }

    /// Whether an own event changed nothing, or all of it has its old value again.
    async fn nothing_left(&mut self, event: &Value) -> Res<bool> {
        let Some(was) = event.as_str().and_then(|e| self.was.get(e)).cloned() else {
            return Ok(false);
        };
        if was.nothing() {
            return Ok(true);
        }
        self.pull().await?;
        self.store.is_back(&was).map_err(sql)
    }

    async fn flush(&mut self) -> Res<()> {
        // A receipt can atomically enqueue an inverse. Drain it now, even
        // when there is no stream hint to wake another round.
        let mut blocked = HashSet::new();
        // A command taken during a request can lock the window. Then nothing more is sent.
        while self.proven
            && let Some(store::Delivery {
                write: p,
                attempt,
                restores,
            }) = self.store.next_write(&blocked).map_err(sql)?
        {
            let id = p.input["id"].as_str().unwrap_or_default();
            let fresh = self.uncertain.insert(p.key.clone());
            let response = self.call(&p, &attempt, restores.as_deref()).await;
            if fresh && !matches!(response, Err(Fail::Uncertain)) {
                self.uncertain.remove(&p.key);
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
                    let rev = own_revision(&p, &v);
                    let advance = rev.as_deref().map(|to| (id, p.base_rev.as_str(), to));
                    self.leases_dirty |=
                        p.op.starts_with("key.") || p.input["reply"]["type"] == "release_with_key";
                    let undoable = !p.op.starts_with("key.") && p.op != "event.undo";
                    if let (true, Some(e)) = (undoable, v["event_id"].as_str()) {
                        self.done.insert(p.key.clone(), e.into());
                        if let Some(was) = self.store.was(&p).map_err(sql)? {
                            self.was.insert(e.into(), was);
                        }
                    }
                    self.uncertain.remove(&p.key);
                    let event = v["event_id"].as_str();
                    if p.op == "event.undo" {
                        for (id, back) in put_backs(&v["data"]) {
                            let at = self.store.restored(&p.key, &id, &back).map_err(sql)?;
                            if let Some(at) = at {
                                let all = self.restored.entry(id).or_default();
                                all.extend(back.into_iter().map(|f| (at, f)));
                            }
                        }
                    }
                    let inverse = self.store.settle(&p.key, event, advance).map_err(sql)?;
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
                    if (matches!(p.op.as_str(), "issue.create" | "issue.update")
                        || p.op.ends_with(".save"))
                        && (v["data"]["type"] == "proposal" || v["data"].get("recipient").is_some())
                    {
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
                Err(Fail::No(e)) => {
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
                        self.forget_own();
                    }
                    // These two also stand for undos that are really refused, so look for ourselves.
                    if p.op == "event.undo"
                        && (e["code"] == "invalid_transition" || e["code"] == "stale_revision")
                        && self.nothing_left(&p.input["event_id"]).await?
                    {
                        self.store.retire(&p).map_err(sql)?;
                        self.uncertain.remove(&p.key);
                        self.tell(News::Say("Undone".into()));
                        continue;
                    }
                    let rev = e["current_rev"].as_str().filter(|r| {
                        e["code"] == "stale_revision"
                            && *r != p.base_rev
                            && store::replacement(&p.op).is_some()
                    });
                    if rev.is_some() {
                        self.pull().await?;
                    }
                    // A relation touches no field, so any newer revision will do. Its receipt names
                    // none, which makes the second one of an issue stale every time.
                    let relation = e["current_rev"].as_str().filter(|r| {
                        e["code"] == "stale_revision" && *r != p.base_rev && p.op == "issue.relate"
                    });
                    match self.store.resolve(&p, rev).map_err(sql)? {
                        store::Resolution::Done => {
                            self.store.retire(&p).map_err(sql)?;
                            self.uncertain.remove(&p.key);
                            self.tell(News::Retired(p.key));
                            continue;
                        }
                        store::Resolution::Rebase => {
                            self.store.rebase(&p, rev.unwrap()).map_err(sql)?;
                            continue;
                        }
                        store::Resolution::Compare => {
                            if let Some(rev) = relation {
                                self.store.rebase(&p, rev).map_err(sql)?;
                                continue;
                            }
                        }
                    }
                    let why = match e["code"].as_str() {
                        _ if p.op == "event.undo" => {
                            "Could not undo. Check the latest changes.".to_string()
                        }
                        Some("cursor_expired") => {
                            "Workspace changed. Review your unsaved edit before retrying.".into()
                        }
                        Some("stale_revision") => {
                            "Someone changed this first, your edit was taken back.".to_string()
                        }
                        _ => format!(
                            "Not saved: {}",
                            e["message"].as_str().unwrap_or("the server refused it")
                        ),
                    };
                    self.store.conflict(&p, &e).map_err(sql)?;
                    self.uncertain.remove(&p.key);
                    if self.shown {
                        self.rejected.push(News::Rejected {
                            write: p,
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
                Err(e) => return Err(e),
            }
        }
        if blocked.is_empty() {
            Ok(())
        } else {
            Err(Fail::Uncertain)
        }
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

    async fn call(&mut self, p: &Pending, attempt: &str, restores: Option<&str>) -> Res<Value> {
        let input = &p.input;
        let body = input.to_string().into_bytes();
        // Check the final bytes after completion and rebasing, including old offline edits.
        // Private key.set has its own typed, memory-only path.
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

    /// One try, held in memory only. Returns what to tell the person, as an error when the server
    /// refused the login itself.
    async fn save_key(&mut self, name: KeyName, value: Secret) -> Result<String, String> {
        let what = name.to_string();
        // Checked before the value is written into a request at all, and again for its address.
        if let Err(e) = canonical_origin(&self.login.origin) {
            return Ok(format!("{what} was not saved. {e}"));
        }
        // Revision 0 only ever adds. Replacing a key would end the access of every agent using it.
        let input = KeySetInput {
            r#ref: name,
            expected: Rev::from(0),
            value,
        };
        // Room for the longest value with every byte escaped, so growing leaves no copy behind.
        let mut body = Vec::with_capacity(64 * 1024);
        if serde_json::to_writer(&mut body, &input).is_err() {
            return Ok(format!("{what} was not saved"));
        }
        drop(input);
        let key = uuid::Uuid::new_v4().to_string();
        let (login, http) = (self.login.clone(), self.http.clone());
        Ok(
            match self
                .receiving(login.post(&http, "key.set", Some(&key), None, body))
                .await
            {
                Ok(_) => format!("{what} is in the vault"),
                Err(Fail::No(e)) => match e["code"].as_str() {
                    Some("stale_revision") => {
                        format!("{what} already exists. Nothing was changed.")
                    }
                    Some("forbidden") => match self.recheck().await {
                        Ok(()) => format!("{what} was not saved, you may not write there."),
                        Err(Fail::Lost(why)) => return Err(format!("{what} was not saved. {why}")),
                        Err(_) => format!("{what} was not saved. {UNCONFIRMED}"),
                    },
                    Some("unauthenticated") => {
                        return Err(format!("{what} was not saved. {SIGNED_OUT}"));
                    }
                    _ => format!(
                        "{what} was not saved: {}",
                        e["message"].as_str().unwrap_or("the server refused it")
                    ),
                },
                Err(_) => format!("No answer for {what}. Look in the vault before you try again."),
            },
        )
    }

    /// Whether the server confirmed this login for the rows the store has.
    fn confirmed(&self) -> Res<bool> {
        let proven = self.store.is_proven(&self.login.installation());
        proven.map_err(sql)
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
                            self.forget_own();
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
                        Delta::Upsert(row) => row.kind == "key_collection",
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
/// What an undo put back, by object. Its receipt lists the changes, but no revision.
fn put_backs(event: &Value) -> HashMap<String, Vec<Restored>> {
    let mut all: HashMap<String, Vec<Restored>> = HashMap::new();
    for c in event["changes"].as_array().into_iter().flatten() {
        if let (Some((_, id)), Some(field)) = (
            c["subject"].as_str().and_then(|s| s.split_once(':')),
            c["field"].as_str(),
        ) {
            all.entry(id.into()).or_default().push(Restored {
                field: field.into(),
                from: c["before"].clone(),
                to: c["after"].clone(),
            });
        }
    }
    all
}
/// The window has not drawn our own undo yet. What it put back is what the next edit stands on.
fn put_back(row: &mut Arc<Row>, back: &[(u64, Restored)]) {
    let Ok(shown) = row.rev.parse::<u64>() else {
        return;
    };
    for (_, f) in back.iter().filter(|(at, _)| shown <= *at) {
        if row.data[&f.field] == f.from {
            Arc::make_mut(row).data[&f.field] = f.to.clone();
        }
    }
}

/// Only an exact successor can lend its revision to edits still based on
/// our old screen. A merge, even a successful one, needs a fresh comparison.
fn own_revision(p: &Pending, reply: &Value) -> Option<String> {
    let data = &reply["data"];
    let row = data.get("value").unwrap_or(data);
    let to = row["rev"].as_str()?;
    if row["id"].as_str()? != p.input["id"].as_str()?
        || p.base_rev.parse::<u64>().ok()?.checked_add(1)? != to.parse::<u64>().ok()?
        || data["type"] == "proposal"
        || [reply, data, row].iter().any(|v| v["merged"] == true)
        || p.patch()
            .is_some_and(|fields| fields.iter().any(|(key, value)| row[key] != *value))
    {
        return None;
    }
    Some(to.into())
}

/// The address the server gives a name.
pub(crate) fn slug(s: &str) -> String {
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

/// Some saves replace the whole object. A field the window left out stays as `rows` has it, and one it
/// set to null becomes empty.
fn complete(p: &mut Pending, rows: &[Row]) {
    let Some((_, fields)) = store::whole(&p.op) else {
        return;
    };
    let old = rows
        .iter()
        .find(|r| p.input["id"] == r.id.as_str())
        .map(|r| r.data.clone())
        .unwrap_or_default();
    let name = p.input["title"]
        .as_str()
        .or(p.input["name"].as_str())
        .unwrap_or("untitled")
        .to_string();
    let fresh = json!({"slug": slug(&name), "tier": "firma", "health": "unknown", "archived": false,
        "purpose": "knowledge", "scope": "workspace"});
    let Some(input) = p.input.as_object_mut() else {
        return;
    };
    for (f, clears) in fields {
        let value = match input.get(*f) {
            Some(Value::Null) if *clears => None,
            Some(v) if !v.is_null() => continue,
            _ => [&old, &fresh]
                .into_iter()
                .find_map(|x| x.get(*f).filter(|v| !v.is_null()))
                .cloned(),
        };
        match value {
            Some(v) => input.insert((*f).into(), v),
            None => input.remove(*f),
        };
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
    // Without a name it is the id already.
    if let Some(l) = &f.label {
        q["labels"] = json!([db.label_ids.get(l).unwrap_or(l)]);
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
    let who = f.who.as_ref().and_then(|w| db.person(w)?.remote.as_ref());
    if let Some(r) = who {
        q["assignee"] = json!(r.id);
    }
    if let Some(m) = &f.milestone {
        q["milestone"] = json!(m);
    }
    if let Some(c) = &f.cycle {
        q["cycle"] = json!(c);
    }
    if f.private {
        q["scope"] = json!("private");
    }
    json!({"id": uuid::Uuid::new_v4(), "expected": "0", "name": name, "filter": q,
        "layout": if board { "board" } else { "list" }, "visibility": "workspace"})
}

/// Replica rows with the writes that are still on their way, so a restart or a pull never loses an edit.
pub fn overlay(mut rows: Vec<Row>, pending: &[Pending]) -> Vec<Row> {
    for p in pending {
        // Until acknowledged, this could be a suggestion awaiting review.
        if p.input.get("evidence").is_some() {
            continue;
        }
        let id = p.input["id"].as_str().unwrap_or_default();
        let at = rows.iter().position(|r| r.id == id);
        let set = |rows: &mut Vec<Row>, k: &str, v: Value| {
            if let Some(n) = at {
                rows[n].data[k] = v;
            }
        };
        match p.op.as_str() {
            // The server stops sending what is archived, so it leaves here at once as well.
            "issue.update" if p.input["patch"]["archived"] == true => {
                rows.retain(|r| r.id != id);
            }
            "milestone.save" | "cycle.save" | "label.save" | "view.save"
                if p.input["archived"] == true =>
            {
                rows.retain(|r| r.id != id);
            }
            "issue.update" => {
                for (k, v) in p.input["patch"].as_object().into_iter().flatten() {
                    set(&mut rows, k, v.clone());
                }
                if let Some(x) = lists::moved(&rows, id, &p.input["patch"]) {
                    set(&mut rows, "position", json!(x));
                }
            }
            "issue.transition" => set(&mut rows, "status", p.input["status"].clone()),
            "milestone.save" | "cycle.save" | "label.save" | "view.save" | "project.save"
                if at.is_none() && !id.is_empty() =>
            {
                let kind = match p.op.as_str() {
                    "view.save" => "saved_view",
                    op => op.trim_end_matches(".save"),
                };
                rows.push(Row {
                    kind: kind.into(),
                    id: id.into(),
                    rev: "0".into(),
                    data: p.input.clone(),
                });
            }
            "contact.save" | "note.save" if at.is_none() => {
                let mut data = p.input.clone();
                if p.op == "note.save" && data["at"].is_null() {
                    data["at"] = json!(Utc::now().to_rfc3339());
                }
                rows.push(Row {
                    kind: if p.op == "note.save" {
                        "contact_note"
                    } else {
                        "contact"
                    }
                    .into(),
                    id: id.into(),
                    rev: "0".into(),
                    data,
                });
            }
            "project.save" | "page.save" | "contact.save" | "note.save" | "milestone.save"
            | "cycle.save" | "label.save" | "view.save"
                if at.is_some() =>
            {
                // A queued whole save is complete, so what it leaves out is empty.
                let (_, fields) = store::whole(&p.op).unwrap_or_default();
                for (k, _) in fields.iter().filter(|f| f.1 && p.input[f.0].is_null()) {
                    set(&mut rows, k, Value::Null);
                }
                for (k, v) in p
                    .input
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|x| x.0 != "id" && x.0 != "expected")
                {
                    set(&mut rows, k, v.clone());
                }
            }
            // A pull can already contain the new row while the receipt is missing.
            "issue.create" if at.is_none() => {
                let mut data = p.input["fields"].clone();
                data["id"] = json!(id);
                data["status"] = json!("triage");
                rows.push(Row {
                    kind: "issue".into(),
                    id: id.into(),
                    rev: "0".into(),
                    data,
                });
            }
            "issue.comment" if at.is_none() => {
                let data = json!({"id": id, "issue": p.input["issue"], "body": p.input["body"], "at": Utc::now().to_rfc3339()});
                rows.push(Row {
                    kind: "comment".into(),
                    id: id.into(),
                    rev: "0".into(),
                    data,
                });
            }
            "issue.relate" => {
                let (to, relation) = (&p.input["to"], &p.input["relation"]);
                let same = |r: &Row| {
                    r.kind == "issue_relation"
                        && r.data["from"] == id
                        && r.data["to"] == *to
                        && r.data["relation"] == *relation
                };
                if p.input["remove"] == true {
                    rows.retain(|r| !same(r));
                } else if !rows.iter().any(same) {
                    rows.push(Row {
                        kind: "issue_relation".into(),
                        id: p.key.clone(),
                        rev: "0".into(),
                        data: json!({"from": id, "to": to, "relation": relation}),
                    });
                }
            }
            "request.answer" | "key.grant" => set(&mut rows, "state", json!("answered")),
            "proposal.resolve" => set(&mut rows, "state", json!("accepted")),
            "key.revoke" => {
                for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
                    if let Some(l) = r.data["leases"].as_array_mut() {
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
/// "4m", "3h", "2d".
fn ago(at: &str) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(at) else {
        return String::new();
    };
    match (Utc::now() - t.to_utc()).num_minutes() {
        ..1 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

/// Build the workspace the views read from replica rows.
pub fn project(rows: Vec<Row>, today: NaiveDate, actor: Option<Id>) -> Db {
    project_rows(&rows, today, actor)
}
fn project_rows(rows: &[Row], today: NaiveDate, actor: Option<Id>) -> Db {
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
    let (mut live, archived): (Vec<&Row>, Vec<&Row>) =
        all("project").partition(|r| r.data["archived"] != true);
    // Colours follow the order of the living, so putting one away moves none of the older ones.
    live.extend(archived);
    for (n, r) in live.into_iter().enumerate() {
        let d = &r.data;
        let id = s(&d["slug"]);
        projects.insert(r.id.clone(), id.clone());
        let target = d["target_date"].as_str().and_then(date);
        let mut ms: Vec<(Option<NaiveDate>, &Row)> = all("milestone")
            .filter(|m| m.data["project"] == r.id.as_str())
            .map(|m| (m.data["due_on"].as_str().and_then(date), m))
            .collect();
        ms.sort_by_key(|(at, m)| (*at, s(&m.data["name"])));
        let (ms, undated): (Vec<Milestone>, Vec<Milestone>) = ms
            .into_iter()
            .map(|(at, m)| Milestone {
                id: m.id.clone(),
                name: s(&m.data["name"]),
                date: at.map(short).unwrap_or_default(),
                day: at.map_or(0, day),
                remote: remote(m),
            })
            .partition(|m| !m.date.is_empty());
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
                .map_or(day(today), day),
            to: target.map_or(0, day),
            ms,
            undated,
            tier: s(&d["tier"]),
            side: match d["side"].as_str() {
                Some("sales") => Some(Side::Sales),
                Some("produkt") => Some(Side::Product),
                _ => None,
            },
            start: d["start_date"]
                .as_str()
                .and_then(date)
                .map(|d| d.format("%b %-d %Y").to_string())
                .unwrap_or_default(),
            archived: d["archived"] == true,
            quiet: d["quiet"].is_string(),
            quiet_since: d["quiet"]
                .as_str()
                .and_then(date)
                .map(short)
                .unwrap_or_default(),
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
    db.labels = all("label")
        .map(|r| Label {
            id: r.id.clone(),
            name: s(&r.data["name"]),
            remote: remote(r),
        })
        .collect();
    db.labels.sort_by_key(|l| l.name.to_lowercase());
    let mut ids: HashMap<String, String> = HashMap::new();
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
        i.planned = due(&d["planned_on"]);
        i.milestone = s(&d["milestone"]);
        i.cycle = s(&d["cycle"]);
        i.private = d["scope"] == "private";
        i.expires = due(&d["expires_at"]);
        // A decimal can travel as a number or as text.
        i.position = d["position"]
            .as_f64()
            .or_else(|| d["position"].as_str()?.parse().ok())
            // Zero means "no place yet" here, and is a place like any other there.
            .map_or(0.0, |x| if x == 0.0 { f64::MIN_POSITIVE } else { x });
        i.side = if d["side"] == "sales" {
            Side::Sales
        } else {
            Side::Product
        };
        i.sided = d["side"].is_string();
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
    let mut cycles: Vec<(NaiveDate, NaiveDate, &Row)> = all("cycle")
        .filter_map(|c| {
            let at = |k: &str| c.data[k].as_str().and_then(date);
            Some((at("start")?, at("end")?, c))
        })
        .collect();
    // The one of the whole workspace comes before the one of a project.
    let cycle = cycles
        .iter()
        .filter(|c| c.0 <= today && c.1 >= today)
        .min_by_key(|c| c.2.data["project"].is_string())
        .map(|c| c.2);
    cycles.sort_by_key(|c| (c.0, c.1));
    for (from, to, c) in cycles {
        let left = (to - today).num_days();
        let one = Cycle {
            id: c.id.clone(),
            project: c.data["project"]
                .as_str()
                .and_then(|p| projects.get(p))
                .cloned()
                .unwrap_or_default(),
            name: s(&c.data["name"]),
            dates: format!("{} to {}", short(from), short(to)),
            note: if from <= today && to >= today {
                format!("{left} days left")
            } else {
                String::new()
            },
            from: day(from),
            to: day(to),
            remote: remote(c),
        };
        if cycle.is_some_and(|x| x.id == c.id) {
            db.cycle = Some(one.clone());
        }
        db.cycles.push(one);
    }
    let mut fresh = 0;
    for r in all("issue") {
        let d = &r.data;
        let id = match d["number"].as_u64() {
            Some(n) => format!("Z-{n}"),
            // Two that wait for their number must not answer to the same name.
            None => {
                fresh += 1;
                match fresh {
                    1 => "New".into(),
                    n => format!("New {n}"),
                }
            }
        };
        ids.insert(r.id.clone(), id.clone());
        let mut i = Issue::new(
            &id,
            &s(&d["title"]),
            d["status"]
                .as_str()
                .and_then(Stored::parse)
                .unwrap_or(Stored::Triage),
        );
        i.up = ago(d["updated_at"].as_str().unwrap_or_default());
        // What waits for its first receipt was made here, just now.
        i.changed = d["updated_at"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map_or_else(|| Utc::now().timestamp(), |t| t.timestamp());
        i.creator = person(&d["creator"]);
        fill(d, &mut i);
        i.remote = remote(r);
        if cycle.is_some_and(|c| d["cycle"] == c.id.as_str()) {
            db.in_cycle.insert(id);
        }
        db.issues.push(i);
    }
    let number = |v: &Value| {
        v.as_str()
            .and_then(|i| ids.get(i))
            .cloned()
            .unwrap_or_default()
    };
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
        i.who = person(&r.data["author"]);
        i.creator.clone_from(&i.who);
        i.remote = remote(r);
        db.issues.push(i);
    }
    for r in all("issue") {
        let (above, child) = (number(&r.data["parent"]), number(&json!(r.id)));
        if let Some(parent) = db.issue_mut(&above) {
            parent.subs.push(child.clone());
            if let Some(i) = db.issue_mut(&child) {
                i.parent = above;
            }
        }
    }
    for r in all("issue_relation").filter(|r| r.data["removed"] != true) {
        let to = number(&r.data["to"]);
        let Some(i) = db.issue_mut(&number(&r.data["from"])) else {
            continue;
        };
        match r.data["relation"].as_str() {
            Some("blocks") => i.blocks.push(to),
            Some("duplicate") => i.duplicate = to,
            _ => {}
        }
    }
    let mut comments: Vec<&Row> = all("comment").collect();
    comments.sort_by_key(|r| s(&r.data["at"]));
    for r in comments {
        if let Some(i) = db.issue_mut(&number(&r.data["issue"])) {
            i.act.insert(
                0,
                Activity {
                    who: person(&r.data["author"]),
                    text: s(&r.data["body"]),
                    at: ago(r.data["at"].as_str().unwrap_or_default()),
                    say: true,
                    ..Activity::default()
                },
            );
        }
    }
    db.issues.sort_by_cached_key(lists::rank);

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
        // They went away with their project, and come back with it.
        if db.project(project).is_some_and(|p| p.archived) {
            continue;
        }
        let mut notes = said.remove(r.id.as_str()).unwrap_or_default();
        let at = |r: &Row| DateTime::parse_from_rfc3339(r.data["at"].as_str().unwrap_or("")).ok();
        notes.sort_by_key(|n| std::cmp::Reverse(at(n)));
        db.contacts.push(Contact {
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
        });
    }

    for r in all("agent_session") {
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
                format!("Last seen {seen}")
            },
            access: caps.join(", "),
            target: Some(json!({"actor": r.data["actor"], "connection": r.data["connection"]})),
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
    for i in db.issues.iter_mut().filter(|i| i.creator.is_empty()) {
        i.creator.clone_from(&db.me);
    }
    for c in &mut db.contacts {
        let notes = c.notes.iter_mut().map(|n| &mut n.who);
        for who in notes.chain([&mut c.creator]).filter(|w| w.is_empty()) {
            who.clone_from(&db.me);
        }
    }
    let mut asks: Vec<(String, Ask, bool)> = vec![];
    for r in open {
        let (d, b, card) = (&r.data, &r.data["body"], &r.data["card"]);
        let kind = match d["kind"].as_str() {
            Some("handoff" | "takeover") => AskKind::Handoff,
            Some("key") => AskKind::Keys,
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
        let (q, cx, opts, keys) = match kind {
            AskKind::Handoff if refs().next().is_none() => (
                s(&card["summary"]),
                s(&b["need"]),
                vec![opt("Approve".into(), ""), opt("Decline".into(), "")],
                vec![],
            ),
            AskKind::Handoff => (
                s(&card["summary"]),
                s(&b["need"]),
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
                    "Values stay in the vault, the agent only gets references.".into(),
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
                    .map(|f| format!("Without an answer it continues with: {f}"))
                    .unwrap_or_default();
                (s(&b["question"]), note, o, vec![])
            }
        };
        let snoozed = d["snoozed_until"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .is_some_and(|t| t > Utc::now());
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
            keys,
            remote: remote(r),
            target: card.get("target").filter(|t| t.is_object()).cloned(),
        };
        asks.push((s(&d["deadline"]), ask, snoozed));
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

    let slugs: HashMap<&str, String> = all("page")
        .map(|r| (r.id.as_str(), s(&r.data["slug"])))
        .collect();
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
        db.pages.push(Page {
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
            body: blocks(d["markdown"].as_str().unwrap_or_default()),
            facts: facts.into_iter().map(|f| f.1).collect(),
            back,
            remote: remote(r),
        });
    }
    for r in all("saved_view") {
        let f = &r.data["filter"];
        let list = |k: &str| f[k].as_array().cloned().unwrap_or_default();
        // What is archived or hidden has no name here. Its id keeps the view as narrow as it was.
        let named = |id: &str, name: Option<&String>| name.map_or_else(|| id.into(), Clone::clone);
        let filter = Filter {
            st: list("status")
                .first()
                .and_then(Value::as_str)
                .and_then(Stored::parse)
                .map(Stored::plain),
            project: f["project"].as_str().map(|p| named(p, projects.get(p))),
            agent: f["assignee_kind"].as_str().map(|k| k == "agent"),
            label: list("labels")
                .first()
                .and_then(Value::as_str)
                .map(|l| named(l, labels.get(l))),
            draft: f["include_drafts"] == true,
            high: list("priority").iter().any(|p| p == "high"),
            who: f["assignee"].as_str().map(|w| named(w, who.get(w))),
            milestone: f["milestone"].as_str().map(Into::into),
            cycle: f["cycle"].as_str().map(Into::into),
            private: f["scope"] == "private",
        };
        let owner = person(&r.data["owner"]);
        db.views.push(SavedView {
            id: r.id.clone(),
            private: r.data["visibility"] == "private",
            // One that still waits for its receipt names no owner.
            mine: owner.is_empty() || owner == db.me,
            remote: remote(r),
            board: r.data["layout"] == "board",
            name: s(&r.data["name"]),
            filter,
            caption: String::new(),
        });
    }
    db.derive();
    db
}

/// Markdown to editable blocks, the inverse of [`crate::state::markdown`].
pub fn blocks(md: &str) -> Vec<Block> {
    let mut out = vec![];
    let mut lines = md.lines().peekable();
    while let Some(l) = lines.next() {
        let l = l.trim_end();
        if l.is_empty() {
            continue;
        }
        if let Some(lang) = l.strip_prefix("```") {
            let body: Vec<&str> = lines
                .by_ref()
                .take_while(|l| !l.starts_with("```"))
                .collect();
            out.push(match lang.trim() {
                "mermaid" => Block::Mermaid(body.join("\n")),
                _ => Block::P(format!("`{}`", body.join(" "))),
            });
        } else if l.starts_with('#') {
            out.push(Block::H(l.trim_start_matches('#').trim().into()));
        } else if let Some(first) = l.strip_prefix("- ").or(l.strip_prefix("* ")) {
            let mut items = vec![first.to_string()];
            while let Some(n) = lines
                .peek()
                .and_then(|l| l.strip_prefix("- ").or(l.strip_prefix("* ")))
            {
                items.push(n.to_string());
                lines.next();
            }
            out.push(Block::Ul(items));
        } else {
            let mut p = vec![l.trim().to_string()];
            while let Some(n) = lines.peek().filter(|n| {
                !n.trim().is_empty() && !["#", "```", "- ", "* "].iter().any(|x| n.starts_with(x))
            }) {
                p.push(n.trim().to_string());
                lines.next();
            }
            let ids: Option<Vec<String>> = p
                .iter()
                .map(|x| x.strip_prefix('{')?.strip_suffix('}').map(Into::into))
                .collect();
            out.push(ids.map_or_else(|| Block::P(p.join(" ")), Block::Issues));
        }
    }
    if out.is_empty() {
        out.push(Block::P(String::new()));
    }
    out
}

#[cfg(test)]
mod tests;
