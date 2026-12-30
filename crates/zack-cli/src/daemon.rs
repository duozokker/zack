//! Listener: one stream per profile, and the local line to the sessions that `wake` serves.
use crate::{
    adapters::Homes,
    bridge::{Open, Posted},
    client::{Client, SseParser, backoff},
    error::{Context, Error, Result},
    mcp_stdio::purge_expired,
    os::{self, Listener as Door, service},
    profile::Store,
    road::{
        self,
        gate::{Road, Yes},
        host::Shell,
    },
    runner::Runner,
    screen::desk::{NOT_HERE, Word},
    terms,
    wake::Waker,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    task::JoinSet,
};
use zack_proto::{Hint, Id, Seq, fork};

const BEAT: Duration = Duration::from_secs(30);
/// Three missed keepalives.
const SILENCE: Duration = Duration::from_secs(60);
pub(crate) const MAX_IPC: u64 = 64 * 1024;
pub(crate) const ONLY_A_PERSON: &str =
    "Only a person can do this. Open a terminal on this computer and run it there yourself.";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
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
    /// Goes to another computer. After the reply the line carries what `ssh` says, and nothing else.
    Road {
        to: String,
        /// What the caller says about itself.
        #[serde(default = "yes")]
        agent: bool,
    },
    /// Adds a computer. It answers with every step until the last one, or until the line closes.
    ComputerAdd {
        name: Option<String>,
    },
    ComputerAnswer {
        yes: bool,
        both: bool,
    },
    Computers {
        #[serde(rename = "do")]
        act: Act,
    },
    /// Goes to the screen of a computer, `None`: of this one. After the reply the line carries what
    /// `screen::desk` says.
    Screen {
        to: Option<String>,
        word: Word,
    },
    Screens {
        #[serde(rename = "do")]
        act: ScreenAct,
    },
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ScreenAct {
    List,
    Switch(bool),
    /// `on`: another computer than this one. `id`: the turn that the person saw, and no later one.
    Stop {
        on: Option<String>,
        id: Id,
    },
}
fn yes() -> bool {
    true
}
impl Command {
    /// It lets somebody in, so only a person may say it.
    fn opens(&self) -> bool {
        match self {
            Self::ComputerAdd { .. } | Self::ComputerAnswer { .. } => true,
            Self::Computers { act } => {
                matches!(act, Act::Close(false) | Act::Allow(_) | Act::Agents(true))
            }
            _ => false,
        }
    }
    /// The same for the screen. The app says it without a terminal.
    fn opens_screen(&self) -> bool {
        matches!(
            self,
            Self::Screens {
                act: ScreenAct::Switch(true)
            }
        )
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Act {
    /// Whether agents may work here.
    Agents(bool),
    List,
    /// Another process wrote the key of this computer.
    Again,
    Close(bool),
    Stop(String),
    Allow(String),
    Remove(String),
}

struct Daemon {
    client: Arc<Client>,
    waker: Arc<Waker>,
    road: Arc<Road>,
    peers: AtomicU64,
    id: String,
    /// Bumped by stream hints and reconnects.
    wake: watch::Sender<u64>,
    online: AtomicBool,
    fatal: mpsc::UnboundedSender<Error>,
    stop: tokio::sync::Notify,
}

pub async fn run(store: &Store, id: &str, socket: Option<PathBuf>) -> Result<()> {
    store.load(id)?;
    // The role comes first, so the connection opened below is the one it serves.
    let _role = store
        .try_lock_daemon(id)?
        .ok_or_else(|| Error::invalid(format!("A listener for {id} is already running.")))?;
    let client = Arc::new(Client::open(store.clone(), id)?);
    let socket = socket.unwrap_or_else(|| store.socket(id));
    let listener = os::bind(&socket)?;
    let (fatal, mut failed) = mpsc::unbounded_channel();
    let daemon = Arc::new(Daemon {
        waker: Waker::new(client.clone())?,
        road: Road::new(client.clone(), Arc::new(Shell))?,
        peers: AtomicU64::new(0),
        client,
        id: id.into(),
        wake: watch::channel(0).0,
        online: AtomicBool::new(false),
        fatal,
        stop: Default::default(),
    });
    // Before anything says that this one is there: whoever ends it then finds it ready for that.
    let mut stops = os::Stops::new(false)?;
    eprintln!("Listening for {id} on {}", socket.display());
    let mut tasks = JoinSet::new();
    tasks.spawn(daemon.clone().serve(listener));
    tasks.spawn(daemon.clone().follow());
    tasks.spawn(daemon.clone().tidy());
    tasks.spawn({
        let daemon = daemon.clone();
        async move {
            let hints = daemon.wake.subscribe();
            let error = daemon.waker.clone().run(hints).await;
            let _ = daemon.fatal.send(error);
        }
    });
    tasks.spawn({
        let daemon = daemon.clone();
        async move {
            let error = daemon.road.clone().run().await;
            let _ = daemon.fatal.send(error);
        }
    });
    tasks.spawn({
        let daemon = daemon.clone();
        async move {
            let error = crate::share::run(daemon.client.clone()).await;
            let _ = daemon.fatal.send(error);
        }
    });
    tasks.spawn(daemon.road.desk.clone().watch());
    let runner = Arc::new(Runner::new(daemon.client.clone(), daemon.waker.clone())?);
    // On Windows nothing could end what it starts.
    if !cfg!(windows) {
        let (daemon, runner) = (daemon.clone(), runner.clone());
        tasks.spawn(async move {
            let error = runner.run(daemon.wake.subscribe()).await;
            let _ = daemon.fatal.send(error);
        });
    }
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
    os::unbind(&socket);
    if result.as_ref().is_err_and(Error::is_final) {
        runner.close().await;
    }
    if result.is_ok() {
        // Tells people the truth right away instead of after the 90 s staleness limit.
        let _ = tokio::time::timeout(Duration::from_secs(3), daemon.waker.goodbye()).await;
    }
    result
}
impl Daemon {
    async fn follow(self: Arc<Self>) {
        let mut attempt = 0;
        let mut last = Seq::ZERO;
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
        self.road.look();
        let mut parser = SseParser::default();
        loop {
            let chunk = tokio::time::timeout(SILENCE, response.chunk())
                .await
                .map_err(|_| Error::Network("no keepalive".into()))?
                .map_err(|_| Error::Network("connection lost".into()))?;
            let Some(chunk) = chunk else { return Ok(()) };
            *attempt = 0;
            for event in parser.push(&chunk) {
                if event.event == "computers" {
                    self.road.look();
                }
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

    async fn tidy(self: Arc<Self>) {
        while !self.replaced() {
            purge_expired(self.client.store(), &self.id);
            tokio::time::sleep(BEAT).await;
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
        let caller = os::caller(&stream);
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        let Some(first) = line(&mut read).await else {
            return;
        };
        match serde_json::from_str(&first) {
            Ok(Command::Road { to, agent }) => {
                let agent = agent || road::is_agent_at(caller);
                return self.road.go(&to, agent, read, write).await;
            }
            Ok(Command::Screen { to, word }) => {
                let to = to.as_deref();
                let agent = road::in_agent_at(caller);
                return self.road.go_to_screen(to, agent, word, read, write).await;
            }
            _ => {}
        }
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
            () = self.clone().hear((id, caller), first, read, to) => {}
        }
        self.waker.detach(id);
    }
    async fn hear(
        self: Arc<Self>,
        (id, caller): (u64, Option<u32>),
        first: String,
        mut read: impl tokio::io::AsyncBufRead + Unpin,
        to: mpsc::UnboundedSender<Value>,
    ) {
        let mut next = Some(first);
        // What a person says to a new computer. It ends with this line.
        let mut answers = None;
        let mut adding = JoinSet::new();
        while let Some(text) = next {
            let reply = match serde_json::from_str(&text) {
                Ok(command) if Command::opens(&command) && road::is_agent_at(caller) => {
                    json!({"error":ONLY_A_PERSON})
                }
                Ok(command) if command.opens_screen() && road::in_agent_at(caller) => {
                    json!({"error":ONLY_A_PERSON})
                }
                // While an agent acts here, nobody can tell whose hand it was.
                Ok(command)
                    if (command.opens() || command.opens_screen())
                        && self.road.desk.is_driven() =>
                {
                    json!({"error":NOT_HERE})
                }
                Ok(Command::Attach { open }) => {
                    self.waker.attach(id, &to, open);
                    Value::Null
                }
                Ok(Command::Posted { wake, result }) => {
                    self.waker.posted(wake, result);
                    Value::Null
                }
                Ok(Command::ComputerAdd { name }) => {
                    let (answer, heard) = mpsc::channel(1);
                    answers = Some(answer);
                    let (road, to) = (self.road.clone(), to.clone());
                    adding.spawn(async move {
                        if let Err(e) = road.add(name, &to, heard).await {
                            let _ = to.send(json!({"error":e.to_string()}));
                        }
                    });
                    Value::Null
                }
                Ok(Command::ComputerAnswer { yes, both }) => {
                    if let Some(answer) = &answers {
                        let _ = answer.try_send(Yes { yes, both });
                    }
                    Value::Null
                }
                Ok(Command::Computers { act }) => {
                    let road = &self.road;
                    let done = match act {
                        Act::List => road.status().await,
                        Act::Again => road.again().map(|()| json!({})),
                        Act::Close(closed) => road.close(closed).await.map(|()| json!({})),
                        Act::Stop(name) => road.stop(&name, false).await.map(|()| json!({})),
                        Act::Agents(allowed) => road.agents(allowed).await.map(|()| json!({})),
                        Act::Allow(name) => road.allow(&name).await.map(|()| json!({})),
                        Act::Remove(name) => road.stop(&name, true).await.map(|()| json!({})),
                    };
                    done.unwrap_or_else(|e| json!({"error":e.to_string()}))
                }
                Ok(Command::Screens { act }) => {
                    let done = match act {
                        // It works without other computers as well.
                        ScreenAct::List => self.road.screens().await,
                        ScreenAct::Switch(on) => self.road.screen(on).await.map(|()| json!({})),
                        ScreenAct::Stop { on, id } => {
                            let done = self.road.stop_screen(on.as_deref(), id).await;
                            done.map(|()| json!({}))
                        }
                    };
                    done.unwrap_or_else(|e| json!({"error":e.to_string()}))
                }
                Ok(Command::Road { .. } | Command::Screen { .. }) => {
                    json!({"error":"only as the first word"})
                }
                Ok(Command::Status) => {
                    // The caller sees the older connection below and waits for the next listener.
                    self.replaced();
                    json!({"ok":true,"profile_id":self.id,"pid":std::process::id(),
                        "connection_id":self.client.connection(),
                        "temporary":std::env::var_os(TEMPORARY).is_some(),
                        "online":self.online.load(Ordering::Relaxed),
                        "reachable":self.road.is_reachable().await})
                }
                Ok(Command::Stop) => {
                    self.stop.notify_one();
                    json!({"ok":true})
                }
                Err(e) => json!({"error":e.to_string()}),
            };
            if !reply.is_null() {
                let _ = to.send(reply);
            }
            next = line(&mut read).await;
        }
    }
}
async fn line(read: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> Option<String> {
    let mut line = String::new();
    let read = read.take(MAX_IPC).read_line(&mut line).await;
    (read.is_ok_and(|n| n > 0) && line.ends_with('\n')).then_some(line)
}

/// One request to the local listener. Fails unless this user runs it.
pub async fn ask(socket: &Path, request: &Value) -> Result<Value> {
    ask_for(socket, request, 5).await
}
/// The same for one that takes longer than a moment.
pub async fn ask_for(socket: &Path, request: &Value, seconds: u64) -> Result<Value> {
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
    let line = tokio::time::timeout(Duration::from_secs(seconds), exchange)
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
/// Whether the listener of this profile answers.
pub async fn runs(store: &Store, id: &str) -> bool {
    let found = status(store, id, &store.socket(id)).await;
    matches!(found, Ok(Listener::Ready(_)))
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
/// Set for a listener that an agent ends together with itself.
const TEMPORARY: &str = "ZACK_TEMPORARY";
/// An error if this one, by its own words, does not outlive an agent.
pub fn lasting(status: &Value) -> Result<()> {
    const UNTIL: &str = "Answers reach this computer until you close the agent that started the listener. Then run zack doctor in a terminal.";
    (status["temporary"] != true)
        .then_some(())
        .ok_or_else(|| Error::invalid(UNTIL))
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
    let asked = match socket {
        None => service::wake(store, id).await,
        Some(_) => None,
    };
    if let Some(Ok(())) = asked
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
    // Only the listener needs our Secret Service bus. Keep it out of agent environments.
    #[cfg(target_os = "linux")]
    if let Some(bus) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") {
        command.env("DBUS_SESSION_BUS_ADDRESS", bus);
    }
    if asked.is_some() && os::is_bound() {
        command.env(TEMPORARY, "1");
    }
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
        (_, Ok(Some(status))) => lasting(&status).map_err(|e| e.to_string()),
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
