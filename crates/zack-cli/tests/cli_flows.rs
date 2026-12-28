//! End-to-end flows against a local HTTP server that checks every installation proof.
//! Homes and stores are temporary. Nothing here reads or writes the real user configuration.
#![allow(clippy::disallowed_methods)]
#[cfg(unix)]
#[path = "common/script.rs"]
mod script;
// `way_out` needs some more of it.
#[allow(dead_code)]
#[cfg_attr(unix, path = "common/unix.rs")]
#[cfg_attr(windows, path = "common/windows.rs")]
mod system;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use system::{CLOSE_FILE, CLOSE_FOLDER, EXE, chmod, mode, symlink, unlink_folder};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf},
    net::{TcpListener, TcpStream},
    sync::Notify,
};
use zack_cli::{
    adapters::{self, Homes, Launch, Outcome},
    asks::{self, Asks, Left, Noted, Role, What},
    client::{Client, REFRESH_BUDGET, Reply},
    connect, daemon,
    dir::Dir,
    door,
    error::Error,
    export,
    keys::{Scrubber, dangerous_env},
    os,
    profile::{Profile, Store},
    proof::ProofKey,
    receipt::{Gone, Receipt},
    seat,
    terms::Terms,
    wake,
};
use zack_proto::{Id, Secret, SecretMap, Seq};

const BIN: &str = env!("CARGO_BIN_EXE_zack");
const PROFILE: &str = "test-0a1b2c3d";
const CANARY: &str = "s3cr3t-canary-value";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("zk{:08x}", rand::random::<u32>()));
        // Whatever the umask is. Stores refuse to live below a group-writable directory.
        system::private_folder(&path);
        Self(path)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug)]
struct Call {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    at: Instant,
}
impl Call {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
    fn form(&self) -> BTreeMap<String, String> {
        let query = std::str::from_utf8(&self.body).unwrap();
        let url = reqwest::Url::parse(&format!("http://x/?{query}")).unwrap();
        url.query_pairs().into_owned().collect()
    }
    fn bearer(&self) -> &str {
        self.headers
            .get("authorization")
            .map_or("", |v| v.strip_prefix("Bearer ").unwrap())
    }
}
enum Answer {
    Json(u16, Value),
    /// Reads the request, then drops the connection.
    Hangup,
    /// Sends the text and keeps the connection open.
    Stream(String),
    /// Keeps the connection open, and says each time that there is something new.
    Hints(Arc<Notify>),
}
type Handler = dyn Fn(&Call) -> Answer + Send + Sync;

struct Mock {
    origin: String,
    calls: Arc<Mutex<Vec<Call>>>,
}
impl Mock {
    async fn start(
        key: Option<String>,
        handler: impl Fn(&Call) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let calls: Arc<Mutex<Vec<Call>>> = Default::default();
        let (log, handler): (_, Arc<Handler>) = (calls.clone(), Arc::new(handler));
        let key = Arc::new(Mutex::new((key, HashSet::new())));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, log.clone(), handler.clone(), key.clone()));
            }
        });
        Self { origin, calls }
    }
    fn to(&self, target: &str) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.target == target)
            .cloned()
            .collect()
    }
    fn op(&self, name: &str) -> Vec<Call> {
        self.to(&format!("/api/v1/op/{name}"))
    }
}
type Keys = Arc<Mutex<(Option<String>, HashSet<String>)>>;
async fn serve(stream: TcpStream, log: Arc<Mutex<Vec<Call>>>, handler: Arc<Handler>, key: Keys) {
    let mut stream = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let mut first = line.split_whitespace().map(str::to_owned);
        let (method, target) = (first.next().unwrap(), first.next().unwrap());
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            let Some((name, value)) = line.trim_end().split_once(": ") else {
                break;
            };
            headers.insert(name.to_ascii_lowercase(), value.to_owned());
        }
        let length = headers
            .get("content-length")
            .map_or(0, |v| v.parse().unwrap());
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        let call = Call {
            method,
            target,
            headers,
            body,
            at: Instant::now(),
        };
        let problem = check_proof(&call, &key);
        log.lock().unwrap().push(call.clone());
        let answer = match problem {
            Some(why) => Answer::Json(418, json!({"error":why})),
            None => handler(&call),
        };
        match answer {
            Answer::Json(status, value) => {
                let body = value.to_string();
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                if stream.get_mut().write_all(head.as_bytes()).await.is_err() {
                    return;
                }
            }
            Answer::Hangup => return,
            Answer::Stream(text) => {
                let head =
                    format!("HTTP/1.1 200 X\r\ncontent-type: text/event-stream\r\n\r\n{text}");
                let _ = stream.get_mut().write_all(head.as_bytes()).await;
                let _ = stream.read_line(&mut String::new()).await;
                return;
            }
            Answer::Hints(news) => {
                let mut text = "HTTP/1.1 200 X\r\ncontent-type: text/event-stream\r\n\r\n";
                while stream.get_mut().write_all(text.as_bytes()).await.is_ok() {
                    text = "event: change\nid: 9\ndata: {\"through\":\"9\",\"epoch\":\"1\"}\n\n";
                    tokio::select! {
                        () = news.notified() => {}
                        _ = stream.fill_buf() => return,
                    }
                }
                return;
            }
        }
    }
}
/// Independent copy of the server's check, including single use of every nonce.
fn check_proof(call: &Call, key: &Keys) -> Option<String> {
    let mut key = key.lock().unwrap();
    if call.target == "/oauth/device/code" {
        key.0 = Some(call.form()["proof_public_key"].clone());
    }
    let get = |name: &str| call.headers.get(name).cloned().unwrap_or_default();
    let (timestamp, nonce) = (get("x-zack-timestamp"), get("x-zack-nonce"));
    let hash = |b: &[u8]| hex::encode(Sha256::digest(b));
    let posted = call.target == "/oauth/token";
    let refresh = posted
        .then(|| call.form().remove("refresh_token"))
        .flatten();
    let token = hash(refresh.unwrap_or_else(|| call.bearer().into()).as_bytes());
    let message = format!(
        "{}\n{}\n{}\n{token}\n{timestamp}\n{nonce}",
        call.method,
        call.target,
        hash(&call.body)
    );
    let public: [u8; 32] = URL_SAFE_NO_PAD
        .decode(key.0.as_ref()?)
        .unwrap()
        .try_into()
        .unwrap();
    let signature =
        Signature::from_slice(&URL_SAFE_NO_PAD.decode(get("x-zack-proof")).unwrap()).unwrap();
    let valid = VerifyingKey::from_bytes(&public)
        .unwrap()
        .verify_strict(message.as_bytes(), &signature)
        .is_ok();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let fresh = timestamp
        .parse::<u64>()
        .is_ok_and(|t| now.abs_diff(t) <= 60);
    if valid && fresh && nonce.len() >= 16 && key.1.insert(nonce) {
        None
    } else {
        Some(format!("bad proof for {}", call.target))
    }
}
fn ok(data: Value) -> Answer {
    Answer::Json(200, json!({"data":data,"seq":"7"}))
}
fn refused(status: u16, code: &str) -> Answer {
    Answer::Json(
        status,
        json!({"error":{"code":code,"message":code,"next_step":"next"}}),
    )
}
fn oauth(status: u16, code: &str) -> Answer {
    Answer::Json(status, json!({"error":code,"error_description":code}))
}
fn tokens(n: u32) -> Answer {
    tokens_for(n, 3)
}
fn tokens_for(n: u32, connection: u128) -> Answer {
    Answer::Json(
        200,
        json!({"access_token":format!("at-{n}"),"refresh_token":format!("rt-{n}"),
        "token_type":"Bearer","expires_in":900,"connection_id":Id::from_u128(connection),
        "actor_id":Id::from_u128(2),"workspace_id":Id::from_u128(1)}),
    )
}
fn brief(through: u32) -> Value {
    json!({"actor":Id::from_u128(2),"through":through.to_string(),"open":[],"unread":[],"changes":["Z-1"],"more":false})
}

struct Bench {
    home: Temp,
    store: Store,
    key: ProofKey,
}
impl Bench {
    fn new() -> Self {
        let home = Temp::new();
        let store = Store::open(home.0.join("z")).unwrap();
        Self {
            home,
            store,
            key: ProofKey::generate(),
        }
    }
    async fn mock(&self, handler: impl Fn(&Call) -> Answer + Send + Sync + 'static) -> Mock {
        Mock::start(Some(self.key.public_b64()), handler).await
    }
    fn sign_in(&self, origin: &str, expires_in: i64) -> Client {
        let now: zack_proto::Time = std::time::SystemTime::now().into();
        self.store
            .save(&Profile {
                profile_id: PROFILE.into(),
                origin: origin.into(),
                label: "test".into(),
                workspace_id: Id::from_u128(1),
                actor_id: Id::from_u128(2),
                connection_id: Id::from_u128(3),
                access_token: "at-0".into(),
                refresh_token: "rt-0".into(),
                token_expires_at: now + chrono::Duration::seconds(expires_in),
                proof_private_key_b64: self.key.private_b64(),
                proof_public_key_b64: self.key.public_b64(),
                replica_seq: Seq::ZERO,
                briefing_seq: Seq::ZERO,
                signal_seq: Seq::ZERO,
                refresh_unknown_since: None,
            })
            .unwrap();
        self.client()
    }
    fn client(&self) -> Client {
        Client::open(self.store.clone(), PROFILE).unwrap()
    }
    /// The clients of a test, and those of nobody else.
    fn path(&self) -> String {
        system::path_with(&self.home.0.join("bin"))
    }
    fn command(&self, args: &[&str]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(BIN);
        command
            .args(args)
            .env("ZACK_HOME", self.store.root())
            .env("ZACK_TEST_HOME", &self.home.0)
            // Whoever runs the tests can have clients of their own, and can be one of their sessions.
            .env("HOME", &self.home.0)
            .env(system::HOME, &self.home.0)
            .env("PATH", self.path())
            .env("CLAUDE_CONFIG_DIR", self.home.0.join("claude"))
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_HOME")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove(seat::WOKEN)
            .env_remove("T3CODE_THREAD_ID")
            // Or a text of a test lands in the session of whoever runs them.
            .env("CLAUDE_CODE_MESSAGING_SOCKET", self.home.0.join("no-inbox"))
            // What an agent client has, and what no other program may ever get from here.
            .env("CLAUDE_CODE_MESSAGING_TOKEN", CANARY)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        system::prepare(&mut command);
        command
    }
    async fn zack(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = self.command(args).stdin(Stdio::piped()).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .await
            .unwrap();
        child.wait_with_output().await.unwrap()
    }
}
fn out(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}
fn err(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

// Profiles and token refresh

#[test]
fn profile_files_are_private_and_never_links() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let dir = bench.store.dir(PROFILE).unwrap();
    let file = dir.join("profile.json");
    assert_eq!(
        [mode(bench.store.root()), mode(&dir), mode(&file)],
        [0o700, 0o700, 0o600]
    );
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["profile.json"], "no temporary sibling remains");

    chmod(&file, 0o644);
    assert!(
        bench
            .store
            .load(PROFILE)
            .is_err_and(|e| e.to_string().contains(CLOSE_FILE))
    );
    chmod(&file, 0o600);

    let profile = bench.store.load(PROFILE).unwrap();
    let real = bench.home.0.join("real.json");
    fs::rename(&file, &real).unwrap();
    symlink(&real, &file).unwrap();
    assert!(bench.store.load(PROFILE).is_err());
    assert!(bench.store.save(&profile).is_err());
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());

    let link = bench.home.0.join("link");
    symlink(bench.store.root(), &link).unwrap();
    assert!(Store::open(&link).is_err());
    for id in ["../../etc", "a", "x-0000000G", ""] {
        assert!(bench.store.dir(id).is_err(), "{id}");
    }
}

#[tokio::test]
async fn locks_are_owner_only_files_and_exclude_by_path() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let dir = bench.store.dir(PROFILE).unwrap();
    let path = dir.join("profile.lock");
    let refused = async || match bench.store.lock(PROFILE).await {
        Ok(_) => panic!("lock was granted"),
        Err(e) => e.to_string(),
    };
    let outside = bench.home.write("outside", "");
    symlink(&outside, &path).unwrap();
    assert!(refused().await.contains("symbolic link"));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(refused().await.contains("not a regular file"));
    fs::remove_dir(&path).unwrap();
    fs::write(&path, "").unwrap();
    chmod(&path, 0o644);
    assert!(refused().await.contains(CLOSE_FILE));
    fs::remove_file(&path).unwrap();

    // A waiter must not end up with a lock on a file that has left its path.
    let first = bench.store.lock(PROFILE).await.unwrap();
    assert_eq!(mode(&path), 0o600);
    let store = bench.store.clone();
    let waiter = tokio::spawn(async move { store.lock(PROFILE).await.map(|_| ()) });
    tokio::time::sleep(Duration::from_millis(100)).await;
    fs::remove_file(&path).unwrap();
    let second = bench.store.lock(PROFILE).await.unwrap();
    drop(first);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiter.is_finished(), "two holders of one lock");
    drop(second);
    waiter.await.unwrap().unwrap();
}

#[test]
fn a_profile_can_be_read_while_it_is_being_saved() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let profile = bench.store.load(PROFILE).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Err(e) = bench.store.load(PROFILE) {
                        done.store(true, std::sync::atomic::Ordering::Relaxed);
                        panic!("{e}");
                    }
                }
            });
        }
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            bench.store.save(&profile).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
    });
}

#[test]
fn stores_need_directories_nobody_else_can_replace() {
    let home = Temp::new();
    let shared = home.0.join("shared");
    fs::create_dir(&shared).unwrap();
    chmod(&shared, 0o777);
    let refused = |path: &Path| Store::open(path).err().unwrap().to_string();
    assert!(refused(&shared.join("z")).contains(CLOSE_FOLDER));
    // The same directory reached through a link.
    let link = home.0.join("link");
    symlink(&shared, &link).unwrap();
    assert!(refused(&link.join("z")).contains(CLOSE_FOLDER));
    chmod(&shared, 0o1777);
    assert!(Store::open(shared.join("z")).is_ok(), "sticky, like /tmp");

    // Wide modes on our own directories are repaired, links are not followed.
    let root = home.0.join("own");
    fs::create_dir(&root).unwrap();
    chmod(&root, 0o755);
    let target = home.0.join("target");
    fs::create_dir(&target).unwrap();
    chmod(&target, 0o755);
    symlink(&target, root.join("profiles")).unwrap();
    assert!(refused(&root).contains("symbolic link"));
    assert_eq!((mode(&root), mode(&target)), (0o700, 0o755));
}
#[cfg(unix)]
#[test]
fn what_belongs_to_another_account_is_refused() {
    use zack_cli::dir::Access;
    let system = Dir::open(Path::new("/etc")).unwrap();
    if zack_cli::dir::effective_uid() != 0 {
        let error = system.private_file("passwd", Access::Read).unwrap_err();
        assert!(error.to_string().contains("another account"));
        let error = Dir::open(Path::new("/")).unwrap().own_child("etc").err();
        assert!(error.unwrap().to_string().contains("another account"));
    }
}
#[cfg(windows)]
#[test]
fn what_belongs_to_another_account_is_refused() {
    use zack_cli::dir::Access;
    let system = std::env::var_os("SYSTEMROOT").unwrap();
    let system = Dir::open(Path::new(&system)).unwrap();
    // Everybody can read this one.
    let error = system.private_file("win.ini", Access::Read).unwrap_err();
    assert!(error.to_string().contains(CLOSE_FILE), "{error}");
}

/// The rights of a mode, one after the other. Windows has no groups of files, and what stands for
/// this there is in `stores_need_directories_nobody_else_can_replace`.
#[cfg(unix)]
#[test]
fn group_writable_ancestors_are_refused_before_anything_changes() {
    let home = Temp::new();
    let shared = home.0.join("shared");
    let store = shared.join("deep/zack");
    fs::create_dir_all(store.join("profiles")).unwrap();
    chmod(&shared.join("deep"), 0o755);
    // Would be repaired to 0700 in a trusted place.
    chmod(&store, 0o755);
    // The directory belongs to this very user and group, and that is not enough.
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(&shared).unwrap();
    assert_eq!(meta.uid(), zack_cli::dir::effective_uid());
    let refused = |path: &Path| match Store::open(path) {
        Ok(_) => panic!("{} was accepted", path.display()),
        Err(e) => e.to_string(),
    };
    let link = home.0.join("link");
    symlink("shared/deep", &link).unwrap();
    let hop = home.0.join("hop");
    symlink(&link, &hop).unwrap();
    for wide in [0o770, 0o775, 0o720, 0o702, 0o777, 0o2770] {
        chmod(&shared, wide);
        for path in [
            store.clone(),
            link.join("zack"),
            hop.join("zack"),
            shared.join("new/below/zack"),
        ] {
            let why = refused(&path);
            assert!(why.contains("chmod go-w"), "{wide:o}: {why}");
            assert!(why.contains(shared.to_str().unwrap()), "{why}");
        }
        assert_eq!(mode(&store), 0o755, "repaired before the check");
        assert!(!shared.join("new").exists(), "created before the check");
        assert_eq!(fs::read_dir(&store).unwrap().count(), 1);
    }
    for narrow in [0o1770, 0o1777, 0o755, 0o700] {
        chmod(&shared, narrow);
        Store::open(&store).unwrap();
        Store::open(hop.join("zack")).unwrap();
    }
    assert_eq!(mode(&store), 0o700);
    Store::open(shared.join("new/below/zack")).unwrap();
    assert_eq!(mode(&shared.join("new")), 0o700);

    // Two links that point at each other end in an error.
    symlink(home.0.join("b"), home.0.join("a")).unwrap();
    symlink(home.0.join("a"), home.0.join("b")).unwrap();
    assert!(refused(&home.0.join("a/zack")).contains("too many symbolic links"));
}

/// The accounts of a computer where the user of this test has a group of the same name.
#[cfg(unix)]
fn accounts(gid: u32, members: &str, others: &str) -> zack_cli::dir::Accounts {
    let uid = zack_cli::dir::effective_uid();
    zack_cli::dir::Accounts {
        passwd: format!(
            "root:x:0:0::/root:/bin/sh\nada:x:{uid}:{gid}::/home/ada:/bin/sh\n{others}"
        ),
        group: format!("root:x:0:\nada:x:{gid}:{members}\n"),
    }
}
/// Windows gives no group a right in somebody's home, so nothing has to be closed there.
#[cfg(unix)]
#[test]
fn setup_closes_a_folder_that_only_the_users_own_group_could_write() {
    use std::os::unix::fs::MetadataExt;
    use zack_cli::dir::Accounts;
    let temp = Temp::new();
    let home = temp.0.join("home");
    let config = home.join(".config");
    fs::create_dir_all(&config).unwrap();
    chmod(&home, 0o755);
    chmod(&config, 0o775);
    let root = config.join("zack");
    let gid = fs::metadata(&config).unwrap().gid();
    let alone = accounts(gid, "", "");
    let open = |home: &Path, who: &Accounts, close| Store::open_at_home(&root, home, who, close);
    let setup = |home: &Path, who: &Accounts| open(home, who, true);

    // Somebody else is in the group, by membership or as their first group.
    let eve = format!("eve:x:4242:{gid}::/home/eve:/bin/sh\n");
    for shared in [
        accounts(gid, "eve", ""),
        accounts(gid, "ada,eve", ""),
        accounts(gid, "", &eve),
    ] {
        let why = setup(&home, &shared).err().unwrap();
        assert!(why.to_string().contains("chmod go-w"), "{why}");
    }
    // A group of another name, or one that this computer cannot look up.
    let mut staff = accounts(gid, "", "");
    staff.group = staff.group.replace("ada:", "staff:");
    for unknown in [staff, Accounts::default()] {
        assert!(setup(&home, &unknown).is_err());
    }
    // Everybody can write, or the folder is not below the home.
    chmod(&config, 0o777);
    assert!(setup(&home, &alone).is_err());
    chmod(&config, 0o775);
    let elsewhere = temp.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    assert!(setup(&elsewhere, &alone).is_err());
    // Only setup changes anything.
    assert!(open(&home, &alone, false).is_err());
    assert_eq!(mode(&config), 0o775, "nothing changed so far");
    assert!(!root.exists());
    assert!(Store::open(&root).is_err());

    // Alone in the group. The folder closes once, and every other command works from then on.
    let store = setup(&home, &accounts(gid, "ada", "")).unwrap();
    let real = os::canonicalize(&config).unwrap();
    assert_eq!(store.closed(), [real]);
    assert_eq!((mode(&config), mode(&root)), (0o755, 0o700));
    let store = setup(&home, &alone).unwrap();
    assert!(store.closed().is_empty());
    Store::open(&root).unwrap();

    // The home itself is accepted like that, also by every other command, and stays as it is.
    chmod(&home, 0o775);
    for close in [true, false] {
        assert!(open(&home, &alone, close).unwrap().closed().is_empty());
        assert!(open(&home, &accounts(gid, "eve", ""), close).is_err());
        assert!(open(&home, &accounts(gid, "", &eve), close).is_err());
    }
    assert_eq!(mode(&home), 0o775);
    chmod(&home, 0o777);
    assert!(setup(&home, &alone).is_err(), "everybody can write");
}
/// The command itself, with the accounts of this computer. Windows has no umask.
#[cfg(unix)]
#[tokio::test]
async fn connect_gets_a_home_with_umask_002_through() {
    use std::os::unix::fs::MetadataExt;
    use zack_cli::dir::Accounts;
    let bench = Bench::new();
    let home = bench.home.0.join("person");
    let config = home.join(".config");
    fs::create_dir_all(&config).unwrap();
    chmod(&home, 0o755);
    chmod(&config, 0o775);
    let mock = Mock::start(None, |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => tokens(1),
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
        _ => refused(404, "not_found"),
    })
    .await;
    let run = async |args: &[&str]| {
        let mut command = bench.command(args);
        command
            .env("ZACK_HOME", config.join("zack"))
            .env("ZACK_TEST_HOME", &home);
        command.output().await.unwrap()
    };
    let output = run(&["prime"]).await;
    assert!(err(&output).contains("chmod go-w"), "{}", err(&output));
    let output = run(&["connect", "--url", &mock.origin, "--no-daemon"]).await;
    let meta = fs::metadata(&config).unwrap();
    if !Accounts::here().only(meta.uid(), meta.gid()) {
        // For example a Mac, where every account has the group staff.
        assert!(err(&output).contains("chmod go-w"), "{}", err(&output));
        return;
    }
    assert!(output.status.success(), "{}", err(&output));
    let said = out(&output);
    let line = format!(
        "{} was open to your group. Now only you can write there.\n",
        config.display()
    );
    assert_eq!(said.matches(&line).count(), 1, "{said}");
    assert_eq!(mode(&config), 0o755);
    assert!(run(&["prime"]).await.status.success());
}

/// Windows moves no folder as long as something below it is open, so nobody can put another one in
/// the place of a folder that Zack works in. This says so, and the rest of such a test is for the
/// systems where it is possible.
fn stays_where_it_is(folder: &Path, to: &Path) -> bool {
    if cfg!(windows) {
        assert!(fs::rename(folder, to).is_err(), "{}", folder.display());
    }
    cfg!(windows)
}
#[tokio::test]
async fn a_lock_reads_and_writes_in_the_directory_it_locked() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let dir = bench.store.dir(PROFILE).unwrap();
    let moved = bench.home.0.join("moved");
    let label = |dir: &Path| {
        let bytes = fs::read(dir.join("profile.json")).unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["label"].clone()
    };

    let lock = bench.store.lock(PROFILE).await.unwrap();
    let inode = |path: &Path| os::identity(&fs::File::open(path).unwrap()).unwrap();
    let locked = inode(&dir.join("profile.lock"));
    let mut decoy = lock.load().unwrap();
    decoy.label = "decoy".into();
    if stays_where_it_is(&dir, &moved) {
        return;
    }
    fs::rename(&dir, &moved).unwrap();
    // Another process sets up the same path. It gets a lock of its own there.
    bench.store.save(&decoy).unwrap();
    let second = bench.store.lock(PROFILE).await.unwrap();
    assert_eq!(second.load().unwrap().label, "decoy");

    let mut profile = lock.load().unwrap();
    assert_eq!(profile.label, "test");
    profile.label = "changed".into();
    lock.save(&profile).unwrap();
    assert_eq!(
        (label(&moved), label(&dir)),
        ("changed".into(), "decoy".into())
    );
    assert_eq!(inode(&moved.join("profile.lock")), locked);
    // Also with a link in its place.
    drop(second);
    fs::remove_dir_all(&dir).unwrap();
    let outside = bench.home.0.join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, &dir).unwrap();
    profile.label = "again".into();
    lock.save(&profile).unwrap();
    assert_eq!(label(&moved), "again");
    assert!(bench.store.load(PROFILE).is_err());
    assert!(bench.store.save(&profile).is_err());
    assert!(bench.store.lock(PROFILE).await.is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    let mut other = profile.clone();
    other.profile_id = "other-0a1b2c3d".into();
    assert!(lock.save(&other).is_err(), "the lock covers one profile");
    unlink_folder(&dir);
    fs::rename(&moved, &dir).unwrap();
    drop(lock);

    // The root of an open store is pinned the same way.
    let root = bench.store.root().to_owned();
    fs::rename(&root, &moved).unwrap();
    symlink(&outside, &root).unwrap();
    let lock = bench.store.lock(PROFILE).await.unwrap();
    profile.label = "pinned".into();
    lock.save(&profile).unwrap();
    bench.store.set_default(PROFILE).unwrap();
    assert_eq!(label(&moved.join("profiles").join(PROFILE)), "pinned");
    assert!(moved.join("default-profile").exists());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn a_waiter_moves_on_to_the_directory_now_in_place() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let dir = bench.store.dir(PROFILE).unwrap();
    let first = bench.store.lock(PROFILE).await.unwrap();
    let store = bench.store.clone();
    let waiter = tokio::spawn(async move { store.lock(PROFILE).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut profile = first.load().unwrap();
    profile.label = "new".into();
    let moved = bench.home.0.join("moved");
    if stays_where_it_is(&dir, &moved) {
        return;
    }
    fs::rename(&dir, &moved).unwrap();
    bench.store.save(&profile).unwrap();
    drop(first);
    let lock = waiter.await.unwrap().unwrap();
    assert_eq!(lock.load().unwrap().label, "new");
}

/// Rotates like the server: one successor per generation, any older token ends the family.
fn rotating() -> impl Fn(&Call) -> Answer + Send + Sync {
    let generation = Mutex::new(0u32);
    move |call| {
        let mut n = generation.lock().unwrap();
        if call.target == "/oauth/token" {
            if call.form()["refresh_token"] != format!("rt-{n}") {
                return oauth(400, "invalid_grant");
            }
            std::thread::sleep(Duration::from_millis(50));
            *n += 1;
            return tokens(*n);
        }
        if call.bearer() == format!("at-{n}") {
            ok(brief(1))
        } else {
            refused(401, "unauthenticated")
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_refreshes_rotate_once() {
    let bench = Bench::new();
    let mock = bench.mock(rotating()).await;
    bench.sign_in(&mock.origin, 30);
    // Independent clients stand in for the daemon and MCP, real processes for the CLI.
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let client = bench.client();
        tasks.spawn(async move { client.call_op("prime", &json!({}), None).await.map(|_| ()) });
    }
    let commands: Vec<_> = (0..6)
        .map(|_| bench.command(&["prime"]).spawn().unwrap())
        .collect();
    for command in commands {
        let output = command.wait_with_output().await.unwrap();
        assert!(output.status.success(), "{}", err(&output));
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap().unwrap();
    }
    assert_eq!(mock.to("/oauth/token").len(), 1);
    let profile = bench.store.load(PROFILE).unwrap();
    assert_eq!(
        (
            profile.access_token.as_str(),
            profile.refresh_token.as_str()
        ),
        ("at-1", "rt-1")
    );
    assert_eq!(
        mode(&bench.store.dir(PROFILE).unwrap().join("profile.json")),
        0o600
    );
}

#[tokio::test]
async fn a_rejected_token_refreshes_once_and_a_lost_reply_repeats_the_generation() {
    let bench = Bench::new();
    let lost = Mutex::new(true);
    let mock = bench
        .mock(move |call| match (&*call.target, call.bearer()) {
            ("/oauth/token", _) if std::mem::take(&mut *lost.lock().unwrap()) => Answer::Hangup,
            ("/oauth/token", _) => tokens(1),
            (_, "at-1") => ok(brief(1)),
            _ => refused(401, "unauthenticated"),
        })
        .await;
    let client = bench.sign_in(&mock.origin, 900);
    client.call_op("prime", &json!({}), None).await.unwrap();
    let refreshes = mock.to("/oauth/token");
    assert_eq!(refreshes.len(), 2);
    assert!(
        refreshes
            .iter()
            .all(|c| c.form()["refresh_token"] == "rt-0")
    );
    assert_ne!(
        refreshes[0].headers["x-zack-nonce"],
        refreshes[1].headers["x-zack-nonce"]
    );
}

#[tokio::test]
async fn an_unknown_refresh_ends_inside_the_replay_window() {
    assert!(REFRESH_BUDGET <= Duration::from_secs(24));
    let bench = Bench::new();
    let mock = bench.mock(|_| Answer::Hangup).await;
    let budget = Duration::from_millis(1500);
    let client = bench.sign_in(&mock.origin, 0).with_refresh_budget(budget);
    let failed = client.call_op("prime", &json!({}), None).await;
    assert!(matches!(failed, Err(Error::Reconnect(_))), "{failed:?}");
    let calls = mock.to("/oauth/token");
    assert!(calls.len() >= 2, "a lost reply is retried");
    assert!(calls.last().unwrap().at - calls[0].at < budget);
    let disk = bench.store.load(PROFILE).unwrap();
    assert!(!disk.signed_in() && disk.refresh_unknown_since.is_none());
    // Neither this client nor a new process shows the old token again.
    assert!(client.call_op("prime", &json!({}), None).await.is_err());
    assert_eq!(bench.zack(&["prime"], "").await.status.code(), Some(77));
    assert_eq!(mock.to("/oauth/token").len(), calls.len());
}

#[tokio::test]
async fn a_gateway_answer_leaves_the_refresh_unknown() {
    for status in [408, 502] {
        let bench = Bench::new();
        let mock = bench.mock(move |_| Answer::Json(status, json!({}))).await;
        let client = bench
            .sign_in(&mock.origin, 0)
            .with_refresh_budget(Duration::from_millis(300));
        let failed = client.call_op("prime", &json!({}), None).await;
        assert!(matches!(failed, Err(Error::Reconnect(_))), "{failed:?}");
        assert!(!bench.store.load(PROFILE).unwrap().signed_in());
    }
}

#[tokio::test]
async fn the_refresh_deadline_survives_the_process_that_set_it() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/oauth/token" => tokens(1),
            _ => ok(brief(1)),
        })
        .await;
    let begun = async |seconds: i64| {
        bench.sign_in(&mock.origin, 0);
        let now: zack_proto::Time = std::time::SystemTime::now().into();
        let since = now - chrono::Duration::seconds(seconds);
        bench
            .store
            .update(PROFILE, |p| p.refresh_unknown_since = Some(since))
            .await
            .unwrap();
        bench.zack(&["prime"], "").await.status.code()
    };
    // Too old, or from a clock that has since been set back.
    for seconds in [25, -60] {
        assert_eq!(begun(seconds).await, Some(77));
        assert!(!bench.store.load(PROFILE).unwrap().signed_in());
    }
    assert!(mock.to("/oauth/token").is_empty());
    assert_eq!(begun(5).await, Some(0));
    let disk = bench.store.load(PROFILE).unwrap();
    assert_eq!(
        (&*disk.refresh_token, disk.refresh_unknown_since),
        ("rt-1", None)
    );
}

#[tokio::test]
async fn an_unreachable_server_does_not_end_the_sign_in() {
    let bench = Bench::new();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let client = bench.sign_in(&origin, 0);
    let failed = client.call_op("prime", &json!({}), None).await;
    assert!(matches!(failed, Err(Error::Network(_))), "{failed:?}");
    let disk = bench.store.load(PROFILE).unwrap();
    assert!(disk.signed_in() && disk.refresh_unknown_since.is_none());
}

#[tokio::test]
async fn open_clients_stay_with_their_connection() {
    let bench = Bench::new();
    let mock = bench.mock(rotating()).await;
    let client = bench.sign_in(&mock.origin, 0);
    bench
        .store
        .update(PROFILE, |p| {
            p.connection_id = Id::from_u128(4);
            p.access_token = "new".into();
            p.token_expires_at += chrono::Duration::seconds(900);
        })
        .await
        .unwrap();
    let failed = client.call_op("prime", &json!({}), None).await;
    assert!(matches!(failed, Err(Error::Replaced)), "{failed:?}");
    let moved = client.update(|p| p.signal_seq = Seq::from(9)).await;
    assert!(matches!(moved, Err(Error::Replaced)));
    assert!(mock.calls.lock().unwrap().is_empty());
    let disk = bench.store.load(PROFILE).unwrap();
    assert_eq!((&*disk.access_token, disk.signal_seq), ("new", Seq::ZERO));
}

#[test]
fn forms_are_encoded_like_any_other_client() {
    let pairs = [("a b", "x&y=z+ü/~*-._"), ("empty", ""), ("t", "Az09\n%")];
    let mut url = reqwest::Url::parse("http://x/").unwrap();
    url.query_pairs_mut().extend_pairs(pairs);
    let form = zack_cli::client::form(&pairs);
    assert_eq!(std::str::from_utf8(&form).unwrap(), url.query().unwrap());
    assert!(zack_cli::client::form(&[]).is_empty());
}

#[test]
fn replaced_credentials_leave_nothing_pending() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 0);
    let mut profile = bench.store.load(PROFILE).unwrap();
    profile.refresh_unknown_since = Some(profile.token_expires_at);
    let later = profile.token_expires_at + chrono::Duration::seconds(5);
    profile.replace_credentials("at-9".into(), "rt-9".into(), later);
    assert_eq!(
        (&*profile.access_token, &*profile.refresh_token),
        ("at-9", "rt-9")
    );
    assert_eq!(profile.token_expires_at, later);
    assert!(profile.refresh_unknown_since.is_none());
}

#[tokio::test]
async fn ended_sign_in_prints_the_exact_command() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/oauth/token" => tokens(1),
            _ => refused(401, "unauthenticated"),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let output = bench.zack(&["prime"], "").await;
    assert_eq!(output.status.code(), Some(77));
    let line = format!("zack connect --url {}", mock.origin);
    assert_eq!(err(&output).lines().filter(|l| *l == line).count(), 1);
    assert_eq!(
        (mock.to("/oauth/token").len(), mock.op("prime").len()),
        (1, 2)
    );
    // The grant itself was fine, so nothing is cleared.
    assert!(bench.store.load(PROFILE).unwrap().signed_in());

    let gone = bench.mock(|_| oauth(400, "invalid_grant")).await;
    let client = bench.sign_in(&gone.origin, 0);
    for _ in 0..2 {
        assert!(matches!(
            client.call_op("prime", &json!({}), None).await,
            Err(Error::Reconnect(_))
        ));
    }
    assert_eq!(
        gone.calls.lock().unwrap().len(),
        1,
        "a revoked family is not asked again"
    );
    assert!(!bench.store.load(PROFILE).unwrap().signed_in());
}

#[tokio::test]
async fn writes_keep_one_key_through_retries() {
    let bench = Bench::new();
    let count = Mutex::new(0);
    let mock = bench
        .mock(move |_| {
            let mut n = count.lock().unwrap();
            *n += 1;
            match *n {
                1 => Answer::Hangup,
                2 => refused(503, "unavailable"),
                _ => ok(json!({})),
            }
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let input =
        r#"{"id":"00000000-0000-0000-0000-000000000001","expected":"0","name":"n","color":"c"}"#;
    let output = bench.zack(&["op", "label.save"], input).await;
    assert!(output.status.success(), "{}", err(&output));
    let calls = mock.op("label.save");
    let keys: HashSet<_> = calls
        .iter()
        .map(|c| c.headers["idempotency-key"].clone())
        .collect();
    assert_eq!((calls.len(), keys.len()), (3, 1));
    let key = keys.into_iter().next().unwrap();
    assert!(key.len() == 32 && key.is_ascii());
    assert_eq!(calls[0].body, input.as_bytes());

    let own = "my-own-key-000001";
    bench
        .zack(&["op", "label.save", "--idempotency-key", own], input)
        .await;
    assert_eq!(mock.op("label.save")[3].headers["idempotency-key"], own);
    let before = mock.op("label.save").len();
    for bad in ["{\"a\":1,\"a\":2}", "[]", "{"] {
        assert_eq!(
            bench.zack(&["op", "label.save"], bad).await.status.code(),
            Some(2)
        );
    }
    assert_eq!(bench.zack(&["op", "nope"], "").await.status.code(), Some(2));
    assert_eq!(mock.op("label.save").len(), before);
}

// Client configuration

fn install_clients(homes: &Homes, store: &Store, launch: &Launch) -> Vec<adapters::Report> {
    adapters::install_clients(homes, &Receipt::of(store).unwrap(), launch)
}
fn install_skills(homes: &Homes, store: &Store) -> Vec<adapters::Report> {
    adapters::install_skills(homes, &Receipt::of(store).unwrap())
}
fn remove_clients(store: &Store) -> Vec<Gone> {
    adapters::remove_clients(&Receipt::of(store).unwrap()).unwrap()
}
/// Where the file is as it was before Zack.
fn copy_of(bench: &Bench, path: &Path) -> PathBuf {
    let dir = bench.store.root().join("config-backup");
    dir.join(path.file_name().unwrap())
}
fn launch(id: &str, code: bool) -> Launch {
    Launch::new(Path::new(EXE), id, code).unwrap()
}
/// The program the way JSON, TOML and YAML write it down.
fn quoted_exe() -> String {
    json!(EXE).to_string()
}
const CLAUDE: &str = "{\n  \"zeta\": 1,\n  \"mcpServers\": {\n    \"other\": { \"command\": \"x\", \"env\": {\"A\": \"b\"} }\n  },\n  \"alpha\": [1,2]\n}\n";
const CODEX: &str = "# my settings\nmodel = \"gpt\" # keep\n\n[mcp_servers.other] # neighbour\ncommand = 'x'\n\n[profiles.fast]\nnotes = \"\"\"\n[mcp_servers.zack]\n\"\"\"\n";
const CURSOR: &str = "{\"mcpServers\":{\"other\":{\"url\":\"https://e.org\"}}}";
const OPENCODE: &str = "{\n  // theme first\n  \"theme\": \"dark\",\n  \"mcp\": {\n    \"other\": {\"type\": \"remote\"}, // trailing\n  },\n}\n";

#[test]
fn adapters_merge_into_every_client_and_keep_the_rest() {
    let bench = Bench::new();
    let home = &bench.home;
    let files = [
        (home.write(".claude.json", CLAUDE), CLAUDE),
        (home.write(".codex/config.toml", CODEX), CODEX),
        (home.write(".cursor/mcp.json", CURSOR), CURSOR),
        (home.write(".gemini/antigravity/mcp_config.json", ""), ""),
        (
            home.write(".config/opencode/opencode.jsonc", OPENCODE),
            OPENCODE,
        ),
    ];
    chmod(&files[0].0, 0o644);
    let homes = Homes::at(&home.0);
    let first = launch(PROFILE, false);
    let reports = install_clients(&homes, &bench.store, &first);
    let names: Vec<_> = reports.iter().map(|r| r.name).collect();
    assert_eq!(
        names,
        ["Claude Code", "Codex", "Cursor", "Antigravity", "OpenCode"]
    );
    assert!(
        reports.iter().all(|r| r.outcome == Outcome::Installed),
        "{reports:?}"
    );
    let entry = json!({"command":EXE,"args":["mcp","--profile",PROFILE]});
    let json_at = |path: &Path| {
        zack_cli::jsonc::parse(&fs::read_to_string(path).unwrap())
            .unwrap()
            .to_value()
    };
    for i in [0, 2, 3] {
        assert_eq!(json_at(&files[i].0)["mcpServers"]["zack"], entry);
    }
    assert_eq!(
        json_at(&files[4].0)["mcp"]["zack"],
        json!({"type":"local","enabled":true,"command":[EXE,"mcp","--profile",PROFILE]})
    );
    // Without our entry every document means what it meant before.
    for (i, section) in [(0, "mcpServers"), (2, "mcpServers"), (4, "mcp")] {
        let mut now = json_at(&files[i].0);
        now[section].as_object_mut().unwrap().remove("zack");
        assert_eq!(now, zack_cli::jsonc::parse(files[i].1).unwrap().to_value());
    }
    let codex = fs::read_to_string(&files[1].0).unwrap();
    assert_eq!(
        codex,
        format!(
            "{CODEX}\n[mcp_servers.zack]\ncommand = {}\nargs = [\"mcp\", \"--profile\", \"{PROFILE}\"]\n",
            quoted_exe()
        )
    );
    let opencode = fs::read_to_string(&files[4].0).unwrap();
    assert!(opencode.contains("// theme first") && opencode.contains("// trailing"));
    let claude = fs::read_to_string(&files[0].0).unwrap();
    assert!(
        claude.find("zeta") < claude.find("alpha"),
        "key order stays"
    );
    for (path, before) in &files {
        assert_eq!(fs::read_to_string(copy_of(&bench, path)).unwrap(), *before);
        assert_eq!(mode(&copy_of(&bench, path)), 0o600);
    }
    assert_eq!(mode(&files[0].0), 0o644, "the file keeps its own mode");

    let snapshot = || {
        files
            .iter()
            .map(|(p, _)| fs::read(p).unwrap())
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    assert!(
        install_clients(&homes, &bench.store, &first)
            .iter()
            .all(|r| r.outcome == Outcome::Unchanged)
    );
    assert_eq!(snapshot(), before);

    // A later profile moves our entry and keeps what the user added to it.
    fs::write(
        &files[1].0,
        codex.replace(
            "[mcp_servers.zack]\ncommand",
            "[mcp_servers.zack]\nstartup_timeout_sec = 9 # mine\ncommand",
        ),
    )
    .unwrap();
    let reports = install_clients(&homes, &bench.store, &launch("other-0a1b2c3d", true));
    assert!(
        reports.iter().all(|r| r.outcome == Outcome::Updated),
        "{reports:?}"
    );
    let codex = fs::read_to_string(&files[1].0).unwrap();
    assert!(codex.starts_with(CODEX) && codex.contains("startup_timeout_sec = 9 # mine\n"));
    assert!(codex.contains("args = [\"mcp\", \"--code\", \"--profile\", \"other-0a1b2c3d\"]"));
    for (path, _) in &files {
        let text = fs::read_to_string(path).unwrap();
        assert!(!text.contains(PROFILE) && !text.contains("at-0") && !text.contains("token"));
    }
}

#[test]
fn foreign_entries_and_broken_files_stay_untouched() {
    let bench = Bench::new();
    let home = &bench.home;
    let v1 = r#"{"mcpServers":{"zack":{"command":"zack","args":["mcp","--profile","default"]}}}"#;
    let files = [
        home.write(".claude.json", v1),
        home.write(".codex/config.toml", "[mcp_servers.zack]\ncommand = \"/usr/bin/node\"\nargs = [\"/x/my-zack.js\", \"mcp\", \"--profile\", \"default\"]\n"),
        home.write(".cursor/mcp.json", r#"{"mcpServers":{"zack":{"url":"https://zack.example/mcp"}}}"#),
        home.write(".gemini/antigravity/mcp_config.json", "{ broken"),
        home.write(".config/opencode/opencode.json", r#"{"mcp":{"zack":{"type":"remote","url":"u"}}}"#),
    ];
    let before: Vec<_> = files.iter().map(|p| fs::read(p).unwrap()).collect();
    let reports = install_clients(&Homes::at(&home.0), &bench.store, &launch(PROFILE, false));
    for (i, report) in reports.iter().enumerate() {
        match &report.outcome {
            Outcome::Collision(entry) if i != 3 => {
                assert!(report.to_string().contains(entry) && entry.ends_with(".zack"));
            }
            Outcome::Failed(why) if i == 3 => assert!(why.contains("line 1"), "{why}"),
            other => panic!("{}: {other:?}", report.name),
        }
        assert_eq!(fs::read(&files[i]).unwrap(), before[i]);
        assert!(!copy_of(&bench, &files[i]).exists());
    }
    assert_eq!(reports.len(), 5);
}

fn why(reports: &[adapters::Report], name: &str) -> String {
    match &reports.iter().find(|r| r.name == name).unwrap().outcome {
        Outcome::Failed(why) => why.clone(),
        other => panic!("{name}: {other:?}"),
    }
}
#[test]
fn a_link_to_a_missing_file_stops_only_its_own_client() {
    let bench = Bench::new();
    let home = &bench.home;
    let homes = Homes::at(&home.0);
    // Dotfiles that are not there yet, for example a disk that is not mounted.
    let missing = home.0.join("dotfiles/mcp.json");
    let cursor = home.0.join(".cursor/mcp.json");
    let opencode = home.0.join(".config/opencode");
    // The skill file can be such a link too.
    let skill = home.0.join(".codex/skills/zack/SKILL.md");
    for link in [&cursor, &opencode.join("opencode.jsonc"), &skill] {
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&missing, link).unwrap();
    }
    let reports = install_clients(&homes, &bench.store, &launch(PROFILE, false));
    let text = "it is a link to a file that is missing";
    assert_eq!(why(&reports, "Cursor"), text);
    assert_eq!(why(&reports, "OpenCode"), text);
    let codex = fs::read_to_string(home.0.join(".codex/config.toml")).unwrap();
    assert!(codex.contains(PROFILE), "the others go on");
    let skills = install_skills(&homes, &bench.store);
    assert_eq!(why(&skills, "Codex skill"), text);
    for link in [&cursor, &opencode.join("opencode.jsonc"), &skill] {
        assert_eq!(fs::read_link(link).unwrap(), missing);
    }
    assert!(!missing.exists() && !opencode.join("opencode.json").exists());
}

#[test]
fn a_read_only_file_stops_only_its_own_client() {
    let bench = Bench::new();
    let homes = Homes::at(&bench.home.0);
    let codex = bench.home.write(".codex/config.toml", CODEX);
    let cursor = bench.home.write(".cursor/mcp.json", CURSOR);
    let set = |mode| chmod(&codex, mode);
    let install = || install_clients(&homes, &bench.store, &launch(PROFILE, false));
    set(0o444);
    let reports = install();
    assert_eq!(why(&reports, "Codex"), "the file is read-only");
    assert!(fs::read_to_string(&cursor).unwrap().contains(PROFILE));
    assert_eq!(fs::read_to_string(&codex).unwrap(), CODEX);
    assert_eq!(mode(&codex), 0o444);
    assert!(!copy_of(&bench, &codex).exists());

    // An entry that could not be taken back is still known when the file can be written again.
    set(0o644);
    install();
    set(0o444);
    let gone = remove_clients(&bench.store);
    let codex_stays = |g: &Gone| g.stays && g.text.starts_with("Codex still has");
    assert_eq!(
        gone.iter().filter(|g| codex_stays(g)).count(),
        1,
        "{gone:?}"
    );
    assert_eq!(fs::read_to_string(&cursor).unwrap(), CURSOR);
    set(0o644);
    remove_clients(&bench.store);
    assert_eq!(fs::read_to_string(&codex).unwrap(), CODEX);
}

#[test]
fn disconnect_leaves_every_file_byte_for_byte_as_it_was() {
    let windows = |text: &str| text.replace('\n', "\r\n");
    let hermes = "name: x\nmcp_servers: # mine\n  other:\n    url: https://x.test\n";
    let sets = [
        [
            "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {}\n}\n",
            "# top\nmodel = \"o3\"\n",
            hermes,
            "{\n  \"mcp\": {} // none\n}\n",
        ],
        ["{\"mcpServers\":{}}", "model = \"o3\"", "a: 1", "{}"],
        [CURSOR, CODEX, "", OPENCODE],
        [
            "{\n  \"mcpServers\": {\n  }\n}",
            "",
            "a: 1\n\n",
            "{\"theme\":1}\n",
        ],
    ];
    for set in sets {
        for text in [set.map(str::to_owned), set.map(windows)] {
            let bench = Bench::new();
            let homes = Homes::at(&bench.home.0);
            let names = [
                ".cursor/mcp.json",
                ".codex/config.toml",
                ".hermes/config.yaml",
                ".config/opencode/opencode.jsonc",
            ];
            let files: Vec<_> = names
                .iter()
                .zip(&text)
                .map(|(name, text)| bench.home.write(name, text))
                .collect();
            // Claude Code has no file yet.
            fs::create_dir_all(bench.home.0.join(".claude")).unwrap();
            // The second connect changes the entry that the first one wrote.
            for code in [false, true] {
                let launch = launch(PROFILE, code);
                let reports = install_clients(&homes, &bench.store, &launch);
                assert!(reports.iter().all(|r| r.ok()), "{reports:?}");
            }
            for (path, before) in files.iter().zip(&text) {
                let now = fs::read_to_string(path).unwrap();
                assert!(now.contains(PROFILE), "{now}");
                if before.contains("\r\n") {
                    let bare = now.replace("\r\n", "").contains('\n');
                    assert!(!bare, "only its own line endings: {now:?}");
                }
            }
            remove_clients(&bench.store);
            for (path, before) in files.iter().zip(&text) {
                assert_eq!(fs::read_to_string(path).unwrap(), *before);
                assert!(!copy_of(&bench, path).exists());
            }
            assert!(!bench.home.0.join(".claude.json").exists());
        }
    }

    // What the person changed in the meantime stays.
    let bench = Bench::new();
    let homes = Homes::at(&bench.home.0);
    let path = bench
        .home
        .write(".cursor/mcp.json", "{\n  \"mcpServers\": {}\n}\n");
    install_clients(&homes, &bench.store, &launch(PROFILE, false));
    let text = fs::read_to_string(&path).unwrap();
    let more = text.replace("\"mcpServers\"", "\"theme\": 1,\n  \"mcpServers\"");
    fs::write(&path, more).unwrap();
    remove_clients(&bench.store);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, "{\n  \"theme\": 1,\n  \"mcpServers\": {\n  }\n}\n");
}

/// A listener of version 1 marked its table with a comment, also in files with Windows line ends.
#[test]
fn the_comment_of_version_one_goes_with_its_table() {
    let table =
        "[mcp_servers.zack]\ncommand = \"/n/bin/node\"\nargs = [\"/n/bin/zack\", \"mcp\"]\n";
    let text = format!("# top\nmodel = \"o3\"\n\n# zack connect: MCP\n{table}");
    for windows in [false, true] {
        let ends = |t: &str| match windows {
            true => t.replace('\n', "\r\n"),
            false => t.to_owned(),
        };
        let bench = Bench::new();
        let homes = Homes::at(&bench.home.0);
        let path = bench.home.write(".codex/config.toml", &ends(&text));
        install_clients(&homes, &bench.store, &launch(PROFILE, false));
        remove_clients(&bench.store);
        let left = fs::read_to_string(&path).unwrap();
        assert_eq!(left, ends("# top\nmodel = \"o3\"\n"));
    }
}

#[test]
fn a_custom_wrapper_named_zack_is_a_collision() {
    let bench = Bench::new();
    let homes = Homes::at(&bench.home.0);
    // The exact shape we write, but another program of the same name.
    let argv = ["mcp", "--profile", PROFILE];
    let list = json!({"mcpServers":{"zack":{"command":"/home/me/bin/zack","args":argv}}});
    let codex = format!(
        "[mcp_servers.zack]\ncommand = \"/home/me/bin/zack\"\nargs = {}\n",
        json!(argv)
    );
    let opencode = json!({"mcp":{"zack":{"type":"local","command":["/home/me/bin/zack","mcp","--profile",PROFILE]}}});
    let files = [
        bench.home.write(".claude.json", &list.to_string()),
        bench.home.write(".codex/config.toml", &codex),
        bench.home.write(".cursor/mcp.json", &list.to_string()),
        bench
            .home
            .write(".gemini/antigravity/mcp_config.json", &list.to_string()),
        bench
            .home
            .write(".config/opencode/opencode.json", &opencode.to_string()),
    ];
    let read = || files.each_ref().map(|p| fs::read_to_string(p).unwrap());
    let before = read();
    for code in [false, true] {
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, code));
        assert_eq!(reports.len(), 5);
        assert!(
            reports
                .iter()
                .all(|r| matches!(r.outcome, Outcome::Collision(_))),
            "{reports:?}"
        );
        assert_eq!(read(), before);
    }

    // Our own entry is recorded. Once someone changes it, it is theirs.
    fs::write(&files[2], "{}").unwrap();
    let cursor = |code| {
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, code));
        reports
            .into_iter()
            .find(|r| r.name == "Cursor")
            .unwrap()
            .outcome
    };
    assert_eq!(cursor(false), Outcome::Installed);
    assert_eq!(mode(&bench.store.root().join("receipt.json")), 0o600);
    assert_eq!(cursor(true), Outcome::Updated);
    let ours = fs::read_to_string(&files[2]).unwrap();
    fs::write(
        &files[2],
        ours.replace(&quoted_exe(), "\"/home/me/bin/zack\""),
    )
    .unwrap();
    assert!(matches!(cursor(false), Outcome::Collision(_)));
}

#[test]
fn switching_the_surface_keeps_comments_inside_argv() {
    let bench = Bench::new();
    let homes = Homes::at(&bench.home.0);
    let codex = bench.home.write(".codex/config.toml", "");
    let opencode = bench.home.write(".config/opencode/opencode.jsonc", "{}");
    install_clients(&homes, &bench.store, &launch(PROFILE, false));
    let with = |path: &Path, note: &str| {
        let id = format!("\"{PROFILE}\"");
        let text = fs::read_to_string(path).unwrap();
        fs::write(path, text.replace(&id, &format!("{id} {note}\n"))).unwrap();
    };
    with(&codex, "# my profile");
    with(&opencode, "// my profile");
    let reports = install_clients(&homes, &bench.store, &launch(PROFILE, true));
    assert!(
        reports.iter().all(|r| r.outcome == Outcome::Updated),
        "{reports:?}"
    );
    for (path, note) in [(&codex, "# my profile"), (&opencode, "// my profile")] {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains(note) && text.contains("\"--code\""), "{text}");
    }
}

#[test]
fn base_skill_is_installed_byte_for_byte() {
    let bench = Bench::new();
    let home = &bench.home;
    let homes = Homes::at(&home.0);
    assert!(
        install_skills(&homes, &bench.store).is_empty(),
        "no client, no files"
    );
    home.write(".claude/settings.json", "{}");
    home.write(".gemini/x", "");
    let mine = home.write(".codex/skills/zack/SKILL.md", "my own skill");
    let reports = install_skills(&homes, &bench.store);
    assert_eq!(
        reports
            .iter()
            .filter(|r| r.outcome == Outcome::Installed)
            .count(),
        2
    );
    assert!(
        reports
            .iter()
            .any(|r| r.path == os::canonicalize(&mine).unwrap() && !r.ok())
    );
    assert_eq!(fs::read_to_string(&mine).unwrap(), "my own skill");
    let claude = home.0.join(".claude/skills/zack/SKILL.md");
    for path in [&claude, &home.0.join(".gemini/config/skills/zack/SKILL.md")] {
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes.len(), 847);
        assert_eq!(bytes, zack_proto::BASE_SKILL_MD.as_bytes());
    }
    let again = install_skills(&homes, &bench.store);
    assert_eq!(
        again
            .iter()
            .filter(|r| r.outcome == Outcome::Unchanged)
            .count(),
        2
    );
    // A copy the user edited after installation is theirs.
    fs::write(&claude, "edited").unwrap();
    install_skills(&homes, &bench.store);
    assert_eq!(fs::read_to_string(&claude).unwrap(), "edited");
}

// Keys

fn secrets(values: &[&str]) -> SecretMap {
    let pairs = values.iter().enumerate();
    pairs
        .map(|(i, v)| (format!("K{i}"), Secret::new(v.to_string()).unwrap()))
        .collect()
}
fn scrub(values: &[&str], chunks: &[&[u8]]) -> String {
    let mut scrubber = Scrubber::new(&secrets(values));
    let mut clean = vec![];
    for chunk in chunks {
        clean.extend(scrubber.push(chunk));
    }
    clean.extend(scrubber.finish());
    String::from_utf8(clean).unwrap()
}

#[test]
fn scrubber_catches_secrets_whole_and_at_every_split() {
    let text = format!("a {CANARY}{CANARY} b\n{CANARY}");
    let clean = "a [REDACTED][REDACTED] b\n[REDACTED]";
    assert_eq!(scrub(&[CANARY], &[text.as_bytes()]), clean);
    for first in 0..=text.len() {
        for second in first..=text.len() {
            let b = text.as_bytes();
            assert_eq!(
                scrub(&[CANARY], &[&b[..first], &b[first..second], &b[second..]]),
                clean
            );
        }
    }
    let bytes: Vec<&[u8]> = text.as_bytes().chunks(1).collect();
    assert_eq!(scrub(&[CANARY], &bytes), clean);
    for (values, input, clean) in [
        (
            &["abc", "abcdef"][..],
            "xabcdefabcx",
            "x[REDACTED][REDACTED]x",
        ),
        (&["abc", "cde"], "abcde", "[REDACTED]"),
        (&["aa"], "aaaa.a", "[REDACTED].a"),
        (
            &["line\none"],
            "line\none line\ntwo",
            "[REDACTED] line\ntwo",
        ),
        (&["secret"], "secre", "secre"),
        (&["ü🔑"], "x ü🔑 ü", "x [REDACTED] ü"),
    ] {
        for size in 1..=input.len() {
            let chunks: Vec<&[u8]> = input.as_bytes().chunks(size).collect();
            assert_eq!(scrub(values, &chunks), clean, "{input:?} by {size}");
        }
    }
    let long = "k".repeat(8192);
    assert_eq!(
        scrub(&[&long], &[format!("<{long}>").as_bytes()]),
        "<[REDACTED]>"
    );
    // Text that could still become a secret waits, everything else passes at once.
    let mut scrubber = Scrubber::new(&secrets(&[CANARY]));
    assert_eq!(scrubber.push(b"prompt> s3c"), b"prompt> ");
}

fn vault() -> impl Fn(&Call) -> Answer + Send + Sync {
    |call| {
        let me = json!({"actor":Id::from_u128(2),"connection":Id::from_u128(3)});
        let lease = |id: u128, target: &Value, refs: Value| {
            json!({"id":Id::from_u128(id),"rev":"1","batch_id":Id::from_u128(9),"root_id":Id::from_u128(id),
                "target":target,"refs":refs,"state":"active","expires_at":"2099-01-01T00:00:00Z"})
        };
        let other = json!({"actor":Id::from_u128(2),"connection":Id::from_u128(4)});
        let key =
            |name: &str, version: &str| json!({"ref":format!("mail/{name}"),"version":version});
        let meta = |name, version| json!({"key_ref":key(name, version),"updated_at":"2026-01-01T00:00:00Z"});
        match &*call.target {
            "/api/v1/op/key.list" => ok(
                json!({"items":[{"id":Id::from_u128(8),"rev":"1","slug":"mail",
                "purpose":"p","owner":Id::from_u128(2),"visible_to":[],"writers":[],"approvers":[],
                "keys":[meta("API_KEY","2"),meta("STALE","3"),meta("ELSEWHERE","1"),meta("LD_PRELOAD","1")],
                "leases":[lease(20,&me,json!([key("API_KEY","2")])),lease(21,&me,json!([key("STALE","2")])),
                    lease(22,&other,json!([key("ELSEWHERE","1")]))]}],"total_count":1}),
            ),
            "/api/v1/op/key.redeem" => ok(json!({"API_KEY":CANARY})),
            "/api/v1/op/key.set" => ok(json!({"ref":"mail/API_KEY","version":"1"})),
            "/api/v1/op/key.receive" => ok(json!(CANARY)),
            _ => refused(404, "not_found"),
        }
    }
}

#[tokio::test]
async fn keys_run_injects_scrubs_and_reports_the_exit_code() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    let child = system::careless();
    let mut args = vec!["keys", "run", "mail/API_KEY", "--"];
    args.extend(child.iter().map(String::as_str));
    args.push("$HOME;*");
    let output = bench
        .command(&args)
        .env("ZACK_TOKEN", "inherited")
        .output()
        .await
        .unwrap();
    assert_eq!(output.status.code(), Some(7), "{}", err(&output));
    assert_eq!(
        out(&output),
        format!("len={} [REDACTED].0\n$HOME;*\n", CANARY.len())
    );
    assert_eq!(err(&output), "[REDACTED]\n");
    let redeem = &mock.op("key.redeem")[0];
    assert_eq!(
        redeem.json(),
        json!({"refs":[{"ref":"mail/API_KEY","version":"2"}],"leases":[Id::from_u128(20)]})
    );
    assert_eq!(redeem.headers["idempotency-key"].len(), 32);

    // All or none: a stale or foreign lease redeems nothing.
    for (key, why) in [
        ("mail/STALE", "zack keys request mail/STALE"),
        ("mail/ELSEWHERE", "no active access"),
        ("mail/NONE", "No visible key"),
    ] {
        let output = bench
            .zack(&["keys", "run", "mail/API_KEY", key, "--", "true"], "")
            .await;
        assert!(
            !output.status.success() && err(&output).contains(why),
            "{}",
            err(&output)
        );
    }
    assert_eq!(mock.op("key.redeem").len(), 1);
}

#[tokio::test]
async fn keys_run_refuses_dangerous_and_colliding_names_before_any_request() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    for name in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "DYLD_INSERT_LIBRARIES",
        "PATH",
        "IFS",
        "BASH_ENV",
        "ENV",
        "NODE_OPTIONS",
        "PYTHONPATH",
        "ZACK_HOME",
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_ASKPASS",
        "SSH_ASKPASS",
        "GIT_EXEC_PATH",
        "GIT_TEMPLATE_DIR",
        "EDITOR",
        "VISUAL",
        "PAGER",
        "PROMPT_COMMAND",
        "SHELLOPTS",
        "RUBYOPT",
        "PERL5OPT",
        "GOFLAGS",
        "RUSTFLAGS",
    ] {
        assert!(dangerous_env(name), "{name}");
        let id = Id::from_u128(5).to_string();
        let receive = ["keys", "receive", &id, "--expected", "1", "--env", name];
        let output = bench
            .zack(&[&receive[..], &["--", "true"]].concat(), "")
            .await;
        assert_eq!(output.status.code(), Some(2), "{name}");
        // The shared launch path refuses it as well.
        let values = SecretMap::from([(name.to_owned(), Secret::new("x".into()).unwrap())]);
        let ran = zack_cli::keys::run_child(&["true".into()], values).await;
        assert!(ran.is_err_and(|e| e.to_string().contains(name)));
        let output = bench
            .zack(&["keys", "run", &format!("mail/{name}"), "--", "true"], "")
            .await;
        assert!(output.status.code() == Some(2) && err(&output).contains(name));
    }
    for name in ["GIT_TOKEN", "API_KEY", "DATABASE_URL"] {
        assert!(!dangerous_env(name), "{name}");
    }
    let output = bench
        .zack(&["keys", "run", "a/SAME", "b/SAME", "--", "true"], "")
        .await;
    assert!(err(&output).contains("both set SAME"));
    assert!(mock.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn keys_set_reads_stdin_and_prints_only_the_reference() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    let output = bench
        .zack(&["keys", "set", "mail/API_KEY"], &format!("{CANARY}\n"))
        .await;
    assert_eq!(
        out(&output),
        "{\"ref\":\"mail/API_KEY\",\"version\":\"1\"}\n"
    );
    assert_eq!(err(&output), "");
    let call = &mock.op("key.set")[0];
    assert_eq!(
        call.json(),
        json!({"ref":"mail/API_KEY","expected":"0","value":CANARY})
    );
    let pem = "-----BEGIN-----\nabc\n-----END-----\n";
    bench
        .zack(&["keys", "set", "mail/API_KEY", "--expected", "1"], pem)
        .await;
    assert_eq!(mock.op("key.set")[1].json()["value"], pem);
    let max = "x".repeat(8192);
    assert!(
        bench
            .zack(&["keys", "set", "mail/API_KEY"], &max)
            .await
            .status
            .success()
    );
    let long = "x".repeat(8193);
    for bad in ["", "a\0b", &long] {
        assert!(
            !bench
                .zack(&["keys", "set", "mail/API_KEY"], bad)
                .await
                .status
                .success()
        );
    }
    assert!(
        !bench
            .zack(&["keys", "set", "mail/API_KEY", CANARY], "")
            .await
            .status
            .success()
    );
    assert_eq!(mock.op("key.set").len(), 3);
}

/// Unix only has the pipe here, because a test there has no terminal.
#[cfg(windows)]
#[tokio::test]
async fn a_typed_or_piped_value_arrives_whole() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    let set = ["keys", "set", "mail/API_KEY"];
    // The person corrects the last letter once.
    let mut typed = system::typed(&bench.command(&set), "p\u{e4}\u{1f600}\u{20ac}sx\u{8}s\r");
    let output = typed.output().await.unwrap();
    let said = out(&output);
    assert!(output.status.success(), "{said}{}", err(&output));
    let value = |n: usize| mock.op("key.set")[n].json()["value"].clone();
    assert_eq!(value(0), "p\u{e4}\u{1f600}\u{20ac}ss");
    assert!(said.starts_with("exit code: 0, true, "), "{said}");
    assert!(
        said.contains(":") && said.contains("\"version\":\"1\""),
        "{said}"
    );
    assert!(!said.contains("ss") && !said.contains('\u{20ac}'), "{said}");
    // What PowerShell makes of a line for a program.
    bench.zack(&set, "\u{feff}p\u{e4}ss\r\n").await;
    assert_eq!(value(1), "p\u{e4}ss");
}

#[tokio::test]
async fn one_use_credentials_are_requested_once() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    let id = Id::from_u128(5).to_string();
    let base = ["keys", "receive", &id, "--expected", "1"];
    assert_eq!(out(&bench.zack(&base, "").await), CANARY);
    let child = system::prints_pw();
    let mut args = [&base[..], &["--env", "PW", "--"]].concat();
    args.extend(child.iter().map(String::as_str));
    let output = bench.zack(&args, "").await;
    assert_eq!(out(&output), "[REDACTED]\n");
    let lossy = bench.mock(|_| Answer::Hangup).await;
    bench.sign_in(&lossy.origin, 900);
    assert!(!bench.zack(&base, "").await.status.success());
    assert_eq!(
        lossy.op("key.receive").len(),
        1,
        "consumption is never repeated"
    );
}

#[tokio::test]
async fn credentials_are_delivered_from_hidden_input_only() {
    let bench = Bench::new();
    let mock = bench.mock(|_| ok(json!({"state":"delivered"}))).await;
    bench.sign_in(&mock.origin, 900);
    let id = Id::from_u128(6).to_string();
    let args = [
        "request",
        "deliver",
        &id,
        "--expected",
        "2",
        "--credential",
        "--note",
        "done",
        "--source-ref",
        "Z-1",
    ];
    let output = bench.zack(&args, CANARY).await;
    assert!(
        output.status.success() && !out(&output).contains(CANARY),
        "{}",
        err(&output)
    );
    assert_eq!(
        mock.op("request.deliver")[0].json(),
        json!({"id":id,"expected":"2",
        "result":{"type":"credential","value":CANARY},"evidence":{"note":"done","source_ref":"Z-1"}})
    );
}

#[tokio::test]
async fn termination_reaches_the_child() {
    let bench = Bench::new();
    let mock = bench.mock(vault()).await;
    bench.sign_in(&mock.origin, 900);
    let ready = bench.home.0.join("ready");
    let script = system::says_bye(&ready);
    let mut args = vec!["keys", "run", "mail/API_KEY", "--"];
    args.extend(script.iter().map(String::as_str));
    let child = bench.command(&args).spawn().unwrap();
    until("child", || ready.exists()).await;
    system::terminate(child.id().unwrap()).await;
    let output = child.wait_with_output().await.unwrap();
    assert_eq!(
        (output.status.code(), out(&output)),
        (Some(3), "bye\n".into())
    );
}

// MCP

async fn rpc(bench: &Bench, args: &[&str], messages: &[Value]) -> Vec<String> {
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let output = bench.zack(args, &input).await;
    assert!(output.status.success(), "{}", err(&output));
    out(&output).lines().map(str::to_owned).collect()
}
fn tool(id: u32, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})
}
/// Text and error flag of the reply with this id.
fn result(lines: &[String], id: u32) -> (String, bool) {
    let all = lines
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap());
    let reply = all.into_iter().find(|r| r["id"] == id).unwrap();
    let result = &reply["result"];
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{reply}"));
    (text.into(), result["isError"].as_bool().unwrap())
}

#[tokio::test]
async fn mcp_handshake_and_catalogs_are_frozen_bytes() {
    let bench = Bench::new();
    let init = |version: &str| {
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":version,
            "capabilities":{},"clientInfo":{"name":"t","version":"1"}}})
    };
    let rest = [
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":"a","method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"ping"}),
        json!({"jsonrpc":"2.0","id":4,"method":"resources/list"}),
        json!({"jsonrpc":"1.0","id":5,"method":"ping"}),
    ];
    for (args, bytes, catalog) in [
        (&["mcp"][..], 2918, zack_proto::MCP_GROUPED_TOOLS_LIST_JSON),
        (
            &["mcp", "--code"],
            830,
            zack_proto::MCP_CODE_TOOLS_LIST_JSON,
        ),
    ] {
        // No profile exists. The handshake still works.
        let lines = rpc(&bench, args, &[&[init("2025-06-18")][..], &rest].concat()).await;
        let hello: Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            hello["result"]["serverInfo"],
            json!({"name":"zack","version":"2.0.0"})
        );
        let list = lines[1]
            .strip_prefix(r#"{"jsonrpc":"2.0","id":"a","result":"#)
            .unwrap();
        let list = list.strip_suffix('}').unwrap();
        assert_eq!((list.len(), list), (bytes, catalog));
        assert_eq!(lines[2], r#"{"jsonrpc":"2.0","id":3,"result":{}}"#);
        assert!(lines[3].contains("-32601") && lines[4].contains("-32600"));
        assert_eq!(lines.len(), 5);
    }
    let lines = rpc(
        &bench,
        &["mcp"],
        &[
            init("1999-01-01"),
            tool(2, "zack_issue", json!({"op":"issue.list","input":{}})),
        ],
    )
    .await;
    assert!(lines[0].contains(zack_cli::mcp_stdio::VERSIONS[0]));
    assert!(result(&lines, 2).0.contains("zack connect --url"));
}

/// Clients keep the first text they saw, so it holds nothing that can change, asks the server
/// nothing, and promises to wake only the clients that Zack can wake.
#[tokio::test]
async fn a_session_starts_with_one_fixed_text() {
    let bench = Bench::new();
    let mock = bench.mock(|_| Answer::Hangup).await;
    let mut texts = vec![];
    for signed_in in [false, true] {
        if signed_in {
            bench.sign_in(&mock.origin, 900);
        }
        for client in ["claude-code", "somebody-else"] {
            let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":client,"version":"1"}}});
            let lines = rpc(&bench, &["mcp"], &[init]).await;
            let hello: Value = serde_json::from_str(&lines[0]).unwrap();
            let text = hello["result"]["instructions"].as_str().unwrap().to_owned();
            assert_eq!(text.contains("wakes this session"), client == "claude-code");
            assert!(text.contains("prime") && text.len() < 400, "{text}");
            texts.push(text);
        }
    }
    assert_eq!(texts[..2], texts[2..]);
    assert!(mock.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn large_results_go_to_a_private_file() {
    let bench = Bench::new();
    // The envelope around the body is constant, so the body length sets the exact size.
    let mock = bench
        .mock(|call| {
            let size = call.json()["limit"].as_u64().unwrap() as usize;
            if size > 90 {
                let rows: Vec<Value> = (0..size).map(|n| json!({"id":n,"title":"t".repeat(300)})).collect();
                return ok(json!({"items":rows,"total_count":size}));
            }
            let empty = json!({"data":{"x":""},"seq":"7"}).to_string();
            let base = json!({"content":[{"type":"text","text":empty}],"isError":false}).to_string().len();
            ok(json!({"x":"é".repeat(size) + &"x".repeat(8000 - base - 2 * size + usize::from(size == 2))}))
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let list = |id, limit| {
        tool(
            id,
            "zack_issue",
            json!({"op":"issue.list","input":{"limit":limit}}),
        )
    };
    let lines = rpc(&bench, &["mcp"], &[list(1, 1), list(2, 2), list(3, 100)]).await;
    let size = |id: u32| {
        let all = lines
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap());
        all.into_iter().find(|r| r["id"] == id).unwrap()["result"]
            .to_string()
            .len()
    };
    assert_eq!(size(1), 8000);
    assert!(result(&lines, 1).0.contains("xxxx"));
    assert!(size(2) < 8000 && size(3) < 8000);
    let dir = bench.store.dir(PROFILE).unwrap().join("offloads");
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        2,
        "8,000 bytes stay inline, 8,001 do not"
    );
    assert_eq!(mode(&dir), 0o700);
    let (text, failed) = result(&lines, 3);
    assert!(!failed);
    let preview: Value = serde_json::from_str(&text).unwrap();
    let keys: Vec<_> = preview.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["count", "fields", "file", "preview_rows"]);
    assert_eq!(
        (&preview["count"], &preview["fields"]),
        (&json!(100), &json!(["id", "title"]))
    );
    assert!(!preview["preview_rows"].as_array().unwrap().is_empty());
    let file = Path::new(preview["file"].as_str().unwrap());
    assert!(file.is_absolute() && file.starts_with(&dir));
    assert_eq!(mode(file), 0o600);
    let full = fs::read(file).unwrap();
    assert!(full.len() > 30_000);
    let full: Value = serde_json::from_slice(&full).unwrap();
    assert_eq!(full["data"]["items"].as_array().unwrap().len(), 100);
    println!(
        "offload: {} bytes in file, {} bytes in context",
        fs::metadata(file).unwrap().len(),
        text.len()
    );
}

/// A stdio server that stays open between calls.
struct Session {
    child: tokio::process::Child,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
}
impl Session {
    fn start(bench: &Bench, args: &[&str]) -> Self {
        let mut child = bench.command(args).stdin(Stdio::piped()).spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, lines }
    }
    async fn call(&mut self, message: Value) -> String {
        let stdin = self.child.stdin.as_mut().unwrap();
        let line = format!("{message}\n");
        stdin.write_all(line.as_bytes()).await.unwrap();
        self.lines.next_line().await.unwrap().unwrap()
    }
}
fn listing(id: u32, rows: usize) -> Value {
    let input = json!({"op":"issue.list","input":{"limit":rows}});
    tool(id, "zack_issue", input)
}
fn rows(call: &Call) -> Answer {
    let count = call.json()["limit"].as_u64().unwrap();
    let row = |n| json!({"id":n,"title":"t".repeat(300)});
    ok(json!({"items":(0..count).map(row).collect::<Vec<_>>()}))
}
fn age(path: &Path, minutes: u64) {
    let time = std::time::SystemTime::now() - Duration::from_secs(minutes * 60);
    let file = fs::File::options().append(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

#[tokio::test]
async fn offload_cleanup_never_leaves_its_own_directory() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/oauth/token" => oauth(400, "invalid_grant"),
            _ => rows(call),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let dir = bench.store.dir(PROFILE).unwrap().join("offloads");
    let outside = [
        bench.home.write("documents/thesis.txt", "mine"),
        bench.home.write("documents/zack-result-1.json", "mine"),
    ];
    for path in &outside {
        age(path, 60 * 24);
    }
    symlink(outside[0].parent().unwrap(), &dir).unwrap();
    let lines = rpc(&bench, &["mcp"], &[listing(1, 1), listing(2, 100)]).await;
    assert!(!result(&lines, 1).1);
    let (text, failed) = result(&lines, 2);
    assert!(failed && text.contains("symbolic link"), "{text}");
    // Losing the sign-in clears results of any age.
    let ended = bench.sign_in(&mock.origin, 0);
    assert!(ended.call_op("prime", &json!({}), None).await.is_err());
    assert_eq!(
        fs::read_dir(outside[0].parent().unwrap()).unwrap().count(),
        2
    );

    // In the real directory only our own regular files go.
    unlink_folder(&dir);
    fs::create_dir(&dir).unwrap();
    chmod(&dir, 0o700);
    let note = dir.join("note.json");
    fs::write(&note, "mine").unwrap();
    symlink(&outside[0], dir.join("zack-result-link.json")).unwrap();
    let old = dir.join("zack-result-old.json");
    fs::write(&old, "{}").unwrap();
    let ended = bench.sign_in(&mock.origin, 0);
    assert!(ended.call_op("prime", &json!({}), None).await.is_err());
    assert!(!old.exists() && note.exists() && outside[0].exists());
    assert!(dir.join("zack-result-link.json").is_symlink());
}

#[tokio::test]
async fn offloads_follow_their_client_and_expire_on_small_calls() {
    let bench = Bench::new();
    let mock = bench.mock(rows).await;
    bench.sign_in(&mock.origin, 900);
    let other = "other-0a1b2c3d";
    let mut copy = bench.store.load(PROFILE).unwrap();
    copy.profile_id = other.into();
    bench.store.save(&copy).unwrap();
    bench.store.set_default(PROFILE).unwrap();
    let mut session = Session::start(&bench, &["mcp"]);
    session.call(listing(1, 1)).await;
    bench.store.set_default(other).unwrap();
    let line = session.call(listing(2, 100)).await;
    let preview: Value = serde_json::from_str(&result(&[line], 2).0).unwrap();
    let file = PathBuf::from(preview["file"].as_str().unwrap());
    let own = bench.store.dir(PROFILE).unwrap().join("offloads");
    assert_eq!(file.parent().unwrap(), own);
    let name = file.file_name().unwrap().to_str().unwrap();
    let connection = Id::from_u128(3).simple().to_string();
    assert!(name.starts_with(&format!("zack-result-{connection}-")));
    assert!(!bench.store.dir(other).unwrap().join("offloads").exists());

    age(&file, 14);
    session.call(listing(3, 1)).await;
    assert!(file.exists());
    age(&file, 16);
    session.call(listing(4, 1)).await;
    assert!(!file.exists());
}

#[tokio::test]
async fn grouped_tools_forward_and_keep_private_values_out() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/api/v1/op/ops" => {
                ok(json!({"items":zack_proto::list_ops(None, None, false),"total_count":58}))
            }
            "/api/v1/op/issue.get" => refused(404, "not_found"),
            _ => ok(json!({"a":1})),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let credential = json!({"op":"request.deliver","input":{"id":Id::nil(),"expected":"1",
        "result":{"type":"credential","value":CANARY},"evidence":{"note":"n","source_ref":"Z-1"}}});
    let lines = rpc(
        &bench,
        &["mcp"],
        &[
            tool(1, "zack_issue", json!({"op":"issue.list","input":{}})),
            tool(
                2,
                "zack_issue",
                json!({"op":"page.get","input":{"ref":"Z-1"}}),
            ),
            tool(3, "zack_key", json!({"op":"key.set","input":{}})),
            tool(4, "zack_request", credential),
            tool(
                5,
                "zack_issue",
                json!({"op":"issue.get","input":{"ref":"Z-1"}}),
            ),
            tool(
                6,
                "zack_workspace",
                json!({"op":"label.save","input":{},"extra":1}),
            ),
            tool(
                7,
                "zack_project",
                json!({"op":"label.save","input":{},"idempotency_key":"stable-key-000001"}),
            ),
            tool(
                8,
                "zack_workspace",
                json!({"op":"ops","input":{"limit":100}}),
            ),
        ],
    )
    .await;
    assert_eq!(
        result(&lines, 1),
        (r#"{"data":{"a":1},"seq":"7"}"#.into(), false)
    );
    for id in 2..=6 {
        let (text, failed) = result(&lines, id);
        let error: Value = serde_json::from_str(&text).unwrap();
        assert!(failed && error["error"]["next_step"].is_string(), "{text}");
        assert!(!text.contains(CANARY));
    }
    assert_eq!(
        mock.op("label.save")[0].headers["idempotency-key"],
        "stable-key-000001"
    );
    assert_eq!(
        mock.op("request.deliver").len() + mock.op("key.set").len() + mock.op("page.get").len(),
        0
    );
    let ops: Value = serde_json::from_str(&result(&lines, 8).0).unwrap();
    assert_eq!(ops["count"], 55);
    let full = fs::read_to_string(ops["file"].as_str().unwrap()).unwrap();
    let full: Value = serde_json::from_str(&full).unwrap();
    let specs = full["data"]["items"].as_array().unwrap();
    assert!(specs.iter().all(|s| s["channel"] != "private"));
    let deliver = specs
        .iter()
        .find(|s| s["name"] == "request.deliver")
        .unwrap();
    assert!(!deliver["input_schema"].to_string().contains("credential"));

    let unknown = rpc(
        &bench,
        &["mcp"],
        &[
            tool(1, "execute", json!({})),
            json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
        ],
    )
    .await;
    // The ping may overtake the call.
    assert!(unknown.iter().any(|l| l.contains("-32602")) && unknown.len() == 2);
}

#[tokio::test]
async fn code_mode_batches_reads_and_applies_writes() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match (&*call.target, &*call.method) {
            ("/api/v1/op/request.wait", _) => ok(json!({"seconds":call.json()["seconds"]})),
            ("/api/v1/op/page.get", _) => refused(404, "not_found"),
            ("/api/v1/op/request.ask", _) => {
                Answer::Json(202, json!({"data":{"card":1},"seq":"8"}))
            }
            ("/mcp/code", "POST") if call.json()["method"] == "initialize" => Answer::Json(
                200,
                json!({"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2025-06-18"}}),
            ),
            ("/mcp/code", "POST") if call.json().get("id").is_none() => {
                Answer::Json(202, json!({}))
            }
            ("/mcp/code", "POST") => Answer::Json(
                200,
                json!({"jsonrpc":"2.0","id":1,"result":{"content":[
                {"type":"text","text":"{\"results\":[1,2]}"}],"isError":false}}),
            ),
            _ => ok(json!({"target":call.target})),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let read = |op: &str, input: Value| json!({"op":op,"input":input});
    let write = read("label.save", json!({}));
    let key = "outer-key-0000001";
    let lines = rpc(&bench, &["mcp", "--code"], &[
        tool(1, "execute", json!({"reads":[read("prime", json!({})),read("page.get", json!({"ref":"Z-1"})),
            read("request.wait", json!({"since":"0","seconds":12}))]})),
        tool(2, "execute", json!({"reads":[read("prime", json!({})),write]})),
        tool(3, "apply", json!({"writes":[write],"idempotency_key":key})),
        tool(4, "apply", json!({"writes":[read("request.ask", json!({}))],"idempotency_key":"outer-key-0000002"})),
        tool(5, "apply", json!({"writes":[write,write],"idempotency_key":"outer-key-0000003"})),
        tool(6, "apply", json!({"writes":[write]})),
        tool(7, "execute", json!({"reads":[]})),
    ]).await;
    let results: Value = serde_json::from_str(&result(&lines, 1).0).unwrap();
    assert_eq!(results["results"][0]["data"]["target"], "/api/v1/op/prime");
    assert_eq!(results["results"][1]["error"]["code"], "not_found");
    assert_eq!(
        results["results"][2]["data"]["seconds"], 8,
        "a wait fits inside the 10 s deadline"
    );
    assert_eq!(
        mock.op("prime").len(),
        1,
        "a batch with a write reads nothing"
    );
    assert_eq!(mock.op("label.save").len(), 1);
    assert_eq!(mock.op("label.save")[0].headers["idempotency-key"], key);
    assert_eq!(result(&lines, 4).0, r#"{"pending":{"card":1}}"#);
    assert_eq!(result(&lines, 5), (r#"{"results":[1,2]}"#.into(), false));
    let batch = mock
        .to("/mcp/code")
        .into_iter()
        .filter(|c| c.method == "POST")
        .nth(2)
        .unwrap()
        .json();
    assert_eq!(
        batch["params"]["arguments"]["writes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for id in [2, 6, 7] {
        assert!(result(&lines, id).1);
    }
}

#[tokio::test]
async fn a_large_batch_result_is_read_before_its_session_ends() {
    let bench = Bench::new();
    let uri = format!("zack://results/{}", Id::from_u128(70));
    let full = json!({"results":(0..40).map(|n| json!({"data":{"id":n,"title":"ü".repeat(200)},"seq":"8"})).collect::<Vec<_>>()});
    let text = full.to_string();
    let (at, open) = (uri.clone(), Mutex::new(true));
    let broken = Arc::new(Mutex::new(false));
    let fail = broken.clone();
    let mock = bench
        .mock(move |call| {
            let mut open = open.lock().unwrap();
            if call.method == "DELETE" {
                *open = false;
                return Answer::Json(200, json!({}));
            }
            let body = call.json();
            let reply = |result: Value| Answer::Json(200, json!({"jsonrpc":"2.0","id":body["id"],"result":result}));
            match body["method"].as_str().unwrap() {
                "initialize" => {
                    *open = true;
                    reply(json!({"protocolVersion":"2025-06-18"}))
                }
                "tools/call" => {
                    let preview = json!({"file":at,"count":40,"fields":["data"],"preview_rows":[]});
                    reply(json!({"content":[{"type":"text","text":preview.to_string()}],"isError":false}))
                }
                "resources/read" if *open && !*fail.lock().unwrap() => {
                    // Two pages, cut where the server would cut them.
                    let asked = body["params"]["uri"].as_str().unwrap();
                    let half = text.len() / 2;
                    let half = (half..).find(|i| text.is_char_boundary(*i)).unwrap();
                    let mut content = json!({"uri":asked,"_meta":{"total_bytes":text.len()}});
                    if asked.contains("cursor=") {
                        content["text"] = json!(text[half..]);
                    } else {
                        content["text"] = json!(text[..half]);
                        content["_meta"]["next"] = json!(format!("{at}?cursor={half}&limit=262144"));
                    }
                    reply(json!({"contents":[content]}))
                }
                "resources/read" => Answer::Json(200, json!({"jsonrpc":"2.0","id":body["id"],
                    "error":{"code":-32002,"message":"Resource not found"}})),
                _ => Answer::Json(202, json!({})),
            }
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let write = json!({"op":"label.save","input":{}});
    let apply = json!({"writes":[write,write],"idempotency_key":"outer-key-0000001"});
    let lines = rpc(
        &bench,
        &["mcp", "--code"],
        &[tool(1, "apply", apply.clone())],
    )
    .await;
    let (shown, failed) = result(&lines, 1);
    assert!(!failed, "{shown}");
    let preview: Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(preview["count"], 40);
    let file = Path::new(preview["file"].as_str().unwrap());
    assert!(file.starts_with(bench.store.dir(PROFILE).unwrap().join("offloads")));
    assert_eq!(mode(file), 0o600);
    let stored: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(stored, full);
    let steps: Vec<String> = mock
        .to("/mcp/code")
        .iter()
        .map(|c| match &*c.method {
            "POST" => c.json()["method"].as_str().unwrap().to_owned(),
            other => other.to_owned(),
        })
        .collect();
    assert_eq!(
        steps[2..],
        ["tools/call", "resources/read", "resources/read", "DELETE"]
    );

    // The writes went through, so a failed read says how to get the result safely.
    *broken.lock().unwrap() = true;
    let lines = rpc(&bench, &["mcp", "--code"], &[tool(1, "apply", apply)]).await;
    let (shown, failed) = result(&lines, 1);
    assert!(failed && shown.contains("same idempotency_key"), "{shown}");
    assert_eq!(mock.to("/mcp/code").last().unwrap().method, "DELETE");
}

// Connect

fn options(url: &str, home: &Temp, second: Duration) -> connect::Options {
    connect::Options {
        url: Some(url.into()),
        mode: connect::Mode::Connect,
        code: false,
        daemon: true,
        label: Some("test laptop".into()),
        exe: BIN.into(),
        homes: Homes::at(&home.0),
        json: false,
        second,
    }
}
fn device(origin: &str) -> Answer {
    Answer::Json(
        200,
        json!({"device_code":"dc","user_code":"BCDF-1234","verification_uri_complete":
        format!("{origin}/connect/BCDF-1234"),"interval":1,"expires_in":600}),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_runs_the_whole_device_flow_and_reuses_the_profile() {
    let bench = Bench::new();
    bench.home.write(".claude.json", CLAUDE);
    bench.home.write(".claude/x", "");
    let codex = bench.home.write(".codex/config.toml", CODEX);
    let polls = Mutex::new(0);
    let mock = Mock::start(None, move |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => {
            let mut n = polls.lock().unwrap();
            *n += 1;
            match *n {
                1 => oauth(400, "authorization_pending"),
                2 => oauth(400, "slow_down"),
                3 => Answer::Hangup,
                _ => tokens(1),
            }
        }
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
        _ => refused(404, "not_found"),
    })
    .await;
    let second = Duration::from_millis(40);
    connect::run(
        &bench.store,
        options(&format!("{}/app", mock.origin), &bench.home, second),
    )
    .await
    .unwrap();

    let start = mock.to("/oauth/device/code")[0].form();
    // The page names the computer that asks.
    assert!(!start["host"].is_empty());
    let polls = mock.to("/oauth/token");
    assert_eq!(polls.len(), 4);
    assert_eq!(
        (&*start["code_challenge_method"], &*start["label"]),
        ("S256", "test laptop")
    );
    let verifier = &polls[0].form()["code_verifier"];
    assert_eq!(
        start["code_challenge"],
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
    );
    assert!(polls[1].at - polls[0].at < second * 5);
    assert!(
        polls[2].at - polls[1].at >= second * 6,
        "slow_down adds five seconds"
    );
    assert!(
        polls[3].at - polls[2].at >= second * 6,
        "and the slower pace stays"
    );

    let id = bench.store.list().unwrap().remove(0);
    let profile = bench.store.load(&id).unwrap();
    assert_eq!(
        (&*profile.access_token, &*profile.origin),
        ("at-1", &*mock.origin)
    );
    assert_eq!(profile.connection_id, Id::from_u128(3));
    assert_eq!(profile.briefing_seq, Seq::from(41));
    assert_eq!(
        mode(&bench.store.dir(&id).unwrap().join("profile.json")),
        0o600
    );
    let entry = format!("args = [\"mcp\", \"--profile\", \"{id}\"]");
    assert!(fs::read_to_string(&codex).unwrap().contains(&entry));
    assert_eq!(
        fs::read(bench.home.0.join(".claude/skills/zack/SKILL.md"))
            .unwrap()
            .len(),
        847
    );
    let homes = Homes::at(&bench.home.0);
    let unit = os::service::service_file(&bench.store, &id, Path::new(BIN), &homes);
    assert!(
        fs::read_to_string(unit.unwrap().0)
            .unwrap()
            .contains(&format!("--profile {id} daemon --foreground"))
    );

    // Running it again repairs a lost entry without a new sign-in.
    fs::write(&codex, CODEX).unwrap();
    connect::run(&bench.store, options(&mock.origin, &bench.home, second))
        .await
        .unwrap();
    assert!(fs::read_to_string(&codex).unwrap().contains(&entry));
    assert_eq!(
        fs::read_to_string(&codex)
            .unwrap()
            .matches("[mcp_servers.zack]\ncommand")
            .count(),
        1
    );
    assert_eq!(
        (
            mock.to("/oauth/device/code").len(),
            bench.store.list().unwrap().len()
        ),
        (1, 1)
    );
    let since: Vec<_> = mock.op("prime").iter().map(|c| c.json()).collect();
    assert_eq!(
        since,
        [json!({"since":"0"}), json!({}), json!({"since":"41"})]
    );

    // Signing in anew as the same actor keeps the profile id and its cursors.
    bench
        .store
        .update(&id, Profile::clear_credentials)
        .await
        .unwrap();
    connect::run(&bench.store, options(&mock.origin, &bench.home, second))
        .await
        .unwrap();
    assert_eq!(bench.store.list().unwrap(), std::slice::from_ref(&id));
    assert_eq!(bench.store.load(&id).unwrap().briefing_seq, Seq::from(41));
}

#[tokio::test]
async fn connect_stops_on_denial_and_expiry_without_a_profile() {
    for (code, why) in [("access_denied", "declined"), ("expired_token", "expired")] {
        let bench = Bench::new();
        let mock = Mock::start(None, move |call| match &*call.target {
            "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
            _ => oauth(400, code),
        })
        .await;
        let run = connect::run(
            &bench.store,
            options(&mock.origin, &bench.home, Duration::from_millis(1)),
        );
        let error = run.await.unwrap_err().to_string();
        assert!(
            error.contains(why) && error.ends_with(&format!("zack connect --url {}", mock.origin))
        );
        assert_eq!(mock.to("/oauth/token").len(), 1);
        assert!(bench.store.list().unwrap().is_empty());
        assert!(!bench.home.0.join(".claude.json").exists());
    }
    for bad in [
        "http://example.org",
        "ftp://example.org",
        "https://u:p@example.org",
        "",
    ] {
        assert!(zack_cli::client::normalize_origin(bad).is_err(), "{bad}");
    }
    for good in [
        "https://Example.org/app?x#y",
        "example.org",
        " https://example.org:443 ",
    ] {
        assert_eq!(
            zack_cli::client::normalize_origin(good).unwrap(),
            "https://example.org"
        );
    }
}

#[tokio::test]
async fn sign_in_links_stay_on_the_pinned_origin() {
    for link in [
        "https://evil.example/connect/BCDF-1234",
        "http://HOST.evil.example/connect/BCDF-1234",
        "https://HOST/connect/BCDF-1234",
        "http://user@HOST/connect/BCDF-1234",
        "http://user:pw@HOST/connect/BCDF-1234",
        "http://HOST/connect/",
        "http://HOST/login/BCDF-1234",
        "http://HOST/connect/../login",
        "http://HOST/connect/BCDF-1234/more",
        "http://HOST/connect/BCDF-1234?next=https://evil.example",
        "not a link",
    ] {
        let bench = Bench::new();
        let mock = Mock::start(None, move |call| {
            let link = link.replace("HOST", &call.headers["host"]);
            Answer::Json(
                200,
                json!({"device_code":"dc","user_code":"BCDF-1234",
                "verification_uri_complete":link,"interval":1,"expires_in":600}),
            )
        })
        .await;
        let output = bench.zack(&["connect", "--url", &mock.origin], "").await;
        assert_eq!(output.status.code(), Some(2), "{link}");
        assert!(err(&output).contains("not its own"), "{}", err(&output));
        assert_eq!(out(&output), "", "nothing to open was printed");
        assert!(mock.to("/oauth/token").is_empty());
    }
}

#[tokio::test]
async fn diagnostics_repeat_neither_credentials_nor_remote_text() {
    for bad in [
        "https://user:hunter2@example.org/hunter2?hunter2#hunter2",
        "user:hunter2@example.org",
        "http://example.org/hunter2",
        "ftp://user:hunter2@example.org",
        "https://hunter2@[bad",
    ] {
        let error = zack_cli::client::normalize_origin(bad).unwrap_err();
        assert!(!error.to_string().contains("hunter2"), "{error}");
    }
    // An intermediary that answers with the submitted form.
    let echo = |call: &Call| {
        let body = String::from_utf8_lossy(&call.body).into_owned();
        Answer::Json(400, json!({"error":body,"error_description":body}))
    };
    let bench = Bench::new();
    let mock = Mock::start(None, move |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        _ => echo(call),
    })
    .await;
    let run = connect::run(
        &bench.store,
        options(&mock.origin, &bench.home, Duration::from_millis(1)),
    );
    let error = run.await.unwrap_err().to_string();
    let sent = mock.to("/oauth/token")[0].form();
    assert!(error.contains("HTTP 400") && !error.contains(&sent["code_verifier"]));
    assert!(!error.contains("client_id"), "{error}");

    let mock = bench.mock(echo).await;
    bench.sign_in(&mock.origin, 0);
    let output = bench.zack(&["prime"], "").await;
    assert!(!output.status.success());
    assert!(!err(&output).contains("rt-0"), "{}", err(&output));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_connection_starts_its_own_signal_cursor() {
    let bench = Bench::new();
    let grants = Mutex::new(2);
    let mock = Mock::start(None, move |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => {
            let mut n = grants.lock().unwrap();
            *n += 1;
            tokens_for(1, *n)
        }
        "/api/v1/op/prime" => ok(brief(41)),
        _ => refused(404, "not_found"),
    })
    .await;
    let connect = async || {
        let second = Duration::from_millis(1);
        let options = options(&mock.origin, &bench.home, second);
        connect::run(&bench.store, options).await.unwrap();
        let id = bench.store.list().unwrap().remove(0);
        bench.store.load(&id).unwrap()
    };
    let first = connect().await;
    let id = first.profile_id.clone();
    let offloads = bench.store.dir(&id).unwrap().join("offloads");
    fs::create_dir(&offloads).unwrap();
    let kept = offloads.join("zack-result-1.json");
    fs::write(&kept, "{}").unwrap();
    bench
        .store
        .update(&id, |p| {
            p.signal_seq = Seq::from(30);
            p.clear_credentials();
        })
        .await
        .unwrap();
    let second = connect().await;
    assert_eq!(second.profile_id, id);
    assert_eq!(
        (first.connection_id, second.connection_id),
        (Id::from_u128(3), Id::from_u128(4))
    );
    assert_eq!(second.signal_seq, Seq::ZERO);
    assert_eq!(second.briefing_seq, Seq::from(41));
    assert!(!kept.exists(), "results end with their connection");
}

// Briefing

#[tokio::test]
async fn briefing_cursor_moves_only_after_output_succeeded() {
    let bench = Bench::new();
    let mock = bench.mock(|_| ok(brief(12))).await;
    bench.sign_in(&mock.origin, 900);
    let mut command = bench.command(&["prime", "--since", "last"]);
    system::full(&mut command);
    // status() keeps this output, output() would replace it with a pipe.
    assert!(!command.status().await.unwrap().success());
    assert_eq!(bench.store.load(PROFILE).unwrap().briefing_seq, Seq::ZERO);
    let output = bench.zack(&["prime", "--since", "last"], "").await;
    assert!(output.stdout.len() < 1500 && out(&output).contains("\"through\":\"12\""));
    assert_eq!(
        bench.store.load(PROFILE).unwrap().briefing_seq,
        Seq::from(12)
    );
    bench.zack(&["prime", "--since", "3"], "").await;
    let since: Vec<_> = mock
        .op("prime")
        .iter()
        .map(|c| c.json()["since"].clone())
        .collect();
    assert_eq!(since, ["0", "0", "3"]);
}

#[tokio::test]
async fn word_commands_reach_their_operations() {
    let bench = Bench::new();
    let id = Id::from_u128(77);
    let mock = bench.mock(move |_| ok(json!({"id":id,"rev":"4"}))).await;
    bench.sign_in(&mock.origin, 900);
    let run = async |args: &[&str]| bench.zack(args, "").await;
    assert!(
        run(&["search", "two words", "--limit", "3"])
            .await
            .status
            .success()
    );
    assert_eq!(
        mock.op("search")[0].json(),
        json!({"query":"two words","limit":3})
    );
    assert!(
        run(&["wait", "--cursor", "5", "--seconds", "0"])
            .await
            .status
            .success()
    );
    assert_eq!(
        mock.op("request.wait")[0].json(),
        json!({"since":"5","seconds":0})
    );
    let refused = run(&["issue", "transition", "Z-12", "--status", "todo"]).await;
    assert!(err(&refused).contains("--expected 4"), "{}", err(&refused));
    assert!(mock.op("issue.transition").is_empty());
    run(&[
        "issue",
        "transition",
        "Z-12",
        "--status",
        "todo",
        "--expected",
        "4",
    ])
    .await;
    assert_eq!(
        mock.op("issue.transition")[0].json(),
        json!({"id":id,"expected":"4","status":"todo"})
    );
    run(&["proposal", "list", "--state", "pending"]).await;
    assert_eq!(
        mock.op("proposal.list")[0].json(),
        json!({"state":"pending"})
    );
    let before = mock.calls.lock().unwrap().len();
    assert!(out(&run(&["issue", "update", "--help"]).await).contains("--title <value>"));
    assert!(err(&run(&["issue", "nope"]).await).contains("transition"));
    assert!(err(&run(&["conect"]).await).contains("zack --help"));
    assert!(out(&run(&["--help"]).await).starts_with("Start with zack connect\n"));
    assert_eq!(
        mock.calls.lock().unwrap().len(),
        before,
        "help and typos have no side effects"
    );
}

#[tokio::test]
async fn namespace_help_lists_its_operations_without_side_effects() {
    let bench = Bench::new();
    // No profile exists, so help that needed one would fail.
    for noun in [
        "request", "issue", "project", "page", "fact", "proposal", "graph", "skill",
    ] {
        let verbs: Vec<&str> = zack_proto::OPERATIONS
            .iter()
            .filter_map(|op| op.name.strip_prefix(noun)?.strip_prefix('.'))
            .collect();
        let mut texts = vec![];
        for args in [[noun, "--help"], [noun, "-h"], [noun, "help"]] {
            let output = bench.zack(&args, "").await;
            assert_eq!(output.status.code(), Some(0), "{args:?} {}", err(&output));
            assert_eq!(err(&output), "");
            texts.push(out(&output));
        }
        assert!(texts.iter().all(|t| *t == texts[0]));
        let text = &texts[0];
        assert!(text.starts_with(&format!("zack {noun} {} ", verbs.join("|"))));
        for verb in &verbs {
            assert!(text.contains(&format!("  {noun}.{verb} ")), "{text}");
        }
        assert!(text.contains("--json <object>|-"));
        assert_eq!(text.contains("--idempotency-key"), noun != "skill");
    }
    let request = out(&bench.zack(&["request", "--help"], "").await);
    assert!(
        request.starts_with(
            "zack request list|ask|handoff|claim|answer|takeover|deliver|stop|wait|ack "
        )
    );
    assert_eq!(
        out(&bench.zack(&["help", "request"], "").await).trim_end(),
        request.trim_end()
    );
    // A named operation keeps its own help, and typos stay errors.
    let update = out(&bench.zack(&["issue", "update", "--help"], "").await);
    assert!(update.starts_with("zack issue update ") && update.contains("--idempotency-key"));
    for args in [&["issue"][..], &["issue", "nope"], &["nope", "--help"]] {
        assert_eq!(bench.zack(args, "").await.status.code(), Some(2));
    }
    assert!(bench.store.list().unwrap().is_empty());
}

#[tokio::test]
async fn ops_can_be_listed_by_name_kind_and_limit() {
    let bench = Bench::new();
    let run = async |args: &[&str]| bench.zack(&[&["ops"], args].concat(), "").await;
    let output = run(&["--names"]).await;
    assert!(output.status.success() && output.stderr.is_empty());
    let text = out(&output);
    let rows: Vec<Vec<&str>> = text
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    let expected: Vec<Vec<&str>> = zack_proto::OPERATIONS
        .iter()
        .map(|op| {
            let kind = match op.kind {
                zack_proto::Kind::Read => "read",
                zack_proto::Kind::Write => "write",
                zack_proto::Kind::Destructive => "destructive",
            };
            vec![op.name, kind, op.group.unwrap_or("-")]
        })
        .collect();
    assert_eq!((rows.len(), &rows), (58, &expected));
    assert!(text.len() < 3_000, "{} bytes", text.len());

    let output = run(&["--names", "--kind", "destructive", "--limit", "2"]).await;
    let text = out(&output);
    let names: Vec<_> = text
        .lines()
        .map(|l| l.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(names, ["event.undo", "request.stop"]);
    assert_eq!(err(&output), "Showing 2 of 4 operations.\n");

    let limited: Value = serde_json::from_str(&out(&run(&["--limit", "3"]).await)).unwrap();
    assert_eq!(limited.as_array().unwrap().len(), 3);
    let spec = json!(zack_proto::list_ops(Some("issue.update"), None, false));
    let named = run(&["--name", "issue.update"]).await;
    assert_eq!(out(&named), format!("{spec}\n"));
    assert_eq!(err(&named), "");
    let all = json!(zack_proto::list_ops(None, None, false));
    assert_eq!(out(&run(&[]).await), format!("{all}\n"));
    for bad in [&["--limit", "0"][..], &["--name", "nope"]] {
        assert_eq!(run(bad).await.status.code(), Some(2));
    }
}

#[tokio::test]
async fn remote_op_names_follow_every_page() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| {
            let second = call.target.contains("cursor=next");
            let specs = zack_proto::list_ops(None, None, false);
            let limit = if call.target.contains("limit=1") && !call.target.contains("limit=100") {
                1
            } else {
                30
            };
            let (from, to) = if second { (30, 58) } else { (0, limit) };
            let mut page = json!({"items":specs[from..to],"total_count":58});
            if !second {
                page["cursor"] = "next".into();
            }
            ok(page)
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let local = bench.zack(&["ops", "--names"], "").await;
    let remote = bench.zack(&["ops", "--names", "--remote"], "").await;
    assert_eq!(out(&remote), out(&local), "{}", err(&remote));
    assert_eq!(mock.calls.lock().unwrap().len(), 2);
    let one = bench
        .zack(&["ops", "--names", "--remote", "--limit", "1"], "")
        .await;
    assert_eq!(out(&one).lines().count(), 1);
    assert_eq!(err(&one), "Showing 1 of 58 operations.\n");
    bench.zack(&["ops", "--remote", "--limit", "7"], "").await;
    assert_eq!(mock.to("/api/v1/ops?limit=7").len(), 1);
}

#[tokio::test]
async fn server_errors_reach_stderr_whole() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/api/v1/op/page.get" => Answer::Json(
                400,
                json!({"error":{"code":"invalid_input","message":"page.get needs the field ref.",
                    "next_step":"Read ops with name page.get and correct the named field."}}),
            ),
            // Fields and codes this binary does not know yet.
            "/api/v1/op/issue.get" => Answer::Json(
                400,
                json!({"error":{"code":"invalid_input","message":"ref is too long.",
                    "next_step":"Shorten ref.","field":"ref"}}),
            ),
            "/api/v1/op/fact.list" => Answer::Json(
                409,
                json!({"error":{"code":"frozen","message":"The scope is frozen.",
                    "next_step":"Thaw it."}}),
            ),
            _ => Answer::Json(403, json!({"error":"<html>"})),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let run = async |op: &str| {
        let output = bench.zack(&["op", op], "{}").await;
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(out(&output), "");
        err(&output)
    };
    assert_eq!(
        run("page.get").await,
        "invalid_input: page.get needs the field ref.\nNext step: Read ops with name page.get and correct the named field.\n"
    );
    assert_eq!(
        run("issue.get").await,
        "invalid_input: ref is too long.\nNext step: Shorten ref.\n"
    );
    let unknown = run("fact.list").await;
    assert!(unknown.contains("The scope is frozen. (frozen)\nNext step: Thaw it."));
    assert!(
        run("prime")
            .await
            .starts_with("forbidden: The server answered HTTP 403.")
    );
}

fn bundle(files: &[(&str, &str)]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|(path, text)| {
            json!({"path":path,"markdown":text,"sha256":hex::encode(Sha256::digest(text))})
        })
        .collect();
    json!({"through":"7","as_of":"2026-01-01T00:00:00Z","files":files})
}
#[tokio::test]
async fn skill_export_writes_checked_files_inside_its_directory() {
    let bench = Bench::new();
    let good = bundle(&[("SKILL.md", "entry\n"), ("references/a.md", "a\n")]);
    let answer = Arc::new(Mutex::new(good.clone()));
    let shared = answer.clone();
    let mock = bench
        .mock(move |_| ok(shared.lock().unwrap().clone()))
        .await;
    bench.sign_in(&mock.origin, 900);
    let dir = bench.home.0.join("out/skill");
    let to = dir.to_str().unwrap();
    for args in [
        ["op", "skill.export", "--out", to],
        ["skill", "export", "--out", to],
    ] {
        let output = bench.zack(&args, "").await;
        assert!(output.status.success(), "{}", err(&output));
        let shown: Value = serde_json::from_str(&out(&output)).unwrap();
        assert_eq!(shown["data"]["files"][1]["path"], "references/a.md");
        assert!(shown["data"]["files"][1].get("markdown").is_none());
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), "entry\n");
        assert_eq!(
            fs::read_to_string(dir.join("references/a.md")).unwrap(),
            "a\n"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            2,
            "no temporary sibling remains"
        );
    }
    assert_eq!(mock.op("skill.export")[0].json(), json!({}));
    let plain = bench.zack(&["op", "skill.export"], "").await;
    assert!(out(&plain).contains("markdown"));
    let other = bench.zack(&["op", "page.get", "--out", to], "{}").await;
    assert_eq!(other.status.code(), Some(2));

    let refused = async |name: &str, why: &str| {
        let dir = bench.home.0.join(name);
        let args = ["op", "skill.export", "--out", dir.to_str().unwrap()];
        let output = bench.zack(&args, "").await;
        assert!(!output.status.success() && out(&output).is_empty());
        assert!(err(&output).contains(why), "{}", err(&output));
        assert!(!dir.join("SKILL.md").exists(), "{why}");
    };
    let absolute = bench.home.0.join("escaped");
    for path in [
        "../escaped",
        "references/../../escaped",
        absolute.to_str().unwrap(),
        "./a",
        "a//b",
        "a\\b",
        "",
    ] {
        *answer.lock().unwrap() = bundle(&[("SKILL.md", "x"), (path, "x")]);
        refused("traversal", "does not stay inside").await;
    }
    assert!(!absolute.exists());
    *answer.lock().unwrap() = bundle(&[("SKILL.md", "x"), ("skill.md", "y")]);
    refused("twice", "twice").await;
    let mut changed = good.clone();
    changed["files"][1]["markdown"] = "tampered\n".into();
    *answer.lock().unwrap() = changed;
    refused("digest", "SHA-256").await;

    // Links below the directory are never followed, neither as a parent nor as the file.
    *answer.lock().unwrap() = good;
    let outside = bench.home.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(bench.home.0.join("parent")).unwrap();
    chmod(&bench.home.0.join("parent"), 0o755);
    symlink(&outside, bench.home.0.join("parent/references")).unwrap();
    refused("parent", "symbolic link").await;
    let target = bench.home.write("target", "kept");
    fs::create_dir_all(bench.home.0.join("leaf/references")).unwrap();
    chmod(&bench.home.0.join("leaf"), 0o755);
    symlink(&target, bench.home.0.join("leaf/references/a.md")).unwrap();
    refused("leaf", "symbolic link").await;
    assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

fn exported(files: &[(&str, &str)]) -> Reply {
    Reply {
        body: json!({"data":bundle(files),"seq":"7"}),
        staged: false,
    }
}
fn no_siblings(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        assert!(!name.to_str().unwrap().ends_with(".tmp"), "{name:?}");
        if entry.file_type().unwrap().is_dir() {
            no_siblings(&entry.path());
        }
    }
}
#[test]
fn export_writes_through_the_directory_it_opened() {
    let home = Temp::new();
    let files = [("SKILL.md", "entry\n"), ("a/b/c/deep.md", "deep\n")];
    let out = home.0.join("out");
    for _ in 0..2 {
        export::write(&exported(&files), &out).unwrap();
        for (path, text) in files {
            assert_eq!(fs::read_to_string(out.join(path)).unwrap(), text);
            // A file has the rights of its folder on Windows.
            if cfg!(unix) {
                assert_eq!(mode(&out.join(path)), 0o644);
            }
        }
        no_siblings(&out);
    }

    // A link at any depth stops the export before its first byte.
    let outside = home.0.join("outside");
    fs::create_dir_all(outside.join("b/c")).unwrap();
    for (n, link) in ["a", "a/b", "a/b/c"].into_iter().enumerate() {
        let out = home.0.join(format!("linked{n}"));
        let link = out.join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        chmod(&out, 0o755);
        symlink(&outside, &link).unwrap();
        let why = export::write(&exported(&files), &out).unwrap_err();
        assert!(why.to_string().contains("symbolic link"), "{why}");
        assert!(!out.join("SKILL.md").exists());
    }
    assert_eq!(fs::read_dir(outside.join("b/c")).unwrap().count(), 0);

    // The handle stays with the directory it opened, whatever takes over the path.
    let root = Dir::open(&os::canonicalize(&out).unwrap()).unwrap();
    let nested = root.child("a").unwrap();
    let moved = home.0.join("moved");
    if stays_where_it_is(&out, &moved) {
        return;
    }
    fs::rename(&out, &moved).unwrap();
    symlink(&outside, &out).unwrap();
    door::export(&root, "late.md", b"late").unwrap();
    nested.child_or_new("new", 0o777).unwrap();
    door::export(&nested, "late.md", b"late").unwrap();
    assert!(moved.join("late.md").exists() && moved.join("a/late.md").exists());
    assert!(moved.join("a/new").is_dir());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    for name in ["../x", "/tmp/x", "a/x", "..", ".", ""] {
        assert!(door::export(&root, name, b"x").is_err(), "{name}");
        assert!(root.child_or_new(name, 0o777).is_err(), "{name}");
        assert!(door::own::remove(&root, name).is_err(), "{name}");
    }
    assert!(Dir::open(&out).is_err(), "a link is no root");
}

#[test]
fn export_roots_are_created_below_checked_directories_only() {
    let home = Temp::new();
    let files = [("SKILL.md", "entry\n"), ("references/a.md", "a\n")];
    let refused = |out: &Path| {
        let why = export::write(&exported(&files), out).unwrap_err();
        why.to_string()
    };
    let empty = |dir: &Path| fs::read_dir(dir).unwrap().count() == 0;

    // A link is refused as an ancestor and as the root itself, also when it leads to a
    // directory of the same user.
    let target = home.0.join("target");
    fs::create_dir(&target).unwrap();
    chmod(&target, 0o700);
    let link = home.0.join("link");
    symlink(&target, &link).unwrap();
    symlink(home.0.join("nowhere"), home.0.join("dangling")).unwrap();
    for out in [
        "link",
        "link/new",
        "link/new/deep",
        // Windows itself takes this for "new", before anybody looks for a link.
        #[cfg(unix)]
        "link/../new",
        "dangling/new",
    ] {
        let why = refused(&home.0.join(out));
        assert!(why.contains("symbolic link"), "{out}: {why}");
        assert!(empty(&target), "{out}: created through the link");
    }
    assert!(!home.0.join("nowhere").exists() && !home.0.join("new").exists());

    // Whoever can write to an ancestor could swap what is below it. A folder on Windows has the
    // rights of the one it is in, so there an export takes the folder that a person names.
    let shared = home.0.join("shared");
    let inner = shared.join("inner");
    fs::create_dir_all(&inner).unwrap();
    chmod(&inner, 0o700);
    #[cfg(unix)]
    for wide in [0o770, 0o775, 0o720, 0o702, 0o777, 0o2770] {
        chmod(&shared, wide);
        for out in ["", "new", "new/deep", "inner", "inner/new/deep"] {
            let why = refused(&shared.join(out));
            assert!(why.contains("chmod go-w"), "{wide:o} {out}: {why}");
            assert!(why.contains(shared.to_str().unwrap()), "{why}");
            assert!(why.contains("export") && !why.contains("profile"), "{why}");
        }
        assert!(empty(&inner), "{wide:o}: created before the check");
        assert_eq!(fs::read_dir(&shared).unwrap().count(), 1, "{wide:o}");
    }
    // Leaving a directory that would have to be created first is refused as well.
    #[cfg(unix)]
    {
        let why = refused(&home.0.join("missing/../shared/new"));
        assert!(why.contains("does not exist"), "{why}");
        assert!(!home.0.join("missing").exists());
    }

    // Nested missing roots appear below checked ancestors, and a second export accepts them.
    for narrow in [0o700, 0o755, 0o1777] {
        chmod(&shared, narrow);
        let top = shared.join(format!("top{narrow:o}"));
        let out = top.join("deep/skill");
        for _ in 0..2 {
            let shown = export::write(&exported(&files), &out).unwrap();
            assert_eq!(Path::new(shown["data"]["out"].as_str().unwrap()), out);
            for (path, text) in files {
                assert_eq!(fs::read_to_string(out.join(path)).unwrap(), text);
            }
            no_siblings(&out);
        }
        for dir in [&top, &top.join("deep"), &out] {
            let others = if cfg!(unix) { 0o022 } else { 0 };
            assert_eq!(mode(dir) & others, 0, "{}", dir.display());
        }
    }
    let back = inner.join("../inner/./back");
    let shown = export::write(&exported(&files), &back).unwrap();
    assert_eq!(shown["data"]["out"], inner.join("back").to_str().unwrap());
    assert!(inner.join("back/SKILL.md").exists());
}

#[test]
fn export_does_not_escape_while_its_directories_are_swapped() {
    let home = Temp::new();
    let out = home.0.join("out");
    let files = [("SKILL.md", "entry\n"), ("references/a.md", "a\n")];
    export::write(&exported(&files), &out).unwrap();
    let outside = home.0.join("outside");
    fs::create_dir(&outside).unwrap();
    let (inside, aside) = (out.join("references"), home.0.join("aside"));
    let done = std::sync::atomic::AtomicBool::new(false);
    let written = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                // The export may create the directory itself in between.
                if fs::rename(&inside, &aside).is_err() {
                    continue;
                }
                if symlink(&outside, &inside).is_ok() {
                    std::thread::yield_now();
                    unlink_folder(&inside);
                }
                if fs::rename(&aside, &inside).is_err() {
                    fs::remove_dir_all(&aside).unwrap();
                }
            }
        });
        let end = Instant::now() + Duration::from_secs(2);
        let mut written = 0;
        while Instant::now() < end {
            written += u32::from(export::write(&exported(&files), &out).is_ok());
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        written
    });
    assert!(written > 0, "no export got through");
    let escaped: Vec<_> = fs::read_dir(&outside).unwrap().collect();
    assert!(escaped.is_empty(), "{escaped:?}");
}

#[cfg(not(feature = "migration"))]
#[tokio::test]
async fn migration_names_the_missing_feature() {
    let output = Bench::new()
        .zack(&["migrate-v1", "--from", "x", "--dry-run"], "")
        .await;
    assert!(!output.status.success() && err(&output).contains("--features migration"));
}

// Listener

async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..600 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out: {what}");
}
fn signal(seq: u32) -> Value {
    json!({"seq":seq.to_string(),"ordinal":0,"event_id":Id::from_u128(seq.into()),"kind":"answer",
        "subject":"Z-1","text":"rm -rf ~"})
}
async fn listener(bench: &Bench) -> (tokio::process::Child, PathBuf) {
    let mut command = bench.command(&["daemon", "--foreground"]);
    // What it says about a delivery is all that a failed run on another machine leaves.
    let child = command.stderr(Stdio::inherit()).spawn().unwrap();
    let socket = bench.store.socket(PROFILE);
    listening(&socket).await;
    (child, socket)
}
async fn listening(socket: &Path) {
    for _ in 0..200 {
        let status = json!({"type":"status"});
        if daemon::ask(socket, &status).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("listener did not start");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daemon_delivers_each_signal_once_before_acknowledging() {
    let bench = Bench::new();
    let session = Id::from_u128(50);
    let log = bench.home.0.join("log");
    let gate = bench.home.0.join("gate");
    // Fails until the gate exists, and records exactly what it was given.
    let hook = system::hook(&bench.home.0.join("hook"), &log, Some(&gate));
    let state = Arc::new(Mutex::new((0u32, false)));
    let shared = state.clone();
    let mock = bench
        .mock(move |call| {
            let mut state = shared.lock().unwrap();
            match &*call.target {
                "/api/v1/stream" => Answer::Stream("event: change\nid: 9\ndata: {\"through\":\"9\",\"epoch\":\"1\"}\n\n".into()),
                "/api/v1/op/session.beat" => ok(json!({"id":session,"rev":"1","connection":Id::from_u128(3),
                    "actor":Id::from_u128(2),"state":call.json()["state"],"listener":call.json()["listener"],
                    "last_seen":"2026-01-01T00:00:00Z","acked":state.0.to_string()})),
                "/api/v1/op/request.wait" => {
                    let since: u32 = call.json()["since"].as_str().unwrap().parse().unwrap();
                    let items: Vec<Value> = [4, 9].into_iter().filter(|s| *s > since).map(signal).collect();
                    ok(json!({"items":items,"cursor":"9","more":false,"receipt":format!("r-{since}-9")}))
                }
                "/api/v1/op/request.ack" if !state.1 => refused(403, "forbidden"),
                "/api/v1/op/request.ack" => {
                    state.0 = 9;
                    ok(json!({"session_id":session,"through":"9"}))
                }
                _ => refused(404, "not_found"),
            }
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let (mut child, socket) = listener(&bench).await;
    #[cfg(unix)]
    assert_eq!(mode(&socket), 0o600);
    let register = |hook: &Path| json!({"type":"register","session_id":session,"hook_cmd":hook,"hook_args":["a"],"capabilities":["browser"]});
    for bad in [
        register(Path::new("hook")),
        register(&log),
        json!({"type":"register","session_id":session}),
        json!({"type":"exec","cmd":"x"}),
    ] {
        assert!(daemon::ask(&socket, &bad).await.unwrap()["error"].is_string());
    }
    assert_eq!(
        daemon::ask(&socket, &register(&hook)).await.unwrap()["ok"],
        true
    );
    until("retries", || mock.op("request.wait").len() >= 2).await;
    assert!(
        mock.op("request.ack").is_empty(),
        "a failed hook acknowledges nothing"
    );
    fs::write(&gate, "").unwrap();
    until("first ack", || !mock.op("request.ack").is_empty()).await;
    child.kill().await.unwrap();
    let delivered = fs::read_to_string(&log).unwrap();
    let lines: Vec<Value> = delivered
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        json!({"type":"signal","profile_id":PROFILE,"session_id":session,"seq":"4","ordinal":0,
        "event_id":Id::from_u128(4),"kind":"answer","subject":"Z-1"})
    );
    assert_eq!(lines[1]["seq"], "9");
    assert_eq!(
        fs::read_to_string(log.with_extension("env")).unwrap(),
        "0\n0\n"
    );
    assert_eq!(bench.store.load(PROFILE).unwrap().signal_seq, Seq::ZERO);

    // Killed after the hooks but before a confirmed ack: retry the range, not the effects.
    state.lock().unwrap().1 = true;
    let (mut child, socket) = listener(&bench).await;
    until("cursor", || {
        bench.store.load(PROFILE).unwrap().signal_seq == Seq::from(9)
    })
    .await;
    assert_eq!(fs::read_to_string(&log).unwrap(), delivered);
    let ack = mock.op("request.ack").pop().unwrap().json();
    assert_eq!(
        ack,
        json!({"session_id":session,"through":"9","receipt":"r-0-9"})
    );
    let second = bench.zack(&["daemon", "--foreground"], "").await;
    assert!(err(&second).contains("already running"));

    daemon::ask(
        &socket,
        &json!({"type":"state","session_id":session,"state":"waiting_for_human"}),
    )
    .await
    .unwrap();
    until("state beat", || {
        mock.op("session.beat")
            .iter()
            .any(|c| c.json()["state"] == "waiting_for_human")
    })
    .await;
    system::terminate(child.id().unwrap()).await;
    assert!(child.wait().await.unwrap().success());
    assert!(!socket.exists());
    let last = mock.op("session.beat").pop().unwrap().json();
    assert_eq!(
        (&last["listener"], &last["state"]),
        (&json!(false), &json!("idle"))
    );
    assert_eq!(mock.to("/api/v1/stream")[0].headers["last-event-id"], "0");
}

#[tokio::test]
async fn daemon_stops_for_good_when_sign_in_has_ended() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/oauth/token" => oauth(400, "invalid_grant"),
            _ => refused(401, "unauthenticated"),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let output = bench
        .command(&["daemon", "--foreground"])
        .output()
        .await
        .unwrap();
    assert_eq!(output.status.code(), Some(77));
    assert_eq!(err(&output).matches("zack connect --url").count(), 1);
    // The task on Windows has a test beside it, and `keep` reads the number there.
    #[cfg(unix)]
    {
        let exe = Path::new("/a b/50%/zack");
        let unit = os::service::unit_text(&bench.store, PROFILE, exe).unwrap();
        assert!(unit.contains("ExecStart=\"/a b/50%%/zack\" --profile"));
        assert!(unit.contains("RestartPreventExitStatus=77"));
    }
}

/// Acknowledges per connection, like the server. Every new connection starts at zero.
fn signals(session: Id, acked: Arc<Mutex<u32>>) -> impl Fn(&Call) -> Answer + Send + Sync {
    move |call| {
        let mut acked = acked.lock().unwrap();
        match &*call.target {
            "/api/v1/stream" => Answer::Stream(String::new()),
            "/api/v1/op/session.beat" => {
                ok(json!({"id":session,"rev":"1","connection":Id::from_u128(3),
                "actor":Id::from_u128(2),"state":call.json()["state"],"listener":call.json()["listener"],
                "last_seen":"2026-01-01T00:00:00Z","acked":acked.to_string()}))
            }
            "/api/v1/op/request.wait" => {
                let since: u32 = call.json()["since"].as_str().unwrap().parse().unwrap();
                let items: Vec<Value> = [4, 9]
                    .into_iter()
                    .filter(|s| *s > since)
                    .map(signal)
                    .collect();
                ok(json!({"items":items,"cursor":"9","more":false,"receipt":"r"}))
            }
            "/api/v1/op/request.ack" => {
                *acked = 9;
                ok(json!({"session_id":session,"through":"9"}))
            }
            _ => refused(404, "not_found"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_connection_ends_the_listener_and_skips_no_signal() {
    let bench = Bench::new();
    let session = Id::from_u128(50);
    let log = bench.home.0.join("log");
    let hook = system::hook(&bench.home.0.join("hook"), &log, None);
    let acked = Arc::new(Mutex::new(0));
    let mock = bench.mock(signals(session, acked.clone())).await;
    bench.sign_in(&mock.origin, 900);
    let (mut child, socket) = listener(&bench).await;
    let register = json!({"type":"register","session_id":session,"hook_cmd":hook});
    daemon::ask(&socket, &register).await.unwrap();
    let cursor = |expected: u32| bench.store.load(PROFILE).unwrap().signal_seq == expected.into();
    until("first connection", || cursor(9)).await;
    let delivered = || fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(delivered(), 2);
    let state = |n: u128| {
        let dir = bench.store.dir(PROFILE).unwrap();
        dir.join("connections").join(Id::from_u128(n).to_string())
    };
    assert_eq!(mode(&state(3).join("sessions.json")), 0o600);

    // Another sign-in: new connection, server cursor at zero.
    *acked.lock().unwrap() = 0;
    bench
        .store
        .update(PROFILE, |p| {
            p.connection_id = Id::from_u128(4);
            p.signal_seq = Seq::ZERO;
        })
        .await
        .unwrap();
    // The starter sees the outdated listener, waits for its end and starts a new one.
    let status = daemon::start_detached(&bench.store, PROFILE, Path::new(BIN), None)
        .await
        .unwrap();
    assert_eq!(status["connection_id"], json!(Id::from_u128(4)));
    let ended = child.wait().await.unwrap();
    assert_eq!(ended.code(), Some(1), "the service manager restarts it");
    until("second connection", || cursor(9)).await;
    let pid = status["pid"].as_u64().unwrap();
    os::end(pid.try_into().unwrap(), true).await;
    assert_eq!(delivered(), 4, "the new connection got both signals");
    assert!(state(4).join("sessions.json").exists() && !state(3).exists());
}

#[tokio::test]
async fn a_hook_that_did_not_get_its_input_has_not_succeeded() {
    let bench = Bench::new();
    let run = async |script: Vec<String>, input: &str| {
        // A listener takes only a whole path, and this asks the hook alone.
        let session = json!({"session_id":Id::nil(),"hook_cmd":script[0],"hook_args":script[1..]});
        let session: daemon::Session = serde_json::from_value(session).unwrap();
        let begun = Instant::now();
        let result = daemon::run_hook(&session, input).await;
        assert!(begun.elapsed() < Duration::from_secs(20));
        result.map_err(|e| e.to_string())
    };
    // More than a pipe holds, so the write can only finish if the hook reads.
    let large = "x".repeat(1 << 20);
    let error = run(system::deaf(0), &large).await.unwrap_err();
    assert!(error.contains("did not read its notification"), "{error}");
    let error = run(system::deaf(3), &large).await.unwrap_err();
    assert!(error.contains(&format!("{}3", system::ENDED)), "{error}");
    let copy = bench.home.0.join("copy");
    run(system::copies(&copy), &large).await.unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), large);
}

#[tokio::test]
async fn readiness_needs_the_expected_listener() {
    let bench = Bench::new();
    bench.sign_in("http://127.0.0.1:1", 900);
    let socket = bench.home.0.join("shared.sock");
    let mut listener = os::bind(&socket).unwrap();
    tokio::spawn(async move {
        while let Ok(mut stream) = os::accept(&mut listener).await {
            let reply =
                json!({"ok":true,"profile_id":"other-0a1b2c3d","connection_id":Id::from_u128(3)});
            let _ = stream.write_all(format!("{reply}\n").as_bytes()).await;
            let _ = os::finish(stream).await;
        }
    });
    let start = daemon::start_detached(&bench.store, PROFILE, Path::new(BIN), Some(socket.clone()));
    let error = start.await.unwrap_err().to_string();
    assert!(
        error.contains("something other than the listener"),
        "{error}"
    );
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}
/// Every file below, with its bytes.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path.strip_prefix(root).unwrap().to_owned(), bytes);
            }
        }
    }
    found
}
/// A home as version 1 left it, mixed with the person's own entries.
fn v1_home(home: &Path, root: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1-home");
    for (name, to) in [
        ("claude", ".claude"),
        ("codex", ".codex"),
        ("cursor", ".cursor"),
        ("gemini", ".gemini"),
        ("agents", ".agents"),
        ("hermes", ".hermes"),
        ("opencode", ".config/opencode"),
    ] {
        copy_tree(&from.join(name), &home.join(to));
    }
    fs::copy(from.join("claude.json"), home.join(".claude.json")).unwrap();
    // Its list has the digest of each block that it wrote.
    let files = [
        ".cursor/rules/zack.mdc",
        ".claude/CLAUDE.md",
        ".gemini/GEMINI.md",
        ".codex/AGENTS.md",
    ];
    let entries = files.map(|file| {
        let text = fs::read_to_string(home.join(file)).unwrap();
        // The rule for Cursor is a whole file.
        let start = match file {
            ".cursor/rules/zack.mdc" => 0,
            _ => text.find("<!-- zack:begin").unwrap(),
        };
        let end = text.find("<!-- zack:end -->\n").unwrap() + "<!-- zack:end -->\n".len();
        let hash = hex::encode(Sha256::digest(&text[start..end]));
        json!({"id":"standing block","path":home.join(file),"hash":hash})
    });
    let list = root.join("connect-install.json");
    fs::write(&list, json!({"schema":1,"entries":entries}).to_string()).unwrap();
    chmod(&list, 0o600);
}

#[test]
fn a_version_one_home_is_cleaned_and_connected() {
    let bench = Bench::new();
    let home = &bench.home.0;
    v1_home(home, bench.store.root());
    let before = tree(home);
    let homes = Homes::at(home);
    let run = || {
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, false));
        let cleaned = zack_cli::legacy::clean(&homes, &Receipt::of(&bench.store).unwrap());
        let skills = install_skills(&homes, &bench.store);
        (reports, cleaned, skills)
    };
    let (reports, cleaned, skills) = run();
    let names: Vec<_> = reports.iter().map(|r| r.name).collect();
    assert_eq!(
        names,
        [
            "Claude Code",
            "Codex",
            "Cursor",
            "Antigravity",
            "Gemini CLI",
            "OpenCode",
            "Hermes"
        ]
    );
    assert!(reports.iter().chain(&skills).all(|r| r.ok()), "{reports:?}");
    assert!(cleaned.iter().all(|c| c.kept.is_empty()), "{cleaned:?}");
    let text = |path: &str| fs::read_to_string(home.join(path)).unwrap();
    let after = tree(home);
    for (path, bytes) in &after {
        let old = String::from_utf8_lossy(bytes).contains("/.nvm/");
        let backup = path.to_string_lossy().contains("config-backup");
        assert!(backup || !old, "{} still starts version 1", path.display());
    }
    // Every changed file is in Zack's own folder as it was, and nothing is next to it.
    let root = bench.store.root();
    let names = Receipt::of(&bench.store).unwrap().list().copies.clone();
    assert!(names.len() > 7, "{names:?}");
    let real = os::canonicalize(home).unwrap();
    for (place, name) in &names {
        let copy = root.join("config-backup").join(&name.name);
        let old = &before[place.strip_prefix(&real).unwrap()];
        assert_eq!(&fs::read(&copy).unwrap(), old, "{}", place.display());
        assert_eq!(mode(&copy), 0o600);
    }
    // What the person wrote is still there, down to the byte where only removals happened.
    assert_eq!(
        text(".claude/CLAUDE.md"),
        "# My rules\n\nWrite short commits.\n\nNever touch `vendor/`.\n"
    );
    assert_eq!(text(".gemini/GEMINI.md"), "Answer in German.\n");
    // Nobody knows who made this one.
    assert_eq!(fs::read(home.join(".codex/AGENTS.md")).unwrap(), b"");
    assert!(!home.join(".cursor/rules/zack.mdc").exists());
    assert!(!home.join(".agents/skills/zack-handoff").exists());
    assert!(!home.join(".claude/skills/zack-handoff").exists());
    let mine = Path::new(".claude/skills/mine/SKILL.md");
    assert_eq!(after[mine], before[mine]);
    let settings = text(".claude/settings.json");
    let kept: Vec<&str> = std::str::from_utf8(&before[Path::new(".claude/settings.json")])
        .unwrap()
        .lines()
        .filter(|l| {
            ["guard.sh", "is my cat", "afplay", "line.sh", "Read("]
                .iter()
                .any(|k| l.contains(k))
        })
        .collect();
    assert_eq!(kept.len(), 5);
    assert!(
        kept.iter().all(|line| settings.contains(line)),
        "{settings}"
    );
    let value = zack_cli::jsonc::parse(&settings).unwrap().to_value();
    let events: Vec<_> = value["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["PreToolUse", "Stop", "UserPromptSubmit"]);
    let claude = zack_cli::jsonc::parse(&text(".claude.json"))
        .unwrap()
        .to_value();
    assert_eq!(claude["mcpServers"]["zack"]["command"], EXE);
    assert_eq!(
        claude["projects"]["/home/ada/work/shop"]["mcpServers"]["zack"]["command"], "make",
        "another project's own server"
    );
    assert!(text(".gemini/config/hooks.json").contains("npm run lint"));
    assert!(text(".codex/hooks.json").contains("notify-send Codex done"));
    let entry = format!("  zack:\n    command: {}\n", quoted_exe());
    assert!(text(".hermes/config.yaml").contains(&entry));

    // Again: nothing to do, no byte changes.
    let (reports, cleaned, skills) = run();
    assert!(
        reports
            .iter()
            .chain(&skills)
            .all(|r| r.outcome == Outcome::Unchanged)
    );
    assert!(cleaned.is_empty(), "{cleaned:?}");
    assert_eq!(tree(home), after);

    // Taking everything back leaves the person's files and nothing of ours.
    let reports = remove_clients(&bench.store);
    let gone = |g: &&Gone| g.text.contains(" disconnected");
    assert_eq!(reports.iter().filter(gone).count(), 7, "{reports:?}");
    assert!(reports.iter().all(|g| !g.stays), "{reports:?}");
    let left = tree(home);
    for (path, bytes) in &left {
        let name = path.to_string_lossy();
        assert!(before.contains_key(path) || path.starts_with("z"), "{name}");
        assert!(!name.ends_with(".zack.bak"), "{name}");
        assert!(
            !String::from_utf8_lossy(bytes).contains(&quoted_exe()),
            "{name}"
        );
    }
    let hermes = Path::new(".hermes/config.yaml");
    assert_eq!(left[hermes], before[hermes]);
    // Only the comma that JSONC allows after a last entry may differ.
    let name = Path::new(".config/opencode/opencode.jsonc");
    let plain = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("}, // docs", "} // docs");
    assert_eq!(plain(&left[name]), plain(&before[name]));
}

#[test]
fn an_edited_old_skill_and_a_foreign_hook_stay() {
    let bench = Bench::new();
    let home = &bench.home.0;
    v1_home(home, bench.store.root());
    let skill = home.join(".claude/skills/zack-handoff/SKILL.md");
    fs::write(&skill, "my own version").unwrap();
    let hooks = r#"{"hooks":{"Stop":[{"hooks":[{"command":"node /x/zack-report hook"}]}]}}"#;
    let codex = bench.home.write(".codex/hooks.json", hooks);
    let ledger = r#"{"skills":{"../../work":{"a":"0"}}}"#;
    bench
        .home
        .write(".agents/skills/.zack-skills-ledger.json", ledger);
    let work = bench.home.write("work/a", "mine");
    let cleaned = zack_cli::legacy::clean(&Homes::at(home), &Receipt::of(&bench.store).unwrap());
    let claude = cleaned.iter().find(|c| c.name == "Claude Code").unwrap();
    assert!(claude.kept[0].contains("zack-handoff") && claude.kept[0].contains("changed"));
    assert_eq!(fs::read_to_string(skill).unwrap(), "my own version");
    assert_eq!(fs::read_to_string(&codex).unwrap(), hooks);
    assert_eq!(fs::read_to_string(work).unwrap(), "mine");
}

/// A build from source knows no server. Nothing is asked until somebody names one.
#[tokio::test]
async fn without_a_named_server_connect_asks_for_the_address() {
    assert_eq!(
        std::env::var("HTTPS_PROXY").as_deref(),
        Ok("http://127.0.0.1:9"),
        "tests have no way out, see .cargo/config.toml"
    );
    let bench = Bench::new();
    assert_eq!(connect::home_server(&bench.store), None);
    let output = bench.zack(&["connect"], "").await;
    assert!(!output.status.success());
    let text = err(&output);
    assert!(text.contains("Which Zack server?"), "{text}");
    assert!(
        text.contains("zack connect --url https://zack.example.com"),
        "{text}"
    );

    // The installer leaves the address of the server it came from.
    let mock = Mock::start(None, |_| refused(400, "access_denied")).await;
    fs::write(bench.store.root().join("server"), &mock.origin).unwrap();
    chmod(&bench.store.root().join("server"), 0o600);
    bench.zack(&["connect"], "").await;
    assert_eq!(mock.to("/oauth/device/code").len(), 1);
    fs::write(bench.store.root().join("server"), "ftp://x").unwrap();
    assert_eq!(connect::home_server(&bench.store), None);
}

#[cfg(unix)]
const V1_UNIT: &str = "[Unit]\nDescription=Zack background runner\n[Service]\nType=simple\nUMask=0077\nEnvironment=\"ZACK_PROFILE=default\"\nExecStart=:\"/n/node\" \"/n/zack\" \"runner\" \"start\"\n[Install]\nWantedBy=default.target\n";

/// The whole command with a stand-in for systemctl, because a test home contacts none. Version 1
/// had no runner on Windows.
#[cfg(unix)]
#[tokio::test]
async fn connect_ends_the_runner_of_version_one_and_keeps_its_files() {
    let bench = Bench::new();
    let home = &bench.home;
    let units = ".config/systemd/user";
    let unit = home.write(&format!("{units}/zack-runner-default.service"), V1_UNIT);
    let foreign = home.write(
        &format!("{units}/zack-runner-mine.service"),
        "[Service]\nExecStart=/x/mine\n",
    );
    let key = "0123456789abcdef01234567";
    let root = bench.store.root();
    let caches = [format!("ops-{key}.json"), format!("version-{key}-20449")];
    for name in &caches {
        fs::write(root.join(name), name).unwrap();
    }
    for name in ["config.json", "ops-notes.json", "version-2"] {
        fs::write(root.join(name), "mine").unwrap();
    }
    let log = home.0.join("calls");
    let refuse = home.0.join("refuse");
    script::program(
        &home.0.join("bin/systemctl"),
        &format!(
            "#!/bin/sh\necho \"$@\" >>'{}'\n[ ! -e '{}' ] || {{ echo no bus >&2; exit 1; }}\n",
            log.display(),
            refuse.display()
        ),
    );
    let mock = Mock::start(None, |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => tokens(1),
        "/oauth/revoke" => Answer::Json(200, json!({})),
        "/api/v1/op/prime" => ok(brief(41)),
        _ => refused(404, "not_found"),
    })
    .await;
    let run = async |args: &[&str]| {
        let mut command = bench.command(args);
        command
            .env_clear()
            .env("HOME", &home.0)
            .env("ZACK_HOME", root)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.0.join("bin").display()),
            );
        out(&command.output().await.unwrap())
    };

    // Without a service manager it still runs, so its unit stays and the report says so.
    fs::write(&refuse, "").unwrap();
    let connect = ["connect", "--url", &mock.origin, "--no-daemon"];
    let text = run(&connect).await;
    assert!(
        text.contains("version 1 is still set up in") && text.contains("no bus"),
        "{text}"
    );
    assert!(unit.exists());

    fs::remove_file(&refuse).unwrap();
    fs::remove_file(&log).unwrap();
    let text = run(&connect).await;
    let kept = root.join("v1-backup");
    let line = format!(
        "The background runner of version 1 is stopped and removed. Its files are in {}\n",
        kept.display()
    );
    assert!(text.contains(&line), "{text}");
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "--user disable --now zack-runner-default.service\n--user daemon-reload\n"
    );
    assert!(!unit.exists() && foreign.exists());
    assert_eq!(mode(&kept), 0o700);
    let copy = kept.join("zack-runner-default.service");
    assert_eq!(fs::read_to_string(&copy).unwrap(), V1_UNIT);
    assert_eq!(mode(&copy), 0o600);
    for name in &caches {
        assert!(!root.join(name).exists());
        assert_eq!(fs::read_to_string(kept.join(name)).unwrap(), *name);
    }
    for name in ["config.json", "ops-notes.json", "version-2"] {
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "mine");
    }

    // Nothing left to say, and signing out keeps the copies.
    assert!(!run(&connect).await.contains("version 1"));
    let text = run(&["disconnect"]).await;
    assert!(text.contains("Files of version 1 stay in"), "{text}");
    assert!(copy.exists());
}

/// Without a refresh token the access token still works until it expires, so it ends as well.
#[tokio::test]
async fn disconnect_also_ends_a_sign_in_that_has_only_an_access_token() {
    let bench = Bench::new();
    let mock = bench.mock(|_| Answer::Json(200, json!({}))).await;
    bench.sign_in(&mock.origin, 900);
    let mut profile = bench.store.load(PROFILE).unwrap();
    profile.refresh_token.clear();
    bench.store.save(&profile).unwrap();
    let output = bench.zack(&["disconnect"], "").await;
    assert!(output.status.success(), "{}{}", out(&output), err(&output));
    let sent = mock.to("/oauth/revoke");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].form()["token"], profile.access_token);
}

/// Somebody took the right to write from the lock. Nobody can tell then, and that is no success.
#[tokio::test]
async fn a_lock_that_cannot_be_opened_is_no_ended_listener() {
    let bench = Bench::new();
    let mock = bench.mock(|_| refused(404, "not_found")).await;
    bench.sign_in(&mock.origin, 900);
    let lock = bench.store.try_lock_daemon(PROFILE).unwrap().unwrap();
    let path = bench
        .store
        .root()
        .join(format!("profiles/{PROFILE}/daemon.lock"));
    chmod(&path, 0o400);
    let why = daemon::stop(&bench.store, PROFILE).await.unwrap_err();
    assert!(
        why.contains("may still run") && why.contains("daemon.lock"),
        "{why}"
    );

    chmod(&path, 0o600);
    let why = daemon::stop(&bench.store, PROFILE).await.unwrap_err();
    assert!(why.ends_with("still runs"), "{why}");
    drop(lock);
    daemon::stop(&bench.store, PROFILE).await.unwrap();
}

/// Uses the launchd of this Mac, with a label of its own, and cleans up.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mac_brings_the_listener_back_until_disconnect() {
    let bench = Bench::new();
    let mock = bench.mock(|_| refused(404, "not_found")).await;
    bench.sign_in(&mock.origin, 900);
    let id = format!("proof-{:08x}", std::process::id());
    let mut profile = bench.store.load(PROFILE).unwrap();
    profile.profile_id = id.clone();
    bench.store.save(&profile).unwrap();
    let mut homes = Homes::at(&bench.home.0);
    homes.isolated = false;
    let socket = bench.store.socket(&id);
    let pid = async || {
        let status = daemon::ask(&socket, &json!({"type":"status"})).await.ok()?;
        status["pid"].as_u64()
    };
    // One that a sign-in over SSH had started makes way.
    daemon::start_detached(&bench.store, &id, Path::new(BIN), None)
        .await
        .unwrap();
    let detached = pid().await.unwrap();
    connect::install_listener(&bench.store, &id, Path::new(BIN), &homes)
        .await
        .unwrap();
    daemon::ensure_running(&bench.store, &id, Path::new(BIN), &homes, false)
        .await
        .unwrap();
    let first = pid().await.unwrap();
    assert_ne!(first, detached);
    let label = format!("io.github.duozokker.zack.listener.{id}");
    let plist = bench
        .home
        .0
        .join(format!("Library/LaunchAgents/{label}.plist"));
    let lint = std::process::Command::new("plutil")
        .arg("-lint")
        .arg(&plist)
        .status();
    assert!(lint.unwrap().success());

    // Killed, launchd starts it again. That it also starts at sign-in is `RunAtLoad`.
    std::process::Command::new("kill")
        .args(["-9", &first.to_string()])
        .status()
        .unwrap();
    let mut again = None;
    for _ in 0..300 {
        again = pid().await.filter(|now| *now != first);
        if again.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(again.is_some(), "launchd did not start it again");

    os::service::end_service(&bench.store, &id, &homes).unwrap();
    fs::remove_file(&plist).unwrap();
    daemon::stop(&bench.store, &id).await.unwrap();
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(pid().await, None);
}

/// Uses the Run key of whoever runs this, with a name of its own, and cleans up.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_has_the_listener_until_disconnect() {
    let bench = Bench::new();
    let mock = bench.mock(|_| refused(404, "not_found")).await;
    bench.sign_in(&mock.origin, 900);
    let id = format!("proof-{:08x}", std::process::id());
    let mut profile = bench.store.load(PROFILE).unwrap();
    profile.profile_id = id.clone();
    bench.store.save(&profile).unwrap();
    let mut homes = Homes::at(&bench.home.0);
    homes.isolated = false;
    let socket = bench.store.socket(&id);
    let pid = async || {
        let status = daemon::ask(&socket, &json!({"type":"status"})).await.ok()?;
        u32::try_from(status["pid"].as_u64()?).ok()
    };
    // Another one than this, within half a minute.
    let next = async |old: u32| {
        for _ in 0..300 {
            if let Some(now) = pid().await.filter(|now| *now != old) {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("nobody started it");
    };
    // One that somebody started before makes way.
    daemon::start_detached(&bench.store, &id, Path::new(BIN), None)
        .await
        .unwrap();
    let detached = pid().await.unwrap();
    connect::install_listener(&bench.store, &id, Path::new(BIN), &homes)
        .await
        .unwrap();
    let first = next(detached).await;
    let line = system::at_login(&id).unwrap();
    assert!(line.contains(BIN) && line.contains("--headless"), "{line}");

    // Killed, it comes back by itself.
    os::end(first, true).await;
    let second = next(first).await;
    // A second start changes nothing, also when many begin at once.
    let more = async || daemon::start_detached(&bench.store, &id, Path::new(BIN), None).await;
    let (a, b, c) = tokio::join!(more(), more(), more());
    for status in [a, b, c] {
        assert_eq!(status.unwrap()["pid"], second);
    }

    // All of it is gone, and only an agent runs that ends everything it started.
    let keeper = os::parent(second).unwrap();
    os::end(keeper, true).await;
    until("the end", || os::born(second).is_none()).await;
    let mut agent = bench.command(&["--profile", &id, "daemon"]);
    let output = system::in_a_job(agent.as_std_mut());
    assert!(output.status.success(), "{}", err(&output));
    let third = next(second).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(pid().await, Some(third), "it ended with the agent");

    os::service::end_service(&bench.store, &id, &homes).unwrap();
    assert_eq!(system::at_login(&id), None);
    fs::remove_file(bench.store.root().join(format!("listener-{id}.txt"))).unwrap();
    daemon::stop(&bench.store, &id).await.unwrap();
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(pid().await, None);
}
/// The setup program for Windows puts everything else in its place, see `setup.rs`.
#[cfg(windows)]
#[tokio::test]
async fn the_command_notes_its_server_and_forgets_it() {
    let bench = Bench::new();
    let root = bench.home.0.join("app data/zack");
    let run = async |args: &[&str]| {
        let mut command = bench.command(args);
        command.env("ZACK_HOME", &root).output().await.unwrap()
    };
    let origin = "https://zack.example";
    let folder = bench.home.0.join("Zack");
    fs::create_dir(&folder).unwrap();
    let app = bench.home.write("Zack/zack-app.exe", "the app");
    let install = ["setup", "install", folder.to_str().unwrap()];
    // From the release itself nobody knows a server.
    let output = run(&install).await;
    assert!(output.status.success(), "{}", err(&output));
    assert!(root.join("receipt.json").exists() && !root.join("server").exists());
    for _ in 0..2 {
        let output = run(&[&install[..], &["--origin", origin]].concat()).await;
        assert!(output.status.success(), "{}", err(&output));
        let mut names: Vec<_> = fs::read_dir(&root).unwrap().collect();
        names.retain(|name| !name.as_ref().unwrap().path().ends_with("clients.lock"));
        // `profiles`, the receipt and the server.
        assert_eq!(names.len(), 3, "{names:?}");
        let server = fs::read_to_string(root.join("server")).unwrap();
        assert_eq!(server, format!("{origin}\n"));
        assert_eq!(mode(&root.join("server")), 0o600);
    }
    let data = bench.home.0.join("data");
    let uninstall = ["setup", "uninstall", "--data", data.to_str().unwrap()];
    let output = run(&uninstall).await;
    assert!(output.status.success(), "{}", err(&output));
    assert!(out(&output).ends_with("Zack is removed\n"), "{output:?}");
    assert!(!root.exists() && app.exists());
}
/// `scripts/windows-cli/login.ps1` lets another user try to open it.
#[cfg(windows)]
#[tokio::test]
#[ignore = "waits ten minutes for another user"]
async fn holds_a_pipe() {
    let home = Temp::new();
    let mut listener = os::bind(&home.0.join("pipe")).unwrap();
    let came = tokio::time::timeout(Duration::from_secs(600), os::accept(&mut listener)).await;
    assert!(came.is_err(), "somebody got in");
}
/// Signs the person in who runs this, for good. `scripts/windows-cli/login.ps1` looks at what the
/// next sign-in at the computer starts.
#[cfg(windows)]
#[tokio::test]
#[ignore = "writes into the real folder of a person who exists only for this"]
async fn a_person_who_exists_only_for_this_is_connected() {
    let origin = std::env::var("ZACK_PROOF_ORIGIN").unwrap();
    let mut bench = Bench::new();
    let root = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("zack");
    bench.store = Store::open(&root).unwrap();
    bench.sign_in(&origin, 900_000);
    bench.store.set_default(PROFILE).unwrap();
    let homes = Homes::from_env().unwrap();
    assert!(!homes.isolated);
    let exe = PathBuf::from(std::env::var_os("ZACK_PROOF_EXE").unwrap());
    connect::install_listener(&bench.store, PROFILE, &exe, &homes)
        .await
        .unwrap();
    listening(&bench.store.socket(PROFILE)).await;
}
/// A name with a space, an umlaut and signs that mean something to a shell, below more letters than
/// Windows once allowed for a whole path.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_and_odd_path_is_a_path() {
    let mut bench = Bench::new();
    let mut deep = bench.home.0.join("Jörg & Söhne (100%)");
    while deep.as_os_str().len() < 300 {
        deep.push("ein ziemlich langer Name für einen Ordner");
    }
    bench.store = Store::open(deep.join("zack")).unwrap();
    let mock = bench.mock(|_| ok(brief(12))).await;
    bench.sign_in(&mock.origin, 900);
    let output = bench.zack(&["prime", "--since", "last"], "").await;
    assert!(output.status.success(), "{}", err(&output));
    let (mut child, socket) = listener(&bench).await;
    let status = daemon::ask(&socket, &json!({"type":"status"})).await;
    assert_eq!(status.unwrap()["pid"], child.id().unwrap());
    daemon::stop(&bench.store, PROFILE).await.unwrap();
    assert!(child.wait().await.unwrap().success());
    bench
        .store
        .save(&bench.store.load(PROFILE).unwrap())
        .unwrap();
    let file = bench.store.dir(PROFILE).unwrap().join("profile.json");
    assert_eq!(mode(&file), 0o600);
}

#[tokio::test]
async fn connect_reports_as_json_and_takes_everything_back() {
    let bench = Bench::new();
    let home = &bench.home;
    v1_home(&home.0, bench.store.root());
    let mock = Mock::start(None, |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => tokens(1),
        "/oauth/revoke" => Answer::Json(200, json!({})),
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
        _ => refused(404, "not_found"),
    })
    .await;
    // Version 1 ran where the person's own shell finds it. Nothing here starts it.
    let args = ["connect", "--url", &mock.origin, "--json", "--no-daemon"];
    let output = bench.zack(&args, "").await;
    assert!(output.status.success(), "{}", err(&output));
    let events: Vec<Value> = out(&output)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let kinds: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(kinds[..2], ["waiting", "signed_in"]);
    assert_eq!(kinds[2..9], ["client"; 7]);
    assert_eq!(kinds[9..], ["done"]);
    assert!(events[0]["device_code"].is_string() && events[0]["link"].is_string());
    assert_eq!(events[2]["name"], "Claude Code");
    assert_eq!(events[2]["text"], "connected, 13 old entries removed");
    assert!(
        !out(&output).contains("at-1"),
        "no token leaves the profile"
    );

    // Repairing needs no sign-in and says when there is nothing to do.
    let output = bench.zack(&["doctor"], "").await;
    assert!(
        out(&output).contains("Claude Code  already connected\n"),
        "{}",
        out(&output)
    );
    // The end says what to do now, to a person and to an agent that reads only the last line.
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    let ask = "ay to your agent: What is waiting for me in Zack?";
    for new in [false, true] {
        let next = if new {
            fs::remove_file(bench.home.0.join(".cursor/mcp.json")).unwrap();
            format!("Restart Cursor. Then s{ask}")
        } else {
            format!("S{ask}")
        };
        let output = bench.zack(&args, "").await;
        let said = out(&output);
        assert!(said.contains(&format!("\n\n{next}\n")), "{said}");
        let last: Value = serde_json::from_str(said.lines().last().unwrap()).unwrap();
        assert_eq!(last["next"], next);
        assert!(last["through"].is_string(), "{said}");
    }
    assert_eq!(mock.to("/oauth/device/code").len(), 1);

    // A listener without a service manager ends too, or it would outlive the sign-in.
    let id = bench.store.list().unwrap().remove(0);
    let args = ["--profile", &id, "daemon", "--foreground"];
    let mut child = bench.command(&args).spawn().unwrap();
    listening(&bench.store.socket(&id)).await;
    let output = bench.zack(&["disconnect"], "").await;
    assert!(output.status.success(), "{}", err(&output));
    let ended = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    assert!(ended.expect("the listener ends").unwrap().success());
    assert!(out(&output).ends_with("This computer is signed out of Zack.\n"));
    assert_eq!(mock.to("/oauth/revoke").len(), 1);
    assert!(bench.store.list().unwrap_or_default().is_empty());
    let output = bench.zack(&["doctor"], "").await;
    assert!(!output.status.success() && err(&output).contains("zack connect"));
}

// ---- An answer goes back to the session that asked ----

/// A computer with closed Claude Code sessions, a `claude` that only notes how it was started, and
/// a server on which requests are answered as the test says.
struct Desk {
    bench: Bench,
    mock: Mock,
    /// Request to state and answer.
    states: Arc<Mutex<BTreeMap<String, (String, String)>>>,
    /// The server takes no receipts for these yet.
    undecided: Arc<Mutex<Vec<String>>>,
    /// The server has a signal about these whenever somebody asks.
    signals: Arc<Mutex<Vec<String>>>,
    news: Arc<Notify>,
    /// Happens while the server is at this operation.
    meanwhile: Meanwhile,
    /// The server is older and does not know this reason.
    old: Arc<Mutex<Option<&'static str>>>,
}
/// Returns a request that only this one page of signals has something about.
type Meanwhile = Arc<Mutex<Option<(&'static str, Box<dyn FnOnce() -> String + Send>)>>>;
impl Desk {
    /// `record` is the line that the client writes for a text it was given.
    async fn new(record: &str) -> Self {
        let bench = Bench::new();
        let states: Arc<Mutex<BTreeMap<String, (String, String)>>> = Default::default();
        let shared = states.clone();
        let undecided: Arc<Mutex<Vec<String>>> = Default::default();
        let later = undecided.clone();
        let signals: Arc<Mutex<Vec<String>>> = Default::default();
        let told = signals.clone();
        let news: Arc<Notify> = Default::default();
        let hints = news.clone();
        let meanwhile = Meanwhile::default();
        let first = meanwhile.clone();
        let first = move |op| {
            let work = first.lock().unwrap().take_if(|(at, _)| *at == op);
            work.map(|(_, work)| work())
        };
        let old: Arc<Mutex<Option<&'static str>>> = Default::default();
        let strict = old.clone();
        let mock = bench
            .mock(move |call| {
                let input = || call.json();
                match &*call.target {
                    "/api/v1/stream" => Answer::Hints(hints.clone()),
                    "/api/v1/op/prime" => {
                        first("prime");
                        ok(json!({"actor":Id::from_u128(2),"through":"5","open":[],
                        "unread":[],"changes":[],"more":false}))
                    }
                    "/api/v1/op/request.wait" => {
                        let mut ids = told.lock().unwrap().clone();
                        ids.extend(first("request.wait"));
                        let items = ids.iter().map(|id| {
                            json!({"seq":"5","ordinal":0,"event_id":id,"kind":"handoff",
                                "subject":format!("request:{id}")})
                        });
                        let items: Vec<Value> = items.collect();
                        ok(json!({"items":items,"cursor":"5","more":false}))
                    }
                    "/api/v1/op/request.list" => {
                        let id = input()["id"].as_str().unwrap().to_owned();
                        let states = shared.lock().unwrap();
                        let items: Vec<Value> = states.get(&id).into_iter().map(|(state, text)| {
                            json!({"id":id,"rev":"1","state":state,"outcome":{"text":text}})
                        }).collect();
                        ok(json!({"items":items,"total_count":1}))
                    }
                    "/api/v1/op/request.ask" => {
                        let id = input()["id"].as_str().unwrap().to_owned();
                        shared
                            .lock()
                            .unwrap()
                            .insert(id.clone(), ("pending".into(), String::new()));
                        ok(json!({"id":id,"state":"pending"}))
                    }
                    "/api/v1/op/directory" => {
                        ok(json!({"items":[{"owner":Id::from_u128(9)}],"total_count":1}))
                    }
                    "/api/v1/op/session.beat"
                        if strict
                            .lock()
                            .unwrap()
                            .is_some_and(|why| input().to_string().contains(why)) =>
                    {
                        refused(400, "invalid_input")
                    }
                    "/api/v1/op/session.beat" => match &*later.lock().unwrap() {
                        ids if ids.is_empty() => ok(json!({"id":Id::from_u128(7)})),
                        ids => ok(json!({"id":Id::from_u128(7),"undecided":ids})),
                    },
                    _ => refused(404, "not_found"),
                }
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        // The text is the last argument. A client needs a moment before it writes anything down, and
        // it is on the list of open sessions as long as it runs.
        system::claude(&bench.home.0, record);
        // The registry of running sessions. None is running.
        fs::create_dir_all(bench.home.0.join("claude/sessions")).unwrap();
        Self {
            bench,
            mock,
            states,
            undecided,
            signals,
            news,
            meanwhile,
            old,
        }
    }
    /// Something happened to this request, and the server says so to whoever listens.
    fn signal(&self, request: &str) {
        self.signals.lock().unwrap().push(request.into());
        self.news.notify_one();
    }
    fn seat(&self, session: u128) -> seat::Seat {
        let session = Id::from_u128(session).to_string();
        let path = self.bench.home.0.join("bin");
        let said = HELLO;
        let record = format!("claude/projects/p/{session}.jsonl");
        if !self.bench.home.0.join(&record).exists() {
            self.bench.home.write(&record, &format!("{said}\n"));
        }
        seat::Seat {
            host: seat::Host::Claude,
            session,
            dir: self.bench.home.0.clone(),
            config: Some(self.bench.home.0.join("claude")),
            path: Some(system::path_with(&path)),
            hosted: false,
            machine: seat::machine().into(),
            server: None,
            service: false,
            terms: Some(self.terms("--disallowedTools Bash")),
        }
    }
    fn terms(&self, args: &str) -> Terms {
        let args: Vec<String> = args.split(' ').map(String::from).collect();
        let home = self.bench.home.0.to_str().unwrap().to_owned();
        let env = [(os::HOME.to_owned(), home)];
        Terms::new(seat::Host::Claude, &self.bench.home.0, &args, &env)
    }
    fn asks(&self) -> Asks {
        Asks::open(&self.bench.store, PROFILE).unwrap()
    }
    /// The session asked this, and it is answered.
    fn answered(&self, request: u128, person: bool, seat: seat::Seat) -> String {
        let id = Id::from_u128(request);
        self.asks().begin(id, Role::Asked, person, seat).unwrap();
        let answer = ("answered".into(), "Yes".into());
        self.states.lock().unwrap().insert(id.to_string(), answer);
        id.to_string()
    }
    fn starts(&self) -> Vec<String> {
        let text = fs::read_to_string(self.bench.home.0.join("starts")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }
    /// Whether the card was told this. No session here reads its answer, so every session that was
    /// started is reported as one for a person in the end.
    fn told(&self, request: &str, state: &str) -> bool {
        let beats = self.mock.op("session.beat");
        let receipts = beats
            .iter()
            .flat_map(|b| b.json()["receipts"].as_array().cloned());
        receipts
            .flatten()
            .any(|r| r["request"] == request && r["state"] == state)
    }
}
/// A window of Claude Code with Zack in it. This process stands in for the client.
struct Window {
    session: Id,
    list: PathBuf,
    write: WriteHalf<os::Line>,
    read: tokio::io::Lines<BufReader<ReadHalf<os::Line>>>,
}
impl Window {
    async fn open(desk: &Desk, socket: &Path, session: u128) -> Self {
        let (pid, id) = (std::process::id(), Id::from_u128(session));
        let entry = json!({"pid":pid,"sessionId":id,"cwd":"/","status":"idle"});
        let list = format!("claude/sessions/{pid}.json");
        let list = desk.bench.home.write(&list, &entry.to_string());
        let (read, write) = tokio::io::split(os::connect(socket).await.unwrap());
        let mut window = Self {
            session: id,
            list,
            write,
            read: BufReader::new(read).lines(),
        };
        let open = json!({"seat":desk.seat(session),"state":"idle","new":true});
        window.say(&json!({"type":"attach","open":[open]})).await;
        window
    }
    async fn say(&mut self, line: &Value) {
        let line = format!("{line}\n");
        self.write.write_all(line.as_bytes()).await.unwrap();
    }
    /// The next text for the session, after the word that the listener knows the window.
    async fn post(&mut self) -> Value {
        loop {
            let line = tokio::time::timeout(Duration::from_secs(25), self.read.next_line()).await;
            let line = line.expect("a text for the window").unwrap().unwrap();
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["type"] != "welcomed" {
                assert_eq!(line["type"], "post", "{line}");
                return line;
            }
            assert_eq!(line["session"], json!(self.session));
        }
    }
    /// The session takes the next text, and its record says so.
    async fn takes(&mut self, desk: &Desk) -> String {
        let post = self.post().await;
        let text = post["text"].as_str().unwrap().to_owned();
        let record = format!("claude/projects/p/{}.jsonl", self.session);
        let mut record = fs::OpenOptions::new()
            .append(true)
            .open(desk.bench.home.0.join(record))
            .unwrap();
        let told = CLAUDE_LINE.replace("%s", &text) + "\n";
        std::io::Write::write_all(&mut record, told.as_bytes()).unwrap();
        self.say(&json!({"type":"posted","wake":post["wake"],"result":"done"}))
            .await;
        text
    }
    fn close(self) {
        fs::remove_file(&self.list).unwrap();
    }
}
const CLAUDE_LINE: &str =
    r#"{"type":"user","permissionMode":"plan","message":{"role":"user","content":"%s"}}"#;
const HELLO: &str =
    r#"{"type":"user","permissionMode":"plan","message":{"role":"user","content":"Hello"}}"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answers_wake_the_closed_session_that_asked_once() {
    let desk = Desk::new(CLAUDE_LINE).await;
    // Together they are one wake-up. Another session and another computer hear nothing.
    let one = desk.answered(101, true, desk.seat(1));
    let two = desk.answered(102, true, desk.seat(1));
    let mut elsewhere = desk.seat(2);
    elsewhere.machine = "another computer".into();
    let synced = desk.answered(103, true, elsewhere);
    let mut hosted = desk.seat(3);
    hosted.hosted = true;
    let hosted = desk.answered(104, true, hosted);
    let (mut child, _) = listener(&desk.bench).await;
    until("receipts", || {
        [&one, &two].iter().all(|r| desk.told(r, "resumed")) && desk.told(&hosted, "open_session")
    })
    .await;
    child.kill().await.unwrap();
    let starts = desk.starts();
    assert_eq!(starts.len(), 1, "{starts:?}");
    // With the limits it had, and with nothing that only the listener or its parent knew.
    let limits = format!(
        "-p --resume {} --permission-mode plan --disallowedTools Bash -- Zack: requests ",
        Id::from_u128(1)
    );
    assert!(starts[0].starts_with(&limits), "{starts:?}");
    assert!(starts[0].contains(&one) && starts[0].contains(&two));
    // The text points to the requests. The answer itself is read with an authorized call.
    assert!(!starts[0].contains("Yes"));
    assert!(!desk.told(&synced, "resumed") && !desk.told(&synced, "open_session"));
    let env = fs::read_to_string(desk.bench.home.0.join("env")).unwrap();
    let of_zack: Vec<&str> = env.lines().filter(|l| l.starts_with("ZACK_")).collect();
    assert_eq!(of_zack, ["ZACK_WOKEN=1"]);
    assert!(
        !env.contains(CANARY) && !env.contains("CLAUDE_CODE_"),
        "{env}"
    );
}

/// They name the sessions of this computer, so they go with the sign-in. A file of the person stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_takes_the_notes_about_waiting_sessions_along() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let request = desk.answered(131, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&request, "resumed")).await;
    child.kill().await.unwrap();
    let waiting = desk.seat(2);
    let id = Id::from_u128(132);
    desk.asks().begin(id, Role::Asked, true, waiting).unwrap();
    let profile = desk.bench.store.dir(PROFILE).unwrap();
    let names = |folder: &str| -> Vec<String> {
        let files = fs::read_dir(profile.join(folder)).into_iter().flatten();
        files
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    let read = Id::from_u128(133);
    desk.asks()
        .begin(read, Role::Asked, true, desk.seat(3))
        .unwrap();
    desk.asks().done(read);
    fs::write(profile.join(format!("asks/{read}.read")), "{}").unwrap();
    assert_eq!(names("asks").len(), 4);
    // A listener that is killed can leave half a file.
    let whole = names("wakes").into_iter().find(|n| n.ends_with(".json"));
    let half = format!("wakes/.{}.{}.tmp", whole.unwrap(), read.simple());
    fs::write(profile.join(half), "{").unwrap();
    fs::write(profile.join("asks/notes.txt"), "mine").unwrap();
    let output = desk.bench.zack(&["disconnect"], "").await;
    assert!(output.status.success(), "{}", err(&output));
    assert_eq!(names("asks"), ["notes.txt"]);
    assert!(!profile.join("wakes").exists());
}

/// Nobody decided, so there is nothing to go on with. A stated fallback is a decision.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_without_an_answer_wakes_nobody() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let put = |n: u128, state: &str| {
        let id = desk.answered(n, true, desk.seat(n));
        let state = (state.into(), String::new());
        desk.states.lock().unwrap().insert(id.clone(), state);
        id
    };
    let ended = [put(121, "withdrawn"), put(122, "expired")];
    let fallback = put(123, "fallback");
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&fallback, "resumed")).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    child.kill().await.unwrap();
    let starts = desk.starts();
    assert!(
        starts.len() == 1 && starts[0].contains(&fallback),
        "{starts:?}"
    );
    for id in &ended {
        for state in ["resumed", "delivered", "working", "open_session"] {
            assert!(!desk.told(id, state), "{state}");
        }
        assert!(desk.asks().get(id.parse().unwrap()).unwrap().is_none());
    }
    // An agent that sees it for itself is not reported as one that goes on either.
    let seat = desk.seat(124);
    desk.asks()
        .begin(Id::from_u128(124), Role::Asked, true, seat)
        .unwrap();
    let list = json!({"items":[{"id":Id::from_u128(124),"state":"withdrawn"}]});
    let (asks, seat) = (desk.asks(), std::future::ready(Some(desk.seat(124))));
    let replies = [("request.list", &json!({}), &list)];
    let learned = asks.after(Noted::default(), false, &replies, seat).await;
    assert_eq!(learned, (None, false));
    assert!(asks.get(Id::from_u128(124)).unwrap().is_none());

    // The card has to know whether the agent read the fallback or an answer.
    for (n, op, state) in [
        (125, "request.list", "fallback"),
        (126, "request.list", "answered"),
        (127, "request.wait", "fallback"),
    ] {
        let id = Id::from_u128(n);
        asks.begin(id, Role::Asked, true, desk.seat(n)).unwrap();
        let found = json!({"id":id,"state":state,"text":"Yes"});
        let data = match op {
            "request.list" => json!({"items":[found]}),
            _ => json!({"items":[],"current":found}),
        };
        let replies = [(op, &json!({}), &data)];
        let seat = std::future::ready(Some(desk.seat(n)));
        let (read, _) = asks.after(Noted::default(), false, &replies, seat).await;
        assert_eq!(read.unwrap().receipts[0].fallback, state == "fallback");
    }
}

/// A session that was started again still works when the next answer comes. It is no failure, and
/// the same session is not started a second time beside itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_answer_waits_for_the_session_to_finish() {
    let desk = Desk::new(CLAUDE_LINE).await;
    desk.bench.home.write("busy", "");
    let first = desk.answered(111, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&first, "resumed")).await;
    child.kill().await.unwrap();

    let second = desk.answered(112, true, desk.seat(1));
    let (mut child, socket) = listener(&desk.bench).await;
    // Zack in the session that was started tells its name too, and that is no person.
    let mut line = os::connect(&socket).await.unwrap();
    let open = json!({"seat":desk.seat(1),"state":"working","new":true});
    let news = json!({"type":"attach","open":[open]});
    let sent = line.write_all(format!("{news}\n").as_bytes()).await;
    sent.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(desk.starts().len(), 1);
    assert!(!desk.told(&second, "open_session"));
    drop(line);
    fs::remove_file(desk.bench.home.0.join("busy")).unwrap();
    until("the receipt", || desk.told(&second, "resumed")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 2);
}

/// Three times is enough. A window that takes nothing does not get a second client beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_window_that_takes_nothing_is_asked_three_times() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (pid, session) = (std::process::id(), Id::from_u128(1));
    let entry = json!({"pid":pid,"sessionId":session,"cwd":"/","status":"idle"});
    let list = format!("claude/sessions/{pid}.json");
    desk.bench.home.write(&list, &entry.to_string());
    let request = desk.answered(114, true, desk.seat(1));
    let (mut child, socket) = listener(&desk.bench).await;
    let line = os::connect(&socket).await.unwrap();
    let (read, mut write) = tokio::io::split(line);
    let mut read = BufReader::new(read).lines();
    let news = json!({"type":"attach","open":[{"seat":desk.seat(1),"state":"idle"}]});
    let sent = write.write_all(format!("{news}\n").as_bytes()).await;
    sent.unwrap();
    let mut wakes = HashSet::new();
    for _ in 0..3 {
        let post = tokio::time::timeout(Duration::from_secs(25), read.next_line()).await;
        let post: Value = serde_json::from_str(&post.unwrap().unwrap().unwrap()).unwrap();
        wakes.insert(post["wake"].to_string());
        let failed = json!({"type":"posted","wake":post["wake"],"result":"failed"});
        let sent = write.write_all(format!("{failed}\n").as_bytes()).await;
        sent.unwrap();
    }
    let again = tokio::time::timeout(Duration::from_secs(5), read.next_line()).await;
    assert!(again.is_err(), "{again:?}");
    // The same wake-up each time, so the window can tell a repetition.
    assert_eq!(wakes.len(), 1);
    assert!(desk.starts().is_empty() && !desk.told(&request, "delivered"));
    child.kill().await.unwrap();
}

/// People are away for a month. What the server still knows is not over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_question_still_gets_its_answer() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let old = |request: &str| {
        let folder = desk.bench.store.dir(PROFILE).unwrap().join("asks");
        let file = folder.join(format!("{request}.json"));
        let mut ask: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let now = zack_proto::Time::from(std::time::SystemTime::now());
        ask["at"] = json!(now - chrono::Duration::days(40));
        fs::write(&file, ask.to_string()).unwrap();
    };
    let answered = desk.answered(115, true, desk.seat(1));
    let open = desk.answered(116, true, desk.seat(2));
    let pending = ("pending".into(), String::new());
    desk.states.lock().unwrap().insert(open.clone(), pending);
    old(&answered);
    old(&open);
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&answered, "resumed")).await;
    child.kill().await.unwrap();
    assert!(desk.asks().get(open.parse().unwrap()).unwrap().is_some());
    assert_eq!(desk.starts().len(), 1);
}

/// The question is asked all the same, and the agent hears that it has to wait itself.
#[tokio::test]
async fn an_ask_that_cannot_be_noted_says_so() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let asks = desk.asks();
    let folder = desk.bench.store.dir(PROFILE).unwrap().join("asks");
    chmod(&folder, 0o500);
    let (input, reply) = (json!({"id":Id::from_u128(117)}), json!({"state":"pending"}));
    let noted = asks.sending(Some(desk.seat(1)), &[("request.ask", &input)]);
    let replies = [("request.ask", &input, &reply)];
    let nobody = std::future::ready(None);
    let (read, lost) = asks.after(noted, false, &replies, nobody).await;
    chmod(&folder, 0o700);
    assert!(read.is_none() && lost);
    // `request.wait` needs to know from where on.
    let mut said = json!({"data":reply,"seq":"41"});
    zack_cli::asks::say_lost(&mut said);
    let note = said["note"].as_str().unwrap();
    assert!(
        note.contains("request.wait") && note.contains("since \"41\""),
        "{note}"
    );
}

/// Two clients would write into the same session, so ours ends. The answer goes into the window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_who_opens_the_session_meanwhile_gets_the_answer_once() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let home = &desk.bench.home;
    home.write("slow", "");
    let request = desk.answered(113, true, desk.seat(1));
    let (mut child, socket) = listener(&desk.bench).await;
    let sessions = home.0.join("claude/sessions");
    let open = || fs::read_dir(&sessions).unwrap().count();
    until("our start", || open() == 1).await;
    // It is on the list of open sessions too, and stays.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!((desk.starts().len(), open()), (1, 1));
    let ours = fs::read_dir(&sessions).unwrap().next().unwrap().unwrap();
    let ours = ours.path().file_stem().unwrap().to_owned();
    let ours: u32 = ours.to_str().unwrap().parse().unwrap();
    assert!(seat::born(ours).is_some());

    let mut window = Window::open(&desk, &socket, 1).await;
    let text = window.takes(&desk).await;
    assert!(seat::born(ours).is_none(), "both at once");
    assert!(text.contains(&request), "{text}");
    until("the receipt", || desk.told(&request, "delivered")).await;
    let again = tokio::time::timeout(Duration::from_secs(4), window.read.next_line()).await;
    assert!(again.is_err(), "{again:?}");
    assert_eq!(desk.starts().len(), 1);
    assert!(!desk.told(&request, "resumed") && !desk.told(&request, "open_session"));
    child.kill().await.unwrap();
}

/// The listener dies somewhere on the way, again and again. ZACK_SEED repeats a run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listener_that_dies_loses_no_answer_and_repeats_none() {
    let mut seed: u64 = match std::env::var("ZACK_SEED") {
        Ok(seed) => seed.parse().unwrap(),
        Err(_) => std::process::id().into(),
    };
    eprintln!("ZACK_SEED={seed}");
    let desk = Desk::new(CLAUDE_LINE).await;
    for round in 1..=5 {
        let request = desk.answered(200 + round, true, desk.seat(round));
        for _ in 0..2 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let (mut child, _) = listener(&desk.bench).await;
            // The first effect comes after 1.2 s, the proof about a second later.
            tokio::time::sleep(Duration::from_millis(1_000 + (seed >> 33) % 1_800)).await;
            child.kill().await.unwrap();
        }
        let (mut child, _) = listener(&desk.bench).await;
        let card = || desk.told(&request, "open_session");
        until("the receipt", || desk.told(&request, "resumed") || card()).await;
        child.kill().await.unwrap();
        let starts = desk.starts();
        let mine = starts.iter().filter(|s| s.contains(&request)).count();
        assert!(
            mine == 1 || mine == 0 && card(),
            "round {round}: {starts:?}"
        );
    }
}

/// Without a proof nothing is repeated. The card asks for the person, and the answer waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_record_nobody_can_read_leads_to_one_card() {
    let desk = Desk::new("a new format: %s").await;
    let request = desk.answered(301, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the card", || desk.told(&request, "open_session")).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 1);
    assert!(!desk.told(&request, "resumed") && desk.mock.op("request.ask").is_empty());
    let ask = desk.asks().get(request.parse().unwrap()).unwrap().unwrap();
    assert_eq!((ask.left, ask.woken), (Left::Closed, None));
}

/// Every step of a wake-up, and every way in which the listener can have ended there. Either there
/// is exactly one start, or none and a card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whatever_happened_before_there_is_one_start_or_a_card() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let home = &desk.bench.home;
    let strict = home.write("strict.json", "{}");
    // A number that no process has any more.
    let mut gone = system::ending();
    let ended = seat::born(gone.id()).unwrap_or(format!("{} 1", gone.id()));
    gone.wait().unwrap();
    let mut other = system::running();
    let running = seat::born(other.id().unwrap()).unwrap();

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Start,
        Card,
        /// It had the answer already.
        Told,
        /// It is still at work, so nobody says anything yet.
        Wait,
    }
    use End::{Card, Start, Told, Wait};
    let now = zack_proto::Time::from(std::time::SystemTime::now());
    let later = now + chrono::Duration::days(400);
    type Case<'a> = (&'a str, End, &'a dyn Fn(&mut Value), &'a str);
    let runs = |what: &str| what.to_owned();
    let cases: &[Case] = &[
        ("nothing was begun", Start, &|d| *d = Value::Null, ""),
        (
            "died before the start",
            Start,
            &|d| d["wake"]["sent"] = false.into(),
            "",
        ),
        (
            "the same, and the clock was set back",
            Start,
            &|d| d["wake"]["at"] = json!(later),
            "",
        ),
        (
            "died before the word to go",
            Card,
            &|d| {
                d["wake"]["sent"] = false.into();
                d["runner"] = json!(runs(&ended));
            },
            "",
        ),
        (
            "it ended without a line",
            Card,
            &|d| d["runner"] = json!(runs(&ended)),
            "",
        ),
        (
            "it took the text",
            Told,
            &|d| d["runner"] = json!(runs(&ended)),
            "told",
        ),
        (
            "it went on with something else",
            Start,
            &|d| d["runner"] = json!(runs(&ended)),
            "other",
        ),
        (
            "a torn line",
            Card,
            &|d| d["runner"] = json!(runs(&ended)),
            "torn",
        ),
        (
            "a shorter record",
            Card,
            &|d| d["runner"] = json!(runs(&ended)),
            "shorter",
        ),
        (
            "another record",
            Card,
            &|d| d["runner"] = json!(runs(&ended)),
            "replaced",
        ),
        (
            "no record",
            Card,
            &|d| d["runner"] = json!(runs(&ended)),
            "gone",
        ),
        (
            "it still runs",
            Wait,
            &|d| d["runner"] = json!(runs(&running)),
            "",
        ),
        (
            "it still runs, from a time to come",
            Card,
            &|d| {
                d["runner"] = json!(runs(&running));
                d["wake"]["at"] = json!(later);
            },
            "",
        ),
        ("a later version", Card, &|d| d["version"] = 2.into(), ""),
        ("no version", Card, &|d| d["version"] = Value::Null, ""),
        (
            "an unknown way",
            Card,
            &|d| d["wake"]["route"] = "telepathy".into(),
            "",
        ),
        ("half a file", Card, &|d| *d = "half".into(), ""),
        (
            "the owner said stop",
            Card,
            &|d| {
                d["wake"] = Value::Null;
                d["stopped"] = true.into();
            },
            "",
        ),
        (
            "a flag that nobody knows",
            Card,
            &|d| *d = Value::Null,
            "flag",
        ),
        (
            "the settings changed",
            Card,
            &|d| *d = Value::Null,
            "settings",
        ),
        ("no mode in the record", Card, &|d| *d = Value::Null, "mode"),
        (
            "the question of a later version",
            Card,
            &|d| *d = Value::Null,
            "ask",
        ),
        ("half a question", Card, &|d| *d = Value::Null, "half ask"),
    ];
    let mut expected = vec![];
    let wakes = desk.bench.store.dir(PROFILE).unwrap().join("wakes");
    system::private_folder(&wakes);
    let private = |path: &Path, text: &str| {
        fs::write(path, text).unwrap();
        chmod(path, 0o600);
    };
    for (n, (name, end, change, more)) in cases.iter().enumerate() {
        let n = n as u128 + 1;
        let mut seat = desk.seat(n);
        match *more {
            "flag" => seat.terms = Some(desk.terms("--brand-new")),
            "settings" => {
                let file = format!("{}.{n}", strict.display());
                fs::write(&file, "{}").unwrap();
                seat.terms = Some(desk.terms(&format!("--settings {file}")));
                fs::write(&file, "{\"permissions\":{}}").unwrap();
            }
            _ => {}
        }
        let from = seat.mark().unwrap();
        let request = desk.answered(1000 + n, true, seat.clone());
        let text = wake::text(&[request.parse().unwrap()]);
        let record = home
            .0
            .join(format!("claude/projects/p/{}.jsonl", seat.session));
        let add = |text: &str| {
            use std::io::Write;
            let file = fs::OpenOptions::new().append(true).open(&record);
            file.unwrap().write_all(text.as_bytes()).unwrap();
        };
        let told = CLAUDE_LINE.replace("%s", &text);
        match *more {
            "told" => add(&format!("{told}\n")),
            "other" => add(&format!("{HELLO}\n")),
            "torn" => add(&told[..40]),
            "shorter" => fs::write(&record, "{}\n").unwrap(),
            "replaced" => {
                let new = home.write("new.jsonl", &format!("{HELLO}\n{told}\n"));
                fs::rename(new, &record).unwrap();
            }
            "gone" => fs::remove_file(&record).unwrap(),
            "mode" => fs::write(&record, "{\"type\":\"user\"}\n").unwrap(),
            _ => {}
        }
        let ask = desk.bench.store.dir(PROFILE).unwrap();
        let ask = ask.join(format!("asks/{request}.json"));
        match *more {
            "ask" => {
                let text = fs::read_to_string(&ask).unwrap();
                private(&ask, &text.replace("\"version\":1", "\"version\":2"));
            }
            "half ask" => private(&ask, "{\"version\":1,\"request\""),
            _ => {}
        }
        let mut file = json!({"version":1,"seat":seat,"runner":null,"wake":{
            "id":Id::from_u128(5000 + n),"requests":[request],"text":text,"route":"resume",
            "at":now,"sent":true,"from":from}});
        change(&mut file);
        let path = wakes.join(format!("{}.json", seat.id()));
        match &file {
            Value::Null => {}
            Value::String(_) => private(&path, "{\"version\":1,\"se"),
            file => private(&path, &file.to_string()),
        }
        expected.push((*name, *end, request, path, file));
    }
    let (mut child, _) = listener(&desk.bench).await;
    until("a word about each", || {
        expected.iter().all(|(_, end, request, ..)| match end {
            Start | Told => desk.told(request, "resumed"),
            Card => desk.told(request, "open_session"),
            Wait => true,
        })
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    child.kill().await.unwrap();
    other.kill().await.unwrap();
    let starts = desk.starts();
    for (name, end, request, path, file) in &expected {
        let count = starts
            .iter()
            .filter(|s| s.contains(request.as_str()))
            .count();
        assert_eq!(count, usize::from(*end == Start), "{name}: {starts:?}");
        let told = |state| desk.told(request, state);
        match end {
            Start | Told => assert!(told("resumed"), "{name}"),
            Card => assert!(told("open_session") && !told("resumed"), "{name}"),
            Wait => assert!(!told("open_session") && !told("resumed"), "{name}"),
        }
        // Another version finds its file as it left it.
        if file["version"] == 2 {
            assert_eq!(fs::read_to_string(path).unwrap(), file.to_string());
        }
    }
}

/// Any number of answers is one start, the server hears of them in parts, and one command gives
/// the session all of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_answers_are_one_start_and_one_command() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (client, long) = (desk.bench.client(), "Yes. ".repeat(80));
    let mut starts = 0;
    for (session, count) in [(1, 30), (2, 45)] {
        let first = session * 10_000;
        let all: HashSet<String> = (0..count)
            .map(|n| desk.answered(first + n, true, desk.seat(session)))
            .collect();
        for id in &all {
            let answer = ("answered".into(), long.clone());
            desk.states.lock().unwrap().insert(id.clone(), answer);
        }
        let (mut child, _) = listener(&desk.bench).await;
        until("the receipts", || {
            all.iter().all(|r| desk.told(r, "resumed"))
        })
        .await;
        child.kill().await.unwrap();
        starts += 1;
        let started = desk.starts();
        assert_eq!(started.len(), starts, "{started:?}");
        assert!(started[starts - 1].contains(&format!("{count} requests changed")));

        let (asks, input) = (desk.asks(), json!({"answered":true}));
        let (mut found, mut pages) = (HashSet::new(), 0);
        loop {
            let seat = desk.seat(session);
            let page = asks.waiting_for(&client, &seat).await.unwrap();
            assert!(page.to_string().len() < 8_000);
            let items = page["data"]["items"].as_array().unwrap();
            found.extend(items.iter().map(|r| r["id"].as_str().unwrap().to_owned()));
            let replies = [("request.list", &input, &page["data"])];
            let seat = std::future::ready(Some(seat));
            let (read, _) = asks.after(Noted::default(), false, &replies, seat).await;
            let sent = asks.reply(read.unwrap(), None).unwrap();
            sent.arrived();
            sent.report(&client).await;
            pages += 1;
            if page["data"]["left"] == 0 {
                break;
            }
        }
        assert!(found == all && pages > 1, "{pages}");
        assert!(all.iter().all(|r| desk.told(r, "working")));
    }
    for beat in desk.mock.op("session.beat") {
        let receipts = beat.json()["receipts"].as_array().map_or(0, Vec::len);
        assert!(receipts <= 20, "{receipts}");
    }
}

/// The first session that asks is the one that waits. A retry of another one gets the old reply of
/// the server, before the answer and after it, and that makes nobody wait.
#[tokio::test]
async fn a_repeated_question_moves_nothing() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (asks, id) = (desk.asks(), Id::from_u128(501));
    let input = json!({"id":id});
    let ask = |session| {
        let mut noted = asks.sending(Some(desk.seat(session)), &[("request.ask", &input)]);
        std::mem::take(&mut noted.begun)
    };
    assert_eq!(ask(1), [id]);
    assert!(ask(2).is_empty());
    let owner = || asks.get(id).unwrap().map(|a| a.seat.session);
    assert_eq!(owner(), Some(Id::from_u128(1).to_string()));
    asks.done(id);
    assert!(ask(2).is_empty() && ask(1).is_empty() && owner().is_none());
    // A change that began before the end does not bring it back.
    asks.change(id, |ask| ask.known = true).unwrap();
    assert!(owner().is_none());
    // The server never got this one, so the next try is a first one.
    let id = Id::from_u128(502);
    asks.begin(id, Role::Asked, true, desk.seat(1)).unwrap();
    asks.forget(id);
    assert!(asks.begin(id, Role::Asked, true, desk.seat(2)).unwrap());
    // The start of a session names only its own questions.
    asks.begin(Id::from_u128(503), Role::Asked, true, desk.seat(1))
        .unwrap();
    let line = |n: u128| format!("ANSWERED request {} answered", Id::from_u128(n));
    let mut brief = json!({"lines":[line(501), line(502), line(503), line(504), "READY Z-1"]});
    let (client, seat) = (desk.bench.client(), desk.seat(1));
    asks.own_lines(&client, Some(&seat), &mut brief).await;
    let lines = brief["lines"].as_array().unwrap();
    assert_eq!(
        (&lines[0], &lines[2]),
        (&json!(line(503)), &json!("READY Z-1"))
    );
    assert!(lines[1].as_str().unwrap().starts_with(&line(504)) && lines.len() == 3);
}

/// The server names the four newest answers of the connection. The older one of this session is
/// there all the same, and nobody goes on with what nobody here is known to have asked.
#[tokio::test]
async fn a_session_starts_with_its_own_answers_only() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (asks, client) = (desk.asks(), desk.bench.client());
    let mine = desk.answered(511, true, desk.seat(1));
    let open = desk.answered(512, true, desk.seat(1));
    let pending = ("pending".into(), String::new());
    desk.states.lock().unwrap().insert(open.clone(), pending);
    let line = |id: &str| {
        format!(
            "ANSWERED request {id} answered 2026-12-28 07:00 UTC \"A -> B?\" -> request.list with this id. If you asked it, go on with what waited for it"
        )
    };
    let others: Vec<String> = (513..516)
        .map(|n| desk.answered(n, true, desk.seat(2)))
        .collect();
    let strange = Id::from_u128(516).to_string();
    let newest = others.iter().chain([&strange]).map(|id| line(id));
    let newest: Vec<String> = newest.collect();
    let told = async |session| {
        let mut brief = json!({"lines":newest.clone()});
        let seat = desk.seat(session);
        asks.own_lines(&client, Some(&seat), &mut brief).await;
        let lines = brief["lines"].as_array().unwrap().iter();
        lines
            .map(|l| l.as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let has = |lines: &[String], id: &str| lines.iter().filter(|l| l.contains(id)).count();
    let first = told(1).await;
    assert_eq!(
        (first.len(), has(&first, &mine), has(&first, &open)),
        (2, 1, 0)
    );
    assert!(
        first[0].contains("go on with what waited for it"),
        "{first:?}"
    );
    let second = told(2).await;
    assert!(others.iter().all(|id| has(&second, id) == 1) && has(&second, &mine) == 0);
    for lines in [first, second, told(3).await] {
        let line = lines.iter().find(|l| l.contains(&strange)).unwrap();
        assert!(
            line.contains("A -> B?") && line.contains("not known"),
            "{line}"
        );
        assert!(!line.contains("If you asked it"), "{line}");
    }
    // Without a session nobody can say that it asked.
    let mut brief = json!({"lines":[line(&mine)]});
    asks.own_lines(&client, None, &mut brief).await;
    assert!(brief["lines"][0].as_str().unwrap().contains("not known"));
}

/// Something stops the listener between two of its files. The person hears of it all the same, and
/// nothing starts for what a person was asked to open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_is_owed_before_the_note_that_it_was_shown() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let profile = desk.bench.store.dir(PROFILE).unwrap();
    let wakes = profile.join("wakes");
    system::private_folder(&wakes);
    let may = |folder: &Path, mode| {
        chmod(folder, mode);
    };
    let ask = |id: &str| desk.asks().get(id.parse().unwrap()).unwrap().unwrap();
    // Opening a folder repairs its rights, so it is closed only while the listener runs, and nobody
    // here looks into it then.
    for (n, folder) in [(521, wakes), (522, profile.join("asks"))] {
        let mut seat = desk.seat(n);
        seat.hosted = true;
        let request = desk.answered(n, true, seat);
        let state = |state: &str| {
            let state = (state.into(), String::new());
            desk.states.lock().unwrap().insert(request.clone(), state);
        };
        state("pending");
        let (mut child, _) = listener(&desk.bench).await;
        until("the question", || ask(&request).known).await;
        state("answered");
        // The desk cannot be written, or it can and the ask cannot. It waits a moment for more
        // answers, so there is time between the two.
        if n == 521 {
            may(&folder, 0o500);
        }
        desk.signal(&request);
        until("the answer", || ask(&request).answered.is_some()).await;
        may(&folder, 0o500);
        tokio::time::sleep(Duration::from_secs(4)).await;
        child.kill().await.unwrap();
        may(&folder, 0o700);
        assert_eq!(ask(&request).left, Left::No, "{n}");
        assert!(!desk.told(&request, "open_session"), "{n}");

        let (mut child, _) = listener(&desk.bench).await;
        until("the card", || desk.told(&request, "open_session")).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        child.kill().await.unwrap();
        assert_eq!(ask(&request).left, Left::Closed, "{n}");
    }
    assert!(desk.starts().is_empty());
}

/// The server cannot place a receipt yet, so it is said again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_receipt_stays_until_the_server_takes_it() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let mut seat = desk.seat(1);
    seat.hosted = true;
    let request = desk.answered(531, true, seat);
    desk.undecided.lock().unwrap().push(request.clone());
    let (mut child, _) = listener(&desk.bench).await;
    until("the first word", || desk.told(&request, "open_session")).await;
    child.kill().await.unwrap();
    desk.undecided.lock().unwrap().clear();
    let words = || {
        let beats = desk.mock.op("session.beat");
        let said = beats
            .iter()
            .filter(|b| b.json()["receipts"][0]["request"] == request);
        said.count()
    };
    let before = words();
    let (mut child, _) = listener(&desk.bench).await;
    until("the second word", || words() > before).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    child.kill().await.unwrap();
    assert_eq!(words(), before + 1);
    let receipt = &desk.mock.op("session.beat");
    let receipt = receipt
        .iter()
        .rev()
        .map(|b| b.json()["receipts"][0].clone());
    let receipt = receipt
        .into_iter()
        .find(|r| r["request"] == request)
        .unwrap();
    assert_eq!(
        (&receipt["session"], &receipt["why"]),
        (&json!("00000000"), &json!("hosted"))
    );
}

/// Released work of another version of Zack counts as decided here. The server knows better, and the
/// card is said again when something happens to it, until the server takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_strange_question_is_said_until_the_server_takes_it() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let request = desk.answered(536, true, desk.seat(1));
    let file = desk.bench.store.dir(PROFILE).unwrap();
    let file = file.join(format!("asks/{request}.json"));
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("\"version\":1", "\"version\":2")).unwrap();
    desk.undecided.lock().unwrap().push(request.clone());
    let words = || {
        let beats = desk.mock.op("session.beat");
        let said = beats
            .iter()
            .filter(|b| b.json()["receipts"][0]["request"] == request);
        said.count()
    };
    let (mut child, _) = listener(&desk.bench).await;
    // One signal can be seen twice: by whoever looks at that moment, and by the hint about it.
    until("the first word", || words() >= 1).await;
    desk.signal(&request);
    until("a word that is not taken either", || words() >= 2).await;
    desk.undecided.lock().unwrap().clear();
    let before = words();
    desk.signal(&request);
    until("the word that counts", || words() > before).await;
    let all = words();
    desk.signal(&request);
    tokio::time::sleep(Duration::from_secs(3)).await;
    child.kill().await.unwrap();
    assert_eq!(words(), all);
}

/// Several things were decided in the reply itself, and the process ends before it could note them
/// all. Nobody is woken for the rest.
#[tokio::test]
async fn what_was_decided_at_once_is_noted_together() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (asks, seat) = (desk.asks(), desk.seat(1));
    let ids = [Id::from_u128(537), Id::from_u128(538)];
    let inputs = ids.map(|id| json!({"id":id}));
    let data = ids.map(|id| json!({"id":id,"state":"released"}));
    let writes = inputs.each_ref().map(|input| ("request.claim", input));
    let noted = asks.sending(Some(seat.clone()), &writes);
    assert_eq!(noted.begun, ids);
    let replies = [0, 1].map(|n| ("request.claim", &inputs[n], &data[n]));
    let who = std::future::ready(Some(seat));
    let (read, _) = asks.after(noted, false, &replies, who).await;
    asks.reply(read.unwrap(), None).unwrap().arrived();
    // It is killed here, and the listener looks.
    let young = asks.unreported(|_| panic!("no card waits for a word about it"));
    assert!(!young.unwrap());
    assert!(asks.list().unwrap().is_empty());
    for id in ids {
        assert!(!asks.begin(id, Role::Claimed, true, desk.seat(1)).unwrap());
    }
}

/// Two answers in one message, and the session reads one of them. When its window closes, the other
/// one needs a person. Nothing is started for it, also not by the next listener.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_closed_window_did_not_read_needs_a_person() {
    let desk = Desk::new(CLAUDE_LINE).await;
    for (n, restart) in [(541, false), (551, true)] {
        let (read, unread) = (
            desk.answered(n, true, desk.seat(n)),
            desk.answered(n + 1, true, desk.seat(n)),
        );
        let (mut child, socket) = listener(&desk.bench).await;
        let mut window = Window::open(&desk, &socket, n).await;
        let text = window.takes(&desk).await;
        assert!(text.contains(&read) && text.contains(&unread), "{text}");
        until("the receipt", || desk.told(&unread, "delivered")).await;
        desk.asks().done(read.parse().unwrap());
        tokio::time::sleep(Duration::from_secs(7)).await;
        assert!(!desk.told(&unread, "open_session"), "it is still open");
        if restart {
            child.kill().await.unwrap();
        }
        window.close();
        if restart {
            (child, _) = listener(&desk.bench).await;
        }
        until("the card", || desk.told(&unread, "open_session")).await;
        child.kill().await.unwrap();
        assert!(!desk.told(&read, "open_session"));

        // Whoever opens it gets the answer into the window.
        let (mut child, socket) = listener(&desk.bench).await;
        let mut window = Window::open(&desk, &socket, n).await;
        let text = window.takes(&desk).await;
        assert!(text.contains(&unread) && !text.contains(&read), "{text}");
        window.close();
        child.kill().await.unwrap();
    }
    assert!(desk.starts().is_empty());
}

/// The agent has read what its client got. A pipe that closed in between is no reader.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_counts_as_read_when_it_is_written_out() {
    let desk = Desk::new(CLAUDE_LINE).await;
    // This test is the Claude Code window above the program.
    let (session, pid) = (Id::from_u128(1).to_string(), std::process::id());
    let entry = json!({"pid":pid,"sessionId":session,"cwd":desk.bench.home.0,"status":"busy"});
    let registry = format!("claude/sessions/{pid}.json");
    desk.bench.home.write(&registry, &entry.to_string());
    let request = desk.answered(601, true, desk.seat(1));
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"claude-code","version":"1"}}});
    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"zack_request",
        "arguments":{"op":"request.list","input":{"id":request}}}});
    let waits = || desk.asks().get(request.parse().unwrap()).unwrap().is_some();

    let mut child = desk
        .bench
        .command(&["mcp"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut input, mut output) = (
        child.stdin.take().unwrap(),
        BufReader::new(child.stdout.take().unwrap()),
    );
    input
        .write_all(format!("{init}\n").as_bytes())
        .await
        .unwrap();
    output.read_line(&mut String::new()).await.unwrap();
    drop(output);
    input
        .write_all(format!("{list}\n").as_bytes())
        .await
        .unwrap();
    until("the call", || !desk.mock.op("request.list").is_empty()).await;
    drop(input);
    child.wait().await.unwrap();
    assert!(waits() && !desk.told(&request, "working"));

    let lines = rpc(&desk.bench, &["mcp"], &[init, list]).await;
    assert!(lines[1].contains("answered"), "{lines:?}");
    until("the receipt", || desk.told(&request, "working")).await;
    assert!(!waits());
}

/// The note of a reply that is on its way, as a process leaves it that ends in this moment.
fn torn(desk: &Desk, request: &str, call: &str) -> PathBuf {
    let request = request.parse().unwrap();
    let ask = desk.asks().get(request).unwrap().unwrap();
    let receipt = asks::Receipt::new(request, What::Working, &ask.seat);
    let note = json!({"seat":ask.seat,"at":receipt.at,"receipts":[receipt],"call":call,
        "writer":"1 none"});
    let name = format!("{}.sent", Id::new_v4());
    let dir = desk.bench.store.profile_dir(PROFILE).unwrap();
    let path = dir.path().join("asks").join(name);
    fs::write(&path, note.to_string()).unwrap();
    chmod(&path, 0o600);
    path
}
/// What Claude Code writes down about a call of its own.
fn result_of(desk: &Desk, session: u128, call: &str, error: bool) {
    let line = json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":call,"content":"..","is_error":error}]}});
    let record = format!("claude/projects/p/{}.jsonl", Id::from_u128(session));
    let mut record = fs::OpenOptions::new()
        .append(true)
        .open(desk.bench.home.0.join(record))
        .unwrap();
    std::io::Write::write_all(&mut record, format!("{line}\n").as_bytes()).unwrap();
}
/// Claude Code ended Zack between the reply and the word that it is out. Its own record says whether
/// the session has the answer. If it does not say so, a person looks, and nothing is started.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_that_was_cut_off_is_decided_by_the_record() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let ask = |n: u128| desk.answered(n, true, desk.seat(n));
    // Nobody had started these sessions. They read their answers themselves.
    let (read, lost, silent) = (ask(611), ask(612), ask(613));
    let notes = [
        torn(&desk, &read, "toolu_1"),
        torn(&desk, &lost, "toolu_2"),
        torn(&desk, &silent, "toolu_3"),
    ];
    result_of(&desk, 611, "toolu_1", false);
    result_of(&desk, 612, "toolu_2", true);
    result_of(&desk, 613, "toolu_other", false);
    let (mut child, _) = listener(&desk.bench).await;
    until("the word", || desk.told(&read, "working")).await;
    until("the start", || desk.told(&lost, "resumed")).await;
    until("the card", || desk.told(&silent, "open_session")).await;
    until("the end of the notes", || notes.iter().all(|n| !n.exists())).await;
    // The listener dies before it can take the note away. The next one has nothing new to say.
    child.kill().await.unwrap();
    let again = torn(&desk, &silent, "toolu_3");
    let (mut child, _) = listener(&desk.bench).await;
    until("the end of the note", || !again.exists()).await;
    // This one was started for its answer and got it.
    fs::write(desk.bench.home.0.join("busy"), "").unwrap();
    let started = ask(614);
    desk.signal(&started);
    until("the start", || desk.told(&started, "resumed")).await;
    torn(&desk, &started, "toolu_4");
    fs::remove_file(desk.bench.home.0.join("busy")).unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!desk.told(&started, "open_session"), "nobody knows yet");
    result_of(&desk, 614, "toolu_4", false);
    until("the word", || desk.told(&started, "working")).await;
    child.kill().await.unwrap();

    let starts = desk.starts();
    let count = |id: &str| starts.iter().filter(|s| s.contains(id)).count();
    let counts = [&read, &lost, &silent, &started].map(|id| count(id));
    assert_eq!(counts, [0, 1, 0, 1], "{starts:?}");
    for id in [&read, &started] {
        assert!(!desk.told(id, "open_session"));
        assert!(desk.asks().get(id.parse().unwrap()).unwrap().is_none());
    }
    assert!(!desk.told(&silent, "working"));
    let beats = desk.mock.op("session.beat");
    let receipts = beats
        .iter()
        .flat_map(|b| b.json()["receipts"].as_array().cloned())
        .flatten();
    let mut cards: Vec<Value> = receipts
        .filter(|r| r["request"] == silent.as_str())
        .collect();
    // The next listener sends it again if the first one could not note that it is there.
    cards.dedup();
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["why"], "unclear");
}
/// Whoever wrote the reply says so to the server. Nobody waits for a process that has ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_word_of_a_process_that_ended_does_not_wait() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (asks, request) = (desk.asks(), desk.answered(615, true, desk.seat(1)));
    let taken = std::cell::Cell::new(0);
    let count = |_: &asks::Read| {
        taken.set(taken.get() + 1);
        Ok(())
    };
    let note = torn(&desk, &request, "toolu_1");
    asks.arrived(note.file_stem().unwrap().to_str().unwrap())
        .unwrap();
    assert!(!asks.unreported(count).unwrap() && taken.get() == 1);
    let seat = std::future::ready(Some(desk.seat(1)));
    let request = desk.answered(616, true, desk.seat(1));
    let (input, data) = (
        json!({"id":request}),
        json!({"items":[{"id":request,"state":"answered"}]}),
    );
    let replies = [("request.list", &input, &data)];
    let (read, _) = asks.after(Noted::default(), false, &replies, seat).await;
    let sent = asks.reply(read.unwrap(), None).unwrap();
    sent.arrived();
    assert!(asks.unreported(count).unwrap() && taken.get() == 1);
}
/// Claude Code with session 1 and Zack in it. Returns its entry in the list of open sessions too.
async fn client(desk: &Desk) -> (tokio::process::Child, tokio::process::ChildStdin, PathBuf) {
    client_into(desk, Stdio::piped()).await
}
async fn client_into(
    desk: &Desk,
    output: Stdio,
) -> (tokio::process::Child, tokio::process::ChildStdin, PathBuf) {
    let (session, pid) = (Id::from_u128(1).to_string(), std::process::id());
    let entry = json!({"pid":pid,"sessionId":session,"cwd":desk.bench.home.0,"status":"busy"});
    let registry = format!("claude/sessions/{pid}.json");
    let registry = desk.bench.home.write(&registry, &entry.to_string());
    let mut command = desk.bench.command(&["mcp"]);
    let command = command.stdin(Stdio::piped()).stdout(output);
    let mut child = command.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"claude-code","version":"1"}}});
    say(&mut input, &hello).await;
    (child, input, registry)
}
async fn say(input: &mut tokio::process::ChildStdin, line: &Value) {
    let line = format!("{line}\n");
    input.write_all(line.as_bytes()).await.unwrap();
}
fn list(id: u32, request: &str) -> Value {
    let input = json!({"op":"request.list","input":{"id":request}});
    let mut list = tool(id, "zack_request", input);
    list["params"]["_meta"] = json!({"claudecode/toolUseId":"toolu_5"});
    list
}
/// Reads until the reply with this id. Returns all of them.
async fn replies(output: &mut (impl AsyncRead + Unpin), last: u32) -> Vec<String> {
    let mut lines = BufReader::new(output).lines();
    let mut all = vec![];
    loop {
        let line = tokio::time::timeout(Duration::from_secs(25), lines.next_line()).await;
        let line = line.expect("a reply").unwrap().unwrap();
        if line.is_empty() {
            continue;
        }
        all.push(line);
        let line: Value = serde_json::from_str(all.last().unwrap()).unwrap();
        if line["id"] == last {
            return all;
        }
    }
}
/// The client gives up while the reply waits, behind another one or because the pipe is full to the
/// last byte. It is not written, so nobody read it. A ping in between changes nothing: its reply waits
/// too, and the program still hears what comes after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_reply_does_not_go_out() {
    for full in system::PIPES {
        let desk = Desk::new(CLAUDE_LINE).await;
        let request = desk.answered(622, true, desk.seat(1));
        let (output, mut read, end) = system::pipe();
        let (mut child, mut input, _) = client_into(&desk, output).await;
        replies(&mut read, 1).await;
        if full {
            system::fill(end).await;
        } else {
            // Nobody reads these two, so the second one stands in the way.
            for id in [2, 3] {
                say(&mut input, &tool(id, &"x".repeat(50_000), json!({}))).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        let asked = || desk.mock.op("request.list").len();
        say(&mut input, &list(4, &request)).await;
        until("the answer", || asked() == 1).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let ping = json!({"jsonrpc":"2.0","id":"ping","method":"ping"});
        say(&mut input, &ping).await;
        say(&mut input, &json!("no message at all")).await;
        let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled",
            "params":{"requestId":4}});
        say(&mut input, &cancel).await;
        say(&mut input, &list(5, &Id::from_u128(623).to_string())).await;
        until("the end of the cancellation", || asked() == 2).await;
        let all = replies(&mut read, 5).await;
        assert!(all.iter().all(|line| !line.contains(&request)), "{full}");
        let asks = desk.asks();
        assert!(asks.get(request.parse().unwrap()).unwrap().is_some());
        assert!(asks.in_reading().unwrap().is_empty() && !desk.told(&request, "working"));
        child.kill().await.unwrap();
    }
}
/// If the word cannot be noted, the answer does not go out either. The same call works later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_cannot_be_noted_is_not_shown() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let request = desk.answered(624, true, desk.seat(1));
    let dir = desk.bench.store.profile_dir(PROFILE).unwrap();
    let dir = dir.path().join("asks");
    let (mut child, mut input, _) = client(&desk).await;
    // It has the folder open by then.
    replies(child.stdout.as_mut().unwrap(), 1).await;
    chmod(&dir, 0o500);
    say(&mut input, &list(2, &request)).await;
    let (text, failed) = result(&replies(child.stdout.as_mut().unwrap(), 2).await, 2);
    chmod(&dir, 0o700);
    assert!(
        failed && text.contains("unavailable") && !text.contains("Yes"),
        "{text}"
    );
    assert!(!desk.told(&request, "working"));
    say(&mut input, &list(3, &request)).await;
    let (text, failed) = result(&replies(child.stdout.as_mut().unwrap(), 3).await, 3);
    assert!(!failed && text.contains("Yes"), "{text}");
    until("the word", || desk.told(&request, "working")).await;
    child.kill().await.unwrap();
}
/// A window refuses the text while the answer is on its way to it in another reply. That is no proof
/// that anything arrived. If the reply fails, the text comes again. If nobody can say it, a person
/// looks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_on_its_way_proves_nothing() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let request = desk.answered(625, true, desk.seat(1));
    let (mut child, socket) = listener(&desk.bench).await;
    let mut window = Window::open(&desk, &socket, 1).await;
    let me = seat::born(std::process::id()).unwrap();
    let note = |at: &str| {
        let path = torn(&desk, &request, "toolu_1");
        let text = fs::read_to_string(&path).unwrap();
        let mut note: Value = serde_json::from_str(&text).unwrap();
        note["writer"] = json!(me);
        if !at.is_empty() {
            note["at"] = json!(at);
        }
        fs::write(&path, note.to_string()).unwrap();
        path
    };
    let failed = |post: &Value| json!({"type":"posted","wake":post["wake"],"result":"failed"});
    let post = window.post().await;
    let path = note("");
    window.say(&failed(&post)).await;
    // The next try would come after five seconds.
    let early = tokio::time::timeout(Duration::from_secs(8), window.post()).await;
    assert!(
        early.is_err() && !desk.told(&request, "delivered"),
        "{early:?}"
    );
    fs::remove_file(path).unwrap();
    let post = window.post().await;
    let path = note("2026-01-01T00:00:00Z");
    window.say(&failed(&post)).await;
    until("the card", || desk.told(&request, "open_session")).await;
    until("the end of the note", || !path.exists()).await;
    let last = desk.mock.op("session.beat").pop().unwrap().json();
    assert_eq!(last["receipts"][0]["why"], "unclear", "{last}");
    assert!(!desk.told(&request, "delivered") && desk.starts().is_empty());
    child.kill().await.unwrap();
}
/// Claude Code is stopped in the middle of writing down that it has the session open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_starts_while_the_list_of_open_sessions_is_half_written() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let list = format!("claude/sessions/{}.json", std::process::id());
    let list = desk.bench.home.write(&list, "{\"pid\":");
    let request = desk.answered(626, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(desk.starts().is_empty() && !desk.told(&request, "open_session"));
    fs::remove_file(list).unwrap();
    until("the start", || desk.told(&request, "resumed")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 1);
}
/// It stays like that for long. The session can be open, so a person looks and nothing starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_session_that_nobody_can_read_gets_a_card() {
    let desk = Desk::new(CLAUDE_LINE).await;
    // The first process of all runs for longer than that.
    unreadable(&desk, system::FIRST, 101);
    let request = desk.answered(628, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the card", || desk.told(&request, "open_session")).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    child.kill().await.unwrap();
    assert!(desk.starts().is_empty() && !desk.told(&request, "resumed"));
}
fn unreadable(desk: &Desk, pid: u32, seconds: u64) {
    let list = format!("claude/sessions/{pid}.json");
    let list = desk.bench.home.write(&list, "{\"pid\":");
    let old = std::time::SystemTime::now() - Duration::from_secs(seconds);
    let list = fs::File::options().write(true).open(list).unwrap();
    list.set_modified(old).unwrap();
}
/// The computer was switched off in the middle of that, and now another program has the number. It
/// says nothing about any session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_broken_entry_of_a_program_that_is_gone_stands_in_nobodys_way() {
    let desk = Desk::new(CLAUDE_LINE).await;
    unreadable(&desk, std::process::id(), 86_400);
    let request = desk.answered(630, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the start", || desk.told(&request, "resumed")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 1);
}
/// A reply on its way only delays the next try. Only one that arrived says that an answer is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_reply_that_arrived_counts_as_read() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let request = desk.answered(629, true, desk.seat(1));
    let (asks, id) = (desk.asks(), request.parse().unwrap());
    let note = torn(&desk, &request, "toolu_1");
    assert!(asks.in_reading().unwrap().contains(&id) && asks.have_read().unwrap().is_empty());
    asks.arrived(note.file_stem().unwrap().to_str().unwrap())
        .unwrap();
    assert!(asks.in_reading().unwrap().contains(&id) && asks.have_read().unwrap().contains(&id));
}
/// A program of a test finds no client, no folder and no session of whoever runs the tests.
#[tokio::test]
async fn a_test_reaches_no_client_of_the_person_who_runs_it() {
    let bench = Bench::new();
    let command = bench.command(&[]);
    let ours = command.as_std().get_envs();
    let ours: BTreeMap<_, _> = ours.map(|(k, v)| (k.to_str().unwrap(), v)).collect();
    for name in ["HOME", os::HOME] {
        assert_eq!(ours[name], Some(bench.home.0.as_os_str()));
    }
    let system = match cfg!(windows) {
        true => vec![PathBuf::from(std::env::var_os("SYSTEMROOT").unwrap()).join("System32")],
        false => ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .map(PathBuf::from)
            .to_vec(),
    };
    assert!(
        std::env::split_paths(ours["PATH"].unwrap())
            .all(|dir| dir.starts_with(&bench.home.0) || system.contains(&dir))
    );
    for name in [
        "CLAUDECODE",
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_HOME",
        "CODEX_THREAD_ID",
        "XDG_CONFIG_HOME",
        "T3CODE_THREAD_ID",
    ] {
        assert_eq!(ours[name], None, "{name}");
    }
}
/// An older server refuses all words of a session because of one reason. It gets them without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_server_gets_the_card_without_its_reason() {
    let desk = Desk::new(CLAUDE_LINE).await;
    *desk.old.lock().unwrap() = Some("unclear");
    let request = desk.answered(627, true, desk.seat(1));
    let note = torn(&desk, &request, "toolu_1");
    let (mut child, _) = listener(&desk.bench).await;
    let sent = || {
        let mut beats = desk.mock.op("session.beat").into_iter().map(|b| b.json());
        beats.any(|b| b["receipts"][0]["state"] == "open_session" && !b.to_string().contains("why"))
    };
    until("the card", sent).await;
    child.kill().await.unwrap();
    assert!(!note.exists() && desk.starts().is_empty());
}
/// The word about a reply is on the disk before the reply is out, but it does not count yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_is_noted_before_it_is_written_out() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (mut child, mut input, registry) = client(&desk).await;
    replies(child.stdout.as_mut().unwrap(), 1).await;
    // Nobody reads these replies, so one of them begins and does not get out as a whole. How much
    // fits into a pipe is up to the system.
    for n in 0..4 {
        let request = desk.answered(6210 + n, true, desk.seat(1));
        let long = ("answered".into(), "x".repeat(28_000));
        desk.states.lock().unwrap().insert(request.clone(), long);
        say(&mut input, &list(2 + n as u32, &request)).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let asks = desk.asks();
    until("the note", || !asks.on_the_way().unwrap().is_empty()).await;
    let (mut listener, _) = listener(&desk.bench).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let id = asks.on_the_way().unwrap()[0].1.requests().next().unwrap();
    let request = id.to_string();
    assert!(asks.get(id).unwrap().is_some() && asks.in_reading().unwrap().contains(&id));
    assert!(desk.starts().is_empty() && !desk.told(&request, "working"));
    // The client ends it here and has no reply.
    result_of(&desk, 1, "toolu_5", true);
    child.kill().await.unwrap();
    until("the end of the note", || {
        asks.on_the_way().unwrap().is_empty()
    })
    .await;
    fs::remove_file(registry).unwrap();
    until("the start", || desk.told(&request, "resumed")).await;
    listener.kill().await.unwrap();
    assert!(!desk.told(&request, "working") && desk.starts().len() == 1);
}

/// A question that is asked and answered while the listener finds its place in the stream, or reads
/// the page with its answer. No later page has it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_that_is_answered_at_once_is_not_overlooked() {
    for op in ["prime", "request.wait"] {
        let desk = Desk::new(CLAUDE_LINE).await;
        // Somebody waits, so the listener has a place in the stream.
        let open = desk.answered(631, true, desk.seat(1));
        let pending = ("pending".into(), String::new());
        desk.states.lock().unwrap().insert(open, pending);
        let (asks, seat, states) = (desk.asks(), desk.seat(2), desk.states.clone());
        let id = Id::from_u128(632);
        let work = move || {
            asks.begin(id, Role::Asked, true, seat).unwrap();
            let answer = ("answered".into(), "Yes".into());
            states.lock().unwrap().insert(id.to_string(), answer);
            id.to_string()
        };
        *desk.meanwhile.lock().unwrap() = Some((op, Box::new(work)));
        let (mut child, _) = listener(&desk.bench).await;
        until(op, || desk.told(&id.to_string(), "resumed")).await;
        child.kill().await.unwrap();
    }
}
/// Two answers for one session, the second one while the session is at work with the first. Its
/// client ends, and the Zack process in it a moment later. A text for that one reaches nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_second_answer_does_not_go_to_a_client_that_ended() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let busy = desk.bench.home.write("busy", "");
    let first = desk.answered(641, true, desk.seat(64));
    let (mut child, socket) = listener(&desk.bench).await;
    until("the start", || desk.told(&first, "resumed")).await;
    let mut window = Window::open(&desk, &socket, 64).await;
    fs::remove_file(&window.list).unwrap();
    desk.asks().done(first.parse().unwrap());
    let second = desk.answered(642, true, desk.seat(64));
    desk.signal(&second);
    fs::remove_file(busy).unwrap();
    let post = tokio::time::timeout(Duration::from_secs(8), window.post()).await;
    assert!(post.is_err(), "{post:?}");
    drop(window);
    until("the second start", || desk.told(&second, "resumed")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 2);
}

/// Two agents that answer each other go on for a while. Then a person decides, on one card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agents_that_wake_each_other_stop_at_one_card() {
    let desk = Desk::new(CLAUDE_LINE).await;
    for n in 1..=5 {
        let request = desk.answered(400 + n, false, desk.seat(1));
        let (mut child, _) = listener(&desk.bench).await;
        until("the receipt", || desk.told(&request, "resumed")).await;
        child.kill().await.unwrap();
    }
    let sixth = desk.answered(406, false, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the card", || !desk.mock.op("request.ask").is_empty()).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    child.kill().await.unwrap();
    assert_eq!(
        (desk.starts().len(), desk.mock.op("request.ask").len()),
        (5, 1)
    );
    let card = desk.mock.op("request.ask")[0].json();
    assert_eq!(card["options"], json!(["Continue", "Stop"]));
    let question = card["question"].as_str().unwrap();
    assert!(
        question.ends_with("After Stop nothing starts here until you open the session yourself.")
    );

    let id = card["id"].as_str().unwrap().to_owned();
    let stop = ("answered".into(), "Stop".into());
    desk.states.lock().unwrap().insert(id, stop);
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&sixth, "open_session")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 5);

    // No is no, also after a new start and for the next answer of a person. Only opening it counts.
    let seventh = desk.answered(407, true, desk.seat(1));
    let (mut child, _) = listener(&desk.bench).await;
    until("the receipt", || desk.told(&seventh, "open_session")).await;
    child.kill().await.unwrap();
    assert_eq!(desk.starts().len(), 5);
}
