//! Live mode. One worker thread owns SQLite and the network: it hydrates from `GET /api/v1/sync`, follows the
//! `GET /api/v1/stream` hints, and sends local writes in order with an idempotency key. The UI thread only
//! exchanges messages with it and never waits.
use crate::model::*;
use crate::signin::{self, Visitor};
use crate::state::{Snooze, feedback};
use crate::store::{self, Delta, Identity, Legacy, Pending, Row, Store};
use crate::table::Table;
use crate::theme::Bead;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{
    DateTime, Datelike, Days, Duration, FixedOffset, Local, NaiveDate, NaiveTime, TimeZone, Utc,
};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::{
    Url,
    header::{HeaderMap, HeaderName},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Instant;
use tokio::sync::{Notify, mpsc as chan, watch};
mod asks;
pub mod files;
mod originals;
mod pages;
pub use asks::No;
pub use originals::Moved;
pub(crate) use pages::united;
pub use pages::{Kept, PageCmd, Text};
use zack_i18n::{own, own_answer, worded};
pub use zack_proto::origin::canonical as canonical_origin;
use zack_proto::{
    ErrorCode, FeedbackKind, Id, LockState, Seq, TalkReadOutput,
    access::{Access, End},
    now::Now,
    nudge::Nudge,
    origin::is_loopback,
    pick::Pick,
    proof, read_reply,
    road::{Computer, Computers},
    runner::Place,
};

mod suggestion;
const CHANGED_DECISION: &str =
    "This changed before your decision arrived. Check it and decide again if needed.";
const CHANGED_PROPOSAL: &str = "This proposal changed. Read it again before you decide.";

/// A record the server found.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: String,
    pub id: String,
    /// It does not contain the words and may not answer the question.
    pub related: bool,
}

/// What became of an end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Done,
    Refused,
    /// No answer came. It can have worked all the same, and only the next list says so.
    Unknown,
}
impl Ended {
    fn of(answer: Res<Value>) -> Self {
        match answer {
            Ok(_) => Self::Done,
            Err(Fail::No(_) | Fail::Lost(_)) => Self::Refused,
            Err(Fail::Uncertain | Fail::Later(_) | Fail::Reset) => Self::Unknown,
        }
    }
}
/// Worker to UI.
pub enum News {
    Unreadable(Legacy),
    Db(Box<Db>),
    VaultUnavailable(bool),
    /// The computers that reach each other. None if they could not be asked for.
    Computers(Option<Vec<Computer>>),
    /// Who may use what. None if it could not be asked for.
    Access(Option<Access>),
    /// What the server said to a press there.
    Ended(End, Ended),
    /// The same for an agent, by its ID here and its connection.
    Left(String, String, Ended),
    /// The agents from other computers that work on this one.
    AgentsHere(Vec<Visitor>),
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
    /// Whether the server hands the house rules to agents.
    House(bool),
    /// The key of the page that has this address or had it once. None if there is no such page.
    Page {
        address: String,
        found: Result<Option<String>, String>,
    },
    Say(String),
    /// What the agents of this person do right now. Sent when that changed, and now and then.
    Now(Box<Now>),
    /// Nobody confirms the last one of these any more, so it says nothing.
    Lost,
    /// What the server found for exactly this text, best first.
    Found(String, Vec<Hit>),
    /// Something did not happen. It is said as a warning.
    Warn(String),
    /// Where the agents are, for what [`Handle::places`] asked about.
    Places(Asked, Vec<Place>),
    /// What stands behind the issue with this id. None if it could not be asked for.
    Proof(String, Option<Option<Proof>>),
    /// What happened to this issue, newest first, and whether there is more. None if it could not be
    /// asked for.
    Past(String, Option<(Vec<zack_proto::Event>, bool)>),
    File(files::Told),
    /// What the server said to [`Handle::ask`] with this key.
    Answer(String, Result<Value, No>),
    /// The file a page was made from arrived there, or here.
    Moved(Id, Moved),
    /// Who is signed in and what the team has turned off, or why the server did not change it.
    Settings(Result<Value, String>),
    /// Who gets feedback and what goes along, or what became of some.
    Feedback(feedback::Told),
    /// What was said elsewhere about the project with this id: the newest lines, as many pages of them
    /// as were asked for, and how many there are. None if it could not be asked for.
    Heard(String, Option<(Vec<Heard>, u32)>),
    /// What an import would do or did, by its number or the key of its write.
    Imported(String, Result<[u32; 5], String>),
    /// The server had news about these issues, by their ids there.
    Changed(Vec<String>),
    /// What was said and done on the issue with this id, from this step on or what counts most.
    Talk(String, Option<u32>, Box<TalkReadOutput>),
    /// The disk did not take an undo, a retry or a choice. Unlike text, nothing of it comes back.
    Refused(String),
    /// Text the last window of this login left behind, right after the first list.
    Drafts(Option<Value>),
    /// The credentials are not those of this workspace identity. Nothing of it may stay on screen.
    Locked(String),
}
/// The issue that somebody wants to give away, or the project of a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Issue(String),
    Project(String),
}
enum Cmd {
    /// Whether the time a key has left is on screen.
    Vault(bool),
    /// Which sessions still give signs. The replica hears of a sign only when it brings news.
    Signs,
    /// Whether somebody looks at who may use what, and at the computers.
    Access(bool),
    /// No agents on this computer any more.
    End(End),
    /// The end of an agent: its ID here, and its connection.
    Disconnect(String, String),
    Write(Pending, Option<String>, Seen),
    Retry(String, String, Option<Value>),
    Keep(String, bool),
    Undo(Vec<String>),
    /// The proof of an issue is not part of the replica.
    Look(String),
    /// What was said on it is not part of the replica either.
    Talk(String, Option<u32>),
    /// Where the agents are, again and again until somebody says that it is enough.
    Places(Option<Asked>),
    /// What happened to an issue, this many pages of it.
    Trace(String, usize),
    /// What the Settings show, after this change if there is one.
    Settings(Option<Value>),
    /// Who gets feedback, or a report with its key.
    Feedback(Option<feedback::Tried>),
    /// Nor is what was said about a project elsewhere.
    Listen(String, usize),
    /// Something changed on the server that was no write of ours.
    Pull,
    /// What an import would do. Only the server knows what it has.
    Try(String, Vec<Value>),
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
    fn row(&self, kind: &str, id: &str) -> Option<&Arc<Row>> {
        self.rows.iter().find(|r| r.is(kind, id))
    }
}
/// Our last saves of one thing that nobody else changed in between.
#[derive(Default)]
struct Own {
    /// What a window can still show.
    from: Vec<String>,
    to: String,
    /// All that the last one said, of a save that replaces the whole.
    said: Option<Value>,
}
#[derive(Clone, Debug, Default, PartialEq)]
/// What a window showed of a row when somebody began to change it.
pub struct Seen {
    row: Option<Arc<Row>>,
    restores: Option<String>,
    /// The change waited in a closed dialog, so our own writes since then are not part of it.
    waited: bool,
}

impl Seen {
    pub(crate) fn rev(&self) -> Option<String> {
        self.row.as_ref().map(|r| r.rev.to_string())
    }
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
    /// The text of the open search. Only the latest matters, and it never causes a pull.
    query: watch::Sender<String>,
    /// Whether the window shows what the agents do right now. Nobody asks for it otherwise.
    /// Files go beside the queue.
    files: chan::UnboundedSender<files::Ask>,
    /// So do the files that pages were made from.
    originals: chan::UnboundedSender<originals::Ask>,
    /// And what a screen asks for itself.
    asks: chan::UnboundedSender<asks::Ask>,
    /// The sign-ins on this computer whose agents have to go.
    stops: chan::UnboundedSender<String>,
    lives: watch::Sender<Option<Pace>>,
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
            query: watch::channel(String::new()).0,
            files: chan::unbounded_channel().0,
            originals: chan::unbounded_channel().0,
            asks: chan::unbounded_channel().0,
            stops: chan::unbounded_channel().0,
            lives: watch::channel(None).0,
            hurry: Arc::new(Notify::new()),
            rx: mpsc::channel().1,
            sent: 0,
            frame: Frame::default(),
            reported_stop: false,
        }
    }
    pub(crate) fn current(&self, p: &Pending) -> Option<&Value> {
        let kind = p.decision_kind().or_else(|| store::replacement(&p.op))?;
        Some(&self.frame.row(kind, p.subject())?.data)
    }

    /// Approval applies the proposal as submitted. Retrying cannot change
    /// its frozen base if the issue or page has moved on.
    pub(crate) fn changed_target(&self, proposal: &Value) -> bool {
        let input = &proposal["input"];
        let [op, id] = [&proposal["op"], &input["id"]].map(|v| v.as_str().unwrap_or_default());
        let target = self.seen(op, id).row;
        self.frame.confirmed
            && input["expected"].is_string()
            && target.is_some_and(|target| input["expected"] != target.rev)
    }

    pub(crate) fn confirmed(&self) -> bool {
        self.frame.confirmed
    }

    fn submit(&mut self, cmd: Cmd) {
        let urgent = matches!(
            &cmd,
            Cmd::Write(..)
                | Cmd::Retry(..)
                | Cmd::Keep(..)
                | Cmd::Undo(..)
                | Cmd::Page(..)
                | Cmd::Pull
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
            return Err(t!("sync.sync_stopped_your_last_change").into());
        }
        self.hurry.notify_one();
        done.recv_timeout(SETTLE)
            .unwrap_or_else(|_| Err(t!("sync.zack_is_still_saving_your").into()))
    }
    /// Asks the server now, without waiting for its hint.
    pub fn pull(&mut self) {
        self.submit(Cmd::Pull);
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
    /// The row `op` would write.
    pub(crate) fn seen(&self, op: &str, id: &str) -> Seen {
        let row = store::replacement(op).and_then(|kind| self.frame.row(kind, id));
        Seen {
            row: row.cloned(),
            restores: self.frame.restores.clone(),
            waited: false,
        }
    }
    pub(crate) fn send_seen(
        &mut self,
        op: &str,
        base_rev: String,
        input: Value,
        replaces: Option<String>,
        seen: Option<Seen>,
    ) -> String {
        let key = uuid::Uuid::new_v4().to_string();
        self.send_as(key, op, base_rev, input, replaces, seen)
    }
    fn send_as(
        &mut self,
        key: String,
        op: &str,
        mut base_rev: String,
        mut input: Value,
        replaces: Option<String>,
        seen: Option<Seen>,
    ) -> String {
        let id = input["id"].as_str().unwrap_or_default();
        let mut seen = seen.unwrap_or_else(|| self.seen(op, id));
        let mine = |r: &Arc<Row>| store::replacement(op).is_some_and(|kind| r.is(kind, id));
        seen.row = seen.row.filter(mine);
        if let Some(row) = &seen.row
            && row.rev.parse::<u64>().ok() < base_rev.parse::<u64>().ok()
        {
            base_rev.clone_from(&row.rev);
            input["expected"] = json!(base_rev);
        }
        let write = Pending {
            key: key.clone(),
            op: op.into(),
            input,
            base_rev,
        };
        // Another editor may open before the worker publishes the queued overlay.
        if let Some(fields) = write.patch()
            && let mut rows = self.frame.rows.iter_mut()
            && let Some(row) = rows.find(|r| r.is(write.kind(), write.subject()))
        {
            let row = Arc::make_mut(row);
            for (name, value) in fields {
                store::set_field(&mut row.data, &name, value);
            }
        }
        self.submit(Cmd::Write(write, replaces, seen));
        key
    }
    /// Send work back: the sentence first, then the move. If the sentence is refused, the move is
    /// dropped with it, so nobody starts again without knowing why. `replaces` is the refused
    /// sentence this one stands for. Returns both keys.
    pub fn send_back(
        &mut self,
        Remote { id, rev }: &Remote,
        text: &str,
        replaces: Option<String>,
    ) -> [String; 2] {
        let comment = json!(uuid::Uuid::new_v4());
        let key = after_comment(&comment).unwrap_or_default();
        let input = json!({"id": comment, "issue": id, "body": text});
        let first = self.send_replacing("issue.comment", "0".into(), input, replaces);
        let input = json!({"id": id, "expected": rev, "status": "todo"});
        [
            first,
            self.send_as(key, "issue.transition", rev.clone(), input, None, None),
        ]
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
    pub fn signs(&mut self) {
        self.submit(Cmd::Signs);
    }
    /// No agents on this computer any more.
    pub fn stop_agents(&mut self, profile: String) {
        let _ = self.stops.send(profile);
    }
    pub fn access(&mut self, open: bool) {
        self.submit(Cmd::Access(open));
    }
    /// Answered by [`News::Ended`].
    pub fn end(&mut self, what: End) {
        self.submit(Cmd::End(what));
    }
    /// Ends an agent for good. Answered by [`News::Left`].
    pub fn disconnect(&mut self, id: String, connection: String) {
        self.submit(Cmd::Disconnect(id, connection));
    }
    /// Answered by [`News::Proof`].
    pub fn look(&mut self, issue: String) {
        self.submit(Cmd::Look(issue));
    }
    /// Answered by [`News::Talk`] if there is something that this person may read.
    pub fn talk(&mut self, issue: String, from: Option<u32>) {
        self.submit(Cmd::Talk(issue, from));
    }
    /// Answered by [`News::Places`], also when it changes, until this is called with None.
    pub fn places(&mut self, about: Option<Asked>) {
        self.submit(Cmd::Places(about));
    }
    /// Asks for the settings, or changes one. Answered by [`News::Settings`].
    pub fn settings(&mut self, change: Option<Value>) {
        self.submit(Cmd::Settings(change));
    }
    /// Asks who gets feedback and what goes along, or sends this report with this key. It goes at once
    /// or not at all, so the person who wrote it knows. Answered by [`News::Feedback`].
    pub fn feedback(&mut self, report: Option<feedback::Tried>) {
        self.submit(Cmd::Feedback(report));
    }
    /// Answered by [`News::Past`].
    pub fn trace(&mut self, issue: String, pages: usize) {
        self.submit(Cmd::Trace(issue, pages));
    }
    /// Answered by [`News::File`]. False once the worker is gone.
    pub fn file(&self, ask: files::Ask) -> bool {
        self.files.send(ask).is_ok()
    }
    /// Answered by [`News::Heard`].
    pub fn listen(&mut self, project: String, pages: usize) {
        self.submit(Cmd::Listen(project, pages));
    }
    /// Answered by [`News::Imported`].
    pub fn try_import(&mut self, id: String, parts: Vec<Value>) {
        self.submit(Cmd::Try(id, parts));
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
    /// Answered by [`News::Now`], again and again as long as somebody can see it.
    pub fn lives(&self, shown: Option<Pace>) {
        self.lives
            .send_if_modified(|on| std::mem::replace(on, shown) != shown);
    }
    pub fn find(&self, query: &str) {
        self.query.send_replace(query.into());
    }
    pub fn drain(&mut self) -> Vec<News> {
        if self.tx.is_closed() {
            if self.reported_stop {
                return vec![];
            }
            self.reported_stop = true;
            self.frame = Frame::default();
            return vec![News::Locked(
                t!("sync.sync_stopped_restart_zack_and").into(),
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

/// The kind of a server card among the rows of a workspace. No replica row has it.
const CARD: &str = "inbox_card";

/// The key of the move that sends work back, made from the sentence it must never leave without.
fn after_comment(comment: &Value) -> Option<String> {
    Some(format!("send-back-{}", comment.as_str()?))
}

/// What a proof in the store stands for: whoami named exactly this workspace, actor and connection,
/// and a complete, checked snapshot replaced whatever rows were there before.
///
/// Older proofs count for nothing. `whoami-v2:` was also written after an empty answer or a delta,
/// over rows that had been served to another installation. Those without a version only stood for an
/// actor whose directory listed the connection.
const PROOF: &str = "whoami-v3:";

/// Never follows a redirect, and speaks plain HTTP to this machine only.
pub fn http_client(origin: &str) -> Result<reqwest::Client, String> {
    let url = Url::parse(origin).map_err(|e| e.to_string())?;
    let builder = zack_proto::http::builder()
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
                .ok_or(t!("sync.no", display = path.display(), k = k))
        };
        let id = |k: &str| {
            field(k)?
                .parse::<Id>()
                .map_err(|_| t!("sync.invalid", display = path.display(), k = k))
        };
        let key = match v["proof_private_key_b64"].as_str() {
            None | Some("") => None,
            Some(k) => Some(
                URL_SAFE_NO_PAD
                    .decode(k)
                    .ok()
                    .and_then(|b| <[u8; 32]>::try_from(b).ok())
                    .ok_or(t!(
                        "sync.invalid_installation_key",
                        display = path.display()
                    ))?,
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
    /// The login in the file when the same person signed in there once more. Only the connection is
    /// another one, so it is still their workspace.
    fn signed_in_again(&self) -> Option<Self> {
        let new = Self::from_profile(&self.profile.as_ref()?.path).ok()?;
        let person = |l: &Self| Identity {
            connection_id: String::new(),
            ..l.identity()
        };
        (person(&new) == person(self) && new.token_fits()).then_some(new)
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
            if from_before(op, &body) {
                // Instead of the header that is there already.
                r = r.headers(knew_before());
            }
        }
        if let Some(restores) = restores {
            r = r.header("If-Zack-Restore", restores);
        }
        response(r.body(body), Some(op), &mut Stamp::default()).await
    }
    async fn settings(&self, http: &reqwest::Client, change: Option<Value>) -> Res<Value> {
        const TARGET: &str = "/api/v1/settings";
        let url = self.url(TARGET).map_err(Fail::Later)?;
        let r = match change {
            None => self.sign(http.get(url), "GET", TARGET, b""),
            Some(change) => {
                let body = change.to_string().into_bytes();
                let r = self.sign(http.post(url), "POST", TARGET, &body);
                r.header("Content-Type", "application/json").body(body)
            }
        };
        let r = r.timeout(std::time::Duration::from_secs(30));
        response(r, None, &mut Stamp::default()).await
    }
    async fn feedback(&self, http: &reqwest::Client) -> Res<Value> {
        const TARGET: &str = zack_proto::feedback::PATH;
        let url = self.url(TARGET).map_err(Fail::Later)?;
        let r = self.sign(http.get(url), "GET", TARGET, b"");
        let r = r.timeout(std::time::Duration::from_secs(30));
        response(r, None, &mut Stamp::default()).await
    }
    /// These are routes of the server and no operations. `id` for the one that something happens to.
    async fn computers(&self, http: &reqwest::Client, route: &str, id: Option<Id>) -> Res<Value> {
        let target = format!("/api/v1/computers{route}");
        let url = self.url(&target).map_err(Fail::Later)?;
        let body = id.map(|id| json!({ "id": id }).to_string().into_bytes());
        let (method, r) = match body {
            Some(_) => ("POST", http.post(url)),
            None => ("GET", http.get(url)),
        };
        let body = body.unwrap_or_default();
        let r = self.sign(r, method, &target, &body);
        let r = r.header("Content-Type", "application/json");
        reply(r.timeout(std::time::Duration::from_secs(30)).body(body)).await
    }
    /// The end of one agent, as its person ends it in the browser.
    async fn disconnect(&self, http: &reqwest::Client, connection: &str) -> Res<Value> {
        const TARGET: &str = "/api/v1/connections/end";
        let url = self.url(TARGET).map_err(Fail::Later)?;
        let body = json!({ "id": connection }).to_string().into_bytes();
        let r = self.sign(http.post(url), "POST", TARGET, &body);
        let r = r.header("Content-Type", "application/json");
        reply(r.timeout(std::time::Duration::from_secs(30)).body(body)).await
    }
    /// Who may use what, or the end of one of them. These are routes of the server and no operations.
    async fn access(&self, http: &reqwest::Client, end: Option<End>) -> Res<Value> {
        let target = match end {
            Some(_) => "/api/v1/access/end",
            None => "/api/v1/access",
        };
        let url = self.url(target).map_err(Fail::Later)?;
        let (method, r) = match end {
            Some(_) => ("POST", http.post(url)),
            None => ("GET", http.get(url)),
        };
        let body = end.map(|end| json!(end).to_string().into_bytes());
        let body = body.unwrap_or_default();
        let r = self.sign(r, method, target, &body);
        let r = r.header("Content-Type", "application/json");
        reply(r.timeout(std::time::Duration::from_secs(30)).body(body)).await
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
        let r = r
            .bearer_auth(&self.token)
            .header(zack_proto::KNOWS, zack_proto::knows());
        let Some(key) = &self.key else { return r };
        let (at, nonce) = (
            Utc::now().timestamp().to_string(),
            uuid::Uuid::new_v4().simple().to_string(),
        );
        let text = proof::message(method, target, body, &self.token, &at, &nonce);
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
    let broken = |e| t!("sync.local_replica", e = e);
    let mut store = Store::open(path.as_deref()).map_err(broken)?;
    let file = path.unwrap_or_default();
    if !store.bind(&login.identity()).map_err(broken)?
        && !store.same_person(&login.identity()).map_err(broken)?
    {
        return Err(t!(
            "sync.belongs_to_another_login",
            display = file.display()
        ));
    }
    let legacy = file.parent().map(|dir| store::legacy(dir, &file));
    let profile = login.profile.as_ref();
    let agents = profile.and_then(|p| signin::still_open(&p.path));
    let root = profile.and_then(|p| p.path.parent()?.parent().map(Into::into));
    let (stops, stopped) = chan::unbounded_channel();
    let (tx, cmds) = chan::unbounded_channel();
    let (out, rx) = mpsc::channel();
    let (query, queries) = watch::channel(String::new());
    let (files, wanted) = chan::unbounded_channel();
    let (asks, questions) = chan::unbounded_channel();
    let (originals, papers) = chan::unbounded_channel();
    let (lives, shown) = watch::channel(None);
    let wake = Arc::new(Mutex::new(wake));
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
            let tell = {
                let (out, wake) = (out.clone(), wake.clone());
                move |n| {
                    if out.send((0, n, Frame::default())).is_ok() {
                        (wake.lock().unwrap_or_else(|e| e.into_inner()))();
                    }
                }
            };
            let wake = move || (wake.lock().unwrap_or_else(|e| e.into_inner()))();
            let mut w = Worker::new(login, http, store, out, Box::new(wake), cmds, hurried);
            let with = || (w.logins.subscribe(), w.http.clone(), tell.clone());
            let (logins, http, said) = with();
            let now = now(logins, http, shown, said);
            let (logins, http, said) = with();
            let find = find(logins, http, queries, said);
            let (logins, http, said) = with();
            let serve = files::serve(logins, http, wanted, said);
            let (logins, http, said) = with();
            let originals = originals::run(logins, http, papers, said);
            let (logins, http, said) = with();
            let answers = asks::run(logins, http, questions, said);
            rt.block_on(async {
                tokio::spawn(find);
                tokio::spawn(now);
                tokio::spawn(serve);
                tokio::spawn(originals);
                tokio::spawn(answers);
                if let Some(root) = root {
                    tokio::spawn(agents_here(root, stopped, tell));
                }
                w.run().await;
            });
            w.store.close();
        })
        .map_err(|e| e.to_string())?;
    Ok(Handle {
        origin,
        legacy: legacy.unwrap_or_default(),
        agents,
        tx,
        query,
        lives,
        files,
        originals,
        asks,
        stops,
        hurry,
        rx,
        sent: 0,
        frame: Frame::default(),
        reported_stop: false,
    })
}

/// How often it looks who works on this computer.
const HERE: std::time::Duration = std::time::Duration::from_secs(2);
/// Tells which agents work on this computer, and sends them away when the person says so.
async fn agents_here(
    root: std::path::PathBuf,
    mut stops: chan::UnboundedReceiver<String>,
    tell: impl Fn(News),
) {
    let mut last = vec![];
    loop {
        let at = root.clone();
        let now = tokio::task::spawn_blocking(move || signin::agents_at_work(&at)).await;
        let now = now.unwrap_or_default();
        if now != last {
            last.clone_from(&now);
            tell(News::AgentsHere(now));
        }
        let profile = tokio::select! {
            () = tokio::time::sleep(HERE) => continue,
            stop = stops.recv() => stop,
        };
        let Some(profile) = profile else { return };
        let at = root.clone();
        let done = tokio::task::spawn_blocking(move || signin::stop_agents(&at, &profile)).await;
        if !done.unwrap_or(false) {
            tell(News::Warn(t!("hands.not_stopped").into()));
        }
    }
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
    talks: Vec<(String, Option<u32>)>,
    /// What an open menu waits for. Silence is no news, so every round asks for it.
    places: Option<Asked>,
    traces: Vec<(String, usize)>,
    /// Questions about the settings and changes of them, in their order.
    settings: Vec<Option<Value>>,
    feedback: Vec<Option<feedback::Tried>>,
    listens: Vec<(String, usize)>,
    /// The server said that something about them changed. An agent may ask for a screen.
    computers_changed: Arc<AtomicBool>,

    access_open: bool,
    ends: Vec<End>,
    leaves: Vec<(String, String)>,
    /// The import that waits for its preview. The last one counts.
    tries: Option<(String, Vec<Value>)>,
    rejected: Vec<News>,
    /// Edits the disk did not take. They stay on screen, and every round tries again.
    unstored: Vec<Unstored>,
    /// The same for edits of a page that wait for a person.
    unkept: Vec<Kept>,
    /// Queued writes that no request has carried yet, so they may still change.
    unsent: HashSet<String>,
    /// Pages whose versions somebody wants to see, and from where on.
    asks: Vec<(String, Option<String>)>,
    /// Whether somebody looks at the house rules and wants to know if the server hands them on.
    asks_house: bool,
    /// Addresses of pages that somebody pressed and this device does not know.
    finds: Vec<String>,
    /// What a person says to sessions of their agents.
    nudges: Vec<(String, Nudge)>,
    /// Pages we archived, as the server put them away. It shows them to nobody.
    away: HashMap<String, Value>,
    /// Pages with a question from before a restore. It is asked once the restored rows are here.
    held: std::collections::BTreeSet<String>,
    /// Which edit of a page the window was last told to ask about, and whether it is being saved.
    told: std::collections::BTreeMap<String, (String, bool)>,
    /// Server receipts keyed by the exact local write that produced them.
    done: HashMap<String, store::UndoReceipt>,
    uncertain: HashSet<String>,
    /// See [`Db::clock`].
    clock: Option<(DateTime<Utc>, Instant)>,
    /// Whether the server is older than this version. Nobody knows before its very first answer.
    older: Option<bool>,
    /// What the server knows, as it last said itself. It may have been before this start.
    knows: Option<String>,
    /// The time zone in the profile of this person, as the server last said.
    zone: Option<String>,
    /// The window heard that something waits for a newer server.
    older_told: bool,
    // A second command can arrive while the first is already in flight.
    own_revs: HashMap<(String, String), Own>,
    // Live metadata from key.list. Never persisted in the replica.
    leases: HashMap<String, Value>,
    /// The inbox as the server puts it together: who has to accept finished work and what holds up
    /// the most are rules it alone knows. Never persisted.
    cards: Vec<Value>,
    cards_dirty: bool,
    vault_open: bool,
    leases_dirty: bool,
    /// `leases` came with the last answer, and somebody has looked at them since.
    leases_read: bool,
    /// Sessions as the directory listed them last, by id, and whether to ask again.
    signs: HashMap<String, Value>,
    signs_dirty: bool,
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
    /// The move whose sentence went back to the person.
    alone: Option<String>,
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
    Fail::Later(t!("sync.local_replica", e = e))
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
        // Without a connection the last word of the server still holds.
        let (knows, zone) = store.heard().unwrap_or_default();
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
            alone: None,
            seen: 0,
            cmds,
            looks: Vec::new(),
            talks: Vec::new(),
            places: None,
            traces: Vec::new(),
            settings: Vec::new(),
            feedback: Vec::new(),
            listens: Vec::new(),
            computers_changed: Default::default(),
            access_open: false,
            ends: Vec::new(),
            leaves: Vec::new(),
            tries: None,
            rejected: Vec::new(),
            unsent: HashSet::new(),
            asks: Vec::new(),
            asks_house: false,
            finds: Vec::new(),
            nudges: vec![],
            away: HashMap::new(),
            held: Default::default(),
            told: Default::default(),
            done: HashMap::new(),
            uncertain: HashSet::new(),
            clock: None,
            older: knows.as_deref().map(is_older),
            knows,
            zone,
            older_told: false,
            own_revs: HashMap::new(),
            leases: HashMap::new(),
            cards: vec![],
            cards_dirty: true,
            vault_open: false,
            leases_dirty: true,
            leases_read: false,
            signs: HashMap::new(),
            signs_dirty: false,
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
            return self.tell(News::Warn(t!("sync.cannot_read_the_queue_check").into()));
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
    /// The login to go on with: what its file has now, or the one of a new sign-in of the same person.
    /// None when the file is somebody else's.
    fn renewed(&self) -> Res<Option<Login>> {
        let ours = |_: &Login| !self.resumed || self.owned();
        let new = self.login.renewed(self.locked)?.filter(ours);
        Ok(new.or_else(|| self.signed_in_again()))
    }
    fn signed_in_again(&self) -> Option<Login> {
        let new = self.login.signed_in_again()?;
        if new.identity() == self.login.identity() {
            return None;
        }
        let same = self.store.same_person(&new.identity());
        same.unwrap_or(false).then_some(new)
    }
    /// Whether the window may stay open until the next round asks the server.
    fn still_ours(&self) -> bool {
        self.login.reload().is_some() || self.signed_in_again().is_some()
    }
    /// The store went over to another login while a request was on its way. When it is a new sign-in of
    /// the same person, the next round takes it up.
    fn taken_over(&self) -> Fail {
        match self.signed_in_again() {
            Some(_) => Fail::Later("signed in again".into()),
            None => Fail::Lost(MISMATCH),
        }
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
        let Some(new) = self.renewed()? else {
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
                let next = self.renewed()?;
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
            if !self.resumed || new.identity() != self.login.identity() {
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
            return self.tell(News::Warn(
                t!("sync.cannot_read_unsaved_edits_check").into(),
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
            let why = why.map(|why| t!("sync.not_saved", t = worded(why)));
            if restored || write.reviewable(stale) {
                let rejection = News::Rejected {
                    write,
                    before: local.get("before").filter(|b| b.is_object()).cloned(),
                    stale,
                    restored,
                    text: if decision {
                        CHANGED_DECISION
                    } else if restored {
                        t!("sync.workspace_changed_review_your_unsaved")
                    } else {
                        why.as_deref()
                            .unwrap_or(t!("sync.not_saved_review_your_edit"))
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
    /// What an answer said about the server. The replica keeps it for a start without a connection.
    fn hear(&mut self, said: Stamp) -> rusqlite::Result<()> {
        let new = (Some(said.knows.clone()), said.zone.clone());
        if self.store.heard()? == new && (&self.knows, &self.zone) == (&new.0, &new.1) {
            return Ok(());
        }
        self.store.hear(&said.knows, said.zone.as_deref())?;
        let older = is_older(&said.knows);
        self.older_told &= older || !zack_proto::names(&said.knows, zack_proto::NEWEST);
        (self.older, self.stale) = (Some(older), true);
        (self.knows, self.zone) = (Some(said.knows), said.zone);
        Ok(())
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
            return self.tell(News::Warn(
                t!("sync.cannot_read_local_changes_check").into(),
            ));
        };
        pending.extend(self.unstored.iter().map(|w| w.0.clone()));
        for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
            if let Some(leases) = self.leases.get(&r.id) {
                Arc::make_mut(r).data["leases"] = leases.clone();
            }
        }
        // The same revision with a later sign, or without one for too long.
        for r in rows.iter_mut().filter(|r| r.kind == "agent_session") {
            if let Some(sign) = self.signs.get(&r.id).filter(|s| s["rev"] == r.rev.as_str()) {
                let data = &mut Arc::make_mut(r).data;
                for name in ["state", "last_seen", "listener"] {
                    data[name] = sign[name].clone();
                }
            }
        }
        rows.extend(self.cards.iter().filter_map(|c| {
            Some(Arc::new(Row {
                kind: CARD.into(),
                id: c["id"].as_str()?.into(),
                rev: c["rev"].as_str()?.into(),
                data: c.clone(),
            }))
        }));
        let zone = self.zone.as_deref().and_then(|zone| zone.parse().ok());
        let mut rows = overlay(rows, &pending, DaysOf(zone));
        let today = Local::now().date_naive();
        let clock = Clock(self.clock);
        let mut db = project_rows(&rows, today, self.actor, &mut self.built, clock.now());
        (db.clock, db.leases_read) = (clock, self.leases_read);
        let knows = self.knows.as_deref();
        db.crm = knows.is_some_and(|knows| zack_proto::names(knows, zack_proto::CRM));
        db.days = DaysOf(zone);
        db.additions = knows.unwrap_or_default().to_owned();
        if self.older == Some(true) {
            db.older = true;
            // It answers nothing about these, so they are not offered.
            db.off = vec![
                zack_proto::parts::Part::Time,
                zack_proto::parts::Part::Services,
            ];
            if !rows.iter().any(|r| r.kind == "contact") {
                db.off.push(zack_proto::parts::Part::Contacts);
            }
        }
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
                && let Some(row) = rows.iter_mut().find(|r| r.is(p.kind(), p.subject()))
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
            self.stay_open(&Ok(self.still_ours()));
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
        let changed = self.computers_changed.clone();
        tokio::spawn(stream(
            self.logins.subscribe(),
            self.http.clone(),
            hint,
            changed,
        ));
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
            if let Some(about) = self.places.clone() {
                let found = if ok {
                    self.find_places(&about).await
                } else {
                    None
                };
                // What nobody can say now is not shown any more.
                self.tell(News::Places(about, found.unwrap_or_default()));
            }
            self.tell_past(ok).await;
            for change in std::mem::take(&mut self.settings) {
                let said = if ok {
                    self.settled(change).await
                } else {
                    Err(t!("company.unanswered").into())
                };
                self.tell(News::Settings(said));
            }
            for report in std::mem::take(&mut self.feedback) {
                let told = self.feedback(report, ok).await;
                self.tell(News::Feedback(told));
            }
            for (project, pages) in std::mem::take(&mut self.listens) {
                let found = match ok {
                    true => self.heard(&project, pages).await,
                    false => None,
                };
                self.tell(News::Heard(project, found));
            }
            if let Some((id, parts)) = self.tries.take() {
                let done = match ok {
                    true => self.try_import(&parts).await,
                    false => Err(t!("time.needs_a_connection").into()),
                };
                self.tell(News::Imported(id, done));
            }
            self.access(ok).await;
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
            let pause = match ok {
                true if self.places.is_some() => 20,
                true => 60,
                false => wait,
            };
            let pause = tokio::time::sleep(std::time::Duration::from_secs(pause));
            tokio::pin!(pause);
            loop {
                tokio::select! {
                    c = self.cmds.recv() => {
                        let Some(c) = c else { return };
                        let late = !self.unstored.is_empty();
                        let mut news = !c.stays_here();
                        let mut only_past = matches!(c, Cmd::Trace(..) | Cmd::Talk(..));
                        self.take(c).await;
                        while let Ok(c) = self.cmds.try_recv() {
                            news |= !c.stays_here();
                            only_past &= matches!(c, Cmd::Trace(..) | Cmd::Talk(..));
                            self.take(c).await;
                        }
                        // To open an issue is no reason to send or pull anything.
                        if only_past && ok && !late && self.shown {
                            self.link();
                            self.publish();
                            let seen = self.seen;
                            self.tell_past(true).await;
                            // Something else can have come in meanwhile.
                            if self.seen == seen {
                                continue;
                            }
                        }
                        // What only concerns this disk is no reason to ask the server, and must not
                        // make the pause after a failed round any longer.
                        if news || (late && self.unstored.is_empty()) {
                            // First that something waits, then how it looks.
                            self.link();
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
                let read = result.is_ok();
                let leases = result.unwrap_or_default();
                self.stale |= self.leases != leases || self.leases_read != read;
                (self.leases, self.leases_read) = (leases, read);
            }
            // Without an answer nobody is known to be there, and the window asks again.
            if std::mem::take(&mut self.signs_dirty)
                && let Ok(signs) = self.live_signs().await
            {
                self.stale |= self.signs != signs;
                self.signs = signs;
            }
            self.cards_dirty |= changed;
            // Without an answer the last known cards stay, and the next round asks again.
            if self.cards_dirty
                && let Ok(cards) = self.live_cards().await
            {
                self.cards_dirty = false;
                self.stale |= self.cards != cards;
                self.cards = cards;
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
                let why = e["message"].as_str().unwrap_or(t!("sync.no_reason_given"));
                tracing::warn!("sync refused: {why}");
                if signed_out(&e) {
                    return self.failed(Fail::Lost(SIGNED_OUT));
                }
                let text = t!("sync.sync_refused", why = worded(why));
                self.tell(News::Warn(text.clone()));
                text
            }
            Fail::Lost(why) => {
                self.disprove(&self.login.clone());
                self.refuse(why);
                return false;
            }
            Fail::Later(e) => {
                if e.starts_with("local replica:") {
                    self.tell(News::Warn(
                        t!("sync.cannot_sync_local_changes_check").into(),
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
        let whole = !store::full_fields(&p.op).is_empty();
        let mut old = seen.row.clone();
        if whole {
            let (Ok(rows), Ok(queue)) = (self.store.rows(), self.store.pending()) else {
                return false;
            };
            old = old.or_else(|| rows.into_iter().find(|r| r.is(p.kind(), p.subject())));
            // Changed a moment ago, so only the queue knows what else it says. The window can still
            // have shown the row before that, and this save would put it back.
            let mine = |q: &Pending| q.op == p.op && q.subject() == p.subject();
            let last = queue.iter().rposition(mine);
            let last = last.filter(|_| !pages::is_save(p));
            let count = |rev: &str| rev.parse::<u64>().unwrap_or(0);
            let made = last.filter(|&n| {
                old.as_ref().is_none_or(|r| {
                    !seen.waited
                        && replaces.is_none()
                        && count(&queue[n].base_rev) >= count(&r.rev)
                        && queue[n..].iter().all(|q| q.op != "event.undo")
                })
            });
            // The answer can be here before the window shows it. What is being undone says nothing.
            let own = self.own_revs.get(&(p.kind().into(), p.subject().into()));
            let own = own.filter(|own| {
                let shown = old.as_ref().map_or(&p.base_rev, |r| &r.rev);
                let undone = queue.iter().any(|q| q.op == "event.undo");
                !seen.waited && replaces.is_none() && !undone && own.from.contains(shown)
            });
            let said = match made.map(|n| &queue[n]) {
                Some(q) => Some((&q.base_rev, &q.input)),
                None => own.and_then(|own| Some((&own.to, own.said.as_ref()?))),
            };
            if let Some((rev, data)) = said {
                old = Some(Arc::new(Row {
                    kind: p.kind().into(),
                    id: p.subject().into(),
                    rev: rev.clone(),
                    data: data.clone(),
                }));
            }
        }
        let old = old.as_deref().filter(|r| r.is(p.kind(), p.subject()));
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
            && p.op != "page.review"
            && let Some(id) = p.input["id"].as_str()
            && let Some(own) = self.own_revs.get(&(p.kind().into(), id.into()))
            && own.from.iter().any(|rev| p.input["expected"] == *rev)
        {
            p.input["expected"] = json!(own.to);
            p.base_rev = own.to.clone();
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
        if self.alone.take_if(|key| *key == p.key).is_some() {
            return;
        }
        // Text from a dialog goes back into it. Everything else waits here for the disk.
        let returns = matches!(p.op.as_str(), "issue.create" | "issue.comment")
            || p.input.get("evidence").is_some() && !pages::is_save(&p);
        let mut one = (p, replaces, seen);
        if !returns {
            self.unstored.push(one);
            if !self.store_rest() {
                self.tell(News::Warn(UNSAVED.into()));
            }
        } else if !self.enqueue(&mut one) {
            self.unsaved = Some(UNSAVED.into());
            self.alone = after_comment(&one.0.input["id"]);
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
            Cmd::Talk(issue, from) => self.talks.push((issue, from)),
            Cmd::Places(about) => self.places = about,
            Cmd::Trace(issue, pages) => {
                self.traces.retain(|t| t.0 != issue);
                self.traces.push((issue, pages));
            }
            Cmd::Settings(change) => self.settings.push(change),
            Cmd::Feedback(report) => self.feedback.push(report),
            Cmd::Listen(project, pages) => {
                self.listens.retain(|l| l.0 != project);
                self.listens.push((project, pages));
            }
            // The same goes for this.
            Cmd::Pull => {}
            Cmd::Try(id, parts) => self.tries = Some((id, parts)),
            Cmd::Settle(answer) => {
                let stored = self.store_rest();
                let why = self.unsaved.take();
                let _ = answer.send(match why {
                    None if stored => Ok(()),
                    why => Err(why.unwrap_or_else(|| UNSAVED.into())),
                });
                return false;
            }
            // What was read before may be over by now.
            Cmd::Vault(open) => (self.vault_open, self.leases_read) = (open, false),
            Cmd::Signs => self.signs_dirty = true,
            Cmd::Access(open) => self.access_open = open,
            Cmd::End(what) => self.ends.push(what),
            Cmd::Disconnect(id, connection) => self.leaves.push((id, connection)),
            Cmd::Write(p, replaces, seen) => self.write_down(p, replaces, seen),
            Cmd::Page(ask) => self.asked(ask),
            Cmd::Undo(keys) => self.undo(keys),
            Cmd::Retry(key, new_key, reviewed) => {
                let done = self.store.retry_reviewed(&key, &new_key, reviewed.as_ref());
                if matches!(done, Err(rusqlite::Error::QueryReturnedNoRows)) {
                    self.publish();
                    self.restore_conflicts();
                    self.tell(News::Warn(t!("sync.this_changed_again_check_the").into()));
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
            Ok(false) => self.tell(News::Warn(t!("sync.that_edit_is_no_longer").into())),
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
            return self.tell(News::Say(t!("sync.unsent_changes_cancelled").into()));
        }
        let msg = match self.store.undo(&keys, &self.done, &self.uncertain) {
            Ok(true) => t!("sync.undo_queued"),
            Ok(false) => t!("sync.unsent_changes_cancelled"),
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                let why = t!("sync.this_action_has_no_further");
                return self.tell(News::Warn(why.into()));
            }
            Err(_) => return self.refused(t!("sync.undo_failed_check_disk_space")),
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
            Ok(self.still_ours())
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
        let (moved, unknown) = self.store.set_clocks_back(Utc::now()).map_err(sql)?;
        if moved {
            self.publish();
        }
        // A receipt can atomically enqueue an inverse. Drain it now, even
        // when there is no stream hint to wake another round.
        // Timers wait as long as nobody said when they began. That holds nothing else back.
        let mut blocked = unknown;
        let mut unsure = false;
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
                return Err(self.taken_over());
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
                    self.tell(News::Say(t!("sync.unsent_changes_cancelled").into()));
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
                    if p.op == "time.import" {
                        self.tell(News::Imported(p.key.clone(), Ok(counts(&v))));
                    }
                    let event = v["event_id"].as_str();
                    let inverse = if page {
                        self.settle_page(&p, &v)?
                    } else {
                        self.store.settle(&p.key, event, advance).map_err(sql)?
                    };
                    if let Some(to) = rev {
                        // A window can still show the start of several of our own
                        // writes. A gap means somebody else's change intervened.
                        let own = (p.kind().into(), id.into());
                        let own = self.own_revs.entry(own).or_default();
                        if own.to != p.base_rev {
                            own.from.clear();
                        }
                        own.from.push(p.base_rev.clone());
                        own.to = to;
                        let whole = !store::full_fields(&p.op).is_empty();
                        own.said = whole.then(|| p.input.clone());
                    }
                    if inverse && event.is_none() {
                        self.tell(News::Warn(t!("sync.no_undo_available_check_the").into()));
                    }
                    if staged(&p.op, &v["data"]) {
                        self.tell(News::Say(t!("sync.sent_for_review").into()));
                    } else if p.input.get("evidence").is_some() {
                        self.tell(News::Say(t!("sync.saved").into()));
                    }
                    if p.op == "event.undo" {
                        self.own_revs.values_mut().for_each(|own| own.said = None);
                        self.tell(News::Say(t!("state.undone").into()));
                    }
                }
                // Not about this write. It stays queued until somebody signs in again.
                Err(Fail::No(e)) if e["code"] == "unauthenticated" => return Err(Fail::No(e)),
                // Nothing is wrong with it, so it waits here until the server is newer.
                Err(Fail::No(e)) if too_new(p.wire().0, &e) => {
                    let (op, mut input) = p.wire();
                    let less = for_older(op, &mut input);
                    if less && self.older.replace(true) != Some(true) {
                        continue;
                    }
                    blocked.insert(p.subject().to_owned());
                    if let Some(id) = p.input["id"].as_str() {
                        blocked.insert(id.into());
                    }
                    if new {
                        self.unsent.insert(p.key.clone());
                        self.join_next(&p);
                    }
                    if !std::mem::replace(&mut self.older_told, true) {
                        self.tell(News::Warn(t!("sync.server_older").into()));
                    }
                }
                Err(Fail::No(mut e)) => {
                    if e["code"] == "forbidden"
                        && let Err(lost) = self.recheck().await
                    {
                        // Not settled: it may be the login that was refused, not this write.
                        if matches!(lost, Fail::Later(_)) {
                            self.tell(News::Warn(t!(
                                "sync.not_sent_yet",
                                why = worded(UNCONFIRMED)
                            )));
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
                            .map_or(t!("sync.could_not_undo").into(), worded)
                            .into_owned(),
                        _ if p.op == "event.undo" => {
                            t!("sync.could_not_undo_check_the").to_string()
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
                            t!("sync.workspace_changed_review_your_unsaved").into()
                        }
                        Some("stale_revision") if p.is_decision() => CHANGED_DECISION.into(),
                        Some("stale_revision") => {
                            t!("sync.someone_changed_this_first_your").to_string()
                        }
                        _ => t!(
                            "sync.not_saved",
                            t = e["message"]
                                .as_str()
                                .map_or(t!("sync.the_server_refused_it").into(), worded)
                        ),
                    };
                    if p.op == "issue.comment"
                        && let Some(key) = after_comment(&p.input["id"])
                    {
                        self.unstored.retain(|w| w.0.key != key);
                        self.store.forget(&key).map_err(sql)?;
                    }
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
                    unsure = true;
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
        if unsure { Err(Fail::Uncertain) } else { Ok(()) }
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

    async fn find_talk(&mut self, issue: &str, from: Option<u32>) -> Option<TalkReadOutput> {
        let mut body = json!({ "issue": issue });
        if let Some(from) = from {
            body["from"] = from.into();
        }
        let body = body.to_string().into_bytes();
        let (login, http) = (self.login.clone(), self.http.clone());
        // Mostly there is none, or it is not for this person. An older server does not know it.
        let reply = self.receiving(login.post(&http, "talk.read", None, None, body));
        let mut reply = reply.await.ok().filter(|_| self.shown)?;
        serde_json::from_value(reply["data"].take()).ok()
    }

    async fn find_places(&mut self, about: &Asked) -> Option<Vec<Place>> {
        let (name, id) = match about {
            Asked::Issue(id) => ("issue", id),
            Asked::Project(id) => ("project", id),
        };
        let id: Id = id.parse().ok()?;
        let target = format!("/api/v1/runner/places?{name}={id}");
        let (login, http) = (self.login.clone(), self.http.clone());
        let r = http.get(login.url(&target).ok()?);
        let r = login.sign(r, "GET", &target, b"");
        let found = self.receiving(reply(r.timeout(std::time::Duration::from_secs(30))));
        // An older server does not know. Then the menu has only the names.
        let found = found.await.ok()?;
        serde_json::from_value(found).ok().filter(|_| self.shown)
    }

    /// Answers whoever asked for the history of an issue, or for what was said on it.
    async fn tell_past(&mut self, ok: bool) {
        for (issue, from) in std::mem::take(&mut self.talks) {
            if ok && let Some(found) = self.find_talk(&issue, from).await {
                self.tell(News::Talk(issue, from, Box::new(found)));
            }
        }
        for (issue, pages) in std::mem::take(&mut self.traces) {
            let found = if ok {
                self.past(&issue, pages).await
            } else {
                None
            };
            self.tell(News::Past(issue, found));
        }
    }

    async fn past(&mut self, issue: &str, pages: usize) -> Option<(Vec<zack_proto::Event>, bool)> {
        let mut events = vec![];
        let mut cursor = Value::Null;
        for _ in 0..pages {
            let mut body = json!({"subject": format!("issue:{issue}"), "limit": 100});
            if !cursor.is_null() {
                body["cursor"] = cursor;
            }
            let body = body.to_string().into_bytes();
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self.receiving(login.post(&http, "event.list", None, None, body));
            let mut reply = reply.await;
            // A command that came in meanwhile can have locked the window.
            if !self.shown {
                return None;
            }
            let data = &mut reply.as_mut().ok()?["data"];
            // One line that this version cannot read hides no other.
            let items = data["items"].as_array().into_iter().flatten();
            events.extend(items.filter_map(|e| serde_json::from_value(e.clone()).ok()));
            cursor = data["cursor"].take();
            if cursor.is_null() {
                return Some((events, false));
            }
        }
        Some((events, true))
    }

    async fn feedback(&mut self, report: Option<feedback::Tried>, ok: bool) -> feedback::Told {
        let (login, http) = (self.login.clone(), self.http.clone());
        let sends = report.as_ref().map(|r| r.input.id);
        let reply = match (ok, report) {
            (false, _) => Err(Fail::Later(String::new())),
            (true, None) => self.receiving(login.feedback(&http)).await,
            (true, Some(report)) => {
                let body = json!(report.input).to_string().into_bytes();
                let sent = login.post(&http, "feedback.send", Some(&report.key), None, body);
                self.receiving(sent).await
            }
        };
        let reply = reply.map_err(|e| match e {
            Fail::No(v) if v["status"] == 404 => feedback::No::Older,
            Fail::No(v) => {
                let why = v["message"].as_str().filter(|m| !m.is_empty());
                let why = why.unwrap_or(t!("company.not_allowed")).to_owned();
                match v["code"] == "target_mismatch" {
                    true => feedback::No::Moved(why),
                    false => feedback::No::Said(why),
                }
            }
            Fail::Lost(why) if !why.is_empty() => feedback::No::Said(why.into()),
            _ => feedback::No::Said(t!("company.unanswered").into()),
        });
        let unread = || feedback::No::Said(t!("company.unanswered").into());
        match sends {
            Some(id) => feedback::Told::Sent(id, reply.map(drop)),
            None => feedback::Told::Info(reply.and_then(|v| read_reply(&v).map_err(|_| unread()))),
        }
    }
    /// The settings, after the change if there is one. A change is sent once. Whoever sees no answer
    /// sees the switch where it was and can press it again, which does no harm.
    async fn settled(&mut self, change: Option<Value>) -> Result<Value, String> {
        let (login, http) = (self.login.clone(), self.http.clone());
        let reply = self.receiving(login.settings(&http, change)).await;
        if !self.shown {
            return Err(t!("company.unanswered").into());
        }
        reply.map_err(|e| match e {
            Fail::No(v) => {
                let why = v["message"].as_str().filter(|m| !m.is_empty());
                why.map_or(t!("company.not_allowed").into(), |m| worded(m).into())
            }
            Fail::Lost(why) => why.into(),
            _ => t!("company.unanswered").into(),
        })
    }

    async fn heard(&mut self, project: &str, pages: usize) -> Option<(Vec<Heard>, u32)> {
        let mut lines: Vec<Heard> = vec![];
        let (mut total, mut cursor) = (0, None);
        for _ in 0..pages {
            let mut body = json!({"id": project, "sources": true, "limit": 100});
            if let Some(cursor) = cursor.take() {
                body["cursor"] = Value::String(cursor);
            }
            let body = body.to_string().into_bytes();
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self.receiving(login.post(&http, "project.list", None, None, body));
            let mut reply = reply.await.ok()?;
            if !self.shown {
                return None;
            }
            // An older server knows nothing of this, and a project can be gone. Then there is nothing
            // to show.
            let said = reply["data"]["items"]
                .get_mut(0)
                .map(|p| p["sources"].take());
            let said = said.unwrap_or_default();
            if said.is_null() {
                break;
            }
            let said: zack_proto::Lines = serde_json::from_value(said).ok()?;
            (total, cursor) = (said.total_count, said.cursor);
            for l in said.items {
                let id = l.id.to_string();
                // A line that came in between moves the others by one.
                if lines.iter().any(|x| x.id == id) {
                    continue;
                }
                lines.push(Heard {
                    id,
                    source: l.source,
                    kind: l.kind,
                    at: ago(&l.at.to_rfc3339()),
                    author: l.author.unwrap_or_default(),
                    title: l.title,
                    link: l.link,
                });
            }
            if cursor.is_none() {
                break;
            }
        }
        Some((lines, total))
    }
    /// Every part of it as a preview. The server does the work and takes it back.
    async fn try_import(&mut self, parts: &[Value]) -> Result<[u32; 5], String> {
        let mut sum = [0; 5];
        for part in parts {
            let mut input = part.clone();
            input["dry_run"] = json!(true);
            let body = json!({ "import": input }).to_string().into_bytes();
            let key = uuid::Uuid::new_v4().to_string();
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self.receiving(login.post(&http, "time.save", Some(&key), None, body));
            let reply = match reply.await {
                Ok(reply) if self.shown => reply,
                Err(Fail::No(e)) => return Err(refused_import(&e)),
                _ => return Err(t!("time.server_did_not_answer").into()),
            };
            for (n, m) in sum.iter_mut().zip(counts(&reply)) {
                *n += m;
            }
        }
        Ok(sum)
    }

    /// Ends what the person pressed, and shows what is true then.
    async fn access(&mut self, ok: bool) {
        let (http, login) = (self.http.clone(), self.login.clone());
        for end in std::mem::take(&mut self.ends) {
            let done = self.receiving(login.access(&http, Some(end))).await;
            self.tell(News::Ended(end, Ended::of(done)));
        }
        for (id, connection) in std::mem::take(&mut self.leaves) {
            let done = self.receiving(login.disconnect(&http, &connection)).await;
            // Its keys ended with it. The next round asks what is left.
            self.leases_dirty = true;
            self.tell(News::Left(id, connection, Ended::of(done)));
        }
        // What agents want at a screen is asked for wherever somebody is in the app.
        let changed = ok && self.computers_changed.swap(false, Ordering::Relaxed);
        if self.access_open || changed {
            let found = match ok {
                true => self.receiving(login.computers(&http, "", None)).await.ok(),
                false => None,
            };
            let found = found.and_then(|list| serde_json::from_value::<Computers>(list).ok());
            if self.shown {
                self.tell(News::Computers(found.map(|list| list.computers)));
            }
        }
        if !self.access_open {
            return;
        }
        let found = match ok {
            true => self.receiving(login.access(&http, None)).await.ok(),
            false => None,
        };
        let found = found.and_then(|all| serde_json::from_value(all).ok());
        if self.shown {
            self.tell(News::Access(found));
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
            let body = serde_json::to_vec(&input)
                .map_err(|_| Fail::Later(t!("sync.invalid_key_list").into()))?;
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

    /// Every session there is. The server says of each when it gave the last sign, and calls it idle
    /// after too long.
    async fn live_signs(&mut self) -> Res<HashMap<String, Value>> {
        let mut signs = HashMap::new();
        let mut cursor = None;
        loop {
            let input = zack_proto::DirectoryInput {
                actor: None,
                limit: Some(100),
                cursor,
            };
            let body =
                serde_json::to_vec(&input).map_err(|_| Fail::Later("invalid directory".into()))?;
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self
                .receiving(login.post(&http, "directory", None, None, body))
                .await?;
            let data = &reply["data"];
            for actor in data["items"].as_array().into_iter().flatten() {
                for s in actor["sessions"].as_array().into_iter().flatten() {
                    signs.insert(s["id"].as_str().unwrap_or_default().to_owned(), s.clone());
                }
            }
            cursor = data["cursor"].as_str().map(String::from);
            if cursor.is_none() {
                return Ok(signs);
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
                return Err(self.taken_over());
            }
            // Another window may have imported a queue between recovery and flush.
            if self.store.needs_recovery(&connection).map_err(sql)? {
                return Err(Fail::Uncertain);
            }
        }
        Ok(first)
    }
    async fn live_cards(&mut self) -> Res<Vec<Value>> {
        let mut cards = vec![];
        // Only finished work and blockers need more than the replica knows.
        let wanted = self.store.rows().map_err(sql)?.iter().any(|r| {
            r.kind == "issue" && r.data["status"] == "in_review"
                || r.kind == "issue_relation" && r.data["relation"] == "blocks"
        });
        if !wanted {
            return Ok(cards);
        }
        let mut input = json!({"limit": 100});
        loop {
            let body = input.to_string().into_bytes();
            let (login, http) = (self.login.clone(), self.http.clone());
            let reply = self
                .receiving(login.post(&http, "inbox.list", None, None, body))
                .await?;
            let data = &reply["data"];
            cards.extend(data["items"].as_array().into_iter().flatten().cloned());
            match data["cursor"].as_str() {
                Some(c) if input["cursor"] != c => input["cursor"] = json!(c),
                _ => return Ok(cards),
            }
        }
    }

    async fn call(&mut self, p: &Pending, attempt: &str, restores: Option<&str>) -> Res<Value> {
        let (op, mut input) = p.wire();
        if self.older == Some(true) {
            for_older(op, &mut input);
        }
        let body = input.to_string().into_bytes();
        // Check the final bytes after completion and rebasing, including old offline edits.
        if !zack_proto::operation(op).is_some_and(|op| op.parse(&body, false).is_ok()) {
            let fields = &input["fields"];
            let message = if fields["title"]
                .as_str()
                .is_some_and(|s| s.chars().count() > 180)
            {
                t!("sync.shorten_the_title_to_180")
            } else if fields["body"]
                .as_str()
                .is_some_and(|s| s.chars().count() > 4000)
            {
                t!("sync.shorten_the_description_to_4")
            } else {
                t!("sync.check_the_fields_and_submit")
            };
            return Err(Fail::No(json!({"code":"invalid_input","message":message})));
        }
        let (login, http) = (self.login.clone(), self.http.clone());
        self.receiving(login.post(&http, op, Some(attempt), restores, body))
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
        let invalid = || Fail::Later(t!("sync.invalid_sync_response").into());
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
            let mut heard = Stamp::default();
            let v = self.receiving(response(r, None, &mut heard)).await;
            // The header has whole seconds, so only more than that is news.
            let news = heard.clock.filter(|(at, now)| {
                let old = self.clock.map(|(at, then)| at + (*now - then));
                old.is_none_or(|old| (*at - old).num_seconds().abs() > 1)
            });
            if news.is_some() {
                (self.clock, self.stale) = (news, true);
            }
            let v = match v {
                Err(Fail::No(e))
                    if e["code"] == "cursor_expired"
                        && (since != Seq::ZERO || cursor.is_some()) =>
                {
                    return Err(Fail::Reset);
                }
                x => x?,
            };
            if !self.owned() {
                return Err(self.taken_over());
            }
            self.hear(heard).map_err(sql)?;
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
                    let issue = |d: &Delta| match d {
                        Delta::Upsert(row) if row.kind == "issue" => Some(row.id.clone()),
                        _ => None,
                    };
                    let issues: Vec<String> = deltas.iter().filter_map(issue).collect();
                    if !issues.is_empty() {
                        self.tell(News::Changed(issues));
                    }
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
    response(r, None, &mut Stamp::default()).await
}
/// What an answer says about the server, whatever else is in it.
#[derive(Default)]
struct Stamp {
    clock: Option<(DateTime<Utc>, Instant)>,
    /// The names of what it knows.
    knows: String,
    /// The time zone in the profile of whoever asked. Only a page of the replica says it.
    zone: Option<String>,
}
/// The last addition to the protocol that more than one screen needs.
const NEEDED: &str = zack_proto::DEC_2026;
/// A server that knows this much lacks what every screen needs.
fn is_older(knows: &str) -> bool {
    !zack_proto::names(knows, NEEDED)
}
/// Whether an older server stopped at something that it does not know yet. This app checks each
/// write against its own contract first, so the write itself is right. Those servers only have words
/// for it.
fn too_new(op: &str, refusal: &Value) -> bool {
    let said = refusal["message"].as_str().unwrap_or_default();
    refusal["older"] == true
        && refusal["code"] == "invalid_input"
        && (said == format!("{op} is not an operation.")
            || said.starts_with(&format!("A field of {op} has the wrong type"))
            || [
                "has no field",
                "needs the field",
                "does not accept this value",
            ]
            .iter()
            .any(|why| said.starts_with(&format!("{op} {why} "))))
}
/// Whether version 1.0 left this write in the queue, with a stage or a next step on the person. The
/// server refuses that from this version, and moves the deal when 1.0 says it.
fn from_before(op: &str, body: &[u8]) -> bool {
    let input = || zack_proto::operation(op)?.parse(body, false).ok();
    matches!(op, "contact.save" | "deal.save")
        && input().is_some_and(|input| zack_proto::instead::instead_of(&input).is_some())
}
/// What such a write says that its program knows.
fn knew_before() -> HeaderMap {
    let knows = zack_proto::knows();
    let names = knows.split(',').filter(|name| *name != zack_proto::CRM);
    let names = names.collect::<Vec<_>>().join(",");
    let names = names.parse().expect("static names");
    HeaderMap::from_iter([(HeaderName::from_static(zack_proto::KNOWS), names)])
}
/// A write as an older server takes it, without what says nothing there. True when that is less.
fn for_older(op: &str, input: &mut Value) -> bool {
    let Some(fields) = input.as_object_mut() else {
        return false;
    };
    let before = fields.len();
    match op {
        // It asks for no such word, so nobody misses it.
        "request.answer" => drop(fields.remove("told")),
        // Nothing to clear where nothing can be set.
        "project.save" | "view.save" => {
            // Every view has this look there.
            let usual = json!(Shape::default().wire());
            fields.retain(|k, v| {
                !["color", "icon", "display"].contains(&&**k) || !v.is_null() && *v != usual
            });
        }
        _ => {}
    }
    fields.len() < before
}
async fn response(r: reqwest::RequestBuilder, op: Option<&str>, heard: &mut Stamp) -> Res<Value> {
    let res = r.send().await.map_err(|e| {
        if op.is_some() && !e.is_connect() {
            Fail::Uncertain
        } else {
            Fail::Later(e.without_url().to_string())
        }
    })?;
    let date = res.headers().get("date").and_then(|d| d.to_str().ok());
    let date = date.and_then(|d| DateTime::parse_from_rfc2822(d).ok());
    heard.clock = date.map(|d| (d.to_utc(), Instant::now()));
    let said = |name: &str| Some(res.headers().get(name)?.to_str().ok()?.to_owned());
    heard.knows = said(zack_proto::KNOWS).unwrap_or_default();
    heard.zone = said(zack_proto::ZONE);
    let status = res.status();
    // Busy, restarting or not ready yet: the write stays queued.
    if status.is_server_error() && op.is_some() {
        // The gateway can fail after the server committed the request.
        return Err(Fail::Uncertain);
    }
    if status.is_server_error() {
        return Err(Fail::Later(t!("sync.server", status = status)));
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
    // A report is not queued. Whoever sends it hears that the day is full, and when there is room.
    if status.as_u16() == 429 && op != Some("feedback.send") {
        return Err(Fail::Later(t!("sync.server", status = status)));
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
    let mut why = refused(status, body.ok());
    if !zack_proto::names(&heard.knows, zack_proto::NEWEST) && op.is_some() {
        why["older"] = json!(true);
    }
    Err(Fail::No(why))
}
/// The error of a refusal, with or without a readable one in its body. For 401 and 403 the status
/// has the last word on the code.
fn refused(status: reqwest::StatusCode, body: Option<Value>) -> Value {
    let told = body.and_then(|mut v| v.get_mut("error").map(Value::take));
    let mut e = told
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "message": t!("sync.server_answered", status = status) }));
    e["status"] = json!(status.as_u16());
    match status.as_u16() {
        401 => e["code"] = json!("unauthenticated"),
        403 => e["code"] = json!("forbidden"),
        _ => {}
    }
    e
}

/// Ask the server what the open search means, once typing pauses. Only a confirmed login asks, and
/// a failure is silent: the window has found what it knows itself already.
async fn find(
    logins: watch::Receiver<Option<Login>>,
    http: reqwest::Client,
    mut queries: watch::Receiver<String>,
    tell: impl Fn(News),
) {
    while queries.changed().await.is_ok() {
        // Every further key starts the pause again.
        while let Ok(more) =
            tokio::time::timeout(std::time::Duration::from_millis(120), queries.changed()).await
        {
            if more.is_err() {
                return;
            }
        }
        let query = queries.borrow_and_update().clone();
        let login = logins.borrow().clone();
        let Some(login) = login.filter(|_| query.chars().count() > 2) else {
            continue;
        };
        let body = json!({"query": query, "kinds": ["issue", "page"], "limit": 8});
        let asked = login.post(&http, "search", None, None, body.to_string().into_bytes());
        let answer = tokio::select! {
            answer = asked => answer,
            // The text has changed. An answer to the old one is of no use.
            _ = queries.changed() => {
                queries.mark_changed();
                continue;
            }
        };
        // The login may have been refused while the answer was on its way.
        let same = |l: &Option<Login>| l.as_ref().is_some_and(|l| l.same_credentials(&login));
        if let Ok(answer) = answer
            && same(&logins.borrow())
        {
            let items = answer["data"]["items"].as_array();
            let hit = |h: &Value| {
                let (kind, id) = h["source"]["ref"].as_str()?.split_once(':')?;
                Some(Hit {
                    kind: kind.to_owned(),
                    id: id.to_owned(),
                    related: h["found_by"] == "similarity",
                })
            };
            let hits = items.into_iter().flatten().filter_map(hit).collect();
            tell(News::Found(query, hits));
        }
    }
}

/// How often the server is asked what the agents do: for a line on the screen, or only for the
/// number of those at work, which stands beside every screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Line,
    Number,
}
/// Without an answer for this long, and for the one that is still awaited, nobody knows any more
/// what an agent does. The server gives up a silent computer after as long: 90 seconds.
const LOST: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 1 } else { 80 });
/// The same answer is told again after this, so whoever keeps it knows how old it is.
const AGAIN: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 0 } else { 30 });

/// Ask what the agents do as long as somebody can see it. A change of theirs wakes nobody, so this
/// comes round by itself.
async fn now(
    logins: watch::Receiver<Option<Login>>,
    http: reqwest::Client,
    mut shown: watch::Receiver<Option<Pace>>,
    tell: impl Fn(News),
) {
    use std::time::Duration;
    const TARGET: &str = "/api/v1/now";
    let mut told: Option<(Login, Now, Instant)> = None;
    // The last answer, and whether it was already said that there is none any more.
    let (mut heard, mut lost) = (Instant::now(), false);
    loop {
        let Ok(pace) = shown.wait_for(Option::is_some).await.map(|pace| *pace) else {
            return;
        };
        let mut wait = Duration::from_secs(match pace {
            Some(Pace::Number) => 30,
            _ => 3,
        });
        let login = logins.borrow().clone();
        if let Some(login) = login
            && let Ok(url) = login.url(TARGET)
        {
            let ask = login.sign(http.get(url), "GET", TARGET, b"");
            let answer = response(
                ask.timeout(Duration::from_secs(10)),
                None,
                &mut Stamp::default(),
            )
            .await;
            // The login may have been refused while the answer was on its way.
            let same = |l: &Login| l.same_credentials(&login);
            match answer.map(serde_json::from_value::<Now>) {
                Ok(Ok(now)) if logins.borrow().as_ref().is_some_and(same) => {
                    (heard, lost) = (Instant::now(), false);
                    let known = |(l, old, at): &(Login, Now, Instant)| {
                        let says = |n: &Now| (n.sessions.clone(), n.others.clone());
                        same(l) && says(old) == says(&now) && at.elapsed() < AGAIN
                    };
                    if !told.as_ref().is_some_and(known) {
                        told = Some((login, now.clone(), heard));
                        tell(News::Now(Box::new(now)));
                    }
                }
                // A server from before this, or one with words that this program does not know.
                Err(Fail::No(_)) | Ok(Err(_)) => {
                    wait = Duration::from_secs(600);
                    if told.is_none() {
                        heard = Instant::now();
                    }
                }
                _ => {}
            }
        }
        if !lost {
            match LOST.checked_sub(heard.elapsed()).filter(|d| !d.is_zero()) {
                Some(left) => wait = wait.min(left),
                None => {
                    (told, lost) = (None, true);
                    tell(News::Lost);
                }
            }
        }
        // Whoever looks away and back again hears at once how it is by then.
        let _ = tokio::time::timeout(wait, shown.wait_for(|now| *now != pace)).await;
    }
}

/// Keep the hint stream open, with a confirmed login only. Any hint only means "pull", so bursts
/// collapse into one.
async fn stream(
    mut logins: watch::Receiver<Option<Login>>,
    http: reqwest::Client,
    hint: chan::Sender<()>,
    computers: Arc<AtomicBool>,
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
                let hit = buf.feed(&chunk);
                if std::mem::take(&mut buf.computers) {
                    computers.store(true, Ordering::Relaxed);
                }
                if hit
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
    /// One of them was about the computers.
    computers: bool,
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
                self.change = matches!(e.trim(), "change" | "computers");
                self.computers |= e.trim() == "computers";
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
    let row = match p.op.as_str() {
        "time.save" => &data["entry"],
        "time.worth" => &data["project"],
        op if op.starts_with("crm.") => &data[&op[4..]],
        _ => data.get("value").unwrap_or(data),
    };
    let to = row["rev"].as_str()?;
    // The server leaves out what is not so: `archived` of an open milestone.
    let kept = |k: &String, v: &Value| {
        let now = store::field(row, k);
        now == v || now.is_null() && *v == false
    };
    if row["id"].as_str()? != p.input["id"].as_str()?
        || p.base_rev.parse::<u64>().ok()?.checked_add(1)? != to.parse::<u64>().ok()?
        || staged(&p.op, data)
        || [reply, data, row].iter().any(|v| v["merged"] == true)
        || p.patch()
            .is_some_and(|fields| fields.iter().any(|(key, value)| !kept(key, value)))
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
    let new = p.input.get("id").is_none() || p.input["expected"] == "0";
    let mut fresh = json!({"slug": slug(&name), "tier": "firma", "health": "unknown", "archived": false,
        "purpose": "knowledge", "scope": if new { "workspace" } else { "private" }});
    // Without its row only the server knows who may read an existing one. It also puts back what it
    // has of a page from the archive.
    if !new && (!pages::is_save(p) || p.input["archived"] != false) {
        fresh = json!({});
    }
    for f in fields {
        // Null takes something away. Only a page has fields that it does not know yet.
        if p.input.get(*f) == Some(&Value::Null) && !pages::is_save(p) {
            _ = p.input.as_object_mut().and_then(|o| o.remove(*f));
        } else if p.input.get(*f).is_none_or(Value::is_null) {
            match old.get(*f).or(fresh.get(*f)).filter(|v| !v.is_null()) {
                Some(v) => p.input[*f] = v.clone(),
                None => _ = p.input.as_object_mut().and_then(|o| o.remove(*f)),
            }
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

/// A saved view as `view.save` takes it: all of it, because a save replaces the whole view.
pub fn view_input(v: &SavedView, db: &Db) -> Value {
    let f = &v.filter;
    let mut q = json!({});
    if !f.st.is_empty() {
        let active = Filter::ACTIVE.iter().all(|s| f.st.contains(s));
        let mut st = vec![];
        for s in &f.st {
            st.extend(match s {
                St::Working => vec!["in_progress", "in_review"],
                St::Todo => vec!["todo"],
                St::Backlog => vec!["backlog", "triage"],
                St::Done => vec!["done", "canceled"],
                // They follow from questions and relations, so only all active work has them.
                St::Needs | St::Blocked => vec![],
            });
        }
        if active || !st.is_empty() {
            q["status"] = json!(st);
        }
    }
    let ids = |all: Vec<Option<&Remote>>| -> Vec<String> {
        all.into_iter().flatten().map(|r| r.id.clone()).collect()
    };
    let project = |p: &String| db.project(p).and_then(|p| p.remote.as_ref());
    let person = |w: &String| db.person(w).and_then(|w| w.remote.as_ref());
    // One goes where versions before this look for it.
    for (one, many, ids) in [
        (
            "project",
            "projects",
            ids(f.project.iter().map(project).collect()),
        ),
        (
            "assignee",
            "assignees",
            ids(f.who.iter().map(person).collect()),
        ),
    ] {
        match &ids[..] {
            [] => {}
            [id] => q[one] = json!(id),
            ids => q[many] = json!(ids),
        }
    }
    let labels: Vec<_> = f.label.iter().filter_map(|l| db.label_ids.get(l)).collect();
    if !labels.is_empty() {
        q["labels"] = json!(labels);
    }
    if !f.prio.is_empty() {
        let all = f.prio.iter().map(|p| PRIORITY_WIRE[*p as usize]);
        q["priority"] = json!(all.collect::<Vec<_>>());
    }
    if let Some(a) = f.agent {
        q["assignee_kind"] = json!(if a { "agent" } else { "human" });
    }
    let milestone = f.milestone.as_ref().and_then(|m| db.milestone(m));
    if let Some(r) = milestone.and_then(|(_, m)| m.remote.as_ref()) {
        q["milestone"] = json!(r.id);
    }
    let cycle = f
        .cycle
        .as_ref()
        .and_then(|c| db.cycles.iter().find(|x| x.id == *c));
    if let Some(r) = cycle.and_then(|c| c.remote.as_ref()) {
        q["cycle"] = json!(r.id);
    }
    if let Some(soon) = f.due {
        q["due"] = json!(soon);
    }
    if f.private {
        q["scope"] = json!("private");
    }
    if f.draft {
        q["include_drafts"] = json!(true);
    }
    if let Some(ready) = f.ready {
        q["ready"] = json!(ready);
    }
    if let Some(side) = f.side {
        q["side"] = json!(if side == Side::Sales {
            "sales"
        } else {
            "product"
        });
    }
    if let Some(up) = &f.parent {
        let i = db.issue(up).and_then(|i| i.remote.as_ref());
        q["parent"] = json!(i.map_or(up, |r| &r.id));
    }
    if let Some(yes) = f.customer {
        q["customer"] = json!(yes);
    }
    if !f.customers.is_empty() {
        let ids = f.customers.iter().map(|id| crate::model::wire_id(id));
        q["customers"] = json!(ids.collect::<Vec<_>>());
    }
    let mut input = json!({"id": v.id, "expected": "0", "name": v.name, "filter": q,
        "layout": if v.shape.board { "board" } else { "list" },
        "visibility": if v.private { "private" } else { "workspace" },
        "display": v.shape.wire()});
    if let Some(list) = &f.list {
        input["customers"] = crate::model::without_empty(json!(list));
    }
    // Null takes it away. Left out the server keeps it.
    input["icon"] = json!(Some(&v.icon).filter(|i| !i.is_empty()));
    if let Some(k) = &v.kept {
        if k.read.0 == v.filter {
            input["filter"] = k.filter.clone();
        }
        if k.read.1 == v.shape {
            input["layout"] = k.layout.clone();
            input["display"] = k.display.clone();
        }
    }
    input
}
/// The filter and the look of a saved view, from its row.
fn read_view(r: &Row, db: &Db, projects: &HashMap<String, String>) -> SavedView {
    let f = &r.data["filter"];
    let list = |k: &str| -> Vec<String> {
        let all = f[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        all.map(Into::into).collect()
    };
    // One value has a field of its own.
    let any = |one: &str, many: &str| {
        let mut all = list(many);
        all.extend(f[one].as_str().map(Into::into));
        all
    };
    let status: Vec<_> = list("status")
        .iter()
        .filter_map(|s| Stored::parse(s))
        .collect();
    let active = [Stored::Todo, Stored::InProgress, Stored::InReview];
    let mut st: Vec<St> = vec![];
    if active.iter().all(|s| status.contains(s)) {
        st.extend(Filter::ACTIVE);
    }
    for s in status.into_iter().map(Stored::plain) {
        if !st.contains(&s) {
            st.push(s);
        }
    }
    let people = any("assignee", "assignees");
    let label = |id: &String| {
        db.labels
            .iter()
            .find(|l| l.id == *id)
            .map(|l| l.name.clone())
    };
    let prio = |p: &String| PRIORITY_WIRE.iter().position(|x| x == p).map(|n| n as u8);
    let mut prio: Vec<u8> = list("priority").iter().filter_map(prio).collect();
    prio.sort_by(|a, b| b.cmp(a));
    let own = |id: &String| projects.get(id.as_str()).cloned().unwrap_or(id.clone());
    let filter = Filter {
        st,
        project: any("project", "projects").iter().map(own).collect(),
        who: people
            .iter()
            .map(|id| db.person(id).map_or(id.clone(), |w| w.id.clone()))
            .collect(),
        agent: f["assignee_kind"].as_str().map(|k| k == "agent"),
        label: list("labels").iter().filter_map(label).collect(),
        prio,
        milestone: f["milestone"].as_str().map(Into::into),
        cycle: f["cycle"].as_str().map(Into::into),
        due: serde_json::from_value(f["due"].clone()).ok(),
        private: f["scope"] == "private",
        draft: f["include_drafts"] == true,
        ready: f["ready"].as_bool(),
        side: f["side"].as_str().map(|s| match s {
            "sales" => Side::Sales,
            _ => Side::Product,
        }),
        parent: f["parent"].as_str().map(|id| {
            let up = db.issue(id);
            up.map_or(id, |i| &i.id).into()
        }),
        customer: f["customer"].as_bool(),
        customers: list("customers"),
        list: serde_json::from_value(r.data["customers"].clone())
            .ok()
            .flatten(),
    };
    let text = |k: &str| r.data[k].as_str().unwrap_or_default().to_string();
    let display = serde_json::from_value(r.data["display"].clone()).unwrap_or_default();
    let shape = Shape::read(display, r.data["layout"] == "board");
    SavedView {
        id: r.id.clone(),
        name: text("name"),
        icon: text("icon"),
        private: r.data["visibility"] == "private",
        owner: db
            .person(&text("owner"))
            .map_or(String::new(), |w| w.id.clone()),
        kept: Some(KeptView {
            filter: f.clone(),
            layout: r.data["layout"].clone(),
            display: r.data["display"].clone(),
            read: (filter.clone(), shape.clone()),
        }),
        filter,
        shape,
        remote: Some(Remote {
            id: r.id.clone(),
            rev: r.rev.clone(),
        }),
    }
}

/// Whether a stage is open, won or lost, as the row of its pipeline says.
fn stage_kind(rows: &[Arc<Row>], stage: &Value) -> Option<String> {
    let lines = rows.iter().filter(|r| r.kind == "crm_pipeline");
    let mut all = lines.flat_map(|r| r.data["stages"].as_array().into_iter().flatten());
    let stage = all.find(|s| s["id"] == *stage)?;
    Some(stage["kind"].as_str()?.into())
}

/// Replica rows with the writes that are still on their way, so a restart or a pull never loses an edit.
pub fn overlay(mut rows: Vec<Arc<Row>>, pending: &[Pending], days: DaysOf) -> Vec<Arc<Row>> {
    for p in pending {
        // Until acknowledged, this could be a suggestion awaiting review.
        if p.input.get("evidence").is_some() {
            continue;
        }
        let (kind, id) = (p.kind(), p.input["id"].as_str().unwrap_or_default());
        let at = rows.iter().position(|r| r.is(kind, id));
        // A stage that goes gives its deals to another one.
        let moved = p.input["moved"].as_object();
        for (from, to) in moved
            .into_iter()
            .flatten()
            .filter(|_| kind == "crm_pipeline")
        {
            let there = |r: &&mut Arc<Row>| r.kind == "deal" && r.data["stage"] == from.as_str();
            for deal in rows.iter_mut().filter(there) {
                Arc::make_mut(deal).data["stage"] = to.clone();
            }
        }
        let set = |rows: &mut Vec<Arc<Row>>, k: &str, v: Value| {
            if let Some(n) = at {
                Arc::make_mut(&mut rows[n]).data[k] = v;
            }
        };
        let add = |rows: &mut Vec<Arc<Row>>, data| {
            rows.push(Arc::new(Row {
                kind: kind.into(),
                id: id.into(),
                rev: "0".into(),
                data,
            }));
        };
        // Days that open here are open, whatever the server said about their entries before.
        if p.op == "time.lock" && (p.input["archived"] == true || p.input["state"] == "returned") {
            let day = |v: &Value| v.as_str().and_then(date);
            let (from, until) = (day(&p.input["from"]), day(&p.input["until"]));
            for row in rows.iter_mut().filter(|r| r.kind == "time_entry") {
                let on = day(&row.data["day"]);
                if row.data["person"] == p.input["person"] && on >= from && on <= until {
                    let data = &mut Arc::make_mut(row).data;
                    (data["locked"], data["settled"]) = (json!(false), json!(false));
                }
            }
        }
        match p.op.as_str() {
            "issue.update" => {
                for (k, v) in p.input["patch"].as_object().into_iter().flatten() {
                    set(&mut rows, k, v.clone());
                }
            }
            "issue.transition" => set(&mut rows, "status", p.input["status"].clone()),
            "page.save" | "contact.save" | "note.save" | "company.save" | "deal.save"
                if p.input["archived"] == true =>
            {
                rows.retain(|r| !r.is(kind, id))
            }
            "milestone.save" | "cycle.save" if p.input["archived"] == true => {
                rows.retain(|r| !r.is(kind, id))
            }
            "contact.save" | "note.save" | "company.save" | "deal.save" | "crm.field"
            | "crm.pipeline" | "project.save" | "milestone.save" | "cycle.save"
                if at.is_none() =>
            {
                let mut data = p.input.clone();
                if p.op == "note.save" && data["at"].is_null() {
                    data["at"] = json!(Utc::now().to_rfc3339());
                }
                if crm_row(kind) {
                    let mut whole = json!({ "unsent": true });
                    crate::model::merge(&mut whole, &data);
                    data = whole;
                }
                add(&mut rows, data);
            }
            // Only one of them exists, and the server makes it.
            "crm.settings" if at.is_none() => {}
            "contact.save" | "company.save" | "deal.save" | "crm.field" | "crm.pipeline"
            | "crm.settings" => {
                if let Some(n) = at {
                    let stage = &rows[n].data["stage"];
                    let to = &p.input["stage"];
                    let to = (kind == "deal" && !to.is_null() && to != stage).then_some(to);
                    let ends = to.and_then(|to| stage_kind(&rows, to));
                    let moved = to.is_some();
                    let data = &mut Arc::make_mut(&mut rows[n]).data;
                    crate::model::merge(data, &p.input);
                    data["unsent"] = json!(true);
                    if let Some(data) = data.as_object_mut() {
                        data.remove("moved");
                    }
                    if moved {
                        let now = Utc::now();
                        crate::model::moved(data, ends.as_deref(), &p.input, now, days);
                    }
                }
            }
            "project.save" | "page.save" | "note.save" | "milestone.save" | "cycle.save"
                if at.is_some() =>
            {
                for (k, v) in p.input.as_object().into_iter().flatten().filter(|x| {
                    !["id", "expected", "base", "own"].contains(&x.0.as_str())
                        && (x.0 != "archived" || p.op == "project.save")
                }) {
                    set(&mut rows, k, v.clone());
                }
            }
            "time.save" | "time.worth" if p.input["archived"] == true => {
                rows.retain(|r| !r.is(kind, id))
            }
            "time.lock" if p.input["archived"] == true => rows.retain(|r| !r.is(kind, id)),
            "time.lock" if at.is_none() => {
                let same = |r: &Row| {
                    r.kind == kind
                        && r.data["state"] == "returned"
                        && ["person", "from"].iter().all(|k| r.data[k] == p.input[k])
                };
                rows.retain(|r| !same(r));
                add(&mut rows, p.input.clone());
            }
            "time.lock" => {
                set(&mut rows, "state", p.input["state"].clone());
                set(&mut rows, "note", p.input["note"].clone());
            }
            "time.save" | "time.worth" if at.is_none() => {
                let mut data = p.input.clone();
                data["timer"] = json!(p.op == "time.save" && data["end"].is_null());
                (data["unsent"], data["unpriced"]) = (json!(true), json!(true));
                add(&mut rows, data);
            }
            "time.save" | "time.worth" => {
                set(&mut rows, "unsent", json!(true));
                for (k, v) in p.patch().into_iter().flatten() {
                    // It gets the price of where it comes to now.
                    if matches!(&*k, "issue" | "project" | "agent") {
                        set(&mut rows, "unpriced", json!(true));
                    }
                    // The project comes with the issue, and the day with the start.
                    match k.as_str() {
                        "issue" if !v.is_null() => set(&mut rows, "project", Value::Null),
                        "start" => {
                            set(&mut rows, "day", Value::Null);
                            set(&mut rows, "offset", Value::Null);
                            set(&mut rows, "asks", Value::Null);
                        }
                        "end" => set(&mut rows, "end_offset", Value::Null),
                        _ => {}
                    }
                    set(&mut rows, &k, v);
                }
            }
            "page.save" => add(&mut rows, pages::row(p)),
            // A pull can already contain the new row while the receipt is missing.
            "issue.create" if at.is_none() => {
                let mut data = p.input["fields"].clone();
                data["id"] = json!(id);
                data["status"] = json!("triage");
                add(&mut rows, data);
            }
            // The pull may already have the relation, or its opposite.
            "issue.relate" => {
                let edge = |r: &Row| {
                    r.data["from"] == id
                        && r.data["to"] == p.input["to"]
                        && r.data["relation"] == p.input["relation"]
                };
                rows.retain(|r| r.kind != "issue_relation" || !edge(r));
                let data = json!({"from": id, "to": p.input["to"],
                    "relation": p.input["relation"], "removed": p.input["remove"]});
                rows.push(Arc::new(Row {
                    kind: "issue_relation".into(),
                    id: p.key.clone(),
                    rev: "0".into(),
                    data,
                }));
            }
            "milestone.save" | "cycle.save" | "label.save" | "view.save" => {
                if at.is_none() {
                    add(&mut rows, p.input.clone());
                    continue;
                }
                for (k, v) in p.input.as_object().into_iter().flatten() {
                    if !["id", "expected", "base", "own"].contains(&k.as_str()) {
                        set(&mut rows, k, v.clone());
                    }
                }
            }
            "issue.comment" if at.is_none() => {
                let data = json!({"id": id, "issue": p.input["issue"], "body": p.input["body"], "at": Utc::now().to_rfc3339()});
                add(&mut rows, data);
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
    ago_from(t.to_utc(), Utc::now())
}
pub(crate) fn ago_from(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - at).num_minutes() {
        ..1 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

/// The sessions worth a line: everything that is going on, and the last sign of each machine.
/// A program starts a new session every time, so there are many old ones.
fn present<'a>(rows: impl Iterator<Item = &'a Row>, now: DateTime<Utc>) -> Vec<&'a Row> {
    let seen = |r: &Row| DateTime::parse_from_rfc3339(r.data["last_seen"].as_str()?).ok();
    let mut rows: Vec<&Row> = rows.collect();
    rows.sort_by_key(|r| std::cmp::Reverse(seen(r)));
    let mut machines = HashSet::new();
    rows.retain(|r| {
        let latest = machines.insert(r.data["connection"].to_string());
        let fresh = seen(r).is_some_and(|t| now - t.to_utc() < SIGN);
        latest || fresh && r.data["state"] != "idle"
    });
    rows
}
/// Silence is a fact. That somebody is stuck would be a guess.
fn no_sign(seen: &str) -> String {
    match seen {
        "" | "now" => t!("sync.at_its_next_start").into(),
        seen => t!("sync.no_sign_for", seen = worded(seen)),
    }
}
fn read_at(v: &Value) -> Option<DateTime<Utc>> {
    Some(DateTime::parse_from_rfc3339(v.as_str()?).ok()?.to_utc())
}
/// An open request that somebody addressed: who waits, for whom, and its id. Nobody waits for a notice.
fn waiting_agent(r: &Row) -> Option<(&Value, &Value, &str)> {
    let open = matches!(r.data["state"].as_str(), Some("pending" | "open"));
    let open = open && r.data["body"]["notice"] != true;
    let to = [&r.data["to"], &r.data["body"]["target"]];
    let to = to.into_iter().find(|v| v.is_string())?;
    open.then_some((&r.data["from"], to, r.id.as_str()))
}
/// Whether this card is addressed to the person who is signed in. The server names exactly the one
/// who can decide it, so whatever this refuses is not theirs to answer or to put away. The Inbox,
/// and with it every number and every notification, takes a request only through here.
fn is_for(card: &Value, me: Option<Id>) -> bool {
    me.is_some_and(|me| card["recipient"] == json!(me))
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
            let question = first(&data["body"]["question"], &data["card"]["summary"]);
            let text = first(&data["outcome"]["text"], &data["state"]);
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
                q: own(&question).into_owned(),
                text: own_answer(&question, &text).into_owned(),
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
    Some(moment(at.to_utc()))
}
pub(crate) fn moment(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    let today = at.date_naive() == Local::now().date_naive();
    let time = at.format("%H:%M").to_string();
    match today {
        true => time,
        false => t!(
            "sync.time_on_day",
            time = time,
            day = worded(&short(at.date_naive()))
        ),
    }
}
/// The words for the clients are ours.
fn client(receipt: &Value) -> &'static str {
    match receipt["client"].as_str() {
        Some("claude") => t!("sync.claude_code"),
        Some("codex") => t!("sync.codex"),
        Some("opencode") => t!("sync.opencode"),
        _ => t!("sync.the_agent"),
    }
}
/// The session of a receipt, as a person finds it among several windows.
fn window(receipt: &Value, machine: &str) -> String {
    let client = client(receipt);
    let plain = |s: &&str| s.len() <= 8 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let name = receipt["session"].as_str().filter(plain);
    let session = match (receipt["client"].is_string(), name) {
        (true, Some(name)) => t!("sync.session_3", client = client, name = name),
        (true, None) => t!("sync.session_2", client = client),
        _ => t!("sync.session").into(),
    };
    match machine {
        "" => session,
        machine => t!("sync.on", client = session, machine = machine),
    }
}
/// For an answer that came after the session had read the fallback. Nothing brings it there.
fn too_late(receipt: &Value, machine: &str, fallback: &str) -> String {
    let at = clock(&receipt["working_at"]).unwrap_or_default();
    t!(
        "sync.this_answer_came_too_late",
        machine = window(receipt, machine),
        fallback = fallback,
        at = at
    )
}
/// What the card says about the way of an answer: only what happened, with its time, so that it
/// stays true.
fn went(receipt: &Value, machine: &str, issue: &str) -> String {
    let client = client(receipt);
    let who = match machine {
        "" => client.to_owned(),
        machine => t!("sync.on", client = client, machine = machine),
    };
    if let Some(read) = clock(&receipt["working_at"]).filter(|_| receipt["fallback"] == true) {
        return t!("sync.went_on_without_an_answer", who = who, read = read);
    }
    let at = clock(&receipt["at"]).unwrap_or_default();
    match (receipt["state"].as_str(), clock(&receipt["working_at"])) {
        (Some("resumed"), Some(read)) => {
            t!(
                "sync.was_started_again_at_and",
                who = who,
                at = at,
                read = read
            )
        }
        (_, Some(read)) => t!("sync.read_the_answer_at", who = who, at = read),
        (Some("working"), None) => t!("sync.read_the_answer_at", who = who, at = at),
        (Some("delivered"), None) => t!("sync.was_told_at", who = who, at = at),
        (Some("resumed"), None) => t!("sync.was_started_again_at", who = who, at = at),
        _ if receipt["why"] == "unclear" => t!(
            "sync.open_the_zack_could_not",
            machine = window(receipt, machine)
        ),
        _ => {
            let to = match issue {
                "" => String::new(),
                issue => t!("sync.to_2", issue = issue),
            };
            let why = match receipt["why"].as_str() {
                Some("settings") => {
                    t!("sync.zack_did_not_start_it_3")
                }
                Some("hosted") => t!("sync.zack_did_not_start_it_2"),
                Some("stopped") => t!("sync.zack_did_not_start_it"),
                Some("unread") => t!("sync.it_was_told_and_ended"),
                _ => "",
            };
            t!(
                "sync.open_the_the_answer_is",
                machine = window(receipt, machine),
                to = to,
                why = why
            )
        }
    }
}

/// What waits here can hold a timer that the server ends as soon as it hears of the next one. Newest
/// first, as they stand here. What the server has already is as it says.
pub(crate) fn cut_timers(work: &mut [Work]) {
    let mut next: HashMap<String, (DateTime<Utc>, bool)> = HashMap::new();
    for w in work.iter_mut().filter(|w| w.timer && !w.agent) {
        if let Some((at, unsent)) = next.insert(w.who.clone(), (w.start, w.unsent))
            && (unsent || w.unsent)
            && w.end.is_none_or(|end| end > at)
        {
            (w.end, w.cut) = (Some(at), true);
        }
    }
}

/// New, changed, as before, and left alone because the days are closed.
fn counts(reply: &Value) -> [u32; 5] {
    let done = &reply["data"]["import"];
    ["created", "updated", "unchanged", "locked", "unclear"].map(|k| {
        let n = done[k].as_u64().and_then(|n| n.try_into().ok());
        n.unwrap_or_default()
    })
}
fn refused_import(error: &Value) -> String {
    match error["code"].as_str() {
        Some("forbidden") => t!("time.only_an_admin_imports").into(),
        _ => t!(
            "time.server_does_not_take",
            why = error["message"]
                .as_str()
                .map_or(t!("time.it_says_no_more").into(), worded)
        ),
    }
}

/// Build the workspace the views read from replica rows.
pub fn project(rows: Vec<impl Into<Arc<Row>>>, today: NaiveDate, actor: Option<Id>) -> Db {
    let rows: Vec<_> = rows.into_iter().map(Into::into).collect();
    project_rows(&rows, today, actor, &mut Built::default(), Utc::now())
}
/// The finished issues, each under a hash of everything it is made of. A row counts by its address,
/// and the rows stay here, so that no address is given out twice.
#[derive(Default)]
struct Built {
    rows: Vec<Arc<Row>>,
    issues: HashMap<u64, Arc<Issue>>,
    contacts: Same<Contact>,
    notes: Same<Note>,
    companies: Same<Rec<Company>>,
    deals: Same<Rec<Deal>>,
}
/// Rows of one kind that are made of the same as the last time.
struct Same<T>(HashMap<u64, Arc<T>>);
impl<T> Default for Same<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}
impl<T> Same<T> {
    /// Every row in its order, made only where something changed. `of` is a hash of all it is made of.
    fn all<'a>(
        &mut self,
        rows: impl Iterator<Item = &'a Row>,
        of: impl Fn(&'a Row) -> u64,
        make: impl Fn(&'a Row) -> Option<T>,
    ) -> Table<Arc<T>> {
        let mut last = std::mem::take(&mut self.0);
        let mut all = vec![];
        for r in rows {
            let of = of(r);
            let one = last.remove(&of).or_else(|| Some(Arc::new(make(r)?)));
            if let Some(one) = one {
                self.0.insert(of, one.clone());
                all.push(one);
            }
        }
        all.into()
    }
}
/// The rows that show whether something of them still waits here.
fn crm_row(kind: &str) -> bool {
    matches!(kind, "company" | "deal") || kind.starts_with("crm_")
}
/// Takes from `built` what is still made of the same, and leaves there what came out this time. `now`
/// is the time of the server.
fn project_rows(
    rows: &[Arc<Row>],
    today: NaiveDate,
    actor: Option<Id>,
    built: &mut Built,
    now: DateTime<Utc>,
) -> Db {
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
            gone: r.data["enabled"] == false,
            client: s(&r.data["client"]),
            admin: r.data["admin"] == true,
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
    db.timeline = Timeline {
        start,
        today: day(today),
    };

    let mut projects: HashMap<String, String> = HashMap::new();
    for (n, r) in all("project").enumerate() {
        let d = &r.data;
        // A new one has no short name before the server gave it one.
        let id = d["slug"].as_str().unwrap_or(&r.id).to_string();
        projects.insert(r.id.clone(), id.clone());
        let target = d["target_date"].as_str().and_then(date);
        let mut ms: Vec<(Option<NaiveDate>, &Row)> = all("milestone")
            .filter(|m| m.data["project"] == r.id.as_str() && m.data["archived"] != true)
            .map(|m| (m.data["due_on"].as_str().and_then(date), m))
            .collect();
        ms.sort_by_key(|(at, m)| (*at, s(&m.data["name"])));
        let (ms, undated) = ms
            .into_iter()
            .map(|(at, m)| Milestone {
                id: m.id.clone(),
                name: s(&m.data["name"]),
                date: at.map(short).unwrap_or_default(),
                day: at.map_or(0, day),
                remote: remote(m),
            })
            .partition(|m: &Milestone| !m.date.is_empty());
        db.projects.push(Project {
            id,
            name: s(&d["name"]),
            bead: Bead::ALL
                .into_iter()
                .find(|b| d["color"] == b.wire())
                .unwrap_or(Bead::ALL[n % 8]),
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
            to: target.map(day),
            ms,
            undated,
            tier: s(&d["tier"]),
            started: d["start_date"].is_string(),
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

    db.labels = all("label")
        .map(|r| Label {
            id: r.id.clone(),
            name: s(&r.data["name"]),
            remote: remote(r),
        })
        .collect();
    db.labels.sort_by_key(|l| l.name.to_lowercase());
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
        ("pr_link", "issue"),
    ] {
        for r in all(kind) {
            let of = r.data[of].as_str().unwrap_or_default();
            parts.entry(of).or_default().push(r);
        }
    }
    // "Belongs together" is written down once and holds for both.
    let mut related: HashMap<&str, Vec<&Row>> = HashMap::new();
    let both = |r: &&Row| r.data["relation"] == "relates" && r.data["removed"] != true;
    for r in all("issue_relation").filter(both) {
        let to = r.data["to"].as_str().unwrap_or_default();
        related.entry(to).or_default().push(r);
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
        i.planned = due(&d["planned_on"]);
        i.position = d["position"].as_f64().unwrap_or_default();
        i.about = crate::model::read_about(&d["about"]);
        i.task = serde_json::from_value(d["task"].clone()).ok();
        i.due_time = s(&d["due_time"]);
        i.milestone = s(&d["milestone"]);
        i.cycle = s(&d["cycle"]);
        i.expires = due(&d["expires_at"]);
        i.sided = d["side"].is_string();
        i.private = d["scope"] == "private";
        i.ends = d["expires_at"]
            .as_str()
            .filter(|_| d["status"] == "backlog")
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.with_timezone(&Local).date_naive());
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
    let archived = |kind| all(kind).filter(|r| r.data["archived"] == true);
    let shut: HashSet<&str> = archived("project").map(|r| r.id.as_str()).collect();
    let mut cycles: Vec<(NaiveDate, NaiveDate, &Row)> = all("cycle")
        .filter(|c| c.data["archived"] != true)
        .filter_map(|c| {
            let at = |k: &str| c.data[k].as_str().and_then(date);
            Some((at("start")?, at("end")?, c))
        })
        .collect();
    cycles.sort_by_key(|c| (c.0, c.1));
    let cycles = cycles.into_iter().map(|(from, to, c)| Cycle {
        id: c.id.clone(),
        project: c.data["project"]
            .as_str()
            .and_then(|p| projects.get(p))
            .cloned()
            .unwrap_or_default(),
        name: s(&c.data["name"]),
        dates: t!(
            "sync.to",
            at = worded(&short(from)),
            at2 = worded(&short(to))
        ),
        from: day(from),
        to: day(to),
        remote: remote(c),
    });
    db.cycles = cycles.collect();
    for r in all("issue") {
        let d = &r.data;
        let parent = number(&d["parent"]);
        let (mut subs, mut blocks, mut said) = (vec![], vec![], vec![]);
        let (mut duplicate, mut relates) = (String::new(), vec![]);
        let mut pulls = vec![];
        for p in parts.remove(r.id.as_str()).unwrap_or_default() {
            match p.kind.as_str() {
                "issue" => subs.push(numbered(p)),
                "comment" => said.push(p),
                "pr_link" => pulls.push(p),
                _ if p.data["removed"] == true => {}
                _ => match p.data["relation"].as_str() {
                    Some("blocks") => blocks.push(number(&p.data["to"])),
                    Some("duplicate") => duplicate = number(&p.data["to"]),
                    Some("relates") => relates.push(number(&p.data["to"])),
                    _ => {}
                },
            }
        }
        let mut of = names.clone();
        for p in related.remove(r.id.as_str()).unwrap_or_default() {
            relates.push(number(&p.data["from"]));
        }
        zack_i18n::now().hash(&mut of);
        (std::ptr::from_ref(r), &subs, &blocks).hash(&mut of);
        (&parent, &duplicate, &relates).hash(&mut of);
        let parts = said.iter().chain(&pulls);
        parts.for_each(|c| std::ptr::hash(*c, &mut of));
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
        i.held = d["blocked"] == true;
        fill(d, &mut i);
        i.remote = remote(r);
        (i.subs, i.blocks) = (subs, blocks);
        (i.parent, i.duplicate, i.relates) = (parent, duplicate, relates);
        i.creator = person(&d["creator"]);
        // Newest first.
        said.sort_by_key(|c| c.data["at"].as_str());
        let said = said.into_iter().rev().map(|c| Activity {
            who: person(&c.data["author"]),
            text: own(&s(&c.data["body"])).into_owned(),
            at: s(&c.data["at"]),
            say: true,
            ..Activity::default()
        });
        i.act = said.collect();
        i.pulls = pulls
            .into_iter()
            .filter_map(|row| serde_json::from_value(row.data.clone()).ok())
            .collect();
        i.pulls
            .sort_by_key(|pr| (pr.state, std::cmp::Reverse(pr.number)));
        i.pr = i.pulls.first().map(|pr| {
            use zack_proto::PrLinkState::*;
            (
                pr.number,
                match pr.state {
                    Open if pr.draft => PrState::Draft,
                    Open => PrState::Open,
                    Closed => PrState::Closed,
                    Merged => PrState::Merged,
                },
            )
        });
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
        i.creator.clone_from(&i.who);
        i.remote = remote(r);
        db.issues.push(i.into());
    }
    db.issues.sort_by_cached_key(|i| {
        (
            std::cmp::Reverse(i.prio),
            i.id.trim_start_matches("Z-").parse::<u32>().unwrap_or(0),
        )
    });

    let me = actor.and_then(|id| who.get(&id.to_string()));
    let me = me.cloned().unwrap_or_default();
    // What still waits here has no author yet.
    let mine = |v: &Value| match v {
        Value::Null => me.clone(),
        v => person(v),
    };
    let place = |v: &Value| {
        let known = v.as_str().and_then(|p| projects.get(p));
        known.cloned().unwrap_or_default()
    };
    let read = |r: &Row| {
        let names = Names {
            person: &person,
            project: &place,
        };
        let creator = mine(&r.data["creator"]);
        Contact {
            creator,
            ..Contact::read(&r.id, &r.rev, &r.data, names)
        }
    };
    let here = |r: &&Row| r.data["archived"] != true;
    // Which row it is, and what the names in it are.
    let made_of = |r: &Row| {
        let mut of = names.clone();
        std::ptr::hash(r, &mut of);
        of.finish()
    };
    db.contacts = built
        .contacts
        .all(all("contact").filter(here), made_of, |r| Some(read(r)));
    db.notes = built
        .notes
        .all(all("contact_note").filter(here), made_of, |r| {
            let names = Names {
                person: &mine,
                project: &place,
            };
            Some(Note::read(&r.id, &r.rev, &r.data, names, now))
        });
    let of_row = |r: &Row| {
        let mut of = DefaultHasher::new();
        std::ptr::hash(r, &mut of);
        of.finish()
    };
    db.companies = built
        .companies
        .all(all("company").filter(here), of_row, |r| {
            crate::model::read(["company", &r.id, &r.rev], &r.data, actor, now)
        });
    db.deals = built.deals.all(all("deal").filter(here), of_row, |r| {
        crate::model::read(["deal", &r.id, &r.rev], &r.data, actor, now)
    });
    for (kind, name) in
        [CrmKind::Contact, CrmKind::Company, CrmKind::Deal].map(|k| (k, row_kind(k)))
    {
        let away = archived(name).map(|r| Away::new(kind, &r.id, &r.rev, &r.data));
        db.customers_away.extend(away);
    }
    db.pipelines = set_up(all("crm_pipeline"), actor, now);
    db.fields = set_up(all("crm_field"), actor, now);
    db.crm_settings = set_up(all("crm_settings"), actor, now);
    db.pipelines
        .sort_by(|a, b| a.position.total_cmp(&b.position));
    db.fields.sort_by(|a, b| a.position.total_cmp(&b.position));

    for r in all("time_project") {
        let d = &r.data;
        let number = |v: &Value| v.as_u64().and_then(|n| n.try_into().ok());
        db.worth.push(Worth {
            id: r.id.clone(),
            rev: r.rev.clone(),
            billable: d["billable"] == true,
            rate: number(&d["rate_cents"]),
            currency: d["currency"].as_str().unwrap_or("EUR").into(),
            budget: number(&d["budget_minutes"]),
        });
    }

    // When each agent wrote last, and when it did on each issue.
    let mut wrote: HashMap<(&str, Option<&str>), DateTime<Utc>> = HashMap::new();
    for c in all("comment") {
        if let (Some(author), Some(at)) = (c.data["author"].as_str(), read_at(&c.data["at"])) {
            for on in [None, c.data["issue"].as_str()] {
                let last = wrote.entry((author, on)).or_insert(at);
                *last = at.max(*last);
            }
        }
    }
    for r in present(all("agent_session"), now) {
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
        let since = read_at(&r.data["since"]);
        let newest = |on: Option<&str>| {
            let author = r.data["actor"].as_str().unwrap_or_default();
            since.map(|t| wrote.get(&(author, on)).map_or(t, |at| t.max(*at)))
        };
        let target = actor
            .and_then(|a| a.data["targets"].as_array())
            .and_then(|t| t.iter().find(|t| t["connection"] == r.data["connection"]));
        // Its sign-in was ended, and nothing of it is there any more.
        if target.is_none() && actor.is_some_and(|a| a.data["targets"].is_array()) {
            continue;
        }
        let halted = target.and_then(|t| serde_json::from_value(t["halted"].clone()).ok());
        db.agents.push(Agent {
            id,
            state,
            halted,
            on: number(&r.data["issue"]),
            machine: target
                .and_then(|t| t["device_label"].as_str())
                .unwrap_or(t!("sync.unknown"))
                .into(),
            wake: if listener {
                t!("demo.instantly").into()
            } else {
                no_sign(&seen)
            },
            access: caps.join(", "),
            target: Some(json!({"actor": r.data["actor"], "connection": r.data["connection"]})),
            session: Some(r.id.clone()),
            heard: newest(None),
            moved: r.data["issue"].as_str().and_then(|i| newest(Some(i))),
            seen: read_at(&r.data["last_seen"]),
            t3: serde_json::from_value(r.data["t3"].clone()).ok(),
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
            let waits = r.data["body"]["mention"].is_null();
            open && waits && r.data["card"].is_object() && r.data["from"] == a.id.as_str()
        });
        let caps = a.data["capabilities"].as_array().into_iter().flatten();
        db.agents.push(Agent {
            id,
            state: asks.map_or(AgentState::Idle, |_| AgentState::Waiting),
            halted: serde_json::from_value(target["halted"].clone()).ok(),
            on: asks.map_or_else(String::new, |r| number(&r.data["issue"])),
            machine: target["device_label"]
                .as_str()
                .unwrap_or(t!("sync.unknown"))
                .into(),
            wake: no_sign(""),
            access: caps.map(&s).collect::<Vec<_>>().join(", "),
            target: Some(json!({"actor": a.id, "connection": target["connection"]})),
            session: None,
            heard: None,
            t3: None,
            moved: None,
            seen: None,
        });
    }

    // Also those for somebody else: they stand on their issue, see `is_for`.
    let open: Vec<&Row> = all("request")
        .filter(|r| {
            let d = &r.data;
            matches!(
                d["state"].as_str(),
                Some("pending" | "pending_release" | "fallback")
            ) && matches!(d["kind"].as_str(), Some("ask" | "handoff" | "key"))
                && d["card"].is_object()
        })
        .collect();
    db.me = actor
        .and_then(|id| who.get(&id.to_string()).cloned())
        .unwrap_or_default();
    for r in all("time_lock") {
        let d = &r.data;
        let day = |v: &Value| v.as_str().and_then(date);
        let Some(until) = day(&d["until"]) else {
            continue;
        };
        db.closed.push(Closed {
            id: r.id.clone(),
            who: d["person"]
                .as_str()
                .map(|p| who.get(p).cloned().unwrap_or_else(|| p.into())),
            from: day(&d["from"]),
            until,
            state: serde_json::from_value(d["state"].clone()).unwrap_or(LockState::Settled),
            note: s(&d["note"]),
        });
    }
    let mut work: Vec<Work> = all("time_entry")
        .filter(|r| r.data["archived"] != true)
        .filter_map(|r| {
            let d = &r.data;
            let at = |v: &Value| v.as_str()?.parse::<DateTime<Utc>>().ok();
            let start = at(&d["start"])?;
            let offset = |of: &Value| {
                let east = of.as_i64().and_then(|m| i32::try_from(m * 60).ok());
                east.and_then(FixedOffset::east_opt)
            };
            let here = start.with_timezone(&Local).date_naive();
            // What waits here names nobody and is yours. Somebody who is not in the list any more
            // stays somebody else.
            let mine = |id: &Value| match id.as_str() {
                None => db.me.clone(),
                Some(id) => who.get(id).cloned().unwrap_or_else(|| id.into()),
            };
            let issue = number(&d["issue"]);
            let project = d["project"].as_str().and_then(|p| projects.get(p)).cloned();
            let project = project
                .or_else(|| Some(db.issue(&issue)?.project.clone()))
                .unwrap_or_default();
            let cents: Option<u32> = d["rate_cents"].as_u64().and_then(|n| n.try_into().ok());
            let rate = match d["unpriced"] == true {
                true => db.price(&project),
                false => cents.zip(d["currency"].as_str().map(String::from)),
            };
            let end = at(&d["end"]);
            let whose = mine(&d["person"]);
            let day = d["day"].as_str().and_then(date).unwrap_or(here);
            // What was said here about these days holds before the server repeats it.
            let mut about = db.closed.iter().filter(|c| c.about(&whose, day));
            let holds = end.is_some() && about.clone().any(Closed::holds);
            let settles = end.is_some() && about.any(|c| c.state == LockState::Settled);
            Some(Work {
                id: r.id.clone(),
                rev: r.rev.clone(),
                locked: d["locked"] == true || holds,
                settled: d["settled"] == true || settles,
                late: d["late"] == true,
                old: d["old"] == true,
                unsent: d["unsent"] == true,
                asks: d["asks"] == true,
                author: mine(&d["author"]),
                agent: d["agent"] == true,
                issue,
                note: s(&d["note"]),
                start,
                end,
                day,
                who: whose,
                offset: offset(&d["offset"]),
                end_offset: offset(&d["end_offset"]),
                timer: d["timer"] == true,
                cut: d["cut"] == true,
                // What waits here without a word about it is as the server will decide.
                billable: d["billable"]
                    .as_bool()
                    .unwrap_or_else(|| d["unpriced"] == true && db.worth(&project).billable),
                project,
                rate,
            })
        })
        .collect();
    work.sort_by(|a, b| (b.start, &b.id).cmp(&(a.start, &a.id)));
    cut_timers(&mut work);
    db.work = work.into_iter().map(Arc::new).collect();
    // Only the session itself knows that it read the fallback.
    let went_on: HashMap<&str, String> = all("agent_session")
        .flat_map(|s| s.data["receipts"].as_array().into_iter().flatten())
        .filter(|receipt| receipt["fallback"] == true)
        .filter_map(|r| Some((r["request"].as_str()?, clock(&r["working_at"])?)))
        .collect();
    let mut asks: Vec<(String, Ask, bool)> = vec![];
    let mut elsewhere: Vec<Ask> = vec![];
    for r in open {
        let (d, b, card) = (&r.data, &r.data["body"], &r.data["card"]);
        let kind = match d["kind"].as_str() {
            Some("handoff") => AskKind::Handoff,
            Some("key") => AskKind::Keys,
            _ if b["mention"].is_string() => AskKind::Mention,
            _ if b["feedback"] == "answer" => AskKind::Reported,
            _ if b["feedback"].is_string() => AskKind::Report(
                serde_json::from_value(b["feedback"].clone()).unwrap_or(FeedbackKind::Other),
            ),
            _ if b["notice"] == true => AskKind::Notice,
            _ if b["several"] == true => AskKind::Multi,
            _ => AskKind::Single,
        };
        let from = person(&d["from"]);
        let changes = || card["changes"].as_array().into_iter().flatten();
        // Work for whoever can do it names nobody before somebody took it.
        let taken = changes().find(|c| c["field"] == "claimant");
        let taken = taken.map_or(&Value::Null, |c| &c["after"]);
        let to = [&card["target"]["actor"], &b["target"], &d["to"], taken]
            .into_iter()
            .map(&person)
            .find(|x| !x.is_empty())
            .unwrap_or_default();
        let opt = |label: String, note: &str| Opt {
            label,
            sends: None,
            note: note.into(),
            on: false,
            does: Does::Answer,
        };
        let access = changes()
            .find(|c| c["field"] == "access")
            .map_or(&Value::Null, |c| &c["after"]);
        let refs = || {
            access["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["ref"].as_str())
        };
        // An older server says nothing about each key, and hands every key out.
        let asked = || -> Vec<KeyAsk> {
            let all = refs().enumerate().map(|(n, name)| KeyAsk {
                name: name.into(),
                right: match access["says"][n].as_str() {
                    Some(says) => says.into(),
                    None => zack_proto::release_says(&to, None),
                },
                on: true,
            });
            all.collect()
        };
        // Some keys need the yes of two people. It stands on the card itself: the button for keys
        // only says that it opens the browser.
        let yeses = access["yeses"].as_array().into_iter().flatten();
        let yeses: Vec<_> = yeses.map(|id| db.name(&person(id)).to_owned()).collect();
        let two = match (access["two_yeses"] == true, yeses.is_empty()) {
            (false, _) => String::new(),
            (true, true) => t!("trust.two_people_have_to_say").into(),
            (true, false) => t!("trust.said_yes_one_more", who = yeses.join(t!("trust.and"))),
        };
        // The page in the browser cuts long texts and sends here for the rest of them.
        let work = || {
            let done = b["success"]
                .as_str()
                .map(|text| t!("sync.finished_when", text = text));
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
                vec![
                    opt(t!("actions.approve").into(), ""),
                    opt(t!("demo.decline").into(), ""),
                ],
                vec![],
            ),
            AskKind::Handoff => (
                s(&card["summary"]),
                match two.is_empty() {
                    true => work(),
                    false => format!("{}\n\n{two}", work()),
                },
                vec![
                    opt(
                        t!("demo.release_with_key").into(),
                        &t!("sync.starts_now", to = to),
                    ),
                    opt(
                        t!("demo.release_without_key").into(),
                        t!("sync.work_only_no_access"),
                    ),
                    opt(t!("sync.keep_it_with", from = from), ""),
                ],
                asked(),
            ),
            AskKind::Keys => (
                s(&card["summary"]),
                two,
                vec![
                    opt(t!("actions.approve").into(), ""),
                    opt(
                        t!("demo.decline").into(),
                        t!("sync.the_issue_stays_blocked"),
                    ),
                ],
                asked(),
            ),
            AskKind::Mention => {
                // The first line stands for the comment in the list, the rest follows below it.
                let text = s(&b["question"]);
                let (first, rest) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
                (first.trim().into(), rest.trim().into(), vec![], vec![])
            }
            AskKind::Report(_) | AskKind::Reported => {
                let text = s(&b["question"]);
                let (first, rest) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
                let detail = s(&b["detail"]);
                let below = match kind {
                    AskKind::Reported => t!("feedback.you_wrote", text = detail),
                    _ => detail,
                };
                let below = [rest.trim().to_owned(), below];
                let below: Vec<String> = below.into_iter().filter(|t| !t.is_empty()).collect();
                (first.trim().into(), below.join("\n\n"), vec![], vec![])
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
                let question = s(&b["question"]);
                for x in &mut o {
                    let says = own_answer(&question, &x.label).into_owned();
                    let sends = std::mem::replace(&mut x.label, says);
                    x.sends = (sends != x.label).then_some(sends);
                }
                // Only a person in the browser opens something for an agent.
                if b["call"].is_object()
                    || b["open"].as_array().is_some_and(|open| !open.is_empty())
                {
                    o = vec![Opt::browser()];
                }
                let note = b["fallback"]
                    .as_str()
                    .map(
                        |f| match (d["state"] == "fallback", went_on.get(r.id.as_str())) {
                            (true, Some(at)) => {
                                t!("sync.the_agent_already_went_on", f = f, at = at)
                            }
                            (true, None) => {
                                t!("sync.the_deadline_has_passed_so", f = f)
                            }
                            _ => t!("sync.without_an_answer_it_continues", f = f),
                        },
                    )
                    .unwrap_or_default();
                let about = [own(&s(&b["detail"])).into_owned(), note];
                let about: Vec<String> = about.into_iter().filter(|t| !t.is_empty()).collect();
                (own(&question).into_owned(), about.join("\n\n"), o, vec![])
            }
        };
        let snoozed = ahead(&d["snoozed_until"]).is_some();
        let ask = Ask {
            files: hung(&d["files"], &person),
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
            facts: vec![],
            pick: Pick::of(b),
            remote: remote(r),
            target: card.get("target").filter(|t| t.is_object()).cloned(),
        };
        if is_for(card, actor) {
            asks.push((s(&d["deadline"]), ask, snoozed));
        } else if !kind.tells() {
            elsewhere.push(ask);
        }
    }
    for r in all("proposal") {
        if let Some(ask) = suggestion::card(r, &by, actor, person) {
            asks.push((s(&r.data["expires_at"]), ask, false));
        }
    }
    for r in all(CARD).filter(|r| r.data["kind"] == "review") {
        // A local move out of review counts at once.
        let id = number(&json!(r.id));
        if let Some(i) = db.issue(&id).filter(|i| i.stored == Stored::InReview) {
            let mut ask = finished(&r.data, i, &person);
            // The revision that was read, whatever the row of the issue says by now.
            ask.remote = remote(r);
            asks.push((String::new(), ask, false));
        }
    }
    for r in all("issue").filter(|r| r.data["status"] == "backlog") {
        let d = &r.data;
        let due = d["expires_at"].as_str();
        let due = due.and_then(|t| DateTime::parse_from_rfc3339(t).ok());
        let left = due.map(|t| t.to_utc() - Utc::now());
        let soon = left.is_some_and(|t| t > Duration::zero() && t <= Duration::days(2));
        let from = person([&d["assignee"], &d["creator"]][usize::from(d["assignee"].is_null())]);
        let boss = db.person(&from).map(|w| &w.boss);
        if !soon || d["renew_backlog"] == true || from != db.me && boss != Some(&db.me) {
            continue;
        }
        let at = clock(&d["expires_at"]).unwrap_or_default();
        let ask = Ask {
            files: vec![],
            id: format!("backlog-{}", r.id),
            issue: number(&json!(r.id)),
            kind: AskKind::Backlog,
            from,
            to: db.me.clone(),
            asked: db.me.clone(),
            at: String::new(),
            q: t!("sync.keep_2", d = s(&d["title"])),
            cx: t!("sync.without_an_answer_it_is", at = at),
            key: String::new(),
            collection: String::new(),
            opts: [t!("sync.keep"), t!("sync.let_it_go")]
                .map(|x| Opt::new(x, Does::Answer))
                .into(),
            suggested: None,
            keys: vec![],
            facts: vec![],
            pick: Default::default(),
            minutes: None,
            remote: remote(r),
            target: None,
        };
        asks.push((s(&d["expires_at"]), ask, false));
    }
    db.elsewhere = elsewhere.into();
    let waiting: HashMap<&str, u64> = all(CARD)
        .filter_map(|r| Some((r.id.as_str(), r.data["waiting"].as_u64()?)))
        .collect();
    // What holds up the most first, then the nearest deadline, open-ended questions last.
    asks.sort_by_key(|(deadline, a, _)| {
        let waiting = waiting.get(a.id.as_str()).copied().unwrap_or(0);
        (
            std::cmp::Reverse(waiting),
            deadline.is_empty(),
            deadline.clone(),
        )
    });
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
        let cards = cards.filter(|c| c.kind != AskKind::Backlog);
        for card in cards.filter(|c| c.from == to && c.id != id && to != from) {
            let also = t!("sync.waits_for", from = from, to = to);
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
    })
    .into();

    // Only the session that read the answer has the work. That somebody is on the issue proves nothing.
    let mut took: HashMap<&str, (DateTime<Utc>, &Row)> = HashMap::new();
    for session in all("agent_session") {
        for x in session.data["receipts"].as_array().into_iter().flatten() {
            if let (Some(id), Some(at)) = (x["request"].as_str(), read_at(&x["working_at"])) {
                let last = took.entry(id).or_insert((at, session));
                if at > last.0 {
                    *last = (at, session);
                }
            }
        }
    }
    db.handed = all("request")
        .filter(|r| {
            r.data["kind"] == "handoff"
                && matches!(r.data["state"].as_str(), Some("released" | "approved"))
        })
        .filter_map(|r| {
            let (at, session) = took.get(r.id.as_str())?;
            // Done or given on, it is no longer on its way.
            let there = r.data["issue"].is_string() && session.data["issue"] == r.data["issue"];
            let ended = matches!(
                session.data["state"].as_str(),
                None | Some("idle" | "ended")
            );
            (there && !ended).then(|| Handed {
                id: r.id.clone(),
                issue: number(&r.data["issue"]),
                from: person(&r.data["from"]),
                to: person(&session.data["actor"]),
                at: Some(*at),
                seen: read_at(&session.data["last_seen"]),
            })
        })
        .filter(|h| h.from != h.to && ![&h.issue, &h.from, &h.to].iter().any(|x| x.is_empty()))
        .collect();
    for r in all("key_collection") {
        let name = s(&r.data["slug"]);
        let mut letters = name.chars();
        let name = letters
            .next()
            .map(|c| c.to_uppercase().collect::<String>() + letters.as_str())
            .unwrap_or_default();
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
            let min = end.map_or(0, |t| (t.to_utc() - now).num_minutes().max(0));
            let who = person(&l["target"]["actor"]);
            // An agent can be on several computers. A grant is for one of them.
            let actor = all("actor").find(|a| l["target"]["actor"] == a.id.as_str());
            let targets = actor.and_then(|a| a.data["targets"].as_array());
            let mut targets = targets.into_iter().flatten();
            let target = targets.find(|t| t["connection"] == l["target"]["connection"]);
            let machine = target.map_or_else(String::new, |t| s(&t["device_label"]));
            let refs: Vec<&str> = l["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k["ref"].as_str())
                .collect();
            // The request that asked for it, or the handover it came with.
            let asked: Vec<&Row> = all("request")
                .filter(|r| {
                    let batch = &l["batch_id"];
                    batch == r.id.as_str() || !batch.is_null() && *batch == r.data["key_batch_id"]
                })
                .collect();
            let issues: BTreeSet<String> = asked.iter().map(|r| number(&r.data["issue"])).collect();
            let mut issues = issues.into_iter().filter(|i| !i.is_empty());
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
                from: name.clone(),
                until: end.map(|t| t.to_utc()),
                used: read_at(&l["used_at"]).max(read_at(&l["calls"]["last_at"])),
                given: asked
                    .iter()
                    .find_map(|r| r.data["outcome"]["batch"]["minutes"].as_i64()),
                // One, or none that can be named.
                issue: issues
                    .next()
                    .filter(|_| issues.next().is_none())
                    .unwrap_or_default(),
                refs: refs.iter().map(|k| k.to_string()).collect(),
                remote: Some(Remote {
                    id: s(&l["id"]),
                    rev: s(&l["rev"]),
                }),
            });
        }
        db.vault.push(Collection {
            name,
            keys: keys.into_iter().map(|k| (k, String::new())).collect(),
            last: String::new(),
            open_to: {
                let lists = ["visible_to", "writers", "approvers"];
                let named = lists.iter().flat_map(|l| r.data[*l].as_array());
                let mut all: Vec<String> = named
                    .flatten()
                    .chain([&r.data["owner"]])
                    .map(&person)
                    .filter(|p| !p.is_empty())
                    .collect();
                all.sort();
                all.dedup();
                all
            },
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
    // Which page is part of which. Of several links the oldest that leads somewhere counts.
    let key = |v: &Value| Some(v.as_str()?.strip_prefix("page:")?.to_string());
    let mut links: Vec<&Row> = all("memory_edge")
        .filter(|r| r.data["removed"] != true)
        .filter(|r| {
            r.data["predicate"]
                .as_str()
                .is_some_and(|p| p.eq_ignore_ascii_case("part of"))
        })
        .collect();
    links.sort_by(|a, b| a.id.cmp(&b.id));
    let mut part_of: HashMap<String, String> = HashMap::new();
    for r in links {
        if let (Some(from), Some(to)) = (key(&r.data["from"]), key(&r.data["to"]))
            && slugs.contains_key(&*to)
        {
            part_of.entry(from).or_insert(to);
        }
    }
    // Use the same unambiguous local names as the tree, even for two pages with one slug.
    let fact_link = |db: &Db, source: &str| {
        let (kind, id) = source.split_once(':')?;
        let parent = |field: &str| all(kind).find(|r| r.id == id)?.data[field].as_str();
        Some(match kind {
            "page" => FactLink::Page(slugs.get(id)?.clone()),
            "fact" => FactLink::Page(slugs.get(parent("page")?)?.clone()),
            "issue" => FactLink::Issue(numbered(ids.get(id)?)),
            "comment" => FactLink::Issue(numbered(ids.get(parent("issue")?)?)),
            "project" => FactLink::Project(projects.get(id)?.clone()),
            "contact" | "company" | "deal" | "contact_note" => {
                let record = match kind {
                    "contact" => RecordId::new(CrmKind::Contact, id),
                    "company" => RecordId::new(CrmKind::Company, id),
                    "deal" => RecordId::new(CrmKind::Deal, id),
                    _ => {
                        let note = db.notes.iter().find(|n| n.id == id)?;
                        note.about
                            .iter()
                            .find(|r| db.record_name(r).is_some())?
                            .clone()
                    }
                };
                db.record_name(&record)?;
                FactLink::Customer(record)
            }
            _ => return None,
        })
    };
    for r in all("page") {
        let d = &r.data;
        let mut facts: Vec<(String, Fact)> = all("fact")
            .filter(|f| f.data["page"] == r.id.as_str())
            .map(|f| {
                let at = s(&f.data["valid_from"]);
                let day = |v: &Value| v.as_str().and_then(date).map(short);
                let reference = s(&f.data["source_ref"]);
                let author = person(&f.data["author"]);
                let source = f.data["source"]
                    .as_str()
                    .or_else(|| {
                        let page = reference.strip_prefix("page:")?;
                        all("page").find(|r| r.id == page)?.data["title"].as_str()
                    })
                    .or_else(|| db.person(&author).map(|p| p.name.as_str()));
                let fact = Fact {
                    date: day(&f.data["valid_from"]).unwrap_or_default(),
                    text: s(&f.data["text"]),
                    source: source.unwrap_or(t!("inspector.source")).into(),
                    link: fact_link(&db, &reference),
                    quote: f.data["quote"].as_str().map(String::from),
                    byline: format!(
                        "{} · {} · {}",
                        match f.data["kind"].as_str() {
                            Some("decision") => t!("inbox.decision"),
                            Some("correction") => t!("wiki.correction"),
                            Some("learning") => t!("wiki.learning"),
                            Some("note") => t!("contacts.note"),
                            _ => t!("wiki.fact"),
                        },
                        db.name(&author),
                        at.get(..10).unwrap_or(&at)
                    ),
                    superseded: f.data["valid_until"]
                        .as_str()
                        .and_then(|end| end.parse::<zack_proto::Time>().ok())
                        .filter(|end| *end <= Utc::now())
                        .map(|end| short(end.date_naive())),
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
            // [`Db::place_pages`] knows it once all pages are there.
            parent: None,
            part_of: part_of.remove(&r.id),
            id: slug,
            name: s(&d["title"]),
            private: d["scope"] == "private",
            editor: format!(
                "{}, {}",
                db.page_author(&s(&d["author"])),
                worded(&ago(d["updated_at"].as_str().unwrap_or_default()))
            ),
            md: s(&d["markdown"]),
            review: serde_json::from_value(d["review"].clone()).ok(),
            facts: facts.into_iter().map(|f| f.1).collect(),
            back,
            remote: remote(r),
            project: d["project"].as_str().and_then(|p| projects.get(p)).cloned(),
        }));
    }
    db.place_pages();
    for r in all("saved_view").filter(|r| r.data["archived"] != true) {
        let view = read_view(r, &db, &projects);
        db.views.push(view);
    }
    let gone: HashSet<&str> = archived("issue").map(|r| r.id.as_str()).collect();
    db.archive_issues(|i| i.remote.as_ref().is_some_and(|r| gone.contains(&*r.id)));
    for id in shut.iter().filter_map(|id| projects.get(*id)) {
        db.archive_project(id);
    }
    // What the team does not use is not shown. It stays in the replica and on the server.
    let off = all("workspace_parts").next();
    db.off = off.map_or(vec![], |r| crate::state::settings::off(&r.data["off"]));
    db.derive();
    let away = db.archived.iter().flat_map(|a| &a.issues);
    let done = db.issues.iter().chain(away).filter(|i| !i.draft);
    let done = done.filter_map(|i| Some((made[&*i.remote.as_ref()?.id], i.clone())));
    (built.issues, built.rows) = (done.collect(), rows.to_vec());
    db
}

/// The card of finished work: what the agent left, its proof with whose word that is, and where the
/// work can be looked at.
/// What a team set up, each as a record of its own.
fn set_up<'a, T: serde::de::DeserializeOwned + Clone>(
    rows: impl Iterator<Item = &'a Row>,
    actor: Option<Id>,
    now: DateTime<Utc>,
) -> Table<Rec<T>> {
    let one = |r: &Row| crate::model::read([&r.kind, &r.id, &r.rev], &r.data, actor, now);
    rows.filter_map(one).collect()
}
/// The files on a request. What this app does not understand is left out.
fn hung(files: &Value, person: &impl Fn(&Value) -> String) -> Vec<Hung> {
    let one = |f: &Value| {
        Some(Hung {
            id: f["id"].as_str()?.parse().ok()?,
            name: f["name"].as_str()?.to_owned(),
            mime: f["mime"].as_str().unwrap_or_default().to_owned(),
            size: f["size"].as_u64().unwrap_or_default(),
            by: person(&f["by"]),
        })
    };
    files
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(one)
        .collect()
}
fn finished(card: &Value, i: &Issue, person: &impl Fn(&Value) -> String) -> Ask {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let changes = || card["changes"].as_array().into_iter().flatten();
    let field = |name: &str| {
        changes()
            .find(|c| c["field"] == name)
            .map_or(&Value::Null, |c| &c["after"])
    };
    let mut facts = vec![];
    let proof = field("proof");
    facts.push(match proof["note"].as_str() {
        Some(note) => {
            let quote = proof["quote"]
                .as_str()
                .map(|q| t!("sync.quoted", quote = q));
            // An agent that cites a person is still an agent. What it cites stands beside its word.
            let cites = proof["cites"].as_str().map(zack_proto::card::drawn);
            let cites = cites.map_or_else(
                || ".".into(),
                |c| t!("sync.citing", source = zack_i18n::cited(&c)),
            );
            let by = match proof["by"].as_str() {
                Some("pull_request") => t!("sync.github_reported_the_pull").into(),
                Some("person") => t!("sync.a_person_says_so", cites = cites),
                _ => t!("sync.only_the_agent_says_so", cites = cites),
            };
            (
                t!("inspector.proof"),
                format!("{note}{}", quote.unwrap_or_default()),
                by,
            )
        }
        None => (
            t!("inspector.proof"),
            t!("sync.none_was_given").into(),
            String::new(),
        ),
    });
    let place = text(&field("stand")["where"]);
    if !place.is_empty() {
        facts.push((t!("agents.where"), place, String::new()));
    }
    for pr in changes().filter(|c| c["field"] == "pr") {
        let pr = &pr["after"];
        // Earlier review cards carry just a number, state and URL.
        let label = match serde_json::from_value::<zack_proto::PrLink>(pr.clone()) {
            Ok(link) => link.summary(zack_i18n::github::label),
            Err(_) => format!("#{}, {}", pr["number"], worded(&text(&pr["state"]))),
        };
        facts.push((t!("sync.pull_request"), label, text(&pr["url"])));
    }
    Ask {
        pick: Default::default(),
        files: vec![],
        id: text(&card["id"]),
        issue: i.id.clone(),
        kind: AskKind::Review,
        from: person(&card["requester"]),
        to: String::new(),
        asked: person(&card["recipient"]),
        at: ago(&i.up),
        q: text(&card["summary"]),
        cx: String::new(),
        key: String::new(),
        collection: String::new(),
        opts: vec![Opt {
            label: t!("sync.accept").into(),
            sends: None,
            note: t!("sync.closes", issue = i.id),
            on: false,
            does: Does::Answer,
        }],
        suggested: None,
        keys: vec![],
        facts,
        minutes: None,
        remote: None,
        target: None,
    }
}

#[cfg(test)]
mod tests;
