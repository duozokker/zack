//! The real `zack-server` process over TCP, as the runtime role under row security,
//! driven by the real `zack` binary and the sync client of `zack-app`.
//! Needs `DATABASE_URL`. Every test owns a workspace, a server and a home directory.
#[path = "../../zack-cli/tests/common/script.rs"]
mod script;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{TimeDelta, Utc};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::{Method, header::CONTENT_TYPE};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{Barrier, OnceCell},
    task::JoinSet,
};
use zack_proto::{BASE_SKILL_MD, Id, proof};
use zack_server::keys;

const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json";
const CANARY: &str = "CANARY_E2E_LIVE_99281";
const OWNER: &str = "mara@example.test";
/// The briefing has to fit an agent's context.
const BRIEF_LIMIT: usize = 1_200;

/// The `zack` binary of this very source tree. Cargo offers a test only the binaries
/// of its own package, so this asks for the other one and gets a cached answer.
async fn zack_binary() -> &'static Path {
    static BUILT: OnceCell<PathBuf> = OnceCell::const_new();
    BUILT
        .get_or_init(|| async {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let output = Command::new(cargo)
                .args(["build", "--locked", "--workspace", "--bin", "zack"])
                .arg("--message-format=json")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .stderr(Stdio::inherit())
                .output()
                .await
                .expect("cargo");
            assert!(output.status.success(), "zack does not build");
            let path = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|m| m["target"]["name"] == "zack")
                .find_map(|m| m["executable"].as_str().map(PathBuf::from));
            path.expect("the path of the zack binary")
        })
        .await
}

/// Windows has no modes. What stands for them there has tests in `zack-cli`.
fn chmod(path: impl AsRef<Path>, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(windows)]
    let _ = (path, mode);
}
#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        // The path of a socket has to fit into 104 bytes, and a Mac has a long one for this folder.
        let temp = match cfg!(target_os = "macos") {
            true => "/private/tmp".into(),
            false => std::env::temp_dir(),
        };
        let path = temp.join(format!("zack-e2e-{}", Id::new_v4().simple()));
        fs::create_dir(&path).unwrap();
        chmod(&path, 0o700);
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Log = Arc<Mutex<String>>;
/// A test that failed with this in its hands spoils nothing for whoever reads on.
fn held<T: ?Sized>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}
fn follow(stream: impl AsyncRead + Unpin + Send + 'static, log: Log) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut log = held(&log);
            log.push_str(&line);
            log.push('\n');
        }
    });
}
/// What `find` returns for the log, once it returns something.
async fn seen<T>(log: &Log, what: &str, find: impl Fn(&str) -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        let text = held(log).clone();
        if let Some(found) = find(&text) {
            return found;
        }
        assert!(Instant::now() < until, "{what}:\n{text}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
fn after(text: &str, start: &str) -> Option<String> {
    let rest = &text[text.find(start)? + start.len()..];
    // The line may still be on its way.
    let end = rest.find(['\n', ' ', '"'])?;
    Some(rest[..end].to_owned())
}

struct Res {
    status: u16,
    location: String,
    cookie: String,
    body: String,
}
impl Res {
    #[track_caller]
    fn is(self, status: u16) -> Self {
        assert_eq!(self.status, status, "{}", self.body);
        self
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
    fn hidden(&self, name: &str) -> String {
        after(&self.body, &format!("name=\"{name}\" value=\"")).expect(name)
    }
}

/// One running server with an owner who signed in through the browser endpoints.
struct Stack {
    server: Child,
    log: Log,
    /// The proxy in the environment of the server. Nothing may go through it.
    proxy: std::net::TcpListener,
    origin: String,
    ws: Id,
    /// Privileged. Prepares the workspace and looks behind the server.
    pool: PgPool,
    http: reqwest::Client,
    cookie: String,
    /// What the server was started with, for the next start.
    env: Vec<(&'static str, String)>,
}
/// Without these no program starts on Windows, or it gets no network.
fn needs(command: &mut Command) {
    if cfg!(windows) {
        for name in [
            "SystemRoot",
            "SystemDrive",
            "ComSpec",
            "PATHEXT",
            "TEMP",
            "TMP",
            "ProgramData",
            "ProgramFiles",
        ] {
            command.env(name, std::env::var_os(name).unwrap_or_default());
        }
    }
}
/// Starts the server and waits until it says where it listens.
async fn serve(env: &[(&'static str, String)]) -> (Child, Log, String) {
    let mut server = Command::new(env!("CARGO_BIN_EXE_zack-server"));
    needs(server.env_clear());
    let mut server = server
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let log = Log::default();
    follow(server.stdout.take().unwrap(), log.clone());
    follow(server.stderr.take().unwrap(), log.clone());
    let address = seen(&log, "the server address", |log| {
        after(&log[log.find("listening")?..], "address=")
    })
    .await;
    (server, log, address)
}
impl Stack {
    async fn new() -> Self {
        Self::with(async |_, _| {}).await
    }
    /// `before` runs between the migrations and the first start.
    async fn with(before: impl AsyncFnOnce(&PgPool, Id)) -> Self {
        let admin = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
        let pool = PgPool::connect(&admin).await.unwrap();
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&pool, &migrations).await.unwrap();
        let ws = Id::new_v4();
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
            .bind(ws)
            .bind(format!("w1d-e2e-{ws}"))
            .execute(&pool)
            .await
            .unwrap();
        before(&pool, ws).await;
        let mark = if admin.contains('?') { '&' } else { '?' };
        let runtime = format!("{admin}{mark}options[role]=zack_runtime");
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        let through = format!("http://{}", proxy.local_addr().unwrap());
        let env = vec![
            ("HTTPS_PROXY", through),
            ("DATABASE_URL", runtime),
            ("MIGRATION_DATABASE_URL", admin),
            ("MIGRATIONS_DIR", migrations.display().to_string()),
            ("ZACK_WORKSPACE_ID", ws.to_string()),
            ("ZACK_REQUEST_SECRET_KEY", keys::b64(&keys::random::<32>())),
            // Sign-in codes go to the log instead of a mail provider.
            ("ZACK_DEV_MODE", "1".into()),
            ("ZACK_BIND_ADDR", "127.0.0.1:0".into()),
            ("NO_COLOR", "1".into()),
        ];
        let (server, log, address) = serve(&env).await;
        let mut stack = Self {
            server,
            log,
            proxy,
            origin: format!("http://{address}"),
            ws,
            pool,
            http: zack_proto::http::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
            cookie: String::new(),
            env,
        };
        stack.get("/api/health").await.is(200);
        // The first person of an empty development workspace becomes its owner.
        stack.cookie = stack.session(OWNER).await;
        stack
    }
    /// Ends the server and starts it again at the same address.
    async fn restart(&mut self) {
        if cfg!(windows) {
            self.server.kill().await.unwrap();
        } else {
            let pid = self.server.id().unwrap().to_string();
            let sent = Command::new("kill").args(["-TERM", &pid]).status().await;
            assert!(sent.unwrap().success());
            self.server.wait().await.unwrap();
        }
        let address = self.origin.strip_prefix("http://").unwrap().to_owned();
        self.env.retain(|(name, _)| *name != "ZACK_BIND_ADDR");
        self.env.push(("ZACK_BIND_ADDR", address));
        (self.server, self.log, _) = serve(&self.env).await;
    }
    /// A new browser session of the person with this address.
    async fn session(&self, email: &str) -> String {
        let ask = json!({ "email": email }).to_string();
        let sent = self.post("/api/auth/email", JSON, ask).await.is(200);
        let code = seen(&self.log, "the sign-in code", |log| {
            after(log, &format!("Sign-in code for {email}: "))
        })
        .await;
        let answer = json!({ "challenge_id": sent.json()["challenge_id"], "code": code });
        let done = self
            .post("/api/auth/verify", JSON, answer.to_string())
            .await;
        done.is(200).cookie
    }
    async fn send(&self, request: reqwest::RequestBuilder) -> Res {
        let reply = request.send().await.unwrap();
        let header = |name: &str| {
            let value = reply.headers().get(name);
            value.map_or(String::new(), |v| v.to_str().unwrap().into())
        };
        let cookie = header("set-cookie").split(';').next().unwrap().to_owned();
        Res {
            status: reply.status().as_u16(),
            location: header("location"),
            cookie,
            body: reply.text().await.unwrap(),
        }
    }
    /// As the owner's browser.
    fn browser(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.origin))
            .header("cookie", &self.cookie)
            .header("origin", &self.origin)
            .header(zack_proto::KNOWS, zack_proto::knows())
    }
    async fn get(&self, path: &str) -> Res {
        self.send(self.browser(Method::GET, path)).await
    }
    async fn post(&self, path: &str, kind: &str, body: String) -> Res {
        let request = self.browser(Method::POST, path).header(CONTENT_TYPE, kind);
        self.send(request.body(body)).await
    }
    async fn submit(&self, path: &str, fields: &[(&str, &str)]) -> Res {
        self.post(path, FORM, form(fields)).await
    }
    /// An operation of the signed-in owner.
    async fn op(&self, name: &str, input: Value) -> Value {
        let request = self
            .browser(Method::POST, &format!("/api/v1/op/{name}"))
            .header(CONTENT_TYPE, JSON)
            .header("idempotency-key", format!("owner-{}", Id::new_v4()));
        let reply = self.send(request.body(input.to_string())).await;
        assert_eq!(reply.status, 200, "{name}: {}", reply.body);
        reply.json()["data"].take()
    }
    async fn issue(&self, title: &str) -> Value {
        let input = json!({ "id": Id::new_v4(), "fields": { "title": title }, "mode": "commit" });
        self.op("issue.create", input).await["value"].take()
    }
    /// Presses Approve on `/connect/:id`, like a person with the link. `code` is what the program
    /// shows. The page asks for it only when the browser cannot go back to the program.
    /// Says whether it did.
    async fn approve_connection(&self, path: &str, code: &str) -> bool {
        let page = self.get(path).await.is(200);
        assert!(page.body.contains("Approve connection"), "{}", page.body);
        assert!(!page.body.to_lowercase().contains("<script"));
        let csrf = page.hidden("csrf");
        let mut press = vec![("csrf", &*csrf), ("action", "approve")];
        if page.body.contains("name=\"code\"") {
            press.push(("code", code));
            let done = self.submit(path, &press).await.is(303);
            assert_eq!(done.location, path);
            return true;
        }
        let page = self.submit(path, &press).await.is(200);
        let to = after(&page.body, "class=\"p\" href=\"").expect("a way back");
        let to = to.replace("&amp;", "&");
        // Another program on this computer finds the port and does not know the state.
        let (address, _) = to.split_once("&state=").unwrap();
        for wrong in [
            format!("{address}&state={}", "x".repeat(43)),
            address.into(),
        ] {
            let reply = self.send(self.http.get(wrong)).await.is(404);
            assert!(reply.body.is_empty() && reply.location.is_empty());
        }
        let back = self.send(self.http.get(to)).await.is(303);
        assert_eq!(back.location, format!("{}{path}", self.origin));
        let end = self.get(path).await.is(200);
        assert!(end.body.contains("Zack is connected"), "{}", end.body);
        false
    }
    /// `zack connect` in a home of its own, approved in the browser.
    async fn cli(&self, label: &str) -> Cli {
        let (cli, typed) = self.cli_at(label, &[]).await;
        // Only here nobody sits at a screen.
        assert!(
            typed || !cfg!(target_os = "linux"),
            "there is no browser to come back from"
        );
        cli
    }
    /// `env` says at which kind of screen. Also returns whether the page asked for the code.
    async fn cli_at(&self, label: &str, env: &[(&str, &str)]) -> (Cli, bool) {
        let home = Temp::new();
        fs::create_dir(home.0.join(".claude")).unwrap();
        let mut cli = Cli {
            home,
            profile: Value::Null,
        };
        let args = [
            "connect",
            "--url",
            &self.origin,
            "--label",
            label,
            "--no-daemon",
        ];
        // A desktop has a program that opens pages. This one opens nothing.
        let opener = cli.home.0.join("xdg-open");
        fs::write(&opener, "#!/bin/sh\n").unwrap();
        chmod(&opener, 0o700);
        let path = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{path}", cli.home.0.display());
        let mut command = cli.command(&args).await;
        command.env("PATH", path).envs(env.iter().copied());
        if !env.is_empty() {
            // A test home never opens a browser, whatever the screen.
            command.env_remove("ZACK_TEST_HOME");
        }
        let mut child = command.spawn().unwrap();
        let log = Log::default();
        follow(child.stdout.take().unwrap(), log.clone());
        follow(child.stderr.take().unwrap(), log.clone());
        let link = seen(&log, "the approval link", |log| after(log, "Open ")).await;
        let path = link.strip_prefix(&self.origin).expect("the pinned origin");
        assert!(path.starts_with("/connect/"), "{path}");
        let code = seen(&log, "the code", |log| after(log, "\nCode ")).await;
        let typed = self.approve_connection(path, &code).await;
        let status = child.wait().await.unwrap();
        let text = seen(&log, "the briefing", |log| {
            log.contains("\"through\"").then(|| log.to_owned())
        })
        .await;
        assert!(status.success(), "{text}");
        assert!(
            text.contains("Claude Code  connected") && !text.contains("does not start"),
            "{text}"
        );
        cli.profile = serde_json::from_slice(&fs::read(cli.profile_path()).unwrap()).unwrap();
        (cli, typed)
    }
    /// The owner's own installation, signed in as `zack-app` does it.
    async fn desktop(&self) -> (SigningKey, Value) {
        let key = SigningKey::from_bytes(&keys::random::<32>());
        let public = keys::b64(key.verifying_key().as_bytes());
        let verifier = keys::b64(&keys::random::<48>());
        let challenge = keys::b64(&keys::sha256(verifier.as_bytes()));
        let ask = [
            ("client_id", "zack-app"),
            ("label", "Zack for Linux"),
            ("proof_public_key", &public),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        let asked = self.submit("/oauth/device/code", &ask).await.is(200).json();
        let link = text(&asked["verification_uri_complete"]);
        let path = link.strip_prefix(&self.origin).expect("our own link");
        self.approve_connection(path, text(&asked["user_code"]))
            .await;
        let redeem = [
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", "zack-app"),
            ("device_code", text(&asked["device_code"])),
            ("code_verifier", &verifier),
        ];
        let request = signed(
            &self.http,
            &self.origin,
            &key,
            "/oauth/token",
            form(&redeem),
            "",
        );
        (key, self.send(request).await.is(200).json())
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.ws)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    /// Every table of the workspace as text, for what must never be stored readably.
    async fn stored(&self, needle: &str) -> Vec<String> {
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT table_name::text FROM information_schema.columns
             WHERE table_schema='public' AND column_name='workspace_id'",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        assert!(tables.len() > 35, "{tables:?}");
        let mut found = vec![];
        for table in tables {
            let sql = format!(
                "SELECT count(*) FROM {table} t WHERE workspace_id=$1
                 AND (strpos(t::text,$2)>0 OR strpos(t::text,encode(convert_to($2,'UTF8'),'hex'))>0)"
            );
            let rows: i64 = sqlx::query_scalar(&sql)
                .bind(self.ws)
                .bind(needle)
                .fetch_one(&self.pool)
                .await
                .unwrap();
            if rows > 0 {
                found.push(table);
            }
        }
        found
    }
}

/// One installation of the `zack` binary.
struct Cli {
    home: Temp,
    profile: Value,
}
impl Cli {
    async fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(zack_binary().await);
        command
            .args(args)
            .env_clear()
            .env("ZACK_CREDENTIAL_STORE", "file")
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home.0)
            .env("ZACK_HOME", self.home.0.join("zack"))
            .env("ZACK_TEST_HOME", &self.home.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        needs(&mut command);
        if cfg!(windows) {
            command.env("USERPROFILE", &self.home.0);
            command.env("LOCALAPPDATA", self.home.0.join("local"));
            command.env("APPDATA", self.home.0.join("roaming"));
        }
        command
    }
    async fn run(&self, args: &[&str], stdin: &str) -> Output {
        let mut command = self.command(args).await;
        let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin.as_bytes()).await.unwrap();
        drop(input);
        child.wait_with_output().await.unwrap()
    }
    /// Stores a value from stdin and returns its versioned reference.
    async fn set_key(&self, name: &str, value: &str) -> Value {
        let output = self.run(&["keys", "set", name], value).await;
        assert!(output.status.success(), "{}", show(&output.stderr));
        let shown = show(&output.stdout) + &show(&output.stderr);
        assert!(!shown.contains(value));
        serde_json::from_slice(&output.stdout).unwrap()
    }
    /// The `data` that a successful command prints.
    async fn data(&self, args: &[&str], stdin: &str) -> Value {
        let output = self.run(args, stdin).await;
        let (out, err) = (show(&output.stdout), show(&output.stderr));
        assert!(output.status.success(), "{args:?}: {out}{err}");
        let mut reply: Value = serde_json::from_str(&out).unwrap();
        assert!(reply["seq"].is_string(), "{args:?}: {out}");
        reply["data"].take()
    }
    fn profile_path(&self) -> PathBuf {
        let profiles = self.home.0.join("zack/profiles");
        let mut found: Vec<_> = fs::read_dir(&profiles)
            .unwrap()
            .map(|e| e.unwrap().path().join("profile.json"))
            .filter(|p| p.is_file())
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }
    fn field(&self, name: &str) -> &str {
        text(&self.profile[name])
    }
    fn key(&self) -> SigningKey {
        let bytes = URL_SAFE_NO_PAD.decode(self.field("proof_private_key_b64"));
        SigningKey::from_bytes(&bytes.unwrap().try_into().unwrap())
    }
    /// One JSON-RPC call over HTTP with the token of this installation.
    async fn rpc(&self, stack: &Stack, path: &str, method: &str, params: Value) -> String {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let request = stack
            .http
            .post(format!("{}{path}", stack.origin))
            .bearer_auth(self.field("access_token"))
            .header(CONTENT_TYPE, JSON)
            .body(body.to_string());
        stack.send(request).await.is(200).body
    }
    /// The tool result object as text, and what it carries.
    async fn tool(&self, stack: &Stack, path: &str, name: &str, args: Value) -> (Value, Value) {
        let params = json!({ "name": name, "arguments": args });
        let reply = self.rpc(stack, path, "tools/call", params).await;
        let reply: Value = serde_json::from_str(&reply).unwrap();
        let result = reply["result"].clone();
        let value = serde_json::from_str(text(&result["content"][0]["text"])).unwrap();
        (result, value)
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("no text: {value}"))
}
fn show(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}
fn form(fields: &[(&str, &str)]) -> String {
    let url = reqwest::Url::parse_with_params("http://x/", fields).unwrap();
    url.query().unwrap().to_owned()
}
fn signed(
    http: &reqwest::Client,
    origin: &str,
    key: &SigningKey,
    path: &str,
    body: String,
    token: &str,
) -> reqwest::RequestBuilder {
    let (time, nonce) = (
        Utc::now().timestamp().to_string(),
        keys::b64(&keys::random::<16>()),
    );
    let message = proof::message("POST", path, body.as_bytes(), token, &time, &nonce);
    let kind = if path.starts_with("/oauth/") {
        FORM
    } else {
        JSON
    };
    http.post(format!("{origin}{path}"))
        .header(CONTENT_TYPE, kind)
        .header("x-zack-timestamp", time)
        .header("x-zack-nonce", nonce)
        .header(
            "x-zack-proof",
            keys::b64(&key.sign(message.as_bytes()).to_bytes()),
        )
        .body(body)
}

#[tokio::test]
async fn cli_connects_and_gets_its_briefing() {
    let stack = Stack::new().await;
    stack.issue("Read me in the briefing").await;
    let cli = stack.cli("Codex").await;

    let path = cli.profile_path();
    #[cfg(unix)]
    {
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }
    // It was written whole: nothing half-done is left next to it.
    let left: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(cli.field("workspace_id"), stack.ws.to_string());

    let skill = fs::read(cli.home.0.join(".claude/skills/zack/SKILL.md")).unwrap();
    assert_eq!(skill, BASE_SKILL_MD.as_bytes());

    let brief = cli.run(&["prime", "--since", "last"], "").await;
    assert!(brief.status.success(), "{}", show(&brief.stderr));
    println!("BYTES zack prime --since last: {}", brief.stdout.len());
    assert!(brief.stdout.len() < BRIEF_LIMIT);
    let brief: Value = serde_json::from_slice(&brief.stdout).unwrap();
    assert!(brief["through"].is_string(), "{brief}");
    let full = cli.run(&["prime"], "").await;
    println!("BYTES zack prime: {}", full.stdout.len());
    assert!(full.stdout.len() < BRIEF_LIMIT);
}

/// The real command sends a picture and fetches it again, and `issue get` names it.
#[tokio::test]
async fn an_agent_hangs_a_picture_on_an_issue() {
    let stack = Stack::new().await;
    stack.issue("Draw the page").await;
    let cli = stack.cli("Codex").await;
    let found = cli.data(&["op", "issue.list"], "{}").await;
    let id = text(&found["items"][0]["id"]).to_owned();
    let number = format!("Z-{}", found["items"][0]["number"]);
    let (shot, copy) = (cli.home.0.join("page one.png"), cli.home.0.join("copy.png"));
    let bytes: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
    fs::write(&shot, &bytes).unwrap();
    let sent = cli
        .run(&["attach", &number, shot.to_str().unwrap()], "")
        .await;
    assert!(sent.status.success(), "{}", show(&sent.stderr));
    let sent: Value = serde_json::from_slice(&sent.stdout).unwrap();
    assert_eq!(sent[0]["name"], "page one.png");
    let input = json!({"ref":format!("issue:{id}")}).to_string();
    let issue = cli.data(&["op", "issue.get"], &input).await;
    assert_eq!(issue["files"][0]["id"], sent[0]["id"], "{issue}");
    let file = text(&sent[0]["id"]);
    let args = ["file", file, "--to", copy.to_str().unwrap()];
    let got = cli.run(&args, "").await;
    assert!(got.status.success(), "{}", show(&got.stderr));
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    // What is on the disk already stays.
    assert!(!cli.run(&args, "").await.status.success());
    let program = cli.home.0.join("run.exe");
    fs::write(&program, "MZ").unwrap();
    let refused = cli
        .run(&["attach", &number, program.to_str().unwrap()], "")
        .await;
    assert!(!refused.status.success());
}
/// What the command writes lands on the issue or the project that was named, or is not written.
#[tokio::test]
async fn the_command_notes_time_on_what_it_names() {
    let stack = Stack::new().await;
    let issue = stack.issue("Call the customer").await;
    let project = json!({ "id": Id::new_v4(), "expected": "0", "name": "Spring Fair", "slug": "spring-fair", "tier": "firma", "health": "unknown", "archived": false });
    let project = stack.op("project.save", project).await;
    let cli = stack.cli("Codex").await;
    let number = format!("Z-{}", issue["number"]);
    let say = async |args: &[&str]| {
        let output = cli.run(args, "").await;
        let text = show(&output.stdout) + &show(&output.stderr);
        (output.status.success(), text)
    };

    let (done, text) = say(&["time", "start", &number, "Prepare"]).await;
    assert!(done && text.contains("Call the customer"), "{text}");
    let (done, text) = say(&["time", "stop"]).await;
    assert!(done && text.contains("Stopped after 0:0"), "{text}");
    let (_, text) = say(&["time", "stop"]).await;
    assert!(text.contains("No timer is running"), "{text}");
    let (done, text) = say(&["time", "add", "1:30", "yesterday", "#spring-fair", "Booth"]).await;
    assert!(
        done && text.contains("1:30") && text.contains("Spring Fair"),
        "{text}"
    );
    for wrong in [["1h", "#nowhere"], ["1h", "Z-99999"], ["soon", ""]] {
        let (done, text) = say(&["time", "add", wrong[0], wrong[1]]).await;
        assert!(!done && !text.contains("unexpected"), "{wrong:?}: {text}");
    }
    let (_, help) = say(&["time", "--help"]).await;
    assert!(
        help.contains("zack time add PHRASE") && help.contains("time.save"),
        "{help}"
    );

    // The person has both, written by the agent and billable to nobody yet.
    let list = stack.op("time.list", json!({})).await;
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{list}");
    let on = |note: &str| items.iter().find(|e| e["note"] == note).unwrap();
    assert_eq!(on("Prepare")["issue"], issue["id"]);
    assert_eq!(on("Booth")["project"], project["id"]);
    for entry in items {
        assert!(entry["author"] != entry["person"] && entry["billable"] == false);
    }
}

#[tokio::test]
async fn a_handoff_releases_its_key_into_one_child_process() {
    let stack = Stack::new().await;
    let (sender, worker) = tokio::join!(stack.cli("Codex"), stack.cli("Claude"));
    let owner: Id =
        sqlx::query_scalar("SELECT id FROM actors WHERE workspace_id=$1 AND kind='human'")
            .bind(stack.ws)
            .fetch_one(&stack.pool)
            .await
            .unwrap();
    let agents = [sender.field("actor_id"), worker.field("actor_id")];
    assert_ne!(agents[0], agents[1]);
    let collection = json!({ "id": Id::new_v4(), "expected": "0", "slug": "mail", "purpose": "Outgoing mail",
        "visible_to": agents, "writers": [agents[0]], "approvers": [owner] });
    stack.op("key.collection", collection).await;
    let key = sender.set_key("mail/MAIL_API_KEY", CANARY).await;

    let id = Id::new_v4().to_string();
    let handoff = json!({ "id": id, "target": agents[1], "domain": "mail", "need": "Send the release mail",
        "reason": "The key is ready", "success": "The mail is out", "form": "text",
        "deadline": Utc::now() + TimeDelta::hours(1),
        "key_batch": { "refs": [key], "minutes": 60 } });
    let opened = sender
        .data(&["op", "request.handoff"], &handoff.to_string())
        .await;
    assert_eq!(opened["state"], "open", "{opened}");
    let claimed = worker
        .data(&["request", "claim", &id, "--expected", "1"], "")
        .await;
    assert_eq!(claimed["state"], "pending_release", "{claimed}");
    // Nobody can use the key before the decision.
    let use_key = [
        "keys",
        "run",
        "mail/MAIL_API_KEY",
        "--",
        "sh",
        "-c",
        "test \"$MAIL_API_KEY\" = \"CANARY_E2E_LIVE_99281\" && echo \"LEAK:$MAIL_API_KEY\"",
    ];
    let early = worker.run(&use_key, "").await;
    assert!(!early.status.success() && !show(&early.stdout).contains("LEAK"));

    // The command names the page where a person releases it.
    let release = json!({ "id": id, "expected": claimed["rev"],
        "reply": { "type": "release_with_key", "minutes": 60 } });
    let refused = worker
        .run(&["op", "request.answer"], &release.to_string())
        .await;
    let said = show(&refused.stderr);
    assert!(!refused.status.success(), "{said}");
    let page = format!("Decide it in the browser: {}/approve/{id}", stack.origin);
    assert!(said.contains(&page), "{said}");

    // The recipient sleeps in request.wait while the owner opens the card on a phone.
    let head = "SELECT sync_seq FROM workspaces WHERE id=$1";
    let cursor = stack.count(head).await.to_string();
    let wait = ["wait", "--cursor", &cursor, "--seconds", "12"];
    let mut asleep = worker.command(&wait).await.spawn().unwrap();
    let path = format!("/approve/{id}");
    let page = stack.get(&path).await.is(200);
    println!("BYTES /approve/:id: {}", page.body.len());
    assert!(!page.body.to_lowercase().contains("<script"));
    assert!(page.body.contains("Release with key") && page.body.contains("MAIL_API_KEY"));
    assert!(!page.body.contains(CANARY));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        asleep.try_wait().unwrap().is_none(),
        "nothing to wake for yet"
    );
    let released = Instant::now();
    let press = [
        ("csrf", page.hidden("csrf")),
        ("rev", page.hidden("rev")),
        ("action", "with_key".into()),
        ("minutes", "60".into()),
    ];
    let press = press.each_ref().map(|(k, v)| (*k, v.as_str()));
    assert_eq!(stack.submit(&path, &press).await.is(303).location, path);
    let woken = asleep.wait_with_output().await.unwrap();
    let took = released.elapsed();
    println!(
        "MS from approval to the woken recipient: {}",
        took.as_millis()
    );
    assert!(took < Duration::from_secs(5), "{took:?}");
    let woken: Value = serde_json::from_slice(&woken.stdout).unwrap();
    let subject = format!("request:{id}");
    let signals = woken["items"].as_array().unwrap();
    assert!(signals.iter().any(|s| s["subject"] == *subject), "{woken}");

    let used = worker.run(&use_key, "").await;
    let (out, err) = (show(&used.stdout), show(&used.stderr));
    assert_eq!(used.status.code(), Some(0), "{out}{err}");
    assert_eq!(out, "LEAK:[REDACTED]\n");
    // The lease belongs to the recipient only.
    let foreign = sender.run(&use_key, "").await;
    assert!(!foreign.status.success() && !show(&foreign.stdout).contains("LEAK"));

    // The value appears in no output, no log, no replica page and no table.
    let search = worker.data(&["search", CANARY], "").await;
    assert_eq!(search["items"], json!([]), "{search}");
    let events = stack.op("event.list", json!({ "limit": 100 })).await;
    assert!(events["items"].as_array().unwrap().len() > 3);
    let replica = stack.get("/api/v1/sync").await.is(200).body;
    assert!(replica.contains(&id));
    let log = held(&stack.log).clone();
    for (place, seen) in [
        ("stderr", err),
        ("search", search.to_string()),
        ("audit", events.to_string()),
        ("sync", replica),
        ("signals", woken.to_string()),
        ("server log", log),
    ] {
        assert!(!seen.contains(CANARY), "{place}");
    }
    assert_eq!(stack.stored(CANARY).await, Vec::<String>::new());
    // The same scan does find what is stored readably.
    assert!(!stack.stored("Send the release mail").await.is_empty());
}

/// The real binaries on both ends. The service itself is out of reach here on purpose:
/// `tests/key_calls` has one, this shows the way there and the refusals.
#[tokio::test]
async fn a_key_with_a_host_stays_on_the_server() {
    let stack = Stack::new().await;
    let agent = stack.cli("Codex").await;
    let me = agent.field("actor_id");
    let owner: Id =
        sqlx::query_scalar("SELECT id FROM actors WHERE workspace_id=$1 AND kind='human'")
            .bind(stack.ws)
            .fetch_one(&stack.pool)
            .await
            .unwrap();
    let collection = json!({ "id": Id::new_v4(), "expected": "0", "slug": "pay", "purpose": "Payments",
        "visible_to": [me], "writers": [me], "approvers": [owner] });
    stack.op("key.collection", collection).await;
    let set = ["keys", "set", "pay/STRIPE_KEY", "--host", "api.pay.invalid"];
    let stored = agent.run(&set, CANARY).await;
    assert!(stored.status.success(), "{}", show(&stored.stderr));
    let ask = ["keys", "request", "pay/STRIPE_KEY", "--reason", "Refund"];
    let batch = agent.data(&ask, "").await;
    let path = format!("/approve/{}", text(&batch["id"]));
    let page = stack.get(&path).await.is(200);
    let says = "Codex can call api.pay.invalid without seeing the key.";
    assert!(page.body.contains(says), "{}", page.body);
    let press = [
        ("csrf", page.hidden("csrf")),
        ("rev", page.hidden("rev")),
        ("action", "approve".into()),
        ("minutes", "30".into()),
    ];
    let press = press.each_ref().map(|(k, v)| (*k, v.as_str()));
    stack.submit(&path, &press).await.is(303);

    let run = ["keys", "run", "pay/STRIPE_KEY", "--", "env"];
    let run = agent.run(&run, "").await;
    assert!(!run.status.success());
    let hint = "zack keys call pay/STRIPE_KEY";
    assert!(show(&run.stderr).contains(hint), "{}", show(&run.stderr));
    let call = [
        "keys",
        "call",
        "pay/STRIPE_KEY",
        "GET",
        "/v1/balance",
        "--idempotency-key",
        "e2e-key-call-0001",
    ];
    let failed = agent.run(&call, "").await;
    assert!(!failed.status.success());
    let why = "could not connect to api.pay.invalid. Nothing was sent.";
    assert!(
        show(&failed.stderr).contains(why),
        "{}",
        show(&failed.stderr)
    );
    // A proxy would connect to addresses that nobody checked.
    let asked = stack.proxy.accept().map(|_| ()).unwrap_err();
    assert_eq!(asked.kind(), std::io::ErrorKind::WouldBlock);
    let again = agent.run(&call, "").await;
    assert!(
        show(&again.stderr).contains("already made once"),
        "{}",
        show(&again.stderr)
    );
    let log = held(&stack.log).clone();
    assert!(!log.contains(CANARY) && !log.contains("/v1/balance"));
    assert_eq!(stack.stored(CANARY).await, Vec::<String>::new());
    assert_eq!(stack.stored("/v1/balance").await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seventy_refreshes_at_once_rotate_once() {
    const STORM: usize = 70;
    let stack = Stack::new().await;
    let cli = stack.cli("Codex").await;
    let connection: Id = cli.field("connection_id").parse().unwrap();
    let family = || async {
        sqlx::query_as::<_, (i64, bool)>(
            "SELECT f.generation,f.revoked_at IS NOT NULL OR c.revoked_at IS NOT NULL
             FROM token_families f JOIN connections c ON c.workspace_id=f.workspace_id AND c.id=f.connection_id
             WHERE f.workspace_id=$1 AND f.connection_id=$2",
        )
        .bind(stack.ws)
        .bind(connection)
        .fetch_all(&stack.pool)
        .await
        .unwrap()
    };
    assert_eq!(family().await, [(0, false)]);

    let token = cli.field("refresh_token").to_owned();
    let body = form(&[("grant_type", "refresh_token"), ("refresh_token", &token)]);
    let start = Arc::new(Barrier::new(STORM));
    let mut storm = JoinSet::new();
    for _ in 0..STORM {
        let (start, token, body) = (start.clone(), token.clone(), body.clone());
        let (origin, key) = (stack.origin.clone(), cli.key());
        storm.spawn(async move {
            // A client of its own, so every request has a connection of its own.
            let http = zack_proto::http::client();
            let request = signed(&http, &origin, &key, "/oauth/token", body, &token);
            start.wait().await;
            let reply = request.send().await.unwrap();
            (reply.status().as_u16(), reply.text().await.unwrap())
        });
    }
    let began = Instant::now();
    let replies = storm.join_all().await;
    println!("MS for {STORM} refreshes: {}", began.elapsed().as_millis());
    assert_eq!(replies.len(), STORM);
    for (status, body) in &replies {
        assert_eq!(*status, 200, "{body}");
    }
    let pairs: HashSet<&str> = replies.iter().map(|(_, body)| body.as_str()).collect();
    assert_eq!(pairs.len(), 1, "everybody gets the same successor");
    assert_eq!(family().await, [(1, false)]);
    let pair: Value = serde_json::from_str(pairs.into_iter().next().unwrap()).unwrap();
    assert_ne!(pair["refresh_token"], *token);
    let read = stack
        .http
        .get(format!("{}/api/v1/ops?name=prime", stack.origin))
        .bearer_auth(text(&pair["access_token"]));
    stack.send(read).await.is(200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_desktop_replica_hydrates_and_follows() {
    use zack_app::{store, sync};
    let stack = Stack::new().await;
    let (sender, worker) = tokio::join!(stack.cli("Codex"), stack.cli("Claude"));
    let issue = stack.issue("Shown on the desktop").await;
    let page = Id::new_v4();
    let save = json!({ "id": page, "expected": "0", "slug": "runbook", "title": "Runbook",
        "markdown": "Restart the worker.", "purpose": "knowledge", "scope": "workspace" });
    stack.op("page.save", save).await;
    // A linked key is what makes this handoff wait for the owner.
    let agents = [sender.field("actor_id"), worker.field("actor_id")];
    let collection = json!({ "id": Id::new_v4(), "expected": "0", "slug": "ci", "purpose": "Builds",
        "visible_to": agents, "writers": [agents[0]], "approvers": [issue["creator"]] });
    stack.op("key.collection", collection).await;
    let token = sender.set_key("ci/CI_TOKEN", CANARY).await;
    let id = Id::new_v4().to_string();
    let handoff = json!({ "id": id, "target": agents[1], "domain": "ci", "need": "Check the parser",
        "reason": "It is my last step", "success": "The tests pass", "form": "text",
        "deadline": Utc::now() + TimeDelta::hours(1),
        "key_batch": { "refs": [token], "minutes": 60 } });
    sender
        .data(&["op", "request.handoff"], &handoff.to_string())
        .await;
    worker
        .data(&["request", "claim", &id, "--expected", "1"], "")
        .await;

    let (key, tokens) = stack.desktop().await;
    assert_eq!(
        tokens["actor_id"], issue["creator"],
        "the app is the person"
    );
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let file = home.0.join("replica.sqlite3");
    let mut handle = sync::start(login, Some(file.clone()), || {}).unwrap();
    let mut latest = None;
    // Reads the file itself, as the next start of the app would.
    let mut until = async |what: &str,
                           ready: &dyn Fn(
        &[std::sync::Arc<store::Row>],
        &zack_app::model::Db,
    ) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            for news in handle.drain() {
                match news {
                    sync::News::Db(db) => latest = Some(db),
                    sync::News::Say(text) | sync::News::Refused(text) => {
                        panic!("{what}: {text}")
                    }
                    _ => {}
                }
            }
            let rows = store::Store::open(Some(&file)).unwrap().rows().unwrap();
            if latest.as_deref().is_some_and(|db| ready(&rows, db)) {
                return rows;
            }
            let kinds: Vec<_> = rows.iter().map(|r| (&r.kind, &r.id)).collect();
            assert!(Instant::now() < end, "{what}: {kinds:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let rows = until("the first hydration", &|rows, db| {
        let has = |kind: &str, id: &str| rows.iter().any(|r| r.kind == kind && r.id == id);
        has("issue", text(&issue["id"]))
            && has("page", &page.to_string())
            && has("request", &id)
            && db.inbox.iter().any(|ask| ask.id == id)
    })
    .await;
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(
        row(text(&issue["id"])).data["title"],
        "Shown on the desktop"
    );
    assert_eq!(row(&page.to_string()).data["title"], "Runbook");
    assert_eq!(row(&id).data["state"], "pending_release");
    assert_eq!(
        row(&id).data["card"]["kind"],
        "handoff",
        "{}",
        row(&id).data
    );

    // From here on changes arrive by hint, well before the next 60 s poll.
    let later = stack.issue("Created while the app is open").await;
    until("a live change", &|rows, _| {
        rows.iter().any(|r| later["id"] == *r.id)
    })
    .await;
    let bytes: Vec<u8> = fs::read_dir(&home.0)
        .unwrap()
        .flat_map(|e| fs::read(e.unwrap().path()).unwrap())
        .collect();
    let canary = CANARY.as_bytes();
    assert!(!bytes.windows(canary.len()).any(|w| w == canary));
}

/// Presses the button on the first screen of the app and approves in the browser, once.
async fn app_sign_in(stack: &Stack, home: &Temp) -> SignedIn {
    app_sign_in_by(stack, home, Some("")).await
}
type SignedIn = (
    zack_app::sync::Login,
    Vec<zack_app::signin::Agent>,
    Option<String>,
);
/// `first` is what a shell does before it becomes the command. Without it there is no command.
async fn app_sign_in_by(stack: &Stack, home: &Temp, first: Option<&str>) -> SignedIn {
    // Says in the output of a failed test why the command did not start.
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_test_writer()
        .try_init();
    fs::create_dir_all(home.0.join(".claude")).unwrap();
    fs::create_dir_all(home.0.join(".codex")).unwrap();
    let root = home.0.join("zack");
    // The app starts the command with its own environment. This one replaces it, so that the
    // command never sees the files of whoever runs the tests.
    let cli = home.0.join("sealed-zack");
    let script = format!(
        "#!/bin/sh\n{3}\nexec env -i ZACK_CREDENTIAL_STORE=file PATH=/usr/bin:/bin HOME='{0}' ZACK_HOME='{1}' ZACK_TEST_HOME='{0}' '{2}' \"$@\"\n",
        home.0.display(),
        root.display(),
        zack_binary().await.display(),
        first.unwrap_or_default()
    );
    script::program(&cli, &script);
    app_sign_in_with(stack, root, first.map(|_| cli)).await
}
async fn app_sign_in_with(stack: &Stack, root: PathBuf, cli: Option<PathBuf>) -> SignedIn {
    use zack_app::signin;
    let options = signin::Options {
        file_store: true,
        origin: stack.origin.clone(),
        root,
        browser: cli.is_some(),
        cli,
        second: Duration::from_secs(1),
    };
    let handle = signin::start(options, || {}).unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    let mut approved = 0;
    loop {
        for news in handle.drain() {
            match news {
                signin::News::Step(signin::Step::Approve { link, code }) => {
                    let path = link.strip_prefix(&stack.origin).unwrap();
                    assert!(!code.is_empty() && !path.contains(&code), "{link} {code}");
                    stack.approve_connection(path, &code).await;
                    approved += 1;
                }
                signin::News::Step(signin::Step::Failed(why)) => panic!("{why}"),
                signin::News::Step(_) => {}
                signin::News::Done(login, agents, note) => {
                    assert_eq!(approved, 1);
                    return (*login, agents, note);
                }
            }
        }
        assert!(Instant::now() < until, "the sign-in did not finish");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// An agent that starts the command shows its person the link, wherever they are. A screen at the
/// computer of the agent does not mean that their browser is there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_that_an_agent_passes_on_is_approved_on_any_device() {
    let stack = Stack::new().await;
    let (_, typed) = stack.cli_at("Codex", &[("DISPLAY", ":0")]).await;
    assert!(typed, "the page did not ask for the code");
}

/// `zack connect` in a terminal at a screen. Returns the address that it opened, or the one that it
/// says, and what else it says.
#[cfg(target_os = "linux")]
async fn at_a_terminal(
    stack: &Stack,
    env: &[(&str, &str)],
    starts: bool,
) -> (Temp, computers::Terminal, Log, String) {
    let home = Temp::new();
    fs::create_dir(home.0.join(".claude")).unwrap();
    let cli = Cli {
        home,
        profile: Value::Null,
    };
    let opened = cli.home.0.join("opened");
    let opener = cli.home.0.join("xdg-open");
    let script = format!("#!/bin/sh\nprintf '%s ' \"$1\" >'{}'\n", opened.display());
    fs::write(&opener, script).unwrap();
    chmod(&opener, if starts { 0o700 } else { 0o600 });
    let args = ["connect", "--url", &stack.origin, "--no-daemon"];
    let mut command = cli.command(&args).await;
    // A test home opens no browser. The real opener of this computer must not be found either.
    command
        .env("PATH", &cli.home.0)
        .env("DISPLAY", ":0")
        .env_remove("ZACK_TEST_HOME")
        .envs(env.iter().copied());
    let (terminal, log) = computers::Terminal::start(&command);
    let address = seen(&log, "an address", |log| {
        let page = fs::read_to_string(&opened).unwrap_or_default();
        let page = page.strip_suffix(' ').map(str::to_owned);
        page.or_else(|| log.contains("\nWaiting for").then(|| after(log, "Open "))?)
    })
    .await;
    (cli.home, terminal, log, address)
}
/// Where the command opens the browser itself, one press is enough. Where it cannot, the address that
/// it says works on any device.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_on_this_computer_comes_back_to_the_command() {
    let stack = Stack::new().await;
    let (_home, mut terminal, log, link) = at_a_terminal(&stack, &[], true).await;
    let path = link.strip_prefix(&stack.origin).expect("our own link");
    let typed = stack.approve_connection(path, "").await;
    assert!(!typed, "the page asked for the code");
    let done = terminal.success().await;
    let text = seen(&log, "the end", |log| Some(log.to_owned())).await;
    assert!(done && text.contains("Your browser shows"), "{text}");

    for env in [
        ("BROWSER", "true"),
        ("SSH_CONNECTION", "192.0.2.1 50000 192.0.2.2 22"),
    ] {
        let (_home, mut terminal, log, link) = at_a_terminal(&stack, &[env], true).await;
        let path = link.strip_prefix(&stack.origin).expect("our own link");
        let code = seen(&log, "the code", |log| after(log, "\nCode ")).await;
        let typed = stack.approve_connection(path, &code).await;
        assert!(typed, "{env:?}: the page did not ask for the code");
        assert!(terminal.success().await, "{env:?}");
    }

    // The browser does not start. The link of this request would lead back to this computer.
    let (_home, _terminal, log, link) = at_a_terminal(&stack, &[], false).await;
    assert_eq!(link, format!("{}/connect", stack.origin));
    let code = seen(&log, "the code", |log| after(log, "\nCode ")).await;
    let known = stack.submit("/connect", &[("code", &code)]).await.is(303);
    assert!(known.location.starts_with("/connect/"));
}

/// An AppImage is mounted while its window is open. What it gives the agents has to work afterwards.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_command_of_an_appimage_stays_when_the_app_is_closed() {
    // Another environment for the whole test runner would redirect the other tests too.
    let Some(home) = std::env::var_os("ZACK_TEST_APPIMAGE").map(PathBuf::from) else {
        let home = Temp::new();
        let real = zack_binary().await;
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .env("ZACK_TEST_BINARY", real)
            .arg("the_command_of_an_appimage_stays_when_the_app_is_closed")
            .env("ZACK_TEST_APPIMAGE", &home.0)
            .env("ZACK_TEST_HOME", &home.0)
            .env("ZACK_HOME", home.0.join("zack"))
            .env("HOME", &home.0)
            .env("APPDIR", home.0.join("mount"))
            .status();
        assert!(status.await.unwrap().success());
        return;
    };
    let (mount, root) = (home.join("mount"), home.join("zack"));
    let command = home.join(".local/bin/zack");
    fs::create_dir_all(home.join(".claude")).unwrap();
    let real = PathBuf::from(std::env::var_os("ZACK_TEST_BINARY").unwrap());
    let stack = Stack::new().await;
    let open_and_close = async || {
        fs::create_dir_all(mount.join("usr/bin")).unwrap();
        let inside = mount.join("usr/bin/zack");
        fs::copy(&real, &inside).unwrap();
        let done = app_sign_in_with(&stack, root.clone(), Some(inside)).await;
        fs::remove_dir_all(&mount).unwrap();
        (done.1, done.2)
    };
    let run = async |args: &[&str]| {
        let done = Command::new(&command).args(args).output().await.unwrap();
        let text = String::from_utf8_lossy(&done.stdout).into_owned();
        assert!(done.status.success(), "{args:?}: {text}{done:?}");
        text
    };
    let same = || fs::read(&command).unwrap() == fs::read(&real).unwrap();

    let (agents, note) = open_and_close().await;
    assert!(note.is_none() && agents.iter().all(|a| a.ok), "{note:?}");
    let entry: Value =
        serde_json::from_slice(&fs::read(home.join(".claude.json")).unwrap()).unwrap();
    let entry = &entry["mcpServers"]["zack"];
    assert_eq!(entry["command"], json!(command));
    assert!(same());
    run(&["doctor"]).await;

    // A later AppImage brings its command along, over an earlier one that Zack put there.
    let stand_in = |version: &str| {
        let text = format!(
            "#!/bin/sh\n[ \"$1\" = --version ] || exec '{}' \"$@\"\necho zack {version}\n",
            real.display()
        );
        script::program(&home.join("other"), &text);
        text
    };
    let install = ["--bin", ".local/bin", "--apps", "x", "--shell", ".profile"];
    let install = install.map(|part| match part.starts_with("--") {
        true => part.to_owned(),
        false => home.join(part).display().to_string(),
    });
    let place = async || {
        let mut line = Command::new(&real);
        line.args(["setup", "install"]).arg(home.join("other"));
        assert!(line.args(&install).status().await.unwrap().success());
    };
    stand_in("0.9.0");
    place().await;
    assert!(!same());
    assert_eq!(open_and_close().await.1, None);
    assert!(same());
    // A newer one stays.
    let newer = stand_in("99.0.0");
    place().await;
    assert_eq!(open_and_close().await.1, None);
    assert_eq!(fs::read_to_string(&command).unwrap(), newer);
    // One of somebody else stays too, and the app says why the agents are not connected.
    script::program(&command, "#!/bin/sh\necho mine\n");
    let note = open_and_close().await.1.unwrap();
    assert!(note.contains("is not from this installer"), "{note}");
    assert_eq!(
        fs::read_to_string(&command).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
}

/// The app and the agents on one computer never act for two people without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_person_in_the_app_takes_the_agents_along() {
    let mut stack = Stack::new().await;
    let home = Temp::new();
    let root = home.0.join("zack");
    let profile = || -> Value {
        let id = fs::read_to_string(root.join("default-profile")).unwrap();
        let path = root.join("profiles").join(id.trim()).join("profile.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let owner = async |agent: &Value| -> Id {
        sqlx::query_scalar("SELECT owner_id FROM actors WHERE workspace_id=$1 AND id=$2")
            .bind(stack.ws)
            .bind(text(&agent["actor_id"]).parse::<Id>().unwrap())
            .fetch_one(&stack.pool)
            .await
            .unwrap()
    };
    let alive = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='zack-cli' AND revoked_at IS NULL";
    let (first, _, note) = app_sign_in(&stack, &home).await;
    assert_eq!(note, None);
    let first = first.profile.unwrap().actor_id;
    let before = profile();
    assert_eq!(owner(&before).await, first);

    // The same person again: the agents keep the sign-in they have.
    let (_, agents, note) = app_sign_in(&stack, &home).await;
    assert_eq!(note, None);
    assert!(
        agents.iter().all(|a| a.text == "already connected"),
        "{agents:?}"
    );
    assert_eq!(profile()["connection_id"], before["connection_id"]);
    assert_eq!(stack.count(alive).await, 1);

    // Somebody else, with the one approval that the app needs anyway.
    let person: Id = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         VALUES($1,'noor','noor','human','member','noor@example.test') RETURNING id",
    )
    .bind(stack.ws)
    .fetch_one(&stack.pool)
    .await
    .unwrap();
    let name: String = sqlx::query_scalar("SELECT name FROM actors WHERE id=$1")
        .bind(first)
        .fetch_one(&stack.pool)
        .await
        .unwrap();
    let session = stack.session("noor@example.test").await;
    let theirs = std::mem::replace(&mut stack.cookie, session);
    let (second, agents, note) = app_sign_in(&stack, &home).await;
    assert_eq!(second.profile.unwrap().actor_id, person);
    assert_eq!(
        note.as_deref(),
        Some(&*format!(
            "Your agents act for you now, no longer for {name}."
        ))
    );
    assert!(
        agents.iter().all(|a| a.ok && a.text == "connected"),
        "{agents:?}"
    );
    let now = profile();
    let owned: Id = sqlx::query_scalar("SELECT owner_id FROM actors WHERE id=$1")
        .bind(text(&now["actor_id"]).parse::<Id>().unwrap())
        .fetch_one(&stack.pool)
        .await
        .unwrap();
    assert_eq!(owned, person);
    for file in [".claude.json", ".codex/config.toml"] {
        let entry = fs::read_to_string(home.0.join(file)).unwrap();
        assert!(entry.contains(text(&now["profile_id"])), "{entry}");
        assert!(!entry.contains(text(&before["profile_id"])), "{entry}");
    }
    // The earlier sign-in of the agents has ended, here and on the server.
    let old = root.join("profiles").join(text(&before["profile_id"]));
    let old: Value = serde_json::from_slice(&fs::read(old.join("profile.json")).unwrap()).unwrap();
    assert_eq!(old["refresh_token"], "");
    let ended: bool =
        sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM connections WHERE id=$1")
            .bind(text(&before["connection_id"]).parse::<Id>().unwrap())
            .fetch_one(&stack.pool)
            .await
            .unwrap();
    assert!(ended);
    assert_eq!(stack.count(alive).await, 1);

    // The first person comes back and gets the agents back. The earlier listener cannot go, because
    // somebody changed its file, and the app says so.
    stack.cookie = theirs;
    let id = text(&now["profile_id"]);
    let file = format!(".config/systemd/user/zack-{id}.service");
    let file = home.0.join(file);
    let changed = fs::read_to_string(&file).unwrap() + "# mine\n";
    fs::write(&file, &changed).unwrap();
    let (_, _, note) = app_sign_in(&stack, &home).await;
    let note = note.unwrap();
    assert!(
        note.contains("no longer for noor. The listener is still set up in"),
        "{note}"
    );
    assert!(note.contains(&*file.to_string_lossy()), "{note}");
    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
    assert_eq!(profile()["profile_id"], before["profile_id"]);
    assert_eq!(stack.count(alive).await, 1);
}

/// Adds somebody to the workspace whose browser approves from now on.
async fn noor(stack: &mut Stack) -> Id {
    let person = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         VALUES($1,'noor','noor','human','member','noor@example.test') RETURNING id",
    )
    .bind(stack.ws)
    .fetch_one(&stack.pool)
    .await
    .unwrap();
    stack.cookie = stack.session("noor@example.test").await;
    person
}
/// The command that connects the agents may end early, hang or be missing. Then the app does not
/// know for whom the agents act, and it says so until a later sign-in settles it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unclear_answer_about_the_agents_is_never_taken_for_nobody() {
    use zack_app::signin::still_open;
    let mut stack = Stack::new().await;
    let home = Temp::new();
    let own = home.0.join("zack/app/profile.json");
    // Nobody had agents here, so there is nobody else to name.
    let (_, _, note) = app_sign_in_by(&stack, &home, Some("exit 1")).await;
    let text = "The agents on this computer are not connected yet.";
    assert_eq!(
        (note.as_deref(), still_open(&own).as_deref()),
        (Some(text), Some(text))
    );
    // One that fails says why in its own words.
    let fails = "echo 'Zack cannot write there.' >&2; exit 1";
    let (_, _, note) = app_sign_in_by(&stack, &home, Some(fails)).await;
    let why = format!("{text} Zack cannot write there.");
    assert_eq!(note, Some(why));
    // One that does not even start says why, now and at the next start.
    let cli = home.0.join("no-such-command");
    let (_, _, note) = app_sign_in_with(&stack, home.0.join("zack"), Some(cli.clone())).await;
    let why = format!("{text} {} does not start: No such file", cli.display());
    assert!(note.as_deref().unwrap().starts_with(&why), "{note:?}");
    assert_eq!(still_open(&own), note);
    let (_, _, note) = app_sign_in(&stack, &home).await;
    assert_eq!((note, still_open(&own)), (None, None));

    let person = noor(&mut stack).await;
    let text = "The agents on this computer may still belong to somebody else.";
    // Before its first line, after it, and no command at all.
    let speaks = "echo '{\"event\":\"cleaned\",\"text\":\"x\"}'; exit 1";
    for first in [Some("exit 1"), Some(speaks), None] {
        let (login, agents, note) = app_sign_in_by(&stack, &home, first).await;
        assert_eq!(login.profile.as_ref().unwrap().actor_id, person);
        assert!(agents.is_empty());
        assert_eq!(note.as_deref(), Some(text), "{first:?}");
        // The window reads the same at the next start.
        let handle = zack_app::sync::start(login, None, || {}).unwrap();
        assert_eq!(handle.agents.as_deref(), Some(text), "{first:?}");
    }
    // The button starts the sign-in again, and this time the agents come along.
    let (_, agents, note) = app_sign_in(&stack, &home).await;
    assert!(agents.iter().all(|a| a.ok), "{agents:?}");
    let note = note.unwrap();
    assert!(
        note.starts_with("Your agents act for you now, no longer for "),
        "{note}"
    );
    assert_eq!(still_open(&own), None);
}
/// Whatever the command could not do reaches the person, and stays until it is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn problems_of_the_command_stay_in_the_app_until_they_are_solved() {
    use zack_app::signin::still_open;
    let stack = Stack::new().await;
    let home = Temp::new();
    let root = home.0.join("zack");
    fs::create_dir_all(&root).unwrap();
    chmod(&root, 0o700);
    // Where the old file should go is something else.
    let (place, old) = (
        root.join("v1-backup"),
        root.join("ops-0123456789abcdef01234567.json"),
    );
    fs::write(&place, "not a folder").unwrap();
    fs::write(&old, "old").unwrap();
    let (login, agents, note) = app_sign_in(&stack, &home).await;
    assert!(agents.iter().all(|a| a.ok), "{agents:?}");
    let note = note.unwrap();
    assert!(
        note.starts_with("Old files of version 1 were not moved."),
        "{note}"
    );
    let handle = zack_app::sync::start(login, None, || {}).unwrap();
    assert_eq!(handle.agents, Some(note));

    fs::remove_file(&place).unwrap();
    let (_, _, note) = app_sign_in(&stack, &home).await;
    assert_eq!(
        (note, still_open(&root.join("app/profile.json"))),
        (None, None)
    );
    assert!(!old.exists());
}

/// The button on the first screen of the app: one approval in the browser, then the person is
/// signed in and the agents on this computer are connected, each with a sign-in of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_approval_opens_the_app_and_connects_the_agents() {
    use zack_app::{signin, sync};
    let stack = Stack::new().await;
    let home = Temp::new();
    let root = home.0.join("zack");
    let (login, agents, note) = app_sign_in(&stack, &home).await;
    assert_eq!(note, None);
    let named: Vec<_> = agents.iter().map(|a| (&*a.name, &*a.text, a.ok)).collect();
    assert_eq!(
        named,
        [
            ("Claude Code", "connected", true),
            ("Codex", "connected", true)
        ]
    );
    let file = signin::file(&root);
    #[cfg(unix)]
    {
        assert_eq!((mode(&file), mode(file.parent().unwrap())), (0o600, 0o700));
    }
    let agent = Cli {
        home,
        profile: Value::Null,
    };
    let profile: Value = serde_json::from_slice(&fs::read(agent.profile_path()).unwrap()).unwrap();
    let person = login.profile.clone().unwrap();
    assert_ne!(profile["actor_id"], person.actor_id.to_string());
    assert_ne!(profile["connection_id"], person.connection_id.to_string());

    // The agent suggests. Only the person decides.
    let draft = json!({ "id": Id::new_v4(), "mode": "draft", "fields": { "title": "Rotate keys" },
        "evidence": { "note": "Audit", "source_ref": format!("actor:{}", text(&profile["actor_id"])) } });
    let draft = agent.run(&["op", "issue.create"], &draft.to_string()).await;
    let draft: Value = serde_json::from_slice(&draft.stdout).unwrap();
    let decision = json!({ "id": draft["data"]["id"], "expected": draft["data"]["rev"], "decision": "approve" });
    let refused = agent
        .run(&["op", "proposal.resolve"], &decision.to_string())
        .await;
    assert!(!refused.status.success(), "an agent decided");
    let decide = async |token: &str| {
        let key = login.key.clone().unwrap();
        let path = "/api/v1/op/proposal.resolve";
        let request = signed(
            &stack.http,
            &stack.origin,
            &key,
            path,
            decision.to_string(),
            token,
        );
        let request = request
            .header("idempotency-key", format!("person-{}", Id::new_v4()))
            .bearer_auth(token);
        stack.send(request).await
    };

    // The app renews its own token, and only when it is due.
    let http = sync::http_client(&stack.origin).unwrap();
    let read = || -> Value { serde_json::from_slice(&fs::read(&file).unwrap()).unwrap() };
    // An access token names its second, so only the refresh token always differs.
    let first = read()["refresh_token"].clone();
    signin::renew(&http, &file, None).await;
    signin::renew(&http, &file, Some("another token")).await;
    assert_eq!(read()["refresh_token"], first);
    // An earlier version left the lock readable for everybody.
    let lock = file.with_file_name("profile.lock");
    fs::write(&lock, "").unwrap();
    chmod(&lock, 0o644);
    signin::renew(&http, &file, Some(&login.token)).await;
    #[cfg(unix)]
    assert_eq!(mode(&lock), 0o600);
    fs::remove_file(&lock).unwrap();
    let renewed = read();
    assert!(renewed["refresh_token"] != first && renewed["refresh_token"] != "");
    decide(text(&renewed["access_token"])).await.is(200);

    // A sign-in that ended stays ended, and says so by having no token left to renew.
    let revoke = form(&[("token", text(&renewed["refresh_token"]))]);
    let key = login.key.clone().unwrap();
    let token = text(&renewed["refresh_token"]);
    let request = signed(
        &stack.http,
        &stack.origin,
        &key,
        "/oauth/revoke",
        revoke,
        token,
    );
    stack.send(request).await.is(200);
    signin::renew(&http, &file, Some(text(&renewed["access_token"]))).await;
    assert_eq!(read()["refresh_token"], "");
    #[cfg(unix)]
    assert_eq!(mode(&lock), 0o600, "a new one too");
}

#[tokio::test]
async fn overdue_work_ends_at_startup_and_sigterm_stops_the_server() {
    let backlog = Id::new_v4();
    let mut stack = Stack::with(async |pool, ws| {
        let creator: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
             VALUES($1,'mara','mara','human','owner',$2) RETURNING id",
        )
        .bind(ws)
        .bind(OWNER)
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO issues(workspace_id,id,number,title,creator_id,status,expires_at)
             VALUES($1,$2,1,'Nobody renewed this',$3,'backlog',now()-interval '1 minute')",
        )
        .bind(ws)
        .bind(backlog)
        .bind(creator)
        .execute(pool)
        .await
        .unwrap();
    })
    .await;
    seen(&stack.log, "the first sweep", |log| {
        log.contains("backlog: 1").then_some(())
    })
    .await;
    let canceled = "SELECT count(*) FROM issues WHERE workspace_id=$1 AND status='canceled'";
    assert_eq!(stack.count(canceled).await, 1);
    let events = "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='sweep.backlog'";
    assert_eq!(stack.count(events).await, 1);

    let pid = stack.server.id().unwrap().to_string();
    let sent = Command::new("kill").args(["-TERM", &pid]).status().await;
    assert!(sent.unwrap().success());
    let ended = tokio::time::timeout(Duration::from_secs(5), stack.server.wait()).await;
    let ended = ended.expect("the sweep must not hold the process").unwrap();
    assert!(ended.success(), "{}", held(&stack.log));
}

#[path = "desktop/contacts.rs"]
mod contacts;

#[path = "flows/computers.rs"]
mod computers;
#[path = "desktop/edit.rs"]
mod edit;

#[path = "desktop/time.rs"]
mod time;
#[path = "desktop/wiki.rs"]
mod wiki;
#[path = "desktop/writes.rs"]
mod writes;
