//! Listener: one stream per profile, exact local wake-up for registered agent sessions.
use crate::{
    adapters::Homes,
    bridge::{Open, Posted},
    client::{Client, SseParser, backoff},
    dir::{Access, Dir},
    door::own,
    error::{Context, Error, Result},
    mcp_stdio::purge_expired,
    os::{self, Listener as Door, service},
    profile::Store,
    terms,
    wake::Waker,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    task::{AbortHandle, JoinSet},
};
use zack_proto::{
    AgentSession, ErrorCode, Hint, Id, Presence, Ref, Seq, Signal, SignalKind as Kind, WaitPage,
    fork,
};

const BEAT: Duration = Duration::from_secs(30);
/// Three missed keepalives.
const SILENCE: Duration = Duration::from_secs(60);
const HOOK_LIMIT: Duration = Duration::from_secs(300);
pub(crate) const MAX_IPC: u64 = 64 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub session_id: Id,
    pub hook_cmd: PathBuf,
    #[serde(default)]
    pub hook_args: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default = "working")]
    pub state: Presence,
    /// Last range the server confirmed as acknowledged.
    #[serde(default)]
    pub confirmed: Seq,
}
const fn working() -> Presence {
    Presence::Working
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Register {
        session_id: Id,
        hook_cmd: PathBuf,
        #[serde(default)]
        hook_args: Vec<String>,
        #[serde(default)]
        capabilities: Vec<String>,
        #[serde(default = "working")]
        state: Presence,
    },
    Unregister {
        session_id: Id,
    },
    State {
        session_id: Id,
        state: Presence,
    },
    /// Every session that is open on this line now. Has no reply.
    Attach {
        open: Vec<Open>,
    },
    /// What became of a text that this listener sent down the line. Has no reply.
    Posted {
        wake: Id,
        result: Posted,
    },
    Status,
    Stop,
}
/// Everything a hook receives. The adapter reads content through its own authorized calls.
#[derive(Serialize)]
struct Notification<'a> {
    r#type: &'static str,
    profile_id: &'a str,
    session_id: Id,
    seq: Seq,
    ordinal: u32,
    event_id: Id,
    kind: Kind,
    subject: &'a Ref,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Effect {
    session_id: Id,
    seq: Seq,
    ordinal: u32,
}

/// Append-only record of hooks that succeeded, synced before anything is acknowledged.
struct Journal {
    dir: Dir,
    done: HashSet<Effect>,
}
const JOURNAL: &str = "journal.jsonl";
const SESSIONS: &str = "sessions.json";
impl Journal {
    fn open(dir: Dir, sessions: &BTreeMap<Id, Session>) -> Result<Self> {
        let bytes = match dir.read_private(JOURNAL) {
            Err(e) if e.is_not_found() => Default::default(),
            bytes => bytes?,
        };
        // A crash can cut the last line. That effect was never confirmed, so it runs again.
        let done: HashSet<Effect> = String::from_utf8_lossy(&bytes)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .filter(|e: &Effect| {
                sessions
                    .get(&e.session_id)
                    .is_some_and(|s| e.seq > s.confirmed)
            })
            .collect();
        let journal = Self { dir, done };
        let text: String = journal
            .done
            .iter()
            .map(|e| format!("{}\n", json!(e)))
            .collect();
        own::write(&journal.dir, JOURNAL, text.as_bytes())?;
        Ok(journal)
    }
    fn record(&mut self, effect: Effect) -> Result<()> {
        let mut file = self.dir.private_file(JOURNAL, Access::Append)?;
        file.write_all(format!("{}\n", json!(effect)).as_bytes())
            .at("journal")?;
        file.sync_data().at("journal")?;
        self.done.insert(effect);
        Ok(())
    }
}

struct Daemon {
    client: Arc<Client>,
    waker: Arc<Waker>,
    peers: AtomicU64,
    id: String,
    dir: Dir,
    sessions: Mutex<BTreeMap<Id, Session>>,
    workers: Mutex<BTreeMap<Id, AbortHandle>>,
    journal: Mutex<Journal>,
    /// Bumped by stream hints and reconnects. Every worker drains after a change.
    wake: watch::Sender<u64>,
    beat: watch::Sender<u64>,
    online: AtomicBool,
    fatal: mpsc::UnboundedSender<Error>,
    stop: tokio::sync::Notify,
}
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Sessions = BTreeMap<Id, Session>;
fn load_sessions(dir: &Dir) -> Result<Option<Sessions>> {
    match dir.read_private(SESSIONS) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| Error::invalid("sessions.json is not valid")),
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(e),
    }
}
fn save_sessions(dir: &Dir, sessions: &Sessions) -> Result<()> {
    let bytes = serde_json::to_vec(sessions).map_err(|_| Error::invalid("sessions"))?;
    own::write(dir, SESSIONS, &bytes)
}
/// Delivery state belongs to one connection, because the server counts acknowledgements per
/// connection. After a new sign-in the registered hooks carry over and their cursors restart.
/// Called with the listener role held, so no other process uses the older state.
fn delivery_state(profile: &Dir, connection: Id) -> Result<(Dir, Sessions)> {
    let all = profile.private_child("connections")?;
    let dir = all.private_child(connection.to_string())?;
    let older: Vec<Dir> = all
        .names()?
        .iter()
        .filter(|name| {
            let id = name.to_str().and_then(|n| n.parse::<Id>().ok());
            id.is_some_and(|id| id != connection)
        })
        .filter_map(|name| all.own_child(name).ok())
        .collect();
    let sessions = match load_sessions(&dir)? {
        Some(sessions) => sessions,
        None => {
            let mut sessions = Sessions::new();
            // Before connections had their own directory, the state was in the profile's.
            for old in older.iter().chain([profile]) {
                sessions.extend(load_sessions(old)?.unwrap_or_default());
            }
            for session in sessions.values_mut() {
                session.confirmed = Seq::ZERO;
            }
            save_sessions(&dir, &sessions)?;
            sessions
        }
    };
    for old in older {
        own::remove_tree(&all, old.path().file_name().unwrap_or_default())?;
    }
    for name in [SESSIONS, JOURNAL] {
        match own::remove(profile, name) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e).at(name),
            _ => {}
        }
    }
    Ok((dir, sessions))
}

pub async fn run(store: &Store, id: &str, socket: Option<PathBuf>) -> Result<()> {
    store.load(id)?;
    // The role comes first, so the connection opened below is the one it serves.
    let role = store
        .try_lock_daemon(id)?
        .ok_or_else(|| Error::invalid(format!("A listener for {id} is already running.")))?;
    let client = Arc::new(Client::open(store.clone(), id)?);
    let (dir, sessions) = delivery_state(role.dir(), client.connection())?;
    let journal = Journal::open(dir.clone(), &sessions)?;
    let socket = socket.unwrap_or_else(|| store.socket(id));
    let listener = os::bind(&socket)?;
    let (fatal, mut failed) = mpsc::unbounded_channel();
    let daemon = Arc::new(Daemon {
        waker: Waker::new(client.clone())?,
        peers: AtomicU64::new(0),
        client,
        id: id.into(),
        dir,
        sessions: Mutex::new(sessions),
        workers: Default::default(),
        journal: Mutex::new(journal),
        wake: watch::channel(0).0,
        beat: watch::channel(0).0,
        online: AtomicBool::new(false),
        fatal,
        stop: Default::default(),
    });
    eprintln!("Listening for {id} on {}", socket.display());
    let mut tasks = JoinSet::new();
    let known: Vec<Id> = held(&daemon.sessions).keys().copied().collect();
    for session in known {
        daemon.clone().start_worker(session);
    }
    tasks.spawn(daemon.clone().serve(listener));
    tasks.spawn(daemon.clone().follow());
    tasks.spawn(daemon.clone().beats());
    tasks.spawn({
        let daemon = daemon.clone();
        async move {
            let hints = daemon.wake.subscribe();
            let error = daemon.waker.clone().run(hints).await;
            let _ = daemon.fatal.send(error);
        }
    });
    let mut stops = os::Stops::new(false)?;
    let result = tokio::select! {
        Some(error) = failed.recv() => Err(error),
        // A task reports why before it ends, but its end can be noticed first.
        _ = tasks.join_next() => Err(failed
            .try_recv()
            .unwrap_or_else(|_| Error::invalid("The listener stopped unexpectedly."))),
        _ = stops.next() => Ok(()),
        _ = daemon.stop.notified() => Ok(()),
    };
    tasks.shutdown().await;
    for (_, worker) in std::mem::take(&mut *held(&daemon.workers)) {
        worker.abort();
    }
    os::unbind(&socket);
    if result.is_ok() {
        // Tells people the truth right away instead of after the 90 s staleness limit.
        let last = async { tokio::join!(daemon.beat_all(false), daemon.waker.goodbye()) };
        let _ = tokio::time::timeout(Duration::from_secs(3), last).await;
    }
    result
}
impl Daemon {
    async fn follow(self: Arc<Self>) {
        let mut attempt = 0;
        let mut last = self.client.profile().signal_seq;
        loop {
            match self.follow_once(&mut last, &mut attempt).await {
                Err(e) if e.is_final() => {
                    let _ = self.fatal.send(e);
                    return;
                }
                Err(e) => eprintln!("Stream: {e}"),
                Ok(()) => {}
            }
            self.online.store(false, Ordering::Relaxed);
            tokio::time::sleep(backoff(attempt)).await;
            attempt += 1;
        }
    }
    async fn follow_once(&self, last: &mut Seq, attempt: &mut u32) -> Result<()> {
        let mut response = self.client.stream(*last).await?;
        self.online.store(true, Ordering::Relaxed);
        // Hints sent while disconnected are gone, so every connection starts with a drain.
        self.wake.send_modify(|n| *n += 1);
        let mut parser = SseParser::default();
        loop {
            let chunk = tokio::time::timeout(SILENCE, response.chunk())
                .await
                .map_err(|_| Error::Network("no keepalive".into()))?
                .map_err(|_| Error::Network("connection lost".into()))?;
            let Some(chunk) = chunk else { return Ok(()) };
            *attempt = 0;
            for event in parser.push(&chunk) {
                if event.event != "change" {
                    continue;
                }
                if let Ok(hint) = serde_json::from_str::<Hint>(&event.data) {
                    *last = hint.through;
                    self.wake.send_modify(|n| *n += 1);
                }
            }
        }
    }

    async fn beats(self: Arc<Self>) {
        let mut changed = self.beat.subscribe();
        loop {
            changed.borrow_and_update();
            if self.replaced() {
                return;
            }
            purge_expired(self.client.store(), &self.id);
            self.beat_all(true).await;
            let _ = tokio::time::timeout(BEAT, changed.changed()).await;
        }
    }
    /// Ends this process once a new sign-in took over the profile. Its replacement starts
    /// with the new connection.
    fn replaced(&self) -> bool {
        match self.client.check_pinned() {
            Err(e) if e.is_final() => {
                let _ = self.fatal.send(e);
                true
            }
            _ => false,
        }
    }
    async fn beat_all(&self, listener: bool) {
        let sessions: Vec<(Id, Presence)> = held(&self.sessions)
            .values()
            .map(|s| (s.session_id, s.state))
            .collect();
        for (id, state) in sessions {
            let state = if listener { state } else { Presence::Idle };
            if let Err(e) = self.beat_one(id, state, listener).await {
                eprintln!("Heartbeat {id}: {e}");
            }
        }
    }
    async fn beat_one(&self, id: Id, state: Presence, listener: bool) -> Result<AgentSession> {
        let input = json!({"session_id":id,"state":state,"listener":listener});
        self.client
            .call_op("session.beat", &input, None)
            .await?
            .parse()
    }

    fn start_worker(self: Arc<Self>, session: Id) {
        let daemon = self.clone();
        let task = tokio::spawn(async move { daemon.work(session).await });
        if let Some(old) = held(&self.workers).insert(session, task.abort_handle()) {
            old.abort();
        }
    }
    async fn work(&self, session: Id) {
        let mut wake = self.wake.subscribe();
        let mut attempt = 0;
        loop {
            wake.borrow_and_update();
            match self.drain(session).await {
                Ok(()) => {
                    attempt = 0;
                    // The timeout recovers a hint that was dropped on a live connection.
                    let _ = tokio::time::timeout(SILENCE, wake.changed()).await;
                }
                Err(e) if e.is_final() => {
                    let _ = self.fatal.send(e);
                    return;
                }
                Err(e) => {
                    eprintln!("Session {session}: {e}");
                    tokio::time::sleep(backoff(attempt)).await;
                    attempt += 1;
                }
            }
        }
    }
    /// Delivers in order from the server's acknowledged cursor. An error leaves the page
    /// unacknowledged, and the journal suppresses the effects that already succeeded.
    async fn drain(&self, session: Id) -> Result<()> {
        let Some(state) = held(&self.sessions).get(&session).map(|s| s.state) else {
            return Ok(());
        };
        let mut since = self.beat_one(session, state, true).await?.acked;
        let mut recovering = false;
        loop {
            let input = json!({"since":since,"seconds":0,"session_id":session});
            let page: WaitPage = match self.client.call_op("request.wait", &input, None).await {
                Err(e) if e.api_code() == Some(ErrorCode::CursorExpired) && !recovering => {
                    self.client.call_op("prime", &json!({}), None).await?;
                    self.client
                        .call_op("request.list", &json!({}), None)
                        .await?;
                    since = Seq::ZERO;
                    recovering = true;
                    continue;
                }
                reply => reply?.parse()?,
            };
            for signal in &page.items {
                self.deliver(session, signal).await?;
            }
            let moved = page.cursor > since || !page.items.is_empty();
            match &page.receipt {
                Some(receipt) if moved => {
                    let input =
                        json!({"session_id":session,"through":page.cursor,"receipt":receipt});
                    self.client.call_op("request.ack", &input, None).await?;
                    self.confirm(session, page.cursor).await?;
                }
                // Recovery pages are covered by one receipt on the last page.
                None if moved && !page.more => {
                    return Err(Error::Network("The server sent no receipt.".into()));
                }
                _ => {}
            }
            if !page.more {
                return Ok(());
            }
            if !moved {
                return Err(Error::Network("The server sent no progress.".into()));
            }
            since = page.cursor;
        }
    }
    async fn deliver(&self, session: Id, signal: &Signal) -> Result<()> {
        let effect = Effect {
            session_id: session,
            seq: signal.seq,
            ordinal: signal.ordinal,
        };
        let Some(target) = held(&self.sessions).get(&session).cloned() else {
            return Err(Error::invalid("session was unregistered"));
        };
        if signal.seq <= target.confirmed || held(&self.journal).done.contains(&effect) {
            return Ok(());
        }
        let notification = json!(Notification {
            r#type: "signal",
            profile_id: &self.id,
            session_id: session,
            seq: signal.seq,
            ordinal: signal.ordinal,
            event_id: signal.event_id,
            kind: signal.kind,
            subject: &signal.subject,
        });
        run_hook(&target, &format!("{notification}\n")).await?;
        held(&self.journal).record(effect)
    }
    async fn confirm(&self, session: Id, through: Seq) -> Result<()> {
        let lowest = {
            let mut sessions = held(&self.sessions);
            if let Some(s) = sessions.get_mut(&session) {
                s.confirmed = s.confirmed.max(through);
            }
            self.persist(&sessions)?;
            sessions.values().map(|s| s.confirmed).min()
        };
        held(&self.journal)
            .done
            .retain(|e| e.session_id != session || e.seq > through);
        let Some(lowest) = lowest else { return Ok(()) };
        if lowest > self.client.profile().signal_seq {
            self.client
                .update(|p| p.signal_seq = p.signal_seq.max(lowest))
                .await?;
        }
        Ok(())
    }
    fn persist(&self, sessions: &BTreeMap<Id, Session>) -> Result<()> {
        save_sessions(&self.dir, sessions)
    }

    async fn serve(self: Arc<Self>, mut listener: Door) {
        let mut peers = JoinSet::new();
        loop {
            tokio::select! {
                accepted = os::accept(&mut listener) => match accepted {
                    Ok(stream) => {
                        peers.spawn(self.clone().peer(stream));
                    }
                    Err(e) => {
                        eprintln!("Local socket: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                },
                Some(_) = peers.join_next() => {}
            }
        }
    }
    async fn peer(self: Arc<Self>, stream: os::Line) {
        if !os::same_user(&stream) {
            return;
        }
        let (read, mut write) = stream.into_split();
        // Replies and texts for the sessions behind this line share it.
        let (to, mut lines) = mpsc::unbounded_channel::<Value>();
        let writer = async move {
            while let Some(line) = lines.recv().await {
                if write
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
            }
        };
        let id = self.peers.fetch_add(1, Ordering::Relaxed);
        tokio::select! {
            () = writer => {}
            () = self.clone().hear(id, read, to) => {}
        }
        self.waker.detach(id);
    }
    async fn hear(
        self: Arc<Self>,
        id: u64,
        read: impl tokio::io::AsyncRead + Unpin,
        to: mpsc::UnboundedSender<Value>,
    ) {
        let mut read = BufReader::new(read);
        loop {
            let mut line = String::new();
            match (&mut read).take(MAX_IPC).read_line(&mut line).await {
                Ok(n) if n > 0 && line.ends_with('\n') => {}
                _ => return,
            }
            let reply = match serde_json::from_str(&line) {
                Ok(Command::Attach { open }) => {
                    self.waker.attach(id, &to, open);
                    continue;
                }
                Ok(Command::Posted { wake, result }) => {
                    self.waker.posted(wake, result);
                    continue;
                }
                Ok(command) => self
                    .clone()
                    .handle(command)
                    .unwrap_or_else(|e| json!({"error":e.to_string()})),
                Err(e) => json!({"error":e.to_string()}),
            };
            let _ = to.send(reply);
        }
    }
    fn handle(self: Arc<Self>, command: Command) -> Result<Value> {
        match command {
            Command::Status => {
                // The caller sees the older connection below and waits for the next listener.
                self.replaced();
                let sessions = held(&self.sessions);
                Ok(
                    json!({"ok":true,"profile_id":self.id,"pid":std::process::id(),
                    "connection_id":self.client.connection(),
                    "online":self.online.load(Ordering::Relaxed),
                    "sessions":sessions.keys().collect::<Vec<_>>()}),
                )
            }
            Command::Register {
                session_id,
                hook_cmd,
                hook_args,
                capabilities,
                state,
            } => {
                if !(hook_cmd.is_absolute() && os::runnable(&hook_cmd)) {
                    return Err(Error::invalid(
                        "hook_cmd must be the absolute path of an executable",
                    ));
                }
                {
                    let mut sessions = held(&self.sessions);
                    let confirmed = sessions.get(&session_id).map_or(Seq::ZERO, |s| s.confirmed);
                    let session = Session {
                        session_id,
                        hook_cmd,
                        hook_args,
                        capabilities,
                        state,
                        confirmed,
                    };
                    sessions.insert(session_id, session);
                    self.persist(&sessions)?;
                }
                self.clone().start_worker(session_id);
                Ok(json!({"ok":true,"session_id":session_id}))
            }
            Command::State { session_id, state } => {
                let mut sessions = held(&self.sessions);
                let session = sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| Error::invalid("unknown session"))?;
                session.state = state;
                self.persist(&sessions)?;
                self.beat.send_modify(|n| *n += 1);
                Ok(json!({"ok":true}))
            }
            Command::Unregister { session_id } => {
                let mut sessions = held(&self.sessions);
                sessions.remove(&session_id);
                self.persist(&sessions)?;
                if let Some(worker) = held(&self.workers).remove(&session_id) {
                    worker.abort();
                }
                Ok(json!({"ok":true}))
            }
            Command::Attach { .. } | Command::Posted { .. } => Ok(Value::Null),
            Command::Stop => {
                self.stop.notify_one();
                Ok(json!({"ok":true}))
            }
        }
    }
}

/// Runs the locally registered command. Exit 0 means it durably took over the event.
pub async fn run_hook(session: &Session, input: &str) -> Result<()> {
    let name = session.hook_cmd.display().to_string();
    let mut command = std::process::Command::new(&session.hook_cmd);
    terms::clean(&mut command);
    let mut command = tokio::process::Command::from(command);
    command
        .args(&session.hook_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().at(&name)?;
    let stdin = child.stdin.take();
    let exchange = async {
        let written = match stdin {
            Some(mut stdin) => match stdin.write_all(input.as_bytes()).await {
                Ok(()) => stdin.shutdown().await,
                failed => failed,
            },
            None => Err(ErrorKind::BrokenPipe.into()),
        };
        // Its own status explains more than the broken pipe that a failing hook leaves.
        (child.wait().await, written)
    };
    let (status, written) = tokio::time::timeout(HOOK_LIMIT, exchange)
        .await
        .map_err(|_| Error::invalid(format!("{name} did not finish in five minutes")))?;
    let status = status.at(&name)?;
    if !status.success() {
        return Err(Error::invalid(format!("{name} failed with {status}")));
    }
    written.at(format!("{name} did not read its notification"))
}

/// One request to the local listener. Fails unless this user runs it.
pub async fn ask(socket: &Path, request: &Value) -> Result<Value> {
    let exchange = async {
        let mut stream = os::connect(socket).await?;
        if !os::same_user(&stream) {
            return Ok(None);
        }
        stream.write_all(format!("{request}\n").as_bytes()).await?;
        let mut line = String::new();
        BufReader::new(stream)
            .take(MAX_IPC)
            .read_line(&mut line)
            .await?;
        if line.is_empty() {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        std::io::Result::Ok(Some(line))
    };
    let line = tokio::time::timeout(Duration::from_secs(5), exchange)
        .await
        .map_err(|_| Error::invalid("The listener did not answer."))?
        .at(socket.display())?
        .ok_or_else(|| {
            Error::invalid(format!(
                "{} is served by another account.",
                socket.display()
            ))
        })?;
    serde_json::from_str(&line).map_err(|_| Error::invalid("The listener sent an invalid reply."))
}
/// Who answers on a socket.
enum Listener {
    /// The expected profile on its current connection.
    Ready(Value),
    /// The expected profile on a connection that was replaced. It is about to end.
    Outdated,
    Other,
}
async fn status(store: &Store, id: &str, socket: &Path) -> Result<Listener> {
    let status = ask(socket, &json!({"type":"status"})).await?;
    if status["ok"] != true || status["profile_id"] != id {
        return Ok(Listener::Other);
    }
    if status["connection_id"] == json!(store.load(id)?.connection_id) {
        Ok(Listener::Ready(status))
    } else {
        Ok(Listener::Outdated)
    }
}
async fn wait_ready(store: &Store, id: &str, socket: &Path) -> Option<Value> {
    for _ in 0..50 {
        if let Ok(Listener::Ready(status)) = status(store, id, socket).await {
            return Some(status);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}
pub async fn start_detached(
    store: &Store,
    id: &str,
    exe: &Path,
    socket: Option<PathBuf>,
) -> Result<Value> {
    let path = socket.clone().unwrap_or_else(|| store.socket(id));
    match status(store, id, &path).await {
        Ok(Listener::Ready(status)) => return Ok(status),
        Ok(Listener::Other) => {
            return Err(Error::invalid(format!(
                "{} is used by something other than the listener for {id}.",
                path.display()
            )));
        }
        Ok(Listener::Outdated) => {
            for _ in 0..50 {
                if store.try_lock_daemon(id)?.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        // Nobody listens there yet.
        Err(Error::Io { .. }) => {}
        Err(e) => return Err(e),
    }
    // Where a listener would end together with whoever starts it here, only the system can do it.
    if socket.is_none()
        && let Some(asked) = service::wake(store, id).await
        && asked.is_ok()
        && let Some(status) = wait_ready(store, id, &path).await
    {
        return Ok(status);
    }
    let mut command = std::process::Command::new(exe);
    command.args(["--profile", id, "daemon", "--foreground"]);
    if let Some(socket) = &socket {
        command.arg("--socket").arg(socket);
    }
    terms::clean(&mut command)
        .env("ZACK_HOME", store.root())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    os::own_group(&mut command);
    fork::patiently(|| command.spawn()).at(exe.display())?;
    wait_ready(store, id, &path).await.ok_or_else(|| {
        Error::invalid(format!(
            "The listener did not start. To see why, run zack daemon --foreground --profile {id}"
        ))
    })
}

/// An error says what is missing, for the connect report. A listener that starts on its own is
/// the normal case and needs no words.
pub async fn ensure_running(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
    changed: bool,
) -> std::result::Result<(), String> {
    const LATER: &str = "New answers arrive when an agent starts its next session.";
    if homes.isolated {
        return Ok(());
    }
    let socket = store.socket(id);
    let outdated = matches!(status(store, id, &socket).await, Ok(Listener::Outdated));
    let service = service::start(store, id, homes, changed, outdated).await;
    let ready = match &service {
        Ok(_) => Ok(wait_ready(store, id, &socket).await),
        // The service manager is out of reach, for example over SSH. A detached listener lasts
        // until sign-out.
        Err(_) => start_detached(store, id, exe, None).await.map(Some),
    };
    match (service, ready) {
        (_, Ok(Some(_))) => Ok(()),
        (Ok(_), _) => Err(format!("The listener does not answer. {LATER}")),
        (Err(e), Ok(None)) => Err(format!("The listener does not run. {LATER} {e}")),
        (Err(e), Err(why)) => Err(format!("The listener does not run. {LATER} {e} {why}")),
    }
}
/// Ends a listener that no service manager looks after. None may be running. An error says that one
/// still is, or why nobody can tell.
pub async fn stop(store: &Store, id: &str) -> std::result::Result<(), String> {
    // Its answer may be lost, because it ends. The lock tells for sure.
    let _ = ask(&store.socket(id), &json!({"type":"stop"})).await;
    for _ in 0..50 {
        match store.try_lock_daemon(id) {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(why) => {
                return Err(format!(
                    "The listener of {id} may still run, because nobody can tell. {why}"
                ));
            }
        }
    }
    Err(format!("The listener of {id} still runs"))
}
