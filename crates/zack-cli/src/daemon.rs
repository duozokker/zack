//! Listener: one stream per profile, and the local line to the sessions that `wake` serves.
use crate::{
    adapters::Homes,
    bridge::{Open, Posted},
    client::{Client, SseParser, backoff},
    dir::effective_uid,
    door::{Ours, take},
    error::{Context, Error, Result},
    mcp_stdio::purge_expired,
    profile::{Store, valid_profile_id},
    terms,
    wake::Waker,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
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
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch},
    task::JoinSet,
};
use zack_proto::{Hint, Id, Seq, fork};

const BEAT: Duration = Duration::from_secs(30);
/// Three missed keepalives.
const SILENCE: Duration = Duration::from_secs(60);
pub(crate) const MAX_IPC: u64 = 64 * 1024;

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
}

struct Daemon {
    client: Arc<Client>,
    waker: Arc<Waker>,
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
    let listener = bind(&socket)?;
    let (fatal, mut failed) = mpsc::unbounded_channel();
    let daemon = Arc::new(Daemon {
        waker: Waker::new(client.clone())?,
        peers: AtomicU64::new(0),
        client,
        id: id.into(),
        wake: watch::channel(0).0,
        online: AtomicBool::new(false),
        fatal,
        stop: Default::default(),
    });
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
    let mut int = signal(SignalKind::interrupt()).at("signal")?;
    let mut term = signal(SignalKind::terminate()).at("signal")?;
    let result = tokio::select! {
        Some(error) = failed.recv() => Err(error),
        // A task reports why before it ends, but its end can be noticed first.
        _ = tasks.join_next() => Err(failed
            .try_recv()
            .unwrap_or_else(|_| Error::invalid("The listener stopped unexpectedly."))),
        _ = int.recv() => Ok(()),
        _ = daemon.stop.notified() => Ok(()),
        _ = term.recv() => Ok(()),
    };
    tasks.shutdown().await;
    let _ = take(&socket, Ours::Socket);
    if result.is_ok() {
        // Tells people the truth right away instead of after the 90 s staleness limit.
        let _ = tokio::time::timeout(Duration::from_secs(3), daemon.waker.goodbye()).await;
    }
    result
}
/// Called with the listener role held, so a leftover socket has no owner.
fn bind(path: &Path) -> Result<UnixListener> {
    if let Ok(meta) = path.symlink_metadata() {
        use std::os::unix::fs::FileTypeExt;
        if !meta.file_type().is_socket() {
            return Err(Error::invalid(format!(
                "{} is not a socket.",
                path.display()
            )));
        }
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(Error::invalid(format!("{} is in use.", path.display())));
        }
        take(path, Ours::Socket).at(path.display())?;
    }
    let listener = UnixListener::bind(path).at(path.display())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).at(path.display())?;
    Ok(listener)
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

    async fn serve(self: Arc<Self>, listener: UnixListener) {
        let mut peers = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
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
    async fn peer(self: Arc<Self>, stream: UnixStream) {
        if !same_user(&stream) {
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
                Ok(Command::Status) => {
                    // The caller sees the older connection below and waits for the next listener.
                    self.replaced();
                    json!({"ok":true,"profile_id":self.id,"pid":std::process::id(),
                        "connection_id":self.client.connection(),
                        "online":self.online.load(Ordering::Relaxed)})
                }
                Ok(Command::Stop) => {
                    self.stop.notify_one();
                    json!({"ok":true})
                }
                Err(e) => json!({"error":e.to_string()}),
            };
            let _ = to.send(reply);
        }
    }
}

pub(crate) fn same_user(stream: &UnixStream) -> bool {
    stream
        .peer_cred()
        .is_ok_and(|peer| peer.uid() == effective_uid())
}
/// One request to the local listener. Fails unless this user runs it.
pub async fn ask(socket: &Path, request: &Value) -> Result<Value> {
    let exchange = async {
        let mut stream = UnixStream::connect(socket).await?;
        if !same_user(&stream) {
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
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    fork::patiently(|| command.spawn()).at(exe.display())?;
    wait_ready(store, id, &path).await.ok_or_else(|| {
        Error::invalid(format!(
            "The listener did not start. To see why, run zack daemon --foreground --profile {id}"
        ))
    })
}

fn unit_quote(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}
pub fn unit_text(store: &Store, id: &str, exe: &Path) -> Result<String> {
    let paths = [exe.to_str(), store.root().to_str()];
    let [Some(exe), Some(root)] = paths else {
        return Err(Error::invalid("The service needs UTF-8 paths."));
    };
    if [exe, root].iter().any(|p| p.contains(['\n', '\r'])) {
        return Err(Error::invalid(
            "The service needs paths without line breaks.",
        ));
    }
    Ok(format!(
        "[Unit]\nDescription=Zack listener {id}\n\n[Service]\nEnvironment={}\nExecStart={} --profile {id} daemon --foreground\nRestart=on-failure\nRestartSec=5\nKillMode=process\nRestartPreventExitStatus={}\nNoNewPrivileges=true\nUMask=0077\n\n[Install]\nWantedBy=default.target\n",
        unit_quote(&format!("ZACK_HOME={root}")),
        unit_quote(&exe.replace('$', "$$")),
        crate::error::EXIT_RECONNECT,
    ))
}
/// Writes the service, then enables it unless this is a test home. Returns its path.
pub async fn install_service(store: &Store, id: &str, homes: &Homes, changed: bool) -> Result<()> {
    match cfg!(target_os = "macos") {
        true => launch_agent(store, id, homes, changed, false, &call).await,
        false => service(id, homes, changed),
    }
}
/// The file with which the service manager of this system finds the listener, and what is in it.
/// Only the `door` writes and removes it.
pub fn service_file(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
) -> Result<(PathBuf, String)> {
    let [agent, unit] = service_files(id, homes);
    Ok(match cfg!(target_os = "macos") {
        true => (agent, agent_text(store, id, exe)?),
        false => (unit, unit_text(store, id, exe)?),
    })
}
/// Those of both systems.
pub fn service_files(id: &str, homes: &Homes) -> [PathBuf; 2] {
    let unit = format!("systemd/user/zack-{id}.service");
    [agent_path(id, homes), homes.config.join(unit)]
}
/// Whose listener such a file starts.
pub fn service_id(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let agent = || name.strip_prefix(AGENT)?.strip_suffix(".plist");
    let unit = name.strip_prefix("zack-");
    let id = unit
        .and_then(|n| n.strip_suffix(".service"))
        .or_else(agent)?;
    valid_profile_id(id).then(|| id.to_owned())
}

const AGENT: &str = "io.github.duozokker.zack.listener.";
fn agent_label(id: &str) -> String {
    format!("{AGENT}{id}")
}
fn agent_path(id: &str, homes: &Homes) -> PathBuf {
    let dir = homes.home.join("Library/LaunchAgents");
    dir.join(format!("{}.plist", agent_label(id)))
}
/// `gui/<uid>` is the session of whoever sits at this Mac.
fn agent_domain() -> String {
    format!("gui/{}", crate::dir::effective_uid())
}
/// Starts at sign-in and after a crash. launchd knows only success and failure, so with
/// `--launchd` a listener whose sign-in has ended leaves with success and stays away.
fn agent_text(store: &Store, id: &str, exe: &Path) -> Result<String> {
    let paths = [exe.to_str(), store.root().to_str()];
    let [Some(exe), Some(root)] = paths else {
        return Err(Error::invalid("The service needs UTF-8 paths."));
    };
    if [exe, root].iter().any(|p| p.contains(char::is_control)) {
        return Err(Error::invalid(
            "The service needs paths without line breaks.",
        ));
    }
    let text = |s: &str| {
        let s = s.replace('&', "&amp;").replace('<', "&lt;");
        format!("<string>{}</string>", s.replace('>', "&gt;"))
    };
    let args = [exe, "--profile", id, "daemon", "--foreground", "--launchd"];
    let args: String = args.into_iter().map(text).collect();
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key>{}
<key>ProgramArguments</key><array>{args}</array>
<key>EnvironmentVariables</key><dict><key>ZACK_HOME</key>{}</dict>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ThrottleInterval</key><integer>10</integer>
<key>ProcessType</key><string>Background</string>
<key>Umask</key><integer>63</integer>
</dict></plist>
"#,
        text(&agent_label(id)),
        text(root)
    ))
}
/// A call of the service manager. An error is what it said.
type Call<'a> = dyn Fn(&str, &[&str]) -> std::result::Result<(), String> + Sync + 'a;
fn call(program: &str, args: &[&str]) -> std::result::Result<(), String> {
    let output = std::process::Command::new(program).args(args).output();
    let output = output.map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "{program} {} failed: {}",
        args.join(" "),
        why.trim()
    ))
}
async fn launch_agent(
    store: &Store,
    id: &str,
    homes: &Homes,
    changed: bool,
    restart: bool,
    call: &Call<'_>,
) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let path = agent_path(id, homes);
    let domain = agent_domain();
    let target = format!("{domain}/{}", agent_label(id));
    let file = path.to_string_lossy();
    let launchctl = |args: &[&str]| call("launchctl", args);
    launchctl(&["print", &domain]).map_err(|why| {
        Error::invalid(format!(
            "Nobody is signed in at the screen of this Mac. {why}"
        ))
    })?;
    let loaded = launchctl(&["print", &target]).is_ok();
    if loaded && !changed && !restart {
        // Does nothing while it runs.
        return launchctl(&["kickstart", &target]).map_err(Error::Invalid);
    }
    // When this fails, the new one cannot be loaded either, and that has a reason too.
    let ended = match loaded {
        true => launchctl(&["bootout", &target]),
        false => Ok(()),
    };
    // One without launchd would keep the new one from starting.
    let _ = stop(store, id).await;
    let mut why = String::new();
    for _ in 0..20 {
        match launchctl(&["bootstrap", &domain, &file]) {
            Ok(()) => return Ok(()),
            Err(e) => why = e,
        }
        // After a bootout launchd needs a moment.
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let ended = ended.err().map(|e| format!("{e}. ")).unwrap_or_default();
    Err(Error::invalid(format!("{ended}{why}")))
}
fn service(id: &str, homes: &Homes, restart: bool) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let name = format!("zack-{id}.service");
    let start = if restart { "restart" } else { "start" };
    for args in [&["daemon-reload"][..], &["enable", &name], &[start, &name]] {
        call("systemctl", &[&["--user"], args].concat()).map_err(Error::Invalid)?;
    }
    Ok(())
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
    let service = match cfg!(target_os = "macos") {
        true => launch_agent(store, id, homes, changed, outdated, &call).await,
        false => service(id, homes, changed || outdated),
    };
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
/// Stops what the service manager runs, so that the file can go. An error says why it would still
/// start the listener. Without a session there is no service manager, and then it does not.
pub fn end_service(id: &str, homes: &Homes) -> std::result::Result<(), String> {
    match homes.isolated {
        true => Ok(()),
        false => end_service_by(id, homes, &call),
    }
}
fn end_service_by(id: &str, homes: &Homes, call: &Call) -> std::result::Result<(), String> {
    let [agent, unit] = service_files(id, homes);
    if agent.exists() {
        let target = format!("{}/{}", agent_domain(), agent_label(id));
        let ended = call("launchctl", &["bootout", &target]);
        // One that was not loaded cannot be ended either, and one that is still ending needs a moment.
        let loaded = || call("launchctl", &["print", &target]).is_ok();
        let mut tries = 50;
        while ended.is_err() && loaded() {
            if tries == 0 {
                return ended;
            }
            tries -= 1;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if unit.exists() {
        let name = format!("zack-{id}.service");
        let ended = call("systemctl", &["--user", "disable", "--now", &name]);
        let wanted = homes.config.join("systemd/user/default.target.wants");
        if ended.is_err() && wanted.join(&name).is_symlink() {
            return ended;
        }
    }
    Ok(())
}
/// Has the service manager forget files that are gone. It does that at the next sign-in anyway, so
/// an error is none.
pub fn forget_services(homes: &Homes) {
    if !homes.isolated && !cfg!(target_os = "macos") {
        let _ = call("systemctl", &["--user", "daemon-reload"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[tokio::test]
    async fn a_launch_agent_is_loaded_once_and_again_after_a_change() {
        let dir = std::env::temp_dir().join(format!("zack-agent-{}", Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&dir, private).unwrap();
        let store = Store::open(dir.join("a&b")).unwrap();
        let mut homes = Homes::at(&dir);
        homes.isolated = false;
        let calls = Mutex::new(vec![]);
        let loaded = AtomicBool::new(false);
        let screen = AtomicBool::new(false);
        let launchctl = |_: &str, args: &[&str]| {
            calls.lock().unwrap().push(args[0].to_owned());
            let done = match args[0] {
                "print" if args[1].matches('/').count() == 1 => screen.load(Ordering::Relaxed),
                "print" => loaded.load(Ordering::Relaxed),
                "bootstrap" => !loaded.swap(true, Ordering::Relaxed),
                "bootout" => loaded.swap(false, Ordering::Relaxed),
                _ => true,
            };
            done.then_some(()).ok_or_else(|| "no such process".into())
        };
        let run = async |changed, restart| {
            calls.lock().unwrap().clear();
            let done = launch_agent(&store, "p", &homes, changed, restart, &launchctl).await;
            (done, calls.lock().unwrap().join(" "))
        };
        // Over SSH nobody is at the screen. launchd reads the file at the next sign-in.
        let (result, called) = run(true, false).await;
        assert!(result.is_err());
        assert_eq!(called, "print");
        let text = agent_text(&store, "p", Path::new("/x/zack")).unwrap();
        for part in [
            "<string>io.github.duozokker.zack.listener.p</string>",
            "<key>RunAtLoad</key><true/>",
            "<string>/x/zack</string><string>--profile</string><string>p</string><string>daemon</string><string>--foreground</string><string>--launchd</string>",
            "a&amp;b</string>",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        screen.store(true, Ordering::Relaxed);
        for (changed, restart, want) in [
            (true, false, "print print bootstrap"),
            (false, false, "print print kickstart"),
            (false, true, "print print bootout bootstrap"),
            (true, false, "print print bootout bootstrap"),
        ] {
            let (result, called) = run(changed, restart).await;
            result.unwrap();
            assert_eq!(called, want);
        }
        // What launchd says about a file that it does not load is what the person reads.
        let refuse = |_: &str, args: &[&str]| match args[0] {
            "bootstrap" => Err("Bootstrap failed: 5".into()),
            _ => Ok(()),
        };
        let done = launch_agent(&store, "p", &homes, true, false, &refuse).await;
        let why = done.unwrap_err().to_string();
        assert!(why.contains("Bootstrap failed: 5"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// A failed call counts only while the listener would still start.
    #[test]
    fn a_service_that_does_not_end_is_named() {
        let dir = std::env::temp_dir().join(format!("zack-end-{}", Id::new_v4()));
        let homes = Homes::at(&dir);
        let [agent, unit] = service_files("p", &homes);
        let wanted = unit.with_file_name("default.target.wants");
        for file in [&agent, &unit, &wanted.join("x")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let loaded = AtomicBool::new(true);
        let call = |_: &str, args: &[&str]| match args[0] {
            "print" if loaded.load(Ordering::Relaxed) => Ok(()),
            _ => Err("no bus".into()),
        };
        let end = || end_service_by("p", &homes, &call);
        assert_eq!(end(), Ok(()));
        std::fs::File::create(&agent).unwrap();
        assert_eq!(end(), Err("no bus".into()));
        loaded.store(false, Ordering::Relaxed);
        assert_eq!(end(), Ok(()));
        std::fs::File::create(&unit).unwrap();
        assert_eq!(end(), Ok(()));
        let link = wanted.join(unit.file_name().unwrap());
        std::os::unix::fs::symlink(&unit, link).unwrap();
        assert_eq!(end(), Err("no bus".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
