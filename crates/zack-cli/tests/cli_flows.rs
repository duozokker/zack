//! End-to-end flows against a local HTTP server that checks every installation proof.
//! Homes and stores are temporary. Nothing here reads or writes the real user configuration.
#![allow(clippy::disallowed_methods)]
#[cfg(unix)]
#[path = "common/handover.rs"]
mod handover;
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
    io::Write as _,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use system::{CLOSE_FILE, CLOSE_FOLDER, EXE, chmod, mode, symlink, unlink_folder};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf},
    net::{TcpListener, TcpStream},
    sync::Notify,
};
#[cfg(unix)]
use zack_cli::runner::Runner;
use zack_cli::{
    adapters::{self, Homes, Launch, Outcome},
    asks::{self, Asks, Left, Noted, Role, What},
    client::{Client, REFRESH_BUDGET},
    connect, daemon,
    dir::Dir,
    door,
    error::Error,
    keys::dangerous_env,
    os,
    profile::{Profile, Store},
    proof::ProofKey,
    receipt::{Gone, Receipt},
    seat,
    terms::Terms,
    wake,
};
use zack_proto::{Id, Secret, SecretMap, Seq, scrub::Scrubber};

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
    /// The answer of another service, as Zack passes it on.
    Passed(u16, Value, &'static str),
    /// Sends the text and keeps the connection open.
    Stream(String),
    /// Keeps the connection open, and says each time that there is something new.
    Hints(Arc<Notify>),
    /// A JSON answer that takes its time.
    Late(Duration, Value),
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
        let key = Arc::new(Mutex::new((Vec::from_iter(key), HashSet::new())));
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
/// Every key that a sign-in brought, and every word that was used once.
type Keys = Arc<Mutex<(Vec<String>, HashSet<String>)>>;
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
            Answer::Late(wait, value) => {
                tokio::time::sleep(wait).await;
                let body = value.to_string();
                let head = format!(
                    "HTTP/1.1 200 X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                if stream.get_mut().write_all(head.as_bytes()).await.is_err() {
                    return;
                }
            }
            Answer::Hangup => return,
            Answer::Passed(status, headers, body) => {
                let headers = URL_SAFE_NO_PAD.encode(headers.to_string());
                let head = format!(
                    "HTTP/1.1 200 X\r\nx-zack-status: {status}\r\nx-zack-headers: {headers}\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.get_mut().write_all(head.as_bytes()).await;
            }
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
    // Everybody may ask for it.
    if call.target == "/api/health" {
        return None;
    }
    let mut key = key.lock().unwrap();
    if call.target == "/oauth/device/code" {
        key.0.push(call.form()["proof_public_key"].clone());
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
    if key.0.is_empty() {
        return None;
    }
    let signature =
        Signature::from_slice(&URL_SAFE_NO_PAD.decode(get("x-zack-proof")).unwrap()).unwrap();
    let valid = key.0.iter().any(|public| {
        let public: [u8; 32] = URL_SAFE_NO_PAD.decode(public).unwrap().try_into().unwrap();
        let public = VerifyingKey::from_bytes(&public).unwrap();
        public.verify_strict(message.as_bytes(), &signature).is_ok()
    });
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
            .env_remove("ZACK_URL")
            .env_remove("ZACK_TOKEN")
            .env_remove("ZACK_PROFILE")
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
        // One that has ended already takes nothing.
        let mut input = child.stdin.take().unwrap();
        if let Err(e) = input.write_all(stdin.as_bytes()).await {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe);
        }
        drop(input);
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

const OLD_TOKEN: &str = "zk_test_only_12345678901234567890";

async fn token_server() -> Mock {
    Mock::start(None, |call| {
        if call.bearer() != OLD_TOKEN {
            return refused(401, "unauthenticated");
        }
        match call.target.as_str() {
            "/api/v1/whoami" => Answer::Json(
                200,
                json!({
                    "workspace": Id::from_u128(1), "actor": Id::from_u128(2),
                    "connection": Id::from_u128(4), "via":"api_token"
                }),
            ),
            "/api/v1/op/contact.save" => ok(json!({"saved":true})),
            "/api/v1/op/contact.list" => refused(401, "unauthenticated"),
            _ => refused(404, "not_found"),
        }
    })
    .await
}

#[tokio::test]
async fn api_token_login_uses_stdin_and_never_tries_oauth() {
    let b = Bench::new();
    let m = token_server().await;
    b.sign_in(&m.origin, 900);
    let args = ["login", "--url", &m.origin, "--token-stdin"];
    let result = b.zack(&args, &format!("{OLD_TOKEN}\n")).await;
    assert!(result.status.success(), "{}", err(&result));
    assert!(!out(&result).contains(OLD_TOKEN) && !err(&result).contains(OLD_TOKEN));
    let id = b.store.select(None).unwrap();
    assert_ne!(id, PROFILE);
    assert!(b.store.load(PROFILE).unwrap().signed_in());
    let saved = b.store.load(&id).unwrap();
    assert!(saved.api_token());
    assert_eq!(saved.connection_id, Id::from_u128(4));
    let file = b.store.dir(&id).unwrap().join("profile.json");
    assert_eq!(mode(&file), 0o600);

    let result = b
        .zack(&["op", "contact.save"], r#"{"name":"Sample"}"#)
        .await;
    assert!(result.status.success(), "{}", err(&result));
    let calls = m.op("contact.save");
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].headers.contains_key("x-zack-proof"));
    assert!(calls[0].headers["idempotency-key"].len() >= 16);

    let refused = b.zack(&["op", "contact.list"], "{}").await;
    assert!(!refused.status.success());
    assert_eq!(m.op("contact.list").len(), 1);
    assert!(m.to("/oauth/token").is_empty());
    assert!(
        !b.zack(&args, "zk_invalid_for_this_test")
            .await
            .status
            .success()
    );
    assert_eq!(b.store.select(None).unwrap(), id);
    assert_eq!(b.store.list().unwrap().len(), 2);
}

#[tokio::test]
async fn api_token_import_keeps_the_saved_origin_and_both_profile_formats() {
    let b = Bench::new();
    let m = token_server().await;
    let other = token_server().await;
    let old = json!({"url": m.origin, "token": OLD_TOKEN}).to_string();
    for file in ["config.json", "profile-sales.json"] {
        let path = b.store.root().join(file);
        fs::write(&path, &old).unwrap();
        chmod(&path, 0o600);
    }
    let wrong = b.zack(&["login", "--url", &other.origin], "").await;
    assert!(!wrong.status.success());
    assert!(other.to("/api/v1/whoami").is_empty() && m.to("/api/v1/whoami").is_empty());
    assert!(b.store.list().unwrap().is_empty());
    for args in [vec!["login"], vec!["login", "--profile", "sales"]] {
        let output = b.zack(&args, "").await;
        assert!(output.status.success(), "{}", err(&output));
    }
    assert_eq!(b.store.list().unwrap().len(), 1);
    assert_eq!(
        fs::read_to_string(b.store.root().join("config.json")).unwrap(),
        old
    );
    let env = b
        .command(&["login"])
        .env("ZACK_URL", &m.origin)
        .env("ZACK_TOKEN", OLD_TOKEN)
        .output()
        .await
        .unwrap();
    assert!(env.status.success(), "{}", err(&env));
    assert_eq!(m.to("/api/v1/whoami").len(), 3);
    assert_eq!(b.store.list().unwrap().len(), 1);
}

#[tokio::test]
async fn api_token_works_for_crm_without_copying_credentials_to_disk() {
    let b = Bench::new();
    let m = token_server().await;
    let cmd = ["op", "contact.save"];
    let result = b
        .command(&cmd)
        .env("ZACK_TOKEN", OLD_TOKEN)
        .env("ZACK_URL", &m.origin)
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    let path = b.store.root().join("config.json");
    fs::write(
        &path,
        json!({"url": m.origin, "token": OLD_TOKEN}).to_string(),
    )
    .unwrap();
    chmod(&path, 0o600);
    let result = b
        .zack(
            &[
                "contact",
                "save",
                "--name",
                "Example",
                "--project",
                &Id::from_u128(17).to_string(),
            ],
            "",
        )
        .await;
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(m.op("contact.save").len(), 2);
    assert!(b.store.list().unwrap().is_empty());
    let result = b
        .zack(&["--profile", "missing", "op", "contact.save"], "{}")
        .await;
    assert!(!result.status.success());
    assert_eq!(m.to("/api/v1/whoami").len(), 2);
}

#[tokio::test]
async fn api_token_import_explains_a_v1_browser_profile() {
    let b = Bench::new();
    let old = b.store.root().join("config.json");
    fs::write(
        &old,
        r#"{"url":"https://example.com","oauth":{"store":"keychain"}}"#,
    )
    .unwrap();
    chmod(&old, 0o600);
    let output = b.zack(&["login"], "").await;
    assert!(!output.status.success());
    assert!(
        err(&output).contains("zack connect --url https://example.com"),
        "{}",
        err(&output)
    );
    assert!(b.store.list().unwrap().is_empty());
}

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

/// An older server refuses what it does not know. The sign of life goes there with less, and
/// anything else says what to do.
#[tokio::test]
async fn an_older_server_hears_less_or_is_named() {
    let bench = Bench::new();
    let mock = bench.mock(|call| {
        let op = call.target.rsplit('/').next().unwrap();
        let sent = call.json();
        let new = ["client", "receipts", "t3", "color"];
        match new.into_iter().find(|name| sent.get(name).is_some()) {
            Some(name) => {
                let message = format!("{op} has no field {name}.");
                let error = json!({"code": "invalid_input", "message": message,
                    "next_step": "Read ops.", "field_errors": []});
                Answer::Json(400, json!({ "error": error }))
            }
            None => Answer::Json(200, json!({"data": {}, "seq": "1"})),
        }
    });
    let mock = mock.await;
    let client = bench.sign_in(&mock.origin, 3600);
    let beat = json!({"session": "s", "client": "Codex", "receipts": true, "t3": {}});
    client.call_op("session.beat", &beat, None).await.unwrap();
    let sent = mock.op("session.beat");
    assert_eq!(sent.last().unwrap().json(), json!({"session": "s"}));
    let save = json!({"id": "x", "color": "red"});
    match client.call_op("project.save", &save, None).await {
        Err(Error::Api(e)) => {
            assert_eq!(e.message, "project.save has no field color.");
            assert!(e.next_step.contains("older than this zack"), "{e:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(mock.op("project.save").len(), 1);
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

// Feedback

/// Answers as a server that takes feedback, or as one from before that.
fn takes_feedback(call: &Call, knows: bool) -> Answer {
    let info = json!({"to": Id::from_u128(3), "name": "Lena", "you": false, "server": {"version": "1.1.0"},
        "recent": [{"op": "issue.update", "outcome": "stale_revision", "at": "2026-12-30T12:03:11Z"}]});
    match &*call.target {
        "/api/v1/feedback" if knows => Answer::Json(200, info),
        "/api/v1/op/feedback.send" if !knows => {
            let error = json!({"code": "invalid_input", "message": "feedback.send is not an operation.",
                "next_step": "Read ops.", "field_errors": []});
            Answer::Json(400, json!({ "error": error }))
        }
        target if target.starts_with("/api/v1/op/") => ok(json!({"lines": []})),
        _ => refused(404, "not_found"),
    }
}
const REPORT: [&str; 6] = [
    "feedback",
    "send",
    "--kind",
    "bug",
    "--text",
    "It hangs. Ask mira@example.com",
];

/// Without a yes the text and everything that goes along are shown, and nothing leaves.
#[tokio::test]
async fn feedback_goes_out_as_it_was_shown_and_only_after_a_yes() {
    let bench = Bench::new();
    let mock = bench.mock(|call| takes_feedback(call, true)).await;
    bench.sign_in(&mock.origin, 900);
    let output = bench.zack(&REPORT, "").await;
    assert_eq!(output.status.code(), Some(2), "{}", out(&output));
    let shown = err(&output);
    for part in [
        "--agreed",
        "It hangs. Ask [address]",
        "CLI 1.",
        "Server 1.1.0",
        "To: Lena",
        "2026-12-30 12:03:11 UTC  issue.update  stale_revision",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains("mira"), "{shown}");
    assert_eq!(mock.op("feedback.send").len(), 0);

    let agreed = [&REPORT[..], &["--agreed"]].concat();
    let output = bench.zack(&agreed, "").await;
    assert!(output.status.success(), "{}", err(&output));
    let printed: Value = serde_json::from_str(&out(&output)).unwrap();
    assert!(printed.is_object());
    let sent = mock.op("feedback.send");
    assert_eq!(sent.len(), 1);
    let input: zack_proto::FeedbackSendInput = serde_json::from_slice(&sent[0].body).unwrap();
    assert_eq!(
        (&*input.text, input.agreed),
        ("It hangs. Ask [address]", true)
    );
    let about = input.about.unwrap();
    assert_eq!(about.surface, zack_proto::Surface::Cli);
    assert_eq!(about.recent.unwrap()[0].op, "issue.update");
}

/// The JSON that the command asks to give back once the person agreed.
fn to_give_back(said: &str) -> String {
    let line = said.lines().find(|l| l.starts_with('{'));
    line.unwrap_or_else(|| panic!("{said}")).to_owned()
}
/// What a person agreed to is what goes, although more happened since then. The same goes for a retry.
#[tokio::test]
async fn feedback_that_was_shown_is_the_one_that_goes_and_goes_again() {
    let bench = Bench::new();
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let mock = bench
        .mock(move |call| match &*call.target {
            // Each time somebody looks, something else was the last thing that was done.
            "/api/v1/feedback" => {
                let n = asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let at = format!("2026-12-30T12:03:{n:02}Z");
                Answer::Json(
                    200,
                    json!({"to": Id::from_u128(3), "name": "Lena", "you": false,
                    "server": {"version": "1.1.0"},
                    "recent": [{"op": "issue.update", "outcome": "ok", "at": at}]}),
                )
            }
            _ => ok(json!({})),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let shown = err(&bench.zack(&REPORT, "").await);
    assert!(shown.contains("12:03:00 UTC  issue.update") && shown.contains("To: Lena"));
    let report = to_give_back(&shown);
    let send = ["feedback", "send", "--agreed", "--json", "-"];
    let with_key = [&send[..], &["--idempotency-key", "feedback-0000000001"]].concat();
    for args in [&with_key, &with_key] {
        let output = bench.zack(args, &report).await;
        assert!(output.status.success(), "{}", err(&output));
    }
    let sent = mock.op("feedback.send");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].body, sent[1].body);
    let mut agreed: Value = serde_json::from_str(&report).unwrap();
    agreed["agreed"] = true.into();
    assert_eq!(sent[0].json(), agreed);
    assert_eq!(agreed["to"], json!(Id::from_u128(3)));

    // The command itself, twice with its own key, is one report as well.
    let id = Id::from_u128(8).to_string();
    let words = [
        &REPORT[..],
        &["--agreed", "--id", &id],
        &["--idempotency-key", "feedback-0000000002"],
    ]
    .concat();
    for _ in 0..2 {
        let output = bench.zack(&words, "").await;
        assert!(output.status.success(), "{}", err(&output));
    }
    let sent = mock.op("feedback.send");
    assert_eq!(sent[2].body, sent[3].body);

    // What somebody else wrote as the details is shown as well, before it goes.
    let mut other: Value = serde_json::from_str(&report).unwrap();
    other["about"]["recent"] = json!([{"op": "issue.close", "outcome": "ok", "at": "2026-12-30T01:02:03Z"},
            {"op": "issue.get", "outcome": "not_found", "at": "2026-12-30T01:02:03Z"}]);
    let args = ["feedback", "send", "--json", "-"];
    let said = err(&bench.zack(&args, &other.to_string()).await);
    assert!(
        said.contains("01:02:03 UTC  issue.get  not_found"),
        "{said}"
    );
    assert!(
        !said.contains("issue.close") && !said.contains("issue.update"),
        "{said}"
    );
    // And not under a name that is not the one who gets it.
    other["to"] = json!(Id::from_u128(4));
    let said = err(&bench.zack(&args, &other.to_string()).await);
    assert!(said.contains("Reports go to Lena now."), "{said}");
    assert_eq!(mock.op("feedback.send").len(), 4);
}

/// After a lost reply nobody has to guess what the same report was.
#[tokio::test]
async fn feedback_without_an_answer_says_how_to_send_the_same_one() {
    let unavailable = || {
        let error = json!({"code": "unavailable", "message": "Later.", "next_step": "Wait.",
            "retry_after_ms": 1, "field_errors": []});
        Answer::Json(503, json!({ "error": error }))
    };
    for cut in [true, false] {
        let bench = Bench::new();
        let lost = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let on = lost.clone();
        let mock = bench
            .mock(move |call| match &*call.target {
                "/api/v1/op/feedback.send" if on.load(std::sync::atomic::Ordering::Relaxed) => {
                    match cut {
                        true => Answer::Json(200, json!("cut off")),
                        false => unavailable(),
                    }
                }
                _ => takes_feedback(call, true),
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let agreed = [&REPORT[..], &["--agreed"]].concat();
        let output = bench.zack(&agreed, "").await;
        assert!(!output.status.success());
        let said = err(&output);
        lost.store(false, std::sync::atomic::Ordering::Relaxed);
        // Nothing but what was printed: the command, and the line for it.
        let command = said
            .split("only with zack ")
            .nth(1)
            .and_then(|rest| rest.split(" and exactly this on stdin").next());
        let command = command.unwrap_or_else(|| panic!("{said}"));
        let command: Vec<&str> = command.split(' ').collect();
        let output = bench.zack(&command, &to_give_back(&said)).await;
        assert!(output.status.success(), "{}", err(&output));
        let sent = mock.op("feedback.send");
        let key = |call: &Call| call.headers["idempotency-key"].clone();
        assert!(sent.len() > 1 && !key(&sent[0]).is_empty());
        for call in &sent {
            assert_eq!((&call.body, key(call)), (&sent[0].body, key(&sent[0])));
        }
    }
}

/// Every write that was maybe saved names its key, also when the reply came and made no sense.
#[tokio::test]
async fn a_reply_that_makes_no_sense_names_the_key() {
    let bench = Bench::new();
    let mock = bench.mock(|_| Answer::Json(200, json!("cut off"))).await;
    bench.sign_in(&mock.origin, 900);
    let input = json!({"id": Id::from_u128(7), "issue": Id::from_u128(8), "body": "Hi"});
    let said = err(&bench
        .zack(&["op", "issue.comment"], &input.to_string())
        .await);
    let sent = mock.op("issue.comment").remove(0);
    let key = format!("--idempotency-key {}", sent.headers["idempotency-key"]);
    assert!(said.contains(&key), "{said}");
    let said = err(&bench.zack(&["op", "issue.list"], "{}").await);
    assert!(
        said.contains("unreadable") && !said.contains("idempotency"),
        "{said}"
    );
}

/// The private part of a text never leaves this computer, whichever way it goes.
#[tokio::test]
async fn every_way_out_cleans_a_report_first() {
    let bench = Bench::new();
    let mock = bench.mock(|call| takes_feedback(call, true)).await;
    let client = bench.sign_in(&mock.origin, 900);
    let input = json!({"id": Id::from_u128(7), "kind": "bug", "agreed": true,
        "text": "It hangs. Ask mira@example.com, password: hunter2, /home/mira/x"});
    let output = bench
        .zack(&["op", "feedback.send"], &input.to_string())
        .await;
    assert!(output.status.success(), "{}", err(&output));
    client.call_op("feedback.send", &input, None).await.unwrap();
    let agreed = ["feedback", "send", "--agreed", "--json", "-"];
    let output = bench.zack(&agreed, &input.to_string()).await;
    assert!(output.status.success(), "{}", err(&output));
    let sent = mock.op("feedback.send");
    assert_eq!(sent.len(), 3);
    for call in &sent {
        let body = call.json();
        assert_eq!(
            body["text"],
            "It hangs. Ask [address], password: [removed] [path]"
        );
        assert_eq!(body["about"]["surface"], "cli");
        let raw = String::from_utf8_lossy(&call.body);
        assert!(!raw.contains("mira") && !raw.contains("hunter2"), "{raw}");
    }

    // Too much is refused here, in words, and nothing of it goes.
    // The second one is short only without its link, and counts as it was written.
    for text in ["a ".repeat(1500), format!("https://{}", "a".repeat(2000))] {
        let mut long = input.clone();
        long["text"] = text.into();
        let long = long.to_string();
        for args in [&agreed[..], &["op", "feedback.send"]] {
            let output = bench.zack(args, &long).await;
            assert_eq!(output.status.code(), Some(2));
            let said = err(&output);
            assert!(said.contains(zack_proto::feedback::TOO_LONG), "{said}");
        }
    }
    assert_eq!(mock.op("feedback.send").len(), 3);
}

#[tokio::test]
async fn an_older_server_takes_no_feedback_and_the_command_says_so() {
    let bench = Bench::new();
    let mock = bench.mock(|call| takes_feedback(call, false)).await;
    let client = bench.sign_in(&mock.origin, 900);
    let agreed = [&REPORT[..], &["--agreed"]].concat();
    let output = bench.zack(&agreed, "").await;
    assert_eq!(output.status.code(), Some(2));
    let said = err(&output);
    assert!(
        said.contains("older than zack and takes no feedback"),
        "{said}"
    );
    assert_eq!(mock.op("feedback.send").len(), 0);
    // An agent gets there through zack_write, without the command.
    let input = json!({"id": Id::from_u128(7), "kind": "bug", "text": "It hangs.", "agreed": true});
    match client.call_op("feedback.send", &input, None).await {
        Err(Error::Api(e)) => assert!(e.next_step.contains("older than this zack"), "{e:?}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn feedback_explains_itself_without_a_server() {
    let bench = Bench::new();
    for args in [
        &["feedback", "--help"][..],
        &["feedback", "send", "--help"],
        &["feedback"],
    ] {
        let output = bench.zack(args, "").await;
        assert!(output.status.success(), "{args:?}: {}", err(&output));
        let help = out(&output);
        for part in [
            "--kind bug|idea|other",
            "--agreed",
            "stays on your own server",
        ] {
            assert!(help.contains(part), "{args:?}: {help}");
        }
    }
    let output = bench.zack(&["feedback", "send", "--kind", "bug"], "").await;
    assert_eq!(output.status.code(), Some(2));
    assert!(err(&output).contains("needs --kind and --text"));
}

/// Zack says which client it was. What the agent writes there itself does not count.
#[tokio::test]
async fn an_agent_sends_feedback_under_the_name_of_its_client() {
    let bench = Bench::new();
    let mock = bench.mock(|call| takes_feedback(call, true)).await;
    bench.sign_in(&mock.origin, 900);
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-03-26", "capabilities": {},
        "clientInfo": {"name": "claude-code", "version": "2"}}});
    let input = json!({"id": Id::from_u128(7), "kind": "idea", "text": "Show mira@example.com the week.",
        "agreed": true, "about": {"surface": "app", "client": "Acme secret project"}});
    let send = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "zack_write", "arguments": {"op": "feedback.send", "input": input,
            "idempotency_key": "feedback-0000000001"}}});
    let mut child = bench.command(&["mcp", "--profile", PROFILE]);
    let mut child = child.stdin(Stdio::piped()).spawn().unwrap();
    let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let mut lines = BufReader::new(stdout).lines();
    for ask in [hello, send] {
        stdin
            .write_all(format!("{ask}\n").as_bytes())
            .await
            .unwrap();
        let reply = async {
            loop {
                let line = lines.next_line().await.unwrap().expect("a reply");
                let reply: Value = serde_json::from_str(&line).unwrap();
                if reply["id"] == ask["id"] {
                    return reply;
                }
            }
        };
        let reply = tokio::time::timeout(Duration::from_secs(20), reply).await;
        let reply = reply.expect("an answer in time");
        assert!(reply["error"].is_null(), "{reply}");
    }
    drop(stdin);
    let sent = mock.op("feedback.send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].json()["text"], "Show [address] the week.");
    let about = sent[0].json()["about"].clone();
    assert_eq!(
        (&about["surface"], &about["client"]),
        (&json!("mcp"), &json!("Claude Code"))
    );
    assert!(about["os"].is_string() && !about.to_string().contains("Acme"));
}

/// The server says an answer to feedback only to a program that asks for it. One that does not know the
/// question still gives the house rules, and one before it the brief.
#[tokio::test]
async fn prime_asks_for_answers_to_feedback_and_does_without() {
    for (known, asked) in [(&["rules", "feedback"][..], 1), (&["rules"], 2), (&[], 3)] {
        let bench = Bench::new();
        let mock = bench
            .mock(move |call| {
                let input = call.json();
                let has = |field: &str| input[field] == true;
                let mut all = ["feedback", "rules"].into_iter();
                if let Some(field) = all.find(|f| has(f) && !known.contains(f)) {
                    let error = json!({"code": "invalid_input", "message": format!("prime has no field {field}. It takes since?."),
                        "next_step": "Read ops.", "field_errors": []});
                    return Answer::Json(400, json!({ "error": error }));
                }
                let mut brief = brief(1);
                if has("feedback") {
                    let line = format!("ANSWERED feedback {} \"Fixed in 1.2.0\"", Id::from_u128(9));
                    brief["lines"] = json!([line]);
                }
                if has("rules") {
                    brief["rules"] = json!("Team rules");
                }
                ok(brief)
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let output = bench.zack(&["prime"], "").await;
        assert!(output.status.success(), "{}", err(&output));
        let said = out(&output);
        assert_eq!(
            said.contains("ANSWERED feedback"),
            known.len() == 2,
            "{said}"
        );
        assert_eq!(said.contains("Team rules"), !known.is_empty(), "{said}");
        assert!(said.contains("Z-1"), "{said}");
        assert_eq!(mock.op("prime").len(), asked);
    }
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
/// `old`: the entry of a version that had two sets of tools.
fn launch(id: &str, old: bool) -> Launch {
    let mut launch = Launch::new(Path::new(EXE), id).unwrap();
    if old {
        launch.args.insert(1, "--code".into());
    }
    launch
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
    let reports = install_clients(&homes, &bench.store, &launch("other-0a1b2c3d", false));
    assert!(
        reports.iter().all(|r| r.outcome == Outcome::Updated),
        "{reports:?}"
    );
    let codex = fs::read_to_string(&files[1].0).unwrap();
    assert!(codex.starts_with(CODEX) && codex.contains("startup_timeout_sec = 9 # mine\n"));
    assert!(codex.contains("args = [\"mcp\", \"--profile\", \"other-0a1b2c3d\"]"));
    for (path, _) in &files {
        let text = fs::read_to_string(path).unwrap();
        assert!(!text.contains(PROFILE) && !text.contains("at-0") && !text.contains("token"));
    }
}

/// The hook that brings the questions of Claude Code into Zack stands beside those of the user.
#[test]
fn the_hook_for_questions_comes_and_goes_and_other_hooks_stay() {
    let bench = Bench::new();
    let mine = json!({"theme":"dark","hooks":{
        "PermissionRequest":[{"matcher":"Bash","hooks":[{"type":"command","command":"/x/zack hook"}]}],
        "Stop":[{"hooks":[{"type":"command","command":"say done"}]}]}});
    let file = bench.home.write(".claude/settings.json", &mine.to_string());
    let homes = Homes::at(&bench.home.0);
    let read = || -> Value { serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap() };
    let handler = |profile: &str| {
        json!({"type":"command","command":EXE,
        "args":["hook","--profile",profile],"timeout":43200})
    };
    let name = "Questions of Claude Code";
    for (profile, outcome) in [
        (PROFILE, Outcome::Installed),
        (PROFILE, Outcome::Unchanged),
        ("other-0a1b2c3d", Outcome::Updated),
    ] {
        let reports = install_clients(&homes, &bench.store, &launch(profile, false));
        let report = reports.iter().find(|r| r.name == name).unwrap();
        assert_eq!(report.outcome, outcome);
        let mut expected = mine.clone();
        let groups = expected["hooks"]["PermissionRequest"]
            .as_array_mut()
            .unwrap();
        groups.push(json!({"hooks":[handler(profile)]}));
        assert_eq!(read(), expected);
    }
    remove_clients(&bench.store);
    assert_eq!(read(), mine);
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
    assert_eq!(why(&skills, "Codex"), text);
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
            for old in [true, false] {
                let launch = launch(PROFILE, old);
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

/// The clients of a person who said yes to T3 Code.
fn threads(bench: &Bench) -> Homes {
    let mut homes = Homes::at(&bench.home.0);
    homes.t3_wish = adapters::Wish::SetUp;
    homes
}
/// T3 Code has a form of its own, and keeps every server that is to start with each session on a
/// second list.
#[test]
fn t3_code_has_zack_in_every_thread_until_disconnect() {
    let name = ".t3/userdata/settings.json";
    let entry = json!({"enabled":true,
        "transport":{"type":"stdio","command":EXE,"args":["mcp","--profile",PROFILE]}});
    let read = |path: &Path| zack_cli::jsonc::read(&fs::read_to_string(path).unwrap()).unwrap();
    let texts = [
        "{}",
        "{}\n",
        "{\n  \"mcpServers\": {},\n  \"eagerMcpServers\": []\n}\n",
        "{\n  // mine\n  \"eagerMcpServers\": [\"other\"], // first\n  \"mcpServers\": {\n    \"other\": {\"command\": \"x\"},\n  },\n}\n",
    ];
    for text in texts {
        let bench = Bench::new();
        let path = bench.home.write(name, text);
        let homes = threads(&bench);
        for old in [true, false] {
            let reports = install_clients(&homes, &bench.store, &launch(PROFILE, old));
            assert_eq!(reports.len(), 1, "{reports:?}");
            assert!(
                reports[0].name == "T3 Code" && reports[0].ok(),
                "{reports:?}"
            );
        }
        let now = read(&path);
        assert_eq!(now["mcpServers"]["zack"], entry, "{text}");
        let eager = now["eagerMcpServers"].as_array().unwrap();
        assert!(eager.contains(&json!("zack")), "{text}");
        assert_eq!(eager.len(), 1 + usize::from(text.contains("first")));
        let again = install_clients(&homes, &bench.store, &launch(PROFILE, false));
        assert_eq!(again[0].outcome, Outcome::Unchanged);
        remove_clients(&bench.store);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    // It saves its settings anew all the time: other order, no defaults, no comments.
    let bench = Bench::new();
    fs::create_dir_all(bench.home.0.join(".t3/userdata")).unwrap();
    let homes = threads(&bench);
    install_clients(&homes, &bench.store, &launch("other-0a1b2c3d", false));
    let args = ["mcp", "--profile", "other-0a1b2c3d"];
    let mut saved = json!({"eagerMcpServers":["zack","mine"],"theme":"dark","mcpServers":{"zack":{
        "transport":{"type":"stdio","command":EXE,"args":args,"env":[{"name":"A","value":"b"}]}}}});
    let path = bench.home.write(name, &saved.to_string());
    let reports = install_clients(&homes, &bench.store, &launch(PROFILE, false));
    assert_eq!(reports[0].outcome, Outcome::Updated);
    saved["mcpServers"]["zack"]["transport"]["args"][2] = json!(PROFILE);
    assert_eq!(read(&path), saved, "what the person added stays");
    remove_clients(&bench.store);
    assert_eq!(
        read(&path),
        json!({"eagerMcpServers":["mine"],"theme":"dark"})
    );

    // A server of the person's own with that name stays, and so does what nobody can read.
    for text in [
        "{\"mcpServers\":{\"zack\":{\"command\":\"mine\"}}}",
        "{\"mcpServers\":",
    ] {
        let bench = Bench::new();
        let path = bench.home.write(name, text);
        let homes = threads(&bench);
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, false));
        assert!(!reports[0].ok(), "{reports:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}

/// The person has the same server there already, and T3 Code starts it only when somebody uses it.
/// Only the name on its other list is from Zack, whatever happens in between.
#[test]
fn a_server_that_the_person_has_in_t3_code_stays_theirs() {
    let name = ".t3/userdata/settings.json";
    let read = |path: &Path| fs::read_to_string(path).unwrap();
    let value = |path: &Path| zack_cli::jsonc::read(&read(path)).unwrap();
    let args = json!(["mcp", "--profile", PROFILE]);
    let entry = format!(
        "\"zack\": {{\"command\": {}, \"args\": {args}, \"env\": {{\"A\": \"b\"}}}} // my own",
        quoted_exe()
    );
    let text = format!(
        "{{\n  // mine\n  \"theme\": \"light\",\n  \"mcpServers\": {{\n    {entry}\n  }},\n}}\n"
    );
    let connect =
        |bench: &Bench, id| install_clients(&threads(bench), &bench.store, &launch(id, false));
    let eager = |path: &Path| value(path)["eagerMcpServers"] == json!(["zack"]);

    for theme in ["light", "dark"] {
        let bench = Bench::new();
        let path = bench.home.write(name, &text);
        assert!(connect(&bench, PROFILE)[0].ok());
        assert!(eager(&path) && read(&path).contains(&entry));
        let changed = read(&path).replace("light", theme);
        fs::write(&path, &changed).unwrap();
        assert_eq!(connect(&bench, PROFILE)[0].outcome, Outcome::Unchanged);
        let gone = remove_clients(&bench.store);
        assert!(
            gone[0].text.contains("keeps your own zack server"),
            "{gone:?}"
        );
        assert_eq!(read(&path), text.replace("light", theme));
    }

    // T3 Code saves it anew in its own form, the person signs in as another agent, and after that
    // they give the entry another command.
    let bench = Bench::new();
    let path = bench.home.write(name, &text);
    connect(&bench, PROFILE);
    let mut saved = json!({"eagerMcpServers":["zack"],"mcpServers":{"zack":{"transport":
        {"type":"stdio","command":EXE,"args":args,"env":[{"name":"A","value":"b"}]}}}});
    fs::write(&path, saved.to_string()).unwrap();
    assert!(connect(&bench, PROFILE)[0].ok());
    let other = connect(&bench, "other-0a1b2c3d");
    assert!(
        matches!(other[0].outcome, Outcome::Collision(_)),
        "{other:?}"
    );
    assert_eq!(value(&path), saved);
    saved["mcpServers"]["zack"]["transport"]["command"] = json!("/my/own");
    fs::write(&path, saved.to_string()).unwrap();
    remove_clients(&bench.store);
    saved.as_object_mut().unwrap().remove("eagerMcpServers");
    assert_eq!(value(&path), saved);

    // The other way round: the name is the person's, and the entry is not.
    let bench = Bench::new();
    let path = bench.home.write(name, "{\"eagerMcpServers\":[\"zack\"]}");
    connect(&bench, PROFILE);
    assert!(value(&path)["mcpServers"]["zack"].is_object());
    let mut saved = value(&path);
    saved["theme"] = json!("dark");
    fs::write(&path, saved.to_string()).unwrap();
    remove_clients(&bench.store);
    assert_eq!(
        value(&path),
        json!({"eagerMcpServers":["zack"],"theme":"dark"})
    );
}
/// Version 1 never wrote into T3 Code. What looks like it there is the person's, every byte of it.
#[tokio::test]
async fn an_own_node_server_in_t3_code_is_not_from_version_1() {
    let mock = signs_in(Arc::default()).await;
    let connect = ["connect", "--url", &mock.origin, "--no-daemon", "--t3"];
    let entries = [
        "{\"transport\": {\"type\": \"stdio\", \"command\": \"node\", \"args\": [\"/h/.local/bin/zack\", \"mcp\"], \"env\": [{\"name\": \"COLOR\", \"value\": \"blue\"}]}}",
        "{\"command\": \"/usr/bin/node\", \"args\": [\"/h/.local/bin/zack\", \"mcp\", \"--code\"], \"env\": {\"COLOR\": \"blue\"}}",
    ];
    for entry in entries {
        for uninstall in [false, true] {
            let bench = Bench::new();
            let text = format!(
                "{{\n  \"theme\": \"light\",\n  \"mcpServers\": {{\n    \"zack\": {entry} // mine\n  }}\n}}\n"
            );
            let path = bench.home.write(".t3/userdata/settings.json", &text);
            let said = out(&bench.zack(&connect, "").await);
            assert!(said.contains("has its own mcpServers.zack"), "{said}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            let text = text.replace("light", "dark");
            fs::write(&path, &text).unwrap();
            bench.zack(&connect, "").await;
            let data = bench.home.0.join("data");
            let args: &[&str] = match uninstall {
                true => &["setup", "uninstall", "--data", data.to_str().unwrap()],
                false => &["disconnect"],
            };
            let output = bench.zack(args, "").await;
            assert!(output.status.success(), "{}{}", out(&output), err(&output));
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
    }
}
/// Zack takes its name off the list that T3 Code starts with every session. The list goes only where
/// Zack made it, and only with nothing else in it.
#[test]
fn the_list_of_t3_code_stays_with_what_the_person_wrote_in_it() {
    let around = |path: &str, text: &str, edit: &dyn Fn(String) -> String| {
        let bench = Bench::new();
        let path = bench.home.write(path, text);
        for _ in 0..2 {
            let reports = install_clients(&threads(&bench), &bench.store, &launch(PROFILE, false));
            assert!(reports[0].ok(), "{reports:?}");
        }
        let now = fs::read_to_string(&path).unwrap();
        assert!(now.matches("zack").count() > 1, "{now}");
        fs::write(&path, edit(now)).unwrap();
        remove_clients(&bench.store);
        fs::read_to_string(&path).unwrap()
    };
    let name = ".t3/userdata/settings.json";
    // The list is from Zack, and the person wrote something into it.
    let note = "// \"other\" is off for now";
    let after = around(name, "{}\n", &|now| {
        now.replace("\"zack\"\n", &format!("\"zack\"\n    {note}\n"))
    });
    assert!(after.contains(note) && !after.contains("zack"), "{after}");
    assert_eq!(
        zack_cli::jsonc::read(&after).unwrap(),
        json!({"eagerMcpServers":[]})
    );
    // It was there before, empty, and something else in the file changed since.
    for list in ["[\n    // none yet\n  ]", "[ /* none */ ]", "[]"] {
        let text = format!("{{\n  \"theme\": \"light\",\n  \"eagerMcpServers\": {list}\n}}\n");
        let after = around(name, &text, &|now| now.replace("light", "dark"));
        let same = |text: &str| text.split_whitespace().collect::<String>();
        assert_eq!(same(&after), same(&text.replace("light", "dark")));
    }
    // One that Zack made and nobody touched goes.
    let text = "{\n  \"theme\": \"light\"\n}\n";
    let after = around(name, text, &|now| now.replace("light", "dark"));
    assert_eq!(after, text.replace("light", "dark"));
}

/// The settings of a T3 Code with two more accounts of Claude Code and one of Codex.
const ACCOUNTS: &str = r#"{"providerInstances":{
    "a":{"driver":"claudeAgent","displayName":"Work","config":{"homePath":"~/.claude-work"}},
    "b":{"driver":"claudeAgent","displayName":"Home","config":{"homePath":"~/.claude-home"}},
    "same":{"driver":"claudeAgent","config":{"homePath":"~/.claude-home/"}},
    "gone":{"driver":"claudeAgent","config":{"homePath":"~/.claude-gone"}},
    "c":{"driver":"codex","displayName":"Two","config":{"homePath":"~/.codex-two"}}}}"#;

#[tokio::test]
async fn the_page_asks_once_for_every_account_that_t3_code_names() {
    let bench = Bench::new();
    let home = &bench.home;
    home.write(".t3/userdata/settings.json", ACCOUNTS);
    // What version 1 wrote. The program behind it is gone.
    let old = "{\"mcpServers\":{\"zack\":{\"type\":\"stdio\",\"command\":\"/usr/bin/node\",\"args\":[\"/h/.local/bin/zack\",\"mcp\"],\"env\":{}}}}";
    let work = home.write(".claude-work/.claude.json", old);
    let private = home.write(".claude-home/.claude.json", old);
    let two = home.write(".codex-two/config.toml", "model = \"o3\"\n");
    let settings = home.0.join(".t3/userdata/settings.json");
    let skill = |folder: &str| home.0.join(folder).join("skills/zack/SKILL.md");
    let has = |path: &Path| fs::read_to_string(path).unwrap().contains(BIN);
    if cfg!(windows) {
        // A path has other signs there, and what counts here is the question.
        return;
    }

    // Nobody was asked. What is there works again, and nothing is new anywhere.
    let homes = Homes::at(&home.0);
    let names: Vec<_> = homes.accounts.iter().map(|a| &*a.account.name).collect();
    assert_eq!(names, ["Work", "Home", "Two"]);
    let own = Launch::new(Path::new(BIN), PROFILE).unwrap();
    let reports = install_clients(&homes, &bench.store, &own);
    let done: Vec<_> = reports.iter().map(|r| (r.name, r.ok())).collect();
    assert_eq!(done, [("Claude Code", true), ("Claude Code", true)]);
    assert!(has(&work) && has(&private) && !has(&two) && !has(&settings));

    let chosen = Mutex::new(vec![
        json!({"t3":false,"accounts":[0]}),
        json!({"t3":true,"accounts":[0, 2]}),
    ]);
    let mock = Mock::start(None, move |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => {
            let Answer::Json(status, mut reply) = tokens(1) else {
                unreachable!()
            };
            reply["chosen"] = chosen.lock().unwrap().pop().unwrap();
            Answer::Json(status, reply)
        }
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
        _ => refused(404, "not_found"),
    })
    .await;
    let second = Duration::from_millis(40);
    let run = async |t3| {
        let options = connect::Options {
            daemon: false,
            t3,
            mode: connect::Mode::Switch,
            ..options(&mock.origin, &bench.home, second)
        };
        connect::run(&bench.store, options).await.unwrap();
        let asked = mock.to("/oauth/device/code").last().unwrap().form()["offers"].clone();
        serde_json::from_str::<Value>(&asked).unwrap()
    };
    let accounts = json!(["Claude Code: Work", "Claude Code: Home", "Codex: Two"]);
    // Only names leave the computer.
    assert_eq!(run(None).await, json!({"t3":true,"accounts":accounts}));
    assert!(has(&settings) && has(&work) && has(&two) && !has(&private));
    assert!(skill(".claude-work").exists() && skill(".codex-two").exists());
    assert!(!skill(".claude-home").exists());

    // Another answer takes out what was there. The page shows the one from before.
    let before = json!({"t3":true,"accounts":accounts,"left_out":[1]});
    assert_eq!(run(None).await, before);
    assert!(has(&work) && !has(&settings) && !has(&two));
    assert!(!skill(".codex-two").exists());
    // It holds until somebody says otherwise.
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    let said = out(&bench.zack(&args, "").await);
    assert!(!said.contains("T3 Code") && !has(&settings), "{said}");
    let said = out(&bench.zack(&[&args[..], &["--t3"]].concat(), "").await);
    assert!(
        said.contains("Zack answers in: T3 Code, Claude Code."),
        "{said}"
    );
    assert!(has(&settings));
    let said = out(&bench.zack(&[&args[..], &["--no-t3"]].concat(), "").await);
    assert!(
        said.contains("T3 Code disconnected") && !has(&settings),
        "{said}"
    );
}

/// A server that answers a sign-in. Its reply to the approval has the ticks, unless it is `null`.
async fn signs_in(chosen: Arc<Mutex<Value>>) -> Mock {
    Mock::start(None, move |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => {
            let Answer::Json(status, mut reply) = tokens(1) else {
                unreachable!()
            };
            let chosen = chosen.lock().unwrap().clone();
            if !chosen.is_null() {
                reply["chosen"] = chosen;
            }
            Answer::Json(status, reply)
        }
        "/oauth/revoke" => Answer::Json(200, json!({})),
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"Ada","owner":Id::from_u128(9)}]})),
        _ => refused(404, "not_found"),
    })
    .await
}
/// An entry of version 1 lies in the folder of an account that Zack never connected. The person says
/// no to it, and no later run, repair or change of the sign-in touches it.
#[cfg(unix)]
#[tokio::test]
async fn an_account_that_was_left_out_stays_out() {
    let bench = Bench::new();
    let home = &bench.home;
    home.write(".t3/userdata/settings.json", ACCOUNTS);
    let old = "{\"mcpServers\":{\"zack\":{\"type\":\"stdio\",\"command\":\"/usr/bin/node\",\"args\":[\"/h/.local/bin/zack\",\"mcp\"],\"env\":{}}}}";
    let work = home.write(".claude-work/.claude.json", old);
    // The folder has two names, and T3 Code knows the other one.
    let private = home.write("real-home/.claude.json", old);
    system::symlink(home.0.join("real-home"), home.0.join(".claude-home")).unwrap();
    let hook = "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"/usr/bin/node /h/.local/bin/zack hook stop claude\"}]}]}}";
    let hooks = home.write("real-home/settings.json", hook);
    home.write(".codex-two/config.toml", "");
    let has = |path: &Path| fs::read_to_string(path).unwrap().contains(BIN);
    let untouched = || {
        assert_eq!(fs::read_to_string(&private).unwrap(), old);
        assert_eq!(fs::read_to_string(&hooks).unwrap(), hook);
        assert!(!home.0.join("real-home/skills").exists());
    };
    let chosen = Arc::new(Mutex::new(json!({"t3":true,"accounts":[0]})));
    let mock = signs_in(chosen.clone()).await;
    let url = ["connect", "--url", &mock.origin, "--no-daemon"];
    let run = async |args: &[&str]| {
        let output = bench.zack(args, "").await;
        assert!(output.status.success(), "{}{}", out(&output), err(&output));
        out(&output)
    };
    run(&url).await;
    assert!(has(&work));
    untouched();
    for args in [&["doctor"][..], &url] {
        let said = run(args).await;
        assert!(!said.contains("Home") && has(&work), "{said}");
        untouched();
    }
    // Another agent of this computer. This server says nothing about ticks.
    *chosen.lock().unwrap() = Value::Null;
    run(&[&url[..], &["--switch"]].concat()).await;
    assert!(has(&work));
    untouched();
    // Until the person ticks it.
    *chosen.lock().unwrap() = json!({"t3":true,"accounts":[0, 1]});
    run(&[&url[..], &["--switch"]].concat()).await;
    assert!(has(&work) && has(&private));
    assert!(home.0.join("real-home/skills/zack/SKILL.md").exists());
}
/// The person left two accounts out. Later they are the ones that a shell works with, and nothing
/// happens in them until the person says yes.
#[cfg(unix)]
#[tokio::test]
async fn an_account_that_was_left_out_stays_out_as_the_current_one() {
    let bench = Bench::new();
    let home = &bench.home;
    home.write(".t3/userdata/settings.json", ACCOUNTS);
    let hook = |of: &str| {
        format!(
            "{{\"hooks\":{{\"Stop\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":\"/usr/bin/node /h/.local/bin/zack hook stop {of}\"}}]}}]}}}}"
        )
    };
    // The folder has two names. T3 Code knows one, and the shell the other.
    let files = [
        ("real-home/.claude.json", "{}".to_owned()),
        ("real-home/settings.json", hook("claude")),
        (".codex-two/config.toml", String::new()),
        (".codex-two/hooks.json", hook("codex")),
    ];
    for (name, text) in &files {
        home.write(name, text);
    }
    system::symlink(home.0.join("real-home"), home.0.join(".claude-home")).unwrap();
    let work = home.write(".claude-work/.claude.json", "{}");
    let skills = ["real-home", ".codex-two"].map(|dir| home.0.join(dir).join("skills"));
    let read = |name: &str| fs::read_to_string(home.0.join(name)).unwrap();
    let untouched = |said: &str| {
        for (name, text) in &files {
            assert_eq!(read(name), *text, "{name}: {said}");
        }
        assert!(skills.iter().all(|dir| !dir.exists()), "{said}");
    };
    let chosen = Arc::new(Mutex::new(json!({"t3":true,"accounts":[0]})));
    let mock = signs_in(chosen.clone()).await;
    let run = async |current: bool, more: &[&str]| {
        let args = [&["connect", "--url", &mock.origin, "--no-daemon"], more].concat();
        let mut command = bench.command(&args);
        if current {
            // Only a real home listens to these two. No service manager of this computer hears of it.
            command
                .env_remove("ZACK_TEST_HOME")
                .env_remove("T3CODE_HOME")
                .env_remove("XDG_RUNTIME_DIR")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env("CLAUDE_CONFIG_DIR", home.0.join("real-home"))
                .env("CODEX_HOME", home.0.join(".codex-two"));
        }
        let output = command.output().await.unwrap();
        assert!(output.status.success(), "{}{}", out(&output), err(&output));
        out(&output)
    };
    untouched(&run(false, &[]).await);
    assert!(read(".claude-work/.claude.json").contains(BIN));
    untouched(&run(true, &[]).await);
    // The page still asks about them, and no answer is a no.
    *chosen.lock().unwrap() = Value::Null;
    untouched(&run(true, &["--switch"]).await);
    let asked = mock.to("/oauth/device/code").last().unwrap().form()["offers"].clone();
    let asked: Value = serde_json::from_str(&asked).unwrap();
    let accounts = json!(["Claude Code: Home", "Codex: Two", "Claude Code: Work"]);
    assert_eq!(
        asked,
        json!({"t3":true,"accounts":accounts,"left_out":[0, 1]})
    );
    *chosen.lock().unwrap() = json!({"t3":true,"accounts":[0, 1, 2]});
    run(true, &["--switch"]).await;
    // From here on they are like any other, under each name.
    for current in [true, false] {
        run(current, &[]).await;
        assert!(fs::read_to_string(&work).unwrap().contains(BIN));
        assert!(read(files[0].0).contains(BIN) && read(files[2].0).contains(BIN));
        assert!(skills.iter().all(|dir| dir.join("zack/SKILL.md").exists()));
        assert!(!read(files[1].0).contains("node") && !read(files[3].0).contains("node"));
    }
}
/// An older `connect` still asks the server while a later one says something about T3 Code. The later
/// word holds, on the disk and in T3 Code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_connect_does_not_undo_a_later_word() {
    type Gate = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);
    for on in [true, false] {
        let bench = Bench::new();
        let path = bench.home.write(".t3/userdata/settings.json", "{}\n");
        let gate: Arc<Mutex<Option<Gate>>> = Default::default();
        let first = gate.clone();
        let mock = bench
            .mock(move |call| match &*call.target {
                "/api/v1/op/prime" => {
                    let held = first.lock().unwrap().take();
                    if let Some((here, go)) = held {
                        here.send(()).unwrap();
                        // The other connections go on meanwhile.
                        tokio::task::block_in_place(|| {
                            let _ = go.recv_timeout(Duration::from_secs(120));
                        });
                    }
                    ok(brief(41))
                }
                "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
                _ => refused(404, "not_found"),
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let args = ["connect", "--url", &mock.origin, "--no-daemon"];
        let say = async |on: bool| {
            let flag = if on { "--t3" } else { "--no-t3" };
            let output = bench.zack(&[&args[..], &[flag]].concat(), "").await;
            assert!(output.status.success(), "{}", err(&output));
        };
        let holds = |on: bool| {
            let said = fs::read(bench.store.root().join("t3.json")).unwrap();
            let said: Value = serde_json::from_slice(&said).unwrap();
            let now = fs::read_to_string(&path).unwrap();
            assert_eq!((&said["t3"], now.contains("zack")), (&json!(on), on));
        };
        say(on).await;
        holds(on);
        let ((here, arrived), (go, release)) =
            (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        *gate.lock().unwrap() = Some((here, release));
        let older = bench.command(&args).spawn().unwrap();
        let waits = move || arrived.recv_timeout(Duration::from_secs(30));
        tokio::task::spawn_blocking(waits).await.unwrap().unwrap();
        say(!on).await;
        holds(!on);
        go.send(()).unwrap();
        let output = older.wait_with_output().await.unwrap();
        assert!(output.status.success(), "{}", err(&output));
        holds(!on);
    }
}
/// Nobody said anything about T3 Code: a server from before that question, and a sign-in from
/// before it. No answer is a no, and a yes is remembered like a no.
#[tokio::test]
async fn without_an_answer_nothing_new_gets_zack() {
    let name = ".t3/userdata/settings.json";
    for reused in [false, true] {
        let bench = Bench::new();
        let path = bench.home.write(name, "{}\n");
        let mock = signs_in(Arc::default()).await;
        let mock = match reused {
            false => mock,
            true => {
                let mock = bench.mock(|call| match &*call.target {
                    "/api/v1/op/prime" => ok(brief(41)),
                    "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
                    _ => refused(404, "not_found"),
                });
                let mock = mock.await;
                bench.sign_in(&mock.origin, 900);
                mock
            }
        };
        let args = ["connect", "--url", &mock.origin, "--no-daemon"];
        let now = || fs::read_to_string(&path).unwrap();
        let said = out(&bench.zack(&args, "").await);
        assert_eq!(now(), "{}\n", "{said}");
        assert!(said.contains("zack connect --t3"), "{said}");
        let said = out(&bench.zack(&["doctor"], "").await);
        assert_eq!(now(), "{}\n", "{said}");
        assert_eq!(mock.to("/oauth/device/code").len(), usize::from(!reused));
        out(&bench.zack(&[&args[..], &["--t3"]].concat(), "").await);
        assert!(now().contains("zack"));
        // The person takes it out in T3 Code, and later they want it again.
        fs::write(&path, "{}\n").unwrap();
        let said = out(&bench.zack(&args, "").await);
        assert!(now().contains("zack") && !said.contains("--t3"), "{said}");
        // An entry of Zack is repaired all the same when the answer is gone.
        fs::remove_file(bench.store.root().join("t3.json")).unwrap();
        let mut lazy: Value = serde_json::from_str(&now()).unwrap();
        lazy.as_object_mut().unwrap().remove("eagerMcpServers");
        fs::write(&path, lazy.to_string()).unwrap();
        let said = out(&bench.zack(&["doctor"], "").await);
        assert!(now().contains("eagerMcpServers"), "{said}");
    }
}
/// Zack keeps the answer about T3 Code in its own folder. A file of the person with that name stays,
/// byte for byte, and Zack says so.
#[tokio::test]
async fn a_file_with_the_name_of_the_answer_is_not_zacks() {
    let mock = signs_in(Arc::default()).await;
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    let bodies = [
        r#"{"notes":"keep"}"#,
        r#"{"t3":false,"left_out":[],"extra":1}"#,
        r#"{ "t3": false, "left_out": [] }"#,
    ];
    for body in bodies {
        let bench = Bench::new();
        bench.home.write(".t3/userdata/settings.json", "{}\n");
        assert!(bench.zack(&args, "").await.status.success());
        let file = bench.store.root().join("t3.json");
        assert!(!file.exists());
        fs::write(&file, body).unwrap();
        #[cfg(unix)]
        chmod(&file, 0o600);
        let kept = || fs::read_to_string(&file).unwrap() == body;
        for flag in ["--t3", "--no-t3"] {
            let output = bench.zack(&[&args[..], &[flag]].concat(), "").await;
            let said = err(&output);
            assert!(
                !output.status.success() && said.contains("is not from Zack"),
                "{said}"
            );
            assert!(kept());
        }
        // Everything else goes on, and says it too.
        let said = out(&bench.zack(&args, "").await);
        assert!(said.contains("is not from Zack") && kept(), "{said}");
        let output = bench.zack(&["disconnect"], "").await;
        let said = out(&output);
        assert!(
            said.contains("is not from Zack, so it stays") && kept(),
            "{said}"
        );
        assert!(output.status.success(), "{}", err(&output));
    }
    // The one that Zack wrote goes with the rest.
    let bench = Bench::new();
    let settings = bench.home.write(".t3/userdata/settings.json", "{}\n");
    let file = bench.store.root().join("t3.json");
    for (flag, on) in [("--t3", true), ("--no-t3", false), ("--t3", true)] {
        bench.zack(&[&args[..], &[flag]].concat(), "").await;
        assert!(file.exists());
        bench.zack(&args, "").await;
        let now = fs::read_to_string(&settings).unwrap();
        assert_eq!(now.contains("zack"), on);
    }
    assert!(bench.zack(&["disconnect"], "").await.status.success());
    assert!(!file.exists());
}
/// The app signs the same person in once more. The agents keep their sign-in, and what the person
/// ticked this time counts.
#[cfg(unix)]
#[tokio::test]
async fn the_same_person_can_change_the_ticks_in_the_app() {
    let bench = Bench::new();
    let home = &bench.home;
    let settings = home.write(".t3/userdata/settings.json", ACCOUNTS);
    let work = home.write(".claude-work/.claude.json", "{}");
    let private = home.write(".claude-home/.claude.json", "{}");
    home.write(".codex-two/config.toml", "");
    let mock = signs_in(Arc::new(Mutex::new(json!({"t3":true,"accounts":[0]})))).await;
    let has = |path: &Path| fs::read_to_string(path).unwrap().contains(BIN);
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    bench.zack(&args, "").await;
    assert!(has(&settings) && has(&work) && !has(&private));
    let agent = bench.store.list().unwrap();
    let json = [&args[..], &["--json"]].concat();
    for (t3, accounts) in [(false, vec![1]), (true, vec![0])] {
        let said = json!({"person":Id::from_u128(9),"chosen":{"t3":t3,"accounts":accounts}});
        let output = bench.zack(&json, &format!("{said}\n")).await;
        let said = out(&output);
        assert!(
            !said.contains("switched") && said.contains("\"done\""),
            "{said}"
        );
        let now = [has(&settings), has(&work), has(&private)];
        assert_eq!(now, [t3, t3, !t3], "{said}");
        // Without a new word it holds.
        bench.zack(&["doctor"], "").await;
        assert_eq!([has(&settings), has(&work), has(&private)], now);
    }
    // An app from before says only who it is.
    let old = json!({"person":Id::from_u128(9)}).to_string();
    bench.zack(&json, &old).await;
    assert!(has(&settings) && has(&work) && !has(&private));
    assert_eq!(bench.store.list().unwrap(), agent);
}
/// The same command in three places is three trials, because one of them can fail alone.
#[cfg(unix)]
#[tokio::test]
async fn every_entry_is_tried_on_its_own() {
    let bench = Bench::new();
    let count = bench.home.0.join("count");
    let exe = bench.home.0.join("bin/zack");
    let script = format!(
        "#!/bin/sh\necho >> '{}'\nexec '{BIN}' \"$@\"\n",
        count.display()
    );
    script::program(&exe, &script);
    for name in [".claude.json", ".cursor/mcp.json", ".gemini/settings.json"] {
        bench.home.write(name, "{}");
    }
    let mock = signs_in(Arc::default()).await;
    let options = connect::Options {
        daemon: false,
        exe,
        ..options(&mock.origin, &bench.home, Duration::from_millis(40))
    };
    connect::run(&bench.store, options).await.unwrap();
    assert_eq!(fs::read_to_string(count).unwrap().lines().count(), 3);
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
    for old in [true, false] {
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, old));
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
    let cursor = |old| {
        let reports = install_clients(&homes, &bench.store, &launch(PROFILE, old));
        reports
            .into_iter()
            .find(|r| r.name == "Cursor")
            .unwrap()
            .outcome
    };
    assert_eq!(cursor(true), Outcome::Installed);
    assert_eq!(mode(&bench.store.root().join("receipt.json")), 0o600);
    assert_eq!(cursor(false), Outcome::Updated);
    let ours = fs::read_to_string(&files[2]).unwrap();
    fs::write(
        &files[2],
        ours.replace(&quoted_exe(), "\"/home/me/bin/zack\""),
    )
    .unwrap();
    assert!(matches!(cursor(false), Outcome::Collision(_)));
}

#[test]
fn an_entry_with_the_old_flag_becomes_the_normal_one_and_keeps_its_comments() {
    let bench = Bench::new();
    let homes = Homes::at(&bench.home.0);
    let codex = bench.home.write(".codex/config.toml", "");
    let opencode = bench.home.write(".config/opencode/opencode.jsonc", "{}");
    install_clients(&homes, &bench.store, &launch(PROFILE, true));
    let with = |path: &Path, note: &str| {
        let id = format!("\"{PROFILE}\"");
        let text = fs::read_to_string(path).unwrap();
        fs::write(path, text.replace(&id, &format!("{id} {note}\n"))).unwrap();
    };
    with(&codex, "# my profile");
    with(&opencode, "// my profile");
    let reports = install_clients(&homes, &bench.store, &launch(PROFILE, false));
    assert!(
        reports.iter().all(|r| r.outcome == Outcome::Updated),
        "{reports:?}"
    );
    for (path, note) in [(&codex, "# my profile"), (&opencode, "// my profile")] {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains(note) && !text.contains("--code"), "{text}");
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
#[test]
fn opencode_alone_has_the_skill_too() {
    let (bench, other) = (Bench::new(), Bench::new());
    let homes = Homes::at(&bench.home.0);
    bench.home.write(".config/opencode/opencode.json", "{}");
    let skill = bench.home.0.join(".config/opencode/skills/zack/SKILL.md");
    for outcome in [Outcome::Installed, Outcome::Unchanged] {
        let reports = install_skills(&homes, &bench.store);
        assert_eq!((reports.len(), &reports[0].outcome), (1, &outcome));
        assert_eq!(
            fs::read(&skill).unwrap(),
            zack_proto::BASE_SKILL_MD.as_bytes()
        );
    }
    let receipt = Receipt::of(&bench.store).unwrap();
    adapters::remove_clients(&receipt).unwrap();
    receipt.close().unwrap();
    assert!(!bench.home.0.join(".config/opencode/skills").exists());

    let mine = other
        .home
        .write(".config/opencode/skills/zack/SKILL.md", "my own skill");
    let reports = install_skills(&Homes::at(&other.home.0), &other.store);
    assert!(!reports[0].ok());
    adapters::remove_clients(&Receipt::of(&other.store).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(&mine).unwrap(), "my own skill");
}

// Keys

fn scrubber(values: &[&str]) -> Scrubber {
    let bytes = values.iter().map(|v| v.as_bytes().to_vec());
    Scrubber::new(bytes.map(zeroize::Zeroizing::new).collect())
}
fn scrub(values: &[&str], chunks: &[&[u8]]) -> String {
    let mut scrubber = scrubber(values);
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
    let mut scrubber = scrubber(&[CANARY]);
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
    assert_eq!(err(&output), "This program sees API_KEY.\n[REDACTED]\n");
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
    // Neither the mark nor the line break counts, and nothing is cut.
    let mut stored = 2;
    for size in [8191, 8192, 8193] {
        for (mark, end) in [
            ("", ""),
            ("\u{feff}", ""),
            ("", "\r\n"),
            ("\u{feff}", "\r\n"),
        ] {
            let text = "x".repeat(size);
            let output = bench.zack(&set, &format!("{mark}{text}{end}")).await;
            assert_eq!(output.status.success(), size <= 8192, "{size}");
            if size <= 8192 {
                assert!(value(stored) == *text, "{size}");
                stored += 1;
            }
            assert_eq!(mock.op("key.set").len(), stored, "{size}");
        }
    }
}

#[tokio::test]
async fn keys_call_sends_one_request_and_prints_the_answer() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match call.json()["url"].as_str() {
            Some("/v1/refunds") => {
                Answer::Passed(201, json!([["request-id", "req_1"]]), "{\"id\":\"re_1\"}")
            }
            Some("/down") => Answer::Hangup,
            _ => Answer::Passed(402, json!([]), "no money"),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let call = |rest: &[&'static str]| [&["keys", "call", "pay/STRIPE_KEY"][..], rest].concat();
    let sent = || {
        let calls = mock.to("/api/v1/key/call");
        let last = calls.last().unwrap();
        assert!((16..=128).contains(&last.headers["idempotency-key"].len()));
        last.json()
    };

    let form = ["post", "/v1/refunds", "-d", "charge=ch_1", "-d", "n=2"];
    let output = bench.zack(&call(&form), "").await;
    assert_eq!(output.status.code(), Some(0), "{}", err(&output));
    assert_eq!(out(&output), "{\"id\":\"re_1\"}");
    assert_eq!(err(&output), "");
    assert_eq!(
        sent(),
        json!({"ref":"pay/STRIPE_KEY","method":"POST","url":"/v1/refunds",
            "headers":{"content-type":"application/x-www-form-urlencoded"},"body":"charge=ch_1&n=2"})
    );

    let piped = [
        "PUT",
        "/v1/refunds",
        "--json",
        "@-",
        "-H",
        "Stripe-Version: 2026-01-01",
        "-i",
    ];
    let output = bench.zack(&call(&piped), "{\"a\":1}").await;
    assert_eq!(
        out(&output),
        "HTTP 201\nrequest-id: req_1\n\n{\"id\":\"re_1\"}"
    );
    assert_eq!(
        sent(),
        json!({"ref":"pay/STRIPE_KEY","method":"PUT","url":"/v1/refunds",
            "headers":{"content-type":"application/json","stripe-version":"2026-01-01"},"body":"{\"a\":1}"})
    );

    let output = bench.zack(&call(&["GET", "/v1/balance"]), "").await;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(out(&output), "no money");
    assert_eq!(err(&output), "The service answered 402.\n");

    // A lost answer is not sent again. The person learns how to find out.
    let before = mock.to("/api/v1/key/call").len();
    let output = bench.zack(&call(&["GET", "/down"]), "").await;
    assert!(!output.status.success());
    let calls = mock.to("/api/v1/key/call");
    assert_eq!(calls.len(), before + 1);
    let key = &calls[before].headers["idempotency-key"];
    assert!(
        err(&output).contains(&format!("--idempotency-key {key}")),
        "{}",
        err(&output)
    );
}

#[tokio::test]
async fn a_key_with_a_host_is_set_asked_for_and_not_given_to_programs() {
    let bench = Bench::new();
    let hosted = json!({"key_ref":{"ref":"pay/STRIPE_KEY","version":"1"},"updated_at":"2026-01-01T00:00:00Z",
        "use":{"host":"api.stripe.com","place":"bearer"}});
    let show = Arc::new(Mutex::new(false));
    let shown = show.clone();
    let mock = bench
        .mock(move |call| match &*call.target {
            "/api/v1/op/key.set" => ok(json!({"ref":"pay/STRIPE_KEY","version":"1"})),
            "/api/v1/op/key.get" => ok(hosted.clone()),
            "/api/v1/op/key.request" => ok(json!({})),
            "/api/v1/op/key.redeem" => ok(json!({"STRIPE_KEY":CANARY})),
            "/api/v1/op/key.list" => {
                let mut lease = json!({"id":Id::from_u128(20),"rev":"1","batch_id":Id::from_u128(9),
                    "root_id":Id::from_u128(20),"target":{"actor":Id::from_u128(2),"connection":Id::from_u128(3)},
                    "refs":[hosted["key_ref"]],"state":"active","expires_at":"2099-01-01T00:00:00Z"});
                if *shown.lock().unwrap() {
                    lease["show"] = json!(true);
                }
                ok(json!({"items":[{"id":Id::from_u128(8),"rev":"1","slug":"pay","purpose":"p",
                    "owner":Id::from_u128(2),"visible_to":[],"writers":[],"approvers":[],
                    "keys":[hosted],"leases":[lease]}],"total_count":1}))
            }
            _ => refused(404, "not_found"),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let set = [
        "keys",
        "set",
        "pay/STRIPE_KEY",
        "--host",
        "api.stripe.com",
        "--as",
        "basic_user",
    ];
    let output = bench.zack(&set, CANARY).await;
    assert!(output.status.success(), "{}", err(&output));
    assert_eq!(
        mock.op("key.set")[0].json()["use"],
        json!({"host":"api.stripe.com","place":"basic_user"})
    );
    // Nothing leaves for a host that is an address, a place without a host or a split value.
    for (bad, value) in [
        (["--host", "127.0.0.1"], ""),
        (["--as", "bearer"], ""),
        (["--host", "api.stripe.com"], "12345678\nabc\n"),
    ] {
        let output = bench
            .zack(
                &[&["keys", "set", "pay/STRIPE_KEY"][..], &bad[..]].concat(),
                value,
            )
            .await;
        assert!(!output.status.success(), "{bad:?}");
        assert!(!err(&output).contains(CANARY));
    }
    assert_eq!(mock.op("key.set").len(), 1);

    let ask = ["keys", "request", "pay/STRIPE_KEY", "--reason", "Refund"];
    bench.zack(&ask, "").await;
    bench.zack(&[&ask[..], &["--show"]].concat(), "").await;
    let asked = mock.op("key.request");
    assert_eq!(asked[0].json().get("show"), None);
    assert_eq!(asked[1].json()["show"], true);

    let run = ["keys", "run", "pay/STRIPE_KEY", "--", BIN, "--version"];
    let output = bench.zack(&run, "").await;
    assert!(!output.status.success());
    for way in ["zack keys call pay/STRIPE_KEY", "--show"] {
        assert!(err(&output).contains(way), "{}", err(&output));
    }
    assert!(mock.op("key.redeem").is_empty());
    *show.lock().unwrap() = true;
    let output = bench.zack(&run, "").await;
    assert_eq!(output.status.code(), Some(0), "{}", err(&output));
    assert_eq!(err(&output), "This program sees STRIPE_KEY.\n");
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
    // The entries of older versions carry the flag.
    for args in [&["mcp"][..], &["mcp", "--code"]] {
        // No profile exists. The handshake still works.
        let lines = rpc(&bench, args, &[&[init("2025-06-18")][..], &rest].concat()).await;
        let hello: Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            hello["result"]["serverInfo"],
            json!({"name":"zack","version":env!("CARGO_PKG_VERSION")})
        );
        let list = lines[1]
            .strip_prefix(r#"{"jsonrpc":"2.0","id":"a","result":"#)
            .unwrap();
        let list = list.strip_suffix('}').unwrap();
        assert_eq!(list, zack_proto::MCP_TOOLS_LIST_JSON);
        assert_eq!(lines[2], r#"{"jsonrpc":"2.0","id":3,"result":{}}"#);
        assert!(lines[3].contains("-32601") && lines[4].contains("-32600"));
        assert_eq!(lines.len(), 5);
    }
    let lines = rpc(
        &bench,
        &["mcp"],
        &[
            init("1999-01-01"),
            tool(2, "zack_read", json!({"op":"issue.list","input":{}})),
        ],
    )
    .await;
    assert!(lines[0].contains(zack_cli::mcp_stdio::VERSIONS[0]));
    assert!(result(&lines, 2).0.contains("zack connect --url"));
}

/// The list names the web only where the server says that it has it. A server that is older,
/// slow or gone gets the list as it always was, and nobody waits long for that.
#[tokio::test]
async fn the_web_is_listed_where_the_server_has_it() {
    let health = |web: Value, browser: bool| json!({"status":"ok","meta":{"version":"1.0.0","web":web,"browser":browser}});
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let ops = tool(2, "zack_read", json!({"op":"ops"}));
    let search = json!({"op":"web.search","input":{"query":"axum release"}});
    use zack_proto::WebAccess::{Browses, None as Nothing, Reads};
    for (web, browser, status, access) in [
        (json!(true), false, 200, Reads),
        (json!(true), true, 200, Browses),
        (json!(false), true, 200, Nothing),
        (json!(null), false, 200, Nothing),
        (json!(true), true, 0, Nothing),
    ] {
        let listed = access != Nothing;
        let bench = Bench::new();
        let answer = health(web, browser);
        let mock = bench
            .mock(move |call| match &*call.target {
                "/api/health" if status == 0 => Answer::Hangup,
                "/api/health" => Answer::Json(status, answer.clone()),
                "/api/v1/op/web.read" => refused(503, "unavailable"),
                _ => ok(json!({"text":"UNTRUSTED"})),
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let messages = [
            list.clone(),
            ops.clone(),
            tool(3, "zack_read", search.clone()),
        ];
        let lines = rpc(&bench, &["mcp"], &messages).await;
        let shown = lines
            .iter()
            .any(|l| l.contains(zack_proto::MCP_TOOLS_LIST_JSON));
        assert!(shown, "{lines:?}");
        assert_eq!(result(&lines, 2).0.contains("web.search"), listed);
        assert!(result(&lines, 3).0.contains("UNTRUSTED"));
        assert_eq!(mock.op("web.search")[0].json(), search["input"]);
        let names = out(&bench.zack(&["ops"], "").await);
        assert_eq!(names.contains("web.read"), listed, "{names}");
        assert_eq!(names.contains("web.browse"), access == Browses, "{names}");
        let open = ["web", "browse", "open", "--url", "https://example.com/"];
        let run = bench.zack(&open, "").await;
        assert!(run.status.success(), "{}", err(&run));
        let sent = &mock.op("web.browse")[0];
        assert_eq!(
            sent.json(),
            json!({"act":"open","url":"https://example.com/"})
        );
        let about = bench.zack(&["ops", "--name", "web.read"], "").await;
        assert_eq!(about.status.success(), listed, "{}", err(&about));

        let run = bench
            .zack(&["web", "search", "axum release", "--limit", "3"], "")
            .await;
        assert!(run.status.success(), "{}", err(&run));
        assert_eq!(
            mock.op("web.search")[1].json(),
            json!({"query":"axum release","limit":3})
        );
        let run = bench.zack(&["web.search", "axum release"], "").await;
        assert!(run.status.success(), "{}", err(&run));
        assert_eq!(
            mock.op("web.search")[2].json(),
            json!({"query":"axum release"})
        );
        // The server has tried for a minute. Nobody waits for that four times.
        let run = bench
            .zack(&["web", "read", "https://example.com/"], "")
            .await;
        assert!(!run.status.success());
        assert_eq!(mock.op("web.read").len(), 1);
        assert_eq!(
            mock.op("web.read")[0].json(),
            json!({"url":"https://example.com/"})
        );
    }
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
    // Signed in, the handshake asks for the house rules and for nothing else. It works without them.
    let calls = mock.calls.lock().unwrap();
    assert!(!calls.is_empty());
    for call in calls.iter() {
        assert_eq!(call.target, "/api/v1/op/prime");
        assert_eq!(call.json(), json!({"rules":true}));
    }
}

#[tokio::test]
async fn a_session_keeps_the_house_rules_it_started_with() {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"somebody-else","version":"1"}}});
    let prime = tool(2, "zack_read", json!({"op":"prime","input":{}}));
    let bench = Bench::new();
    // The rules change right after the session has its copy.
    let asked = Arc::new(AtomicUsize::new(0));
    let mock = bench
        .mock(move |_| {
            let rules = match asked.fetch_add(1, Ordering::SeqCst) {
                0 => "Ship on Friday.",
                _ => "Ship on Monday.",
            };
            let mut brief = brief(1);
            brief["rules"] = rules.into();
            ok(brief)
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let lines = rpc(&bench, &["mcp"], &[init.clone(), prime.clone()]).await;
    let hello: Value = serde_json::from_str(&lines[0]).unwrap();
    let told = hello["result"]["instructions"].as_str().unwrap();
    assert!(told.ends_with("\n\nShip on Friday."), "{told}");
    let (running, error) = result(&lines, 2);
    assert!(!error, "{running}");
    assert!(
        running.contains("Friday") && !running.contains("Monday"),
        "{running}"
    );
    // It asked for the rules once, and afterwards says it has them.
    let inputs: Vec<_> = mock.op("prime").iter().map(|c| c.json()).collect();
    assert_eq!(
        inputs,
        [json!({"rules":true}), json!({"lines":true,"rules":false})]
    );
}

/// What the handshake told is what the session has, also when it told nothing: the answer came too
/// late, or not at all.
#[tokio::test]
async fn a_session_that_started_without_house_rules_takes_up_none() {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"somebody-else","version":"1"}}});
    let prime = tool(2, "zack_read", json!({"op":"prime","input":{}}));
    let with = |rules: &str| {
        let mut brief = brief(1);
        brief["rules"] = rules.into();
        brief
    };
    for late in [false, true] {
        let bench = Bench::new();
        let asked = Arc::new(AtomicUsize::new(0));
        let mock = bench
            .mock(move |call| {
                if call.json()["rules"] != true {
                    return ok(brief(1));
                }
                match asked.fetch_add(1, Ordering::SeqCst) {
                    0 if late => {
                        let slow = json!({"data":with("Ship on Friday."),"seq":"7"});
                        Answer::Late(Duration::from_secs(4), slow)
                    }
                    0 => refused(403, "forbidden"),
                    _ => ok(with("Ship on Monday.")),
                }
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let lines = rpc(&bench, &["mcp"], &[init.clone(), prime.clone()]).await;
        let hello: Value = serde_json::from_str(&lines[0]).unwrap();
        let told = hello["result"]["instructions"].as_str().unwrap();
        assert!(!told.contains("Ship on"), "late {late}: {told}");
        let (running, error) = result(&lines, 2);
        assert!(!error, "{running}");
        assert!(!running.contains("Ship on"), "late {late}: {running}");
        // The next process has what is saved by then.
        let lines = rpc(&bench, &["mcp"], std::slice::from_ref(&init)).await;
        let hello: Value = serde_json::from_str(&lines[0]).unwrap();
        let told = hello["result"]["instructions"].as_str().unwrap();
        assert!(told.ends_with("\n\nShip on Monday."), "late {late}: {told}");
    }
}

#[tokio::test]
async fn a_server_without_house_rules_goes_on_working() {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"somebody-else","version":"1"}}});
    let prime = tool(2, "zack_read", json!({"op":"prime","input":{}}));
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match call.json().get("rules") {
            Some(_) => refused(400, "invalid_input"),
            None => ok(brief(1)),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let lines = rpc(&bench, &["mcp"], &[init, prime]).await;
    let hello: Value = serde_json::from_str(&lines[0]).unwrap();
    let told = hello["result"]["instructions"].as_str().unwrap();
    assert_eq!(told, zack_proto::fixtures::instructions(false));
    let (running, error) = result(&lines, 2);
    assert!(!error && running.contains("Z-1"), "{running}");
    assert!(bench.zack(&["prime"], "").await.status.success());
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
            "zack_read",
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
    tool(id, "zack_read", input)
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
async fn tools_forward_and_keep_private_values_out() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/api/v1/op/issue.get" => refused(404, "not_found"),
            "/api/v1/key/call" => Answer::Passed(201, json!([["request-id", "req_1"]]), "made"),
            _ => ok(json!({"a":1})),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let service = json!({"ref":"pay/STRIPE_KEY","method":"POST","url":"/v1/refunds"});
    let credential = json!({"op":"request.deliver","input":{"id":Id::nil(),"expected":"1",
        "result":{"type":"credential","value":CANARY},"evidence":{"note":"n","source_ref":"Z-1"}}});
    let call = |id, name, op: &str, input: Value| tool(id, name, json!({"op":op,"input":input}));
    let write = json!({"op":"label.save","input":{},"idempotency_key":"stable-key-000001"});
    let lines = rpc(
        &bench,
        &["mcp"],
        &[
            call(1, "zack_read", "issue.list", json!({})),
            // Whoever allows the reading tool for good allows no change with it.
            call(2, "zack_read", "issue.comment", json!({})),
            call(3, "zack_write", "key.set", json!({})),
            tool(4, "zack_write", credential),
            call(5, "zack_read", "issue.get", json!({"ref":"Z-1"})),
            tool(
                6,
                "zack_write",
                json!({"op":"label.save","input":{},"extra":1}),
            ),
            call(7, "zack_read", "ops", json!({"name":"key.set"})),
            call(12, "zack_read", "key.call", service.clone()),
            call(13, "zack_write", "key.call", service.clone()),
            tool(
                14,
                "zack_write",
                json!({"op":"key.call","input":service,"idempotency_key":"stable-key-000002"}),
            ),
            tool(8, "zack_write", write),
            call(9, "zack_read", "ops", json!({"name":"request.deliver"})),
            // Nobody tells an agent about this one, and it works.
            call(10, "zack_write", "session.beat", json!({})),
            tool(11, "zack_read", json!({"op":"project.list"})),
        ],
    )
    .await;
    for id in [1, 11] {
        assert_eq!(
            result(&lines, id),
            (r#"{"data":{"a":1},"seq":"7"}"#.into(), false)
        );
    }
    for id in [2, 3, 4, 5, 6, 7, 12, 13] {
        let (text, failed) = result(&lines, id);
        let error: Value = serde_json::from_str(&text).unwrap();
        assert!(failed && error["error"]["next_step"].is_string(), "{text}");
        assert!(!text.contains(CANARY));
    }
    assert!(result(&lines, 2).0.contains("zack_write"));
    // One call to another service, with its answer as one value.
    let calls = mock.to("/api/v1/key/call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].headers["idempotency-key"], "stable-key-000002");
    let made = json!({"data":{"status":201,"headers":[["request-id","req_1"]],"body":"made"}});
    assert_eq!(result(&lines, 14), (made.to_string(), false));
    assert_eq!(
        mock.op("label.save")[0].headers["idempotency-key"],
        "stable-key-000001"
    );
    for op in ["request.deliver", "key.set", "issue.comment", "ops"] {
        assert!(mock.op(op).is_empty(), "{op}");
    }
    let (deliver, failed) = result(&lines, 9);
    assert!(!failed && deliver.contains("evidence") && !deliver.contains("credential"));
    assert!(!result(&lines, 10).1);

    let unknown = rpc(
        &bench,
        &["mcp"],
        &[
            tool(1, "execute", json!({})),
            json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
            tool(3, "zack_workspace", json!({"op":"prime","input":{}})),
        ],
    )
    .await;
    // The ping may overtake the call.
    let refused: Vec<_> = unknown.iter().filter(|l| l.contains("-32602")).collect();
    assert_eq!((refused.len(), unknown.len()), (2, 3));
    // A prompt or a list from before still names the old tools.
    assert!(refused.iter().any(|l| l.contains(zack_proto::OLD_TOOL)));
}

// Connect

fn options(url: &str, home: &Temp, second: Duration) -> connect::Options {
    connect::Options {
        url: Some(url.into()),
        mode: connect::Mode::Connect,
        daemon: true,
        label: Some("test laptop".into()),
        t3: None,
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
        fs::read_to_string(bench.home.0.join(".claude/skills/zack/SKILL.md")).unwrap(),
        zack_proto::BASE_SKILL_MD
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
        [
            json!({"since":"0","rules":true,"feedback":true}),
            json!({}),
            json!({"since":"41","rules":true,"feedback":true})
        ]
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
    // What people type. The app reads the same.
    for (typed, origin) in [
        ("localhost:13710", "http://localhost:13710"),
        ("127.0.0.1:8080/", "http://127.0.0.1:8080"),
        ("[::1]:8080", "http://[::1]:8080"),
        ("example.org:8443", "https://example.org:8443"),
    ] {
        assert_eq!(
            zack_cli::client::normalize_origin(typed).unwrap(),
            origin,
            "{typed}"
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
    assert!(output.stdout.len() < 1200 && out(&output).contains("\"through\":\"12\""));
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
    let since = "2026-12-01T00:00:00Z";
    assert!(
        run(&[
            "page",
            "list",
            "--parent",
            &id.to_string(),
            "--changed-since",
            since,
            "--limit",
            "7"
        ])
        .await
        .status
        .success()
    );
    assert_eq!(
        mock.op("page.list")[0].json(),
        json!({"parent":id,"changed_since":since,"limit":7})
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
    for noun in ["request", "issue", "project", "page", "fact", "proposal"] {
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
        assert!(text.contains("--idempotency-key"));
    }
    let request = out(&bench.zack(&["request", "--help"], "").await);
    assert!(request.starts_with("zack request list|ask|handoff|claim|answer|deliver|stop|wait "));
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
async fn ops_names_all_and_explains_one() {
    let bench = Bench::new();
    let run = async |args: &[&str]| bench.zack(&[&["ops"], args].concat(), "").await;
    let names: Vec<_> = zack_proto::described().map(|op| op.name).collect();
    // Older texts say `--names`.
    for args in [&[][..], &["--names"]] {
        let output = run(args).await;
        assert!(output.status.success() && output.stderr.is_empty());
        assert_eq!(out(&output).lines().collect::<Vec<_>>(), names);
    }
    let destructive = out(&run(&["--kind", "destructive"]).await);
    assert_eq!(
        destructive.lines().collect::<Vec<_>>(),
        [
            "event.undo",
            "crm.merge",
            "request.stop",
            "key.revoke",
            "key.receive",
            "key.call",
            "screen.use",
        ]
    );
    let call = out(&run(&["--name", "key.call"]).await);
    assert!(call.contains("`zack keys call "), "{call}");
    let op = zack_proto::operation("issue.update").unwrap();
    for (args, output) in [
        (&["--name", "issue.update"][..], false),
        (&["--name", "issue.update", "--output"], true),
    ] {
        assert_eq!(
            out(&run(args).await),
            format!("{}\n", op.told(false, output))
        );
    }
    assert_eq!(run(&["--name", "nope"]).await.status.code(), Some(2));
    let mock = bench.mock(|_| ok(json!({"items":[]}))).await;
    bench.sign_in(&mock.origin, 900);
    assert!(run(&["--remote"]).await.status.success());
    assert_eq!(mock.to("/api/v1/ops?limit=100").len(), 1);
    let args = ["--remote", "--name", "issue.get", "--output"];
    assert!(run(&args).await.status.success());
    let asked = "/api/v1/ops?name=issue.get&output=true&limit=100";
    assert_eq!(mock.to(asked).len(), 1);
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

#[test]
fn a_handle_stays_with_the_directory_it_opened() {
    let home = Temp::new();
    let (out, outside, moved) = (
        home.0.join("out"),
        home.0.join("outside"),
        home.0.join("moved"),
    );
    fs::create_dir_all(out.join("a")).unwrap();
    fs::create_dir(&outside).unwrap();
    let root = Dir::open(&os::canonicalize(&out).unwrap()).unwrap();
    let nested = root.child("a").unwrap();
    // Whatever takes over the path.
    if stays_where_it_is(&out, &moved) {
        return;
    }
    fs::rename(&out, &moved).unwrap();
    symlink(&outside, &out).unwrap();
    door::own::write(&root, "late.md", b"late").unwrap();
    nested.child_or_new("new", 0o777).unwrap();
    door::own::write(&nested, "late.md", b"late").unwrap();
    assert!(moved.join("late.md").exists() && moved.join("a/late.md").exists());
    assert!(moved.join("a/new").is_dir());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    for name in ["../x", "/tmp/x", "a/x", "..", ".", ""] {
        assert!(door::own::write(&root, name, b"x").is_err(), "{name}");
        assert!(root.child_or_new(name, 0o777).is_err(), "{name}");
        assert!(door::own::remove(&root, name).is_err(), "{name}");
    }
    assert!(Dir::open(&out).is_err(), "a link is no root");
}

#[test]
fn export_roots_are_created_below_checked_directories_only() {
    let home = Temp::new();
    let refused = |out: &Path| Dir::export_root(out).err().unwrap().to_string();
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
        let out = top.join("deep/backup");
        for _ in 0..2 {
            assert_eq!(Dir::export_root(&out).unwrap().path(), out);
        }
        for dir in [&top, &top.join("deep"), &out] {
            let others = if cfg!(unix) { 0o022 } else { 0 };
            assert_eq!(mode(dir) & others, 0, "{}", dir.display());
        }
    }
    let back = inner.join("../inner/./back");
    let root = Dir::export_root(&back).unwrap();
    assert_eq!(root.path(), inner.join("back"));
    assert!(inner.join("back").is_dir());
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

fn silent_stream(call: &Call) -> Answer {
    match &*call.target {
        "/api/v1/stream" => Answer::Stream(String::new()),
        _ => refused(404, "not_found"),
    }
}

/// `register`, `state` and `unregister` are words of 0.1.0. A program that still says them must not
/// wait for the listener after an update.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_listener_answers_every_line_and_leaves_clean() {
    let bench = Bench::new();
    let mock = bench.mock(silent_stream).await;
    bench.sign_in(&mock.origin, 900);
    let (mut child, socket) = listener(&bench).await;
    #[cfg(unix)]
    assert_eq!(mode(&socket), 0o600);
    let session = Id::from_u128(50);
    for unknown in [
        json!({"type":"register","session_id":session,"hook_cmd":"/bin/true"}),
        json!({"type":"state","session_id":session,"state":"idle"}),
        json!({"type":"unregister","session_id":session}),
        json!({"type":"exec","cmd":"x"}),
    ] {
        let reply = daemon::ask(&socket, &unknown).await.unwrap();
        assert!(reply["error"].is_string(), "{reply}");
    }
    let second = bench.zack(&["daemon", "--foreground"], "").await;
    assert!(err(&second).contains("already running"));
    until("stream", || !mock.to("/api/v1/stream").is_empty()).await;
    assert_eq!(mock.to("/api/v1/stream")[0].headers["last-event-id"], "0");
    system::terminate(child.id().unwrap()).await;
    assert!(child.wait().await.unwrap().success());
    assert!(!socket.exists());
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_connection_ends_the_listener() {
    let bench = Bench::new();
    let mock = bench.mock(silent_stream).await;
    bench.sign_in(&mock.origin, 900);
    let (mut child, _) = listener(&bench).await;

    // Another sign-in brings a new connection.
    bench
        .store
        .update(PROFILE, |p| p.connection_id = Id::from_u128(4))
        .await
        .unwrap();
    // The starter sees the outdated listener, waits for its end and starts a new one.
    let status = daemon::start_detached(&bench.store, PROFILE, Path::new(BIN), None)
        .await
        .unwrap();
    assert_eq!(status["connection_id"], json!(Id::from_u128(4)));
    let ended = child.wait().await.unwrap();
    assert_eq!(ended.code(), Some(1), "the service manager restarts it");
    daemon::stop(&bench.store, PROFILE).await.unwrap();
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
            "Questions of Claude Code",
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
    let kept = [
        "PermissionRequest",
        "PreToolUse",
        "Stop",
        "UserPromptSubmit",
    ];
    assert_eq!(events, kept);
    // The one of version 1 went, and the new one came.
    let asks = &value["hooks"]["PermissionRequest"];
    assert_eq!(asks.as_array().unwrap().len(), 1, "{asks}");
    assert_eq!(asks[0]["hooks"][0]["command"], EXE);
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
    assert_eq!(reports.iter().filter(gone).count(), 8, "{reports:?}");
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
    // Where systemd of this person listens while it runs.
    home.write("run/systemd/private", "");
    let run = async |args: &[&str]| {
        let mut command = bench.command(args);
        command
            .env_clear()
            .env("HOME", &home.0)
            .env("ZACK_HOME", root)
            .env("XDG_RUNTIME_DIR", home.0.join("run"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.0.join("bin").display()),
            );
        out(&command.output().await.unwrap())
    };

    // It may still run when systemd refuses, so its unit stays and the report says so.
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
    let quiet = match Path::new(BIN).with_file_name("zack-app.exe").is_file() {
        true => r#"\zack-app.exe" --listener --profile"#.to_owned(),
        false => format!(r#"conhost.exe" --headless "{BIN}" --profile"#),
    };
    assert!(line.contains(&quiet), "{line}");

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
    // Codex does not hand this on, and then PowerShell needs up to 25 seconds for a module.
    agent.env_remove("PSModulePath");
    let output = system::in_a_job(agent.as_std_mut());
    assert!(output.status.success(), "{}", err(&output));
    let third = next(second).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(pid().await, Some(third), "it ended with the agent");

    // Windows refuses to start it, or starts something that brings no listener. Then the one that
    // the agent starts itself ends with it, and that is said, also by whoever finds it.
    let file = bench.store.root().join(format!("listener-{id}.txt"));
    let known = fs::read_to_string(&file).unwrap();
    let free = || bench.store.try_lock_daemon(&id).unwrap().is_some();
    let ensure = || daemon::ensure_running(&bench.store, &id, Path::new(BIN), &homes, false);
    let no_listener = "conhost.exe --headless cmd.exe /c exit 1";
    for useless in [r#""C:\none\zack.exe""#, no_listener] {
        os::end(os::parent(pid().await.unwrap()).unwrap(), true).await;
        until("the end", free).await;
        fs::write(&file, known.replace(&line, useless)).unwrap();
        let mut agent = bench.command(&["--profile", &id, "daemon"]);
        let output = system::in_a_job(agent.as_std_mut());
        assert!(!output.status.success(), "{useless}");
        assert!(out(&output).contains(r#""temporary":true"#), "{useless}");
        assert!(err(&output).contains("until you close"), "{}", err(&output));
        until("the end with the agent", free).await;
        fs::write(&file, &known).unwrap();
        let mut found = bench.command(&["--profile", &id, "daemon", "--foreground"]);
        let mut found = found.env("ZACK_TEMPORARY", "1").spawn().unwrap();
        listening(&socket).await;
        assert!(ensure().await.unwrap_err().starts_with("Answers reach"));
        found.kill().await.unwrap();
        // As zack doctor in a terminal afterwards.
        ensure().await.unwrap();
    }

    // Somebody made something else of the line, once also as another kind of value.
    let install =
        async || connect::install_listener(&bench.store, &id, Path::new(BIN), &homes).await;
    let end = || os::service::end_service(&bench.store, &id, &homes);
    let launcher = format!(r#"C:\my\launcher.exe {line}"#);
    for (kind, theirs) in [("REG_SZ", &launcher), ("REG_EXPAND_SZ", &line)] {
        system::set_at_login(&id, kind, theirs);
        assert!(install().await.unwrap_err().to_string().contains("Run key"));
        assert!(end().unwrap_err().contains("Run key"));
        assert_eq!(system::at_login(&id).as_ref(), Some(theirs), "{kind}");
    }
    // The line of a command in another place is ours, also without the file that knows it.
    let old = format!(
        r#""{}\System32\conhost.exe" --headless "C:\old\zack.exe" --profile{}"#,
        std::env::var("SYSTEMROOT").unwrap(),
        line.split_once("--profile").unwrap().1
    );
    system::set_at_login(&id, "REG_SZ", &old);
    install().await.unwrap();
    assert_eq!(system::at_login(&id).as_ref(), Some(&line));
    fs::remove_file(&file).unwrap();
    end().unwrap();
    assert_eq!(system::at_login(&id), None);
    end().unwrap();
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
    // One line for one program: the questions of Claude Code are a second file of the same one.
    assert_eq!(kinds[2..9], ["client"; 7]);
    // Every entry was started once, as its client does it.
    assert_eq!(kinds[9..], ["works", "done"]);
    let works = events[9]["text"].as_str().unwrap();
    assert!(
        works.contains("Claude Code") && works.contains("Codex"),
        "{works}"
    );
    assert!(events[0]["device_code"].is_string() && events[0]["link"].is_string());
    assert_eq!(events[2]["name"], "Claude Code");
    assert_eq!(events[2]["text"], "connected");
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
    // A list that the person made for the old tools hides the new ones. Only they change it.
    let codex = bench.home.0.join(".codex/config.toml");
    let before = fs::read_to_string(&codex).unwrap();
    let list = "enabled_tools = [\"zack_workspace\", \"zack_issue\"]";
    let table = "[mcp_servers.zack]\n";
    let with = |list: &str| before.replacen(table, &format!("{table}{list}\n"), 1);
    let url = mock.origin.as_str();
    for args in [&["doctor"][..], &["connect", "--url", url, "--no-daemon"]] {
        fs::write(&codex, with(list)).unwrap();
        let said = out(&bench.zack(args, "").await);
        let line = said.lines().find(|l| l.contains("Codex")).unwrap();
        for part in ["enabled_tools", "zack_read", "zack_write", "restart Codex"] {
            assert!(line.contains(part), "{said}");
        }
        assert_eq!(fs::read_to_string(&codex).unwrap(), with(list));
    }
    fs::write(&codex, with("enabled_tools = [\"zack_read\"]")).unwrap();
    let said = out(&bench.zack(&["doctor"], "").await);
    assert!(!said.contains("enabled_tools"), "{said}");
    assert!(!said.contains("Questions of"), "{said}");
    fs::write(&codex, &before).unwrap();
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

/// The app holds the input of the command open. When the app is gone, however it ended, nobody waits
/// for this sign-in any more.
#[tokio::test]
async fn a_sign_in_ends_with_the_app_that_asked_for_it() {
    let mock = Mock::start(None, |call| match &*call.target {
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => oauth(400, "authorization_pending"),
        _ => refused(404, "not_found"),
    })
    .await;
    let args = ["connect", "--url", &mock.origin, "--json", "--no-daemon"];
    let start = |bench: &Bench, held: bool| {
        let mut command = bench.command(&args);
        if held {
            command.env("ZACK_HELD", "1");
        }
        command.stdin(Stdio::piped()).spawn().unwrap()
    };
    let bench = Bench::new();
    let mut child = start(&bench, true);
    until("a question", || !mock.to("/oauth/token").is_empty()).await;
    assert!(child.try_wait().unwrap().is_none(), "it waits with the app");
    drop(child.stdin.take());
    let ended = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output()).await;
    let output = ended.expect("it ends with the app").unwrap();
    assert!(!output.status.success());
    assert!(out(&output).contains("has ended"), "{}", out(&output));

    // Anybody else may start it without an input.
    let bench = Bench::new();
    let mut child = start(&bench, false);
    drop(child.stdin.take());
    let asked = mock.to("/oauth/token").len();
    until("two more questions", || {
        mock.to("/oauth/token").len() > asked + 1
    })
    .await;
    assert!(child.try_wait().unwrap().is_none());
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
    /// How the issue stands that the runner has at work. Without it the server cannot say.
    #[cfg_attr(windows, allow(dead_code))]
    known: Arc<Mutex<Value>>,
    /// The sessions that the server has as open, if it has a place for what they do.
    live: Arc<Mutex<Option<Vec<Id>>>>,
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
        let known: Arc<Mutex<Value>> = Default::default();
        let stands = known.clone();
        let live: Arc<Mutex<Option<Vec<Id>>>> = Default::default();
        let open = live.clone();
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
                    "/api/v1/now" => match &*open.lock().unwrap() {
                        Some(ids) => Answer::Json(200, json!({"known":ids})),
                        None => refused(404, "not_found"),
                    },
                    "/api/v1/runner/stop" if stands.lock().unwrap()["down"] != "/stop" => {
                        ok(json!({"on":false}))
                    }
                    "/api/v1/runner/account" if stands.lock().unwrap()["paused"].is_object() => {
                        // The card is there from now on, and no second time.
                        if let Some(id) = input()["ask"].as_str() {
                            let new = || ("pending".into(), String::new());
                            shared.lock().unwrap().entry(id.into()).or_insert_with(new);
                        }
                        Answer::Json(200, stands.lock().unwrap()["paused"].clone())
                    }
                    "/api/v1/runner/account" => refused(404, "not_found"),
                    at if at.starts_with("/api/v1/runner") => match &*stands.lock().unwrap() {
                        Value::Null => refused(503, "unavailable"),
                        // All that this server says, and what it does not take at the moment.
                        all if all["down"].as_str().is_some_and(|down| at.contains(down)) => {
                            refused(503, "unavailable")
                        }
                        // It takes the call and never says anything.
                        all if all["hangs"].as_str().is_some_and(|name| at.contains(name)) => {
                            Answer::Stream(String::new())
                        }
                        all if all["old"] == true && at.contains("held") => {
                            refused(400, "invalid_input")
                        }
                        all if all["issues"].is_array() => Answer::Json(200, all.clone()),
                        known => Answer::Json(200, json!({"on":true,"issues":[],"known":known})),
                    },
                    "/api/v1/op/issue.transition" | "/api/v1/op/issue.comment"
                        if stands.lock().unwrap()["issues"].is_array() =>
                    {
                        let mut all = stands.lock().unwrap();
                        if call.target.ends_with("transition") {
                            (all["known"], all["issues"]) = (all["then"].take(), json!([]));
                            if all["known"].get("claim").is_some() {
                                all["known"]["claim"] = json!(call.headers["idempotency-key"]);
                            }
                        }
                        ok(json!({"id":Id::from_u128(50)}))
                    }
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
            known,
            live,
        }
    }
    /// The runner started this session, and its first client has ended. Returns its file.
    #[cfg(unix)]
    fn runs(&self, seat: &seat::Seat) -> PathBuf {
        let run = json!({"profile":PROFILE,"issue":Id::from_u128(50),"number":50,"repo":"/till",
            "seat":seat,"prepared":true,"client":"999999999 1"});
        let file = self.bench.store.root().join("runner/run.json");
        system::private_folder(file.parent().unwrap());
        fs::write(&file, run.to_string()).unwrap();
        chmod(&file, 0o600);
        file
    }
    /// Its client. Whoever started it waits for it. Until then its group is still there.
    #[cfg(unix)]
    fn at_work(&self, file: &Path) -> tokio::task::JoinHandle<()> {
        let mut client = tokio::process::Command::new("/bin/sleep");
        let client = client.arg("300").process_group(0).kill_on_drop(true);
        let mut client = client.spawn().unwrap();
        let born = seat::born(client.id().unwrap()).unwrap();
        let run = fs::read_to_string(file).unwrap();
        fs::write(file, run.replace("999999999 1", &born)).unwrap();
        tokio::spawn(async move { drop(client.wait().await) })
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
            t3: None,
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
        Self::open_as(desk, socket, &desk.seat(session)).await
    }
    async fn open_as(desk: &Desk, socket: &Path, seat: &seat::Seat) -> Self {
        let (pid, id) = (std::process::id(), seat.session.parse().unwrap());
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
        let open = json!({"seat":seat,"state":"idle","new":true});
        window.say(&json!({"type":"attach","open":[open]})).await;
        window
    }
    async fn say(&mut self, line: &Value) {
        let line = format!("{line}\n");
        self.write.write_all(line.as_bytes()).await.unwrap();
    }
    /// The word that the listener knows the window.
    #[cfg(unix)]
    async fn welcomed(&mut self) {
        let line = tokio::time::timeout(Duration::from_secs(25), self.read.next_line()).await;
        let line = line.expect("a word for the window").unwrap().unwrap();
        assert!(line.contains("\"welcomed\""), "{line}");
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

/// The person of an agent sees what it does right now, and nothing else leaves this computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_hears_what_an_open_session_does_and_no_more() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let seat = desk.seat(1);
    let id = seat.id();
    *desk.live.lock().unwrap() = Some(vec![id]);
    let (mut child, socket) = listener(&desk.bench).await;
    let window = Window::open(&desk, &socket, 1).await;
    let calls = |name: &str, input: Value| {
        let call = json!({"type":"tool_use","name":name,"input":input});
        let line =
            json!({"type":"assistant","timestamp":chrono::Utc::now(),"message":{"content":[call]}});
        let record = format!("claude/projects/p/{}.jsonl", seat.session);
        let file = fs::OpenOptions::new()
            .append(true)
            .open(desk.bench.home.0.join(record));
        writeln!(file.unwrap(), "{line}").unwrap();
    };
    let says = |verb: &str, object: &str| {
        let last = desk.mock.to("/api/v1/now").pop();
        let said = last.map(|call| call.json()["sessions"][0].clone());
        said.is_some_and(|s| s["doing"] == json!({"verb":verb,"object":object}))
    };
    let on = |issue: Value| {
        let last = desk.mock.op("session.beat").pop();
        last.is_some_and(|beat| beat.json()["issue"] == issue)
    };
    // What a session does with an issue goes through these two, from every kind of client.
    let asks = desk.asks();
    let does = async |op: &str, issue: Id, input: Value| {
        let mut input = input;
        input["id"] = json!(issue);
        let noted = asks.sending(Some(seat.clone()), &[(op, &input)]);
        let reply = json!({"id":issue});
        let nobody = std::future::ready(None);
        asks.after(noted, false, &[(op, &input, &reply)], nobody)
            .await;
    };
    let (issue, other) = (Id::from_u128(50), Id::from_u128(51));
    let secret = "Bearer hunter2";
    calls(
        "Bash",
        json!({"command":format!("curl -H 'Authorization: {secret}' https://till.example")}),
    );
    does("issue.transition", issue, json!({"status":"in_progress"})).await;
    until("the program", || says("run", "curl") && on(json!(issue))).await;
    calls(
        "Edit",
        json!({"file_path":seat.dir.join("src/auth.rs"),"new_string":secret}),
    );
    does("issue.comment", other, json!({"body":"Look here"})).await;
    until("the file", || says("edit", "src/auth.rs")).await;
    assert!(on(json!(issue)), "a comment moves nobody");
    let beats = desk.mock.op("session.beat").len();
    does("issue.transition", issue, json!({"status":"in_review"})).await;
    until("the end of the work", || on(Value::Null)).await;
    // The server lost sight of it, so it hears everything again.
    desk.live.lock().unwrap().as_mut().unwrap().clear();
    until("a whole beat", || {
        desk.mock.op("session.beat").len() > beats + 1
    })
    .await;
    child.kill().await.unwrap();
    window.close();
    for call in desk.mock.to("/api/v1/now") {
        let said = call.json();
        let text = said.to_string();
        for private in ["hunter2", "Authorization", "till.example", "Hello"] {
            assert!(!text.contains(private), "{text}");
        }
        let keys = |value: &Value| {
            value
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&said), ["sessions"]);
        assert_eq!(keys(&said["sessions"][0]), ["ago", "doing", "session"]);
        assert_eq!(said["sessions"][0]["session"], json!(id));
    }
}
/// A server from before this has no such place. It is asked once, and hears the beats as ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_server_hears_only_that_a_session_is_there() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (mut child, socket) = listener(&desk.bench).await;
    let mut window = Window::open(&desk, &socket, 1).await;
    let states = || -> Vec<Value> {
        let beats = desk.mock.op("session.beat");
        beats.iter().map(|b| b.json()["state"].clone()).collect()
    };
    until("the first beat", || states() == ["idle"]).await;
    let open = json!({"seat":desk.seat(1),"state":"working"});
    window.say(&json!({"type":"attach","open":[open]})).await;
    until("the second beat", || states() == ["idle", "working"]).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    child.kill().await.unwrap();
    window.close();
    assert_eq!(states().len(), 2, "nothing changed");
    assert_eq!(desk.mock.to("/api/v1/now").len(), 1);
}

/// How an issue stands that this computer has at work in the folder `/till`.
#[cfg(unix)]
fn at_work(mine: bool) -> Value {
    json!({"status":"in_progress","folder":"/till","mine":mine,"changed":false,"asked":true})
}
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_wakes_the_runners_session_only_while_the_issue_is_here() {
    // Nobody can say whose it is, another computer has it, another folder is allowed now, or it is here.
    let mut moved = at_work(true);
    moved["folder"] = json!("/other");
    for (known, wakes) in [
        (Value::Null, false),
        (at_work(false), false),
        (moved, false),
        (at_work(true), true),
    ] {
        let desk = Desk::new(CLAUDE_LINE).await;
        *desk.known.lock().unwrap() = known.clone();
        desk.runs(&desk.seat(1));
        let request = desk.answered(101, true, desk.seat(1));
        let (mut child, _) = listener(&desk.bench).await;
        if wakes {
            until("the receipt", || desk.told(&request, "resumed")).await;
            // What it starts can be found again, by one mark for all its turns.
            let env = fs::read_to_string(desk.bench.home.0.join("env")).unwrap();
            let mark = format!("ZACK_RUN={}", Id::from_u128(1));
            assert!(env.lines().any(|l| l == mark), "{env}");
        } else {
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
        child.kill().await.unwrap();
        assert_eq!(desk.starts().len(), usize::from(wakes), "{known}");
    }
}

/// Nobody else clears the place that all profiles of this computer share.
/// A stop finds the work by the number of its session, so each of these tests has `own` one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_without_a_listener_leaves_no_work_behind() {
    let own = Id::new_v4().as_u128();
    let desk = Desk::new(CLAUDE_LINE).await;
    let mut known = at_work(true);
    known["folder"] = Value::Null;
    *desk.known.lock().unwrap() = known;
    let file = desk.runs(&desk.seat(own));
    assert_eq!(Runner::stop(&desk.bench.store).await.unwrap(), "Stopped.");
    assert!(!file.exists());
    let cards = desk.mock.op("request.ask");
    assert_eq!(cards.len(), 1);
    let said = cards[0].json()["question"].to_string();
    assert!(said.contains("Z-50: It was stopped."), "{said}");
}

/// The other one is at work. Nobody reads "Stopped." while its agent goes on or its server says On.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_for_every_profile_of_the_computer() {
    let own = Id::new_v4().as_u128();
    const OTHER: &str = "other-0a1b2c3d";
    for reachable in [true, false] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let mut known = at_work(true);
        known["folder"] = Value::Null;
        *desk.known.lock().unwrap() = known;
        let mut other = desk.bench.store.load(PROFILE).unwrap();
        other.profile_id = OTHER.into();
        other.access_token = "at-other".into();
        if !reachable {
            other.origin = "http://127.0.0.1:9".into();
        }
        desk.bench.store.save(&other).unwrap();
        let file = desk.runs(&desk.seat(own));
        let client = desk.at_work(&file);

        let stop = ["--profile", OTHER, "runner", "stop"];
        let stop = desk.bench.zack(&stop, "").await;
        let said = out(&stop);
        if reachable {
            assert_eq!(said, "Stopped.\n", "{}", err(&stop));
        } else {
            let left = format!("The server of {OTHER} does not know it yet");
            assert!(
                said.starts_with("Stopped here.") && said.contains(&left),
                "{said}"
            );
            assert!(!said.contains(PROFILE), "{said}");
        }
        let ended = tokio::time::timeout(Duration::from_secs(5), client).await;
        assert!(ended.is_ok(), "the agent of the other profile goes on");
        let told = desk.mock.to("/api/v1/runner/stop");
        assert_eq!(told.len(), 1 + usize::from(reachable));
        assert!(!file.exists());
        assert_eq!(desk.mock.op("request.ask").len(), 1);
    }
}

/// Not every one of them carries the mark, or shows it. Then it goes with its group.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_what_every_turn_left_in_its_group() {
    let own = Id::new_v4().as_u128();
    let desk = Desk::new(CLAUDE_LINE).await;
    *desk.known.lock().unwrap() = at_work(true);
    desk.runs(&desk.seat(own));
    let left = desk.bench.home.write("leaves", "");
    let (mut child, _) = listener(&desk.bench).await;
    for n in [101, 102] {
        let request = desk.answered(n, true, desk.seat(own));
        desk.signal(&request);
        until("the receipt", || desk.told(&request, "resumed")).await;
    }
    child.kill().await.unwrap();
    let left = fs::read_to_string(left).unwrap();
    let left: Vec<u32> = left.lines().map(|pid| pid.parse().unwrap()).collect();
    assert_eq!(left.len(), 4);
    assert!(left.iter().all(|pid| seat::born(*pid).is_some()));
    assert_eq!(Runner::stop(&desk.bench.store).await.unwrap(), "Stopped.");
    assert!(
        left.iter().all(|pid| seat::born(*pid).is_none()),
        "{left:?}"
    );
}

/// Nobody could stop it after that: its number and its sign-in are gone.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_ends_an_agent_that_started_by_itself() {
    let own = Id::new_v4().as_u128();
    let desk = Desk::new(CLAUDE_LINE).await;
    let file = desk.runs(&desk.seat(own));
    let client = desk.at_work(&file);
    let output = desk.bench.zack(&["disconnect"], "").await;
    assert!(output.status.success(), "{}", err(&output));
    let ended = tokio::time::timeout(Duration::from_secs(5), client).await;
    assert!(ended.is_ok(), "it goes on without a sign-in");
    assert!(!file.exists());
    let cards = desk.mock.op("request.ask");
    assert_eq!(cards.len(), 1);
    let said = cards[0].json()["question"].to_string();
    assert!(said.contains("Z-50: It was stopped."), "{said}");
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
/// there all the same.
#[tokio::test]
async fn a_session_starts_with_its_own_answers_only() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (asks, client) = (desk.asks(), desk.bench.client());
    let mine = desk.answered(511, true, desk.seat(1));
    let open = desk.answered(512, true, desk.seat(1));
    let pending = ("pending".into(), String::new());
    desk.states.lock().unwrap().insert(open.clone(), pending);
    let line = |id: &str| format!("ANSWERED request {id} answered \"A -> B?\"");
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
    assert_eq!(first[0], format!("ANSWERED request {mine} answered"));
    let second = told(2).await;
    assert!(others.iter().all(|id| has(&second, id) == 1) && has(&second, &mine) == 0);
    for lines in [first, second, told(3).await] {
        assert!(lines.contains(&line(&strange)), "{lines:?}");
    }
    // Without a session nobody can say that it asked.
    let mut brief = json!({"lines":[line(&mine)]});
    asks.own_lines(&client, None, &mut brief).await;
    assert_eq!(brief["lines"][0], line(&mine));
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
    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"zack_read",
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
    let mut list = tool(id, "zack_read", input);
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

/// A thread of T3 Code, and the folder in which the stand-in for its command keeps everything.
#[cfg(unix)]
fn threaded(desk: &Desk, session: u128) -> (seat::Seat, PathBuf) {
    system::t3(&desk.bench.home.0);
    let home = desk.bench.home.0.join(".t3");
    let runs = json!({"origin":"http://127.0.0.1:1"}).to_string();
    let runs = desk
        .bench
        .home
        .write(".t3/userdata/server-runtime.json", &runs);
    assert!(runs.starts_with(&home));
    let thread = json!({"id":"thread:a%3Ab","home":home});
    let seat = seat::Seat {
        hosted: true,
        t3: Some(serde_json::from_value(thread).unwrap()),
        ..desk.seat(session)
    };
    (seat, home)
}
#[cfg(unix)]
fn thread(home: &Path, asks: u32, archived: bool, said: &[&str]) {
    let said: Vec<Value> = said
        .iter()
        .map(|text| json!({"role":"user","text":text}))
        .collect();
    let shown = json!({"thread":{"pendingRequestCount":asks,"archived":archived},"messages":said});
    let half = home.join("half");
    fs::write(&half, shown.to_string()).unwrap();
    fs::rename(half, home.join("thread")).unwrap();
}
#[cfg(unix)]
fn sent(home: &Path) -> Vec<String> {
    let text = fs::read_to_string(home.join("sent")).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_is_the_next_message_of_the_thread_that_asked() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (seat, home) = threaded(&desk, 1);
    thread(&home, 0, false, &[]);
    let one = desk.answered(701, true, seat.clone());
    // The client of the thread started a new session since. The thread is the same.
    let other = seat::Seat {
        session: Id::from_u128(2).to_string(),
        ..seat
    };
    let two = desk.answered(702, true, other);
    let (mut child, _) = listener(&desk.bench).await;
    until("receipts", || {
        [&one, &two].iter().all(|r| desk.told(r, "delivered"))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    child.kill().await.unwrap();
    let sent = sent(&home);
    assert_eq!(sent.len(), 2, "each once: {sent:?}");
    for id in [&one, &two] {
        assert!(
            sent.iter()
                .any(|text| text.starts_with("Zack: request ") && text.contains(id.as_str()))
        );
    }
    // Nothing of the answer, and no client of its own beside T3 Code.
    assert!(!sent.concat().contains("Yes") && desk.starts().is_empty());
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert!(
        calls.contains("thread send --json -- thread:a%3Ab -"),
        "{calls}"
    );
}
/// The next message would answer what the thread asks its person. And T3 Code can be off.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_that_cannot_take_it_now_gets_it_later() {
    for (n, asks) in [(711, true), (712, false)] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let (seat, home) = threaded(&desk, 1);
        if asks {
            thread(&home, 1, false, &[]);
        }
        let request = desk.answered(n, true, seat);
        let (mut child, _) = listener(&desk.bench).await;
        let calls = || fs::read_to_string(home.join("calls")).unwrap_or_default();
        until("a look", || calls().contains("show")).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(sent(&home).is_empty() && !desk.told(&request, "open_session"));
        assert!(calls().lines().count() <= 2, "it is not asked all the time");
        thread(&home, 0, false, &[]);
        until("the message", || desk.told(&request, "delivered")).await;
        child.kill().await.unwrap();
        assert_eq!(sent(&home).len(), 1);
    }
}
/// The person put it away, or nobody finds the command of T3 Code.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_out_of_reach_is_a_card() {
    for (n, archived) in [(721, true), (722, false)] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let (seat, home) = threaded(&desk, 1);
        thread(&home, 0, archived, &[]);
        if !archived {
            fs::remove_file(desk.bench.home.0.join("bin/t3")).unwrap();
        }
        let request = desk.answered(n, true, seat);
        let (mut child, _) = listener(&desk.bench).await;
        until("the card", || desk.told(&request, "open_session")).await;
        child.kill().await.unwrap();
        assert!(sent(&home).is_empty() && desk.starts().is_empty());
    }
}
/// What a listener wrote down before it told T3 Code something, and then it was stopped.
#[cfg(unix)]
fn interrupted(desk: &Desk, seat: &seat::Seat, requests: &[&str], text: &str, ago: i64) {
    let at: zack_proto::Time = std::time::SystemTime::now().into();
    let wake = json!({"id":Id::new_v4(),"requests":requests,"text":text,"route":"thread",
        "at":at - chrono::Duration::seconds(ago),"sent":false,"tries":1});
    let note = json!({"version":1,"seat":seat,"wake":wake}).to_string();
    let wakes = desk.bench.store.dir(PROFILE).unwrap().join("wakes");
    fs::create_dir_all(&wakes).unwrap();
    chmod(&wakes, 0o700);
    let file = wakes.join(format!("{}.json", seat.id()));
    fs::write(&file, note).unwrap();
    chmod(&file, 0o600);
}
/// The command ended in the middle, or the listener did after it. What the thread shows decides. A
/// thread that does not show it may show it later, so a person looks, and nothing is said twice.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_may_have_arrived_is_not_sent_again() {
    // The command fails although T3 Code took the message.
    for shows in [true, false] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let (seat, home) = threaded(&desk, 1);
        fs::write(home.join("torn"), "").unwrap();
        thread(&home, 0, false, &["Zack?"]);
        let request = desk.answered(731, true, seat);
        let (mut child, _) = listener(&desk.bench).await;
        until("the message", || !sent(&home).is_empty()).await;
        if shows {
            thread(&home, 0, false, &["Zack?", &sent(&home)[0]]);
        }
        let state = if shows { "delivered" } else { "open_session" };
        until("the end", || desk.told(&request, state)).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        child.kill().await.unwrap();
        assert_eq!(sent(&home).len(), 1);
        assert!(shows || !desk.told(&request, "delivered"));
    }
    // T3 Code had it, and fifty newer ones came. Or it shows it a little later.
    for late in [false, true] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let (seat, home) = threaded(&desk, 1);
        let request = desk.answered(732, true, seat.clone());
        let text = "Zack: one request changed. (Delivery 0a1b2c3d4e5f)";
        interrupted(&desk, &seat, &[&request], text, if late { 0 } else { 600 });
        thread(&home, 0, false, &["later"; 50]);
        let (mut child, _) = listener(&desk.bench).await;
        if late {
            let calls = || fs::read_to_string(home.join("calls")).unwrap_or_default();
            until("two looks", || calls().lines().count() >= 2).await;
            thread(&home, 0, false, &["later", text]);
            until("the proof", || desk.told(&request, "delivered")).await;
        } else {
            until("the card", || desk.told(&request, "open_session")).await;
            let beats = desk.mock.op("session.beat").into_iter().map(|b| b.json());
            let why = |b: Value| b["receipts"][0]["why"] == "unclear";
            assert!(beats.into_iter().any(why));
        }
        child.kill().await.unwrap();
        // Also not after one more start, and not when the person opens the thread, which shows it
        // by now.
        let (mut child, socket) = listener(&desk.bench).await;
        thread(&home, 0, false, &["later", text]);
        let mut window = Window::open_as(&desk, &socket, &seat).await;
        window.welcomed().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        child.kill().await.unwrap();
        assert!(sent(&home).is_empty() && desk.starts().is_empty());
    }
}
/// Six answers at once, and later six others: the words are the same, and so is the thread.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_earlier_delivery_proves_nothing_about_a_later_one() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (seat, home) = threaded(&desk, 1);
    thread(&home, 0, false, &[]);
    let six = |from: u128| -> Vec<String> {
        let all = from..from + 6;
        all.map(|n| desk.answered(n, true, seat.clone())).collect()
    };
    let first = six(741);
    let (mut child, _) = listener(&desk.bench).await;
    until("receipts", || {
        first.iter().all(|r| desk.told(r, "delivered"))
    })
    .await;
    child.kill().await.unwrap();
    let said = sent(&home);
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("Zack: 6 requests changed."), "{said:?}");
    first
        .iter()
        .for_each(|r| desk.asks().done(r.parse().unwrap()));

    // The command takes the message and fails, and the thread shows only the first one.
    fs::write(home.join("torn"), "").unwrap();
    thread(&home, 0, false, &[&said[0]]);
    let second = six(751);
    let (mut child, _) = listener(&desk.bench).await;
    until("the second message", || sent(&home).len() == 2).await;
    let now = sent(&home);
    assert!(
        now[1].starts_with("Zack: 6 requests changed.") && now[1] != now[0],
        "{now:?}"
    );
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(second.iter().all(|r| !desk.told(r, "delivered")));
    // Now it does.
    thread(&home, 0, false, &[&now[0], &now[1]]);
    until("receipts", || {
        second.iter().all(|r| desk.told(r, "delivered"))
    })
    .await;
    child.kill().await.unwrap();
    assert_eq!(sent(&home).len(), 2);
}
/// Five threads whose T3 Code does not answer, and one with an answer. Nobody waits for the others.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn threads_that_do_not_answer_hold_up_no_other_session() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (seat, home) = threaded(&desk, 1);
    thread(&home, 0, false, &[]);
    let stuck = desk.bench.home.0.join("stuck");
    fs::create_dir_all(stuck.join("userdata")).unwrap();
    let runs = "userdata/server-runtime.json";
    fs::copy(home.join(runs), stuck.join(runs)).unwrap();
    // It does not come back before its time is up.
    fs::write(stuck.join("hangs"), "").unwrap();
    // The sessions stand in the order of their ids.
    for n in 1..=5 {
        let place = json!({"id":format!("stuck-{n}"),"home":stuck});
        let place = Some(serde_json::from_value(place).unwrap());
        let session = desk.seat(n).session;
        let seat = seat::Seat {
            session,
            t3: place,
            ..seat.clone()
        };
        desk.answered(760 + n, true, seat);
    }
    let session = desk.seat(9).session;
    let healthy = desk.answered(769, true, seat::Seat { session, ..seat });
    // And one that has nothing to do with T3 Code.
    let plain = desk.answered(768, true, desk.seat(8));
    let began = std::time::Instant::now();
    let (mut child, _) = listener(&desk.bench).await;
    until("the others", || {
        desk.told(&healthy, "delivered") && desk.told(&plain, "resumed")
    })
    .await;
    // One look at a thread can take thirty seconds.
    assert!(
        began.elapsed() < Duration::from_secs(25),
        "{:?}",
        began.elapsed()
    );
    let calls = fs::read_to_string(stuck.join("calls")).unwrap();
    assert_eq!(
        calls.lines().count(),
        5,
        "they were asked beside each other"
    );
    child.kill().await.unwrap();
}
/// Two sessions of one thread. Their messages come one after the other, also when one takes long.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_thread_gets_one_message_at_a_time() {
    let desk = Desk::new(CLAUDE_LINE).await;
    let (seat, home) = threaded(&desk, 1);
    thread(&home, 0, false, &[]);
    fs::write(home.join("slow"), "").unwrap();
    let one = desk.answered(771, true, seat.clone());
    let session = desk.seat(2).session;
    let two = desk.answered(772, true, seat::Seat { session, ..seat });
    let (mut child, _) = listener(&desk.bench).await;
    until("both", || {
        [&one, &two].iter().all(|r| desk.told(r, "delivered"))
    })
    .await;
    child.kill().await.unwrap();
    assert_eq!(sent(&home).len(), 2);
    let order = fs::read_to_string(home.join("order")).unwrap();
    assert_eq!(order, "begin\nend\nbegin\nend\n");
}
/// Codex runs under T3 Code, and its agent asks with the command in a shell. When the answer comes,
/// that Codex is gone. The question remembers the thread by itself.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_from_a_shell_of_codex_remembers_its_thread() {
    let session = Id::from_u128(77).to_string();
    // The one that asks, and whether T3 Code runs it. A second Codex in the shell is not the thread.
    for (n, inner) in [(781, false), (782, true)] {
        let desk = Desk::new(CLAUDE_LINE).await;
        let (_, home) = threaded(&desk, 1);
        thread(&home, 0, false, &[]);
        let request = Id::from_u128(n).to_string();
        let pending = ("pending".into(), String::new());
        desk.states.lock().unwrap().insert(request.clone(), pending);
        // Each of them runs its last argument as a command and waits for it.
        let codex = desk.bench.home.0.join("bin/codex");
        script::program(
            &codex,
            "#!/bin/sh\nfor last; do :; done\nsh -c \"$last\"\nexit 0\n",
        );
        let input = json!({"id":request,"question":"Which one?","options":["Yes","No"]});
        let asks = desk.bench.home.write("ask.sh", &format!(
            "env -u T3CODE_THREAD_ID CODEX_THREAD_ID={session} '{BIN}' op request.ask <<'E'\n{input}\nE\n"
        ));
        let line = format!("sh '{}'", asks.display());
        let line = match inner {
            true => format!("'{}' exec \"{line}\"", codex.display()),
            false => line,
        };
        let mut client = desk.bench.command(&[]);
        let mut ours = tokio::process::Command::new(&codex);
        for (name, value) in client.as_std_mut().get_envs() {
            match value {
                Some(value) => ours.env(name, value),
                None => ours.env_remove(name),
            };
        }
        ours.env("T3CODE_THREAD_ID", "thread:c")
            .env("T3CODE_HOME", &home);
        let output = ours.args(["app-server", &line]).output().await.unwrap();
        assert!(output.status.success(), "{}{}", out(&output), err(&output));
        let asked = desk.asks().get(request.parse().unwrap()).unwrap();
        let asked = asked.unwrap_or_else(|| panic!("{}{}", out(&output), err(&output)));
        assert_eq!(asked.seat.session, session);
        assert_eq!(asked.seat.hosted, !inner);
        let thread = asked.seat.t3.map(|t| (t.id, t.home));
        assert_eq!(thread, (!inner).then(|| ("thread:c".into(), home.clone())));
        if inner {
            continue;
        }
        let answer = ("answered".into(), "Yes".into());
        desk.states.lock().unwrap().insert(request.clone(), answer);
        desk.signal(&request);
        let (mut child, _) = listener(&desk.bench).await;
        until("the message", || desk.told(&request, "delivered")).await;
        child.kill().await.unwrap();
        assert_eq!(sent(&home).len(), 1);
        let calls = fs::read_to_string(home.join("calls")).unwrap();
        assert!(
            calls.contains("thread send --json -- thread:c -"),
            "{calls}"
        );
    }
}
/// A person takes messages of an older thread into the wiki. Only the chosen ones leave the computer,
/// after a yes, without what looks like a secret, and as a suggestion of a private page.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_chosen_messages_of_a_thread_become_a_private_suggestion() {
    let bench = Bench::new();
    let project = Id::from_u128(5);
    let mock = bench.mock(move |call| match &*call.target {
        "/api/v1/op/project.list" => {
            ok(json!({"items":[{"id":project,"slug":"zck"}],"cursor":null}))
        }
        "/api/v1/op/page.save" => ok(json!({"type":"proposal"})),
        _ => refused(404, "not_found"),
    });
    let mock = mock.await;
    let client = bench.sign_in(&mock.origin, 900);
    system::t3(&bench.home.0);
    let home = bench.home.0.join(".t3");
    let runs = json!({"origin":"http://127.0.0.1:1"}).to_string();
    bench.home.write(".t3/userdata/server-runtime.json", &runs);
    let threads = json!([
        {"threadId":"thread:new","title":"Today","updatedAt":"2026-12-28T10:00:00.000Z"},
        {"threadId":"thread:old","title":"How we ship\u{1b}[2J","updatedAt":"2026-05-02T10:00:00.000Z"},
        {"threadId":"-x","title":"How","updatedAt":"2026-05-02T10:00:00.000Z"}]);
    fs::write(home.join("threads"), threads.to_string()).unwrap();
    let key = format!("ghp_{}", "aB3".repeat(12));
    let shown = json!({"thread":{},"messages":[
        {"role":"user","createdBy":"user","text":"keep me out"},
        {"role":"user","createdBy":"user","text":"We ship on Friday."},
        {"role":"system","createdBy":"system","text":"noise"},
        {"role":"assistant","createdBy":"agent","text":format!("Noted: {key}\n```\nopen")},
        {"role":"user","createdBy":"agent","text":"from elsewhere"}]});
    fs::write(home.join("thread"), shown.to_string()).unwrap();
    let programs = bench.home.0.join("bin");
    let choose = async |typed: &str| {
        let mut said = vec![];
        let mut typed = typed.as_bytes();
        let done = zack_cli::keep::choose(
            &client,
            "zck",
            home.clone(),
            Some(programs.as_path()),
            &bench.home.0,
            &mut typed,
            &mut said,
        );
        (done.await.unwrap(), String::from_utf8(said).unwrap())
    };
    // Whoever stops anywhere sent nothing.
    for typed in [
        "",
        "1\n",
        "how\n1\n",
        "how\n1\n2-3\n",
        "how\n1\n2-3\n\n",
        "how\n1\n2-3\n\nno\n",
    ] {
        let (done, _) = choose(typed).await;
        assert_eq!(done, "Nothing was sent.", "{typed:?}");
    }
    assert!(mock.op("page.save").is_empty());
    fs::remove_file(home.join("calls")).unwrap();

    let (done, said) = choose("how\n1\n9\n2-3\n\nyes\n").await;
    assert!(done.contains("waits for you"), "{done}");
    assert!(said.contains("Numbers from 1 to 4") && said.contains("looked like a secret"));
    assert!(!said.contains('\u{1b}') && !said.contains(&key), "{said}");
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert!(calls.contains("-- thread:old") && !calls.contains("thread:new"));
    let saved = mock.op("page.save");
    assert_eq!(saved.len(), 1);
    let saved: Value = serde_json::from_slice(&saved[0].body).unwrap();
    let input: zack_proto::PageSaveInput = serde_json::from_value(saved).unwrap();
    assert_eq!(input.scope, zack_proto::Scope::Private);
    assert_eq!(input.project, Some(project));
    assert!(input.title.starts_with("How we ship"));
    let source = input.markdown.lines().next().unwrap();
    assert!(
        source.contains("How we ship") && source.contains("2 of 4 messages"),
        "{source}"
    );
    let body = &input.markdown;
    assert!(
        body.contains("**You**\n\nWe ship on Friday.") && body.contains("**Agent**\n\nNoted: ")
    );
    for other in ["keep me out", "noise", "elsewhere", &key] {
        assert!(!body.contains(other), "{body}");
    }
    let proof = input.evidence.unwrap();
    assert_eq!(proof.source_ref.to_string(), format!("project:{project}"));

    // An agent, or a program, does not get this far.
    let output = bench
        .zack(&["keep", "--project", "zck"], "how\n1\n1\n\nyes\n")
        .await;
    assert!(!output.status.success() && err(&output).contains("Only a person"));
    assert_eq!(mock.op("page.save").len(), 1);
}

#[tokio::test]
async fn page_save_says_whether_it_changed_the_page_in_the_cli_and_stdio() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| {
            if call.json()["slug"] == "draft" {
                Answer::Json(
                    202,
                    json!({"data":{"kind":"proposal", "recipient":Id::from_u128(9)}, "seq":"8"}),
                )
            } else {
                ok(json!({"type":"page","value":{"markdown":"a".repeat(9000)}}))
            }
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    for (slug, outcome) in [("draft", "suggested"), ("guide", "saved")] {
        let input = json!({"id":Id::new_v4(), "expected":"0", "slug":slug, "title":slug,
            "markdown":"Text", "purpose":"knowledge", "scope":"workspace"});
        let output = bench.zack(&["op", "page.save"], &input.to_string()).await;
        assert!(output.status.success(), "{}", err(&output));
        let body: Value = serde_json::from_str(&out(&output)).unwrap();
        assert_eq!(body["page_save"], outcome);
        let save = tool(1, "zack_write", json!({"op":"page.save","input":input}));
        let lines = rpc(&bench, &["mcp"], &[save]).await;
        let (text, failed) = result(&lines, 1);
        assert!(!failed, "{text}");
        let shown: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(shown["page_save"], outcome);
        assert_eq!(shown["file"].is_string(), outcome == "saved");
    }
}
