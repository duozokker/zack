//! `zack export` against a real `zack-server` over TCP, as the runtime role under row security.
//! Needs `DATABASE_URL`. Every test owns a workspace, a server and its home directories.
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::OnceCell,
};
use zack_cli::{client::Client, profile::Store};
use zack_proto::{Id, REPLICA_KINDS};

const OWNER: &str = "mara@example.test";
const OTHER: &str = "ben@example.test";
const SECRET: &str = "CANARY_EXPORT_KEY_VALUE_7719";

/// The server of this very source tree. Cargo offers a test only the binaries of its own package.
async fn server_binary() -> &'static Path {
    static BUILT: OnceCell<PathBuf> = OnceCell::const_new();
    BUILT
        .get_or_init(|| async {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let output = Command::new(cargo)
                .args(["build", "--locked", "--workspace", "--bin", "zack-server"])
                .arg("--message-format=json")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .stderr(Stdio::inherit())
                .output()
                .await
                .expect("cargo");
            assert!(output.status.success(), "zack-server does not build");
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|m| m["target"]["name"] == "zack-server")
                .find_map(|m| m["executable"].as_str().map(PathBuf::from))
                .expect("the path of the zack-server binary")
        })
        .await
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("zack-export-{}", Id::new_v4().simple()));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Log = Arc<Mutex<String>>;
fn follow(stream: impl AsyncRead + Unpin + Send + 'static, log: Log) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut log = log.lock().unwrap();
            log.push_str(&line);
            log.push('\n');
        }
    });
}
async fn until<T>(what: &str, mut find: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(found) = find() {
            return found;
        }
        assert!(Instant::now() < end, "waited for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
fn after(text: &str, start: &str) -> Option<String> {
    let rest = &text[text.find(start)? + start.len()..];
    let end = rest.find(['\n', ' ', '"'])?;
    Some(rest[..end].to_owned())
}

/// A person in a browser.
#[derive(Clone)]
struct Person {
    origin: String,
    http: reqwest::Client,
    cookie: String,
    actor: String,
}
impl Person {
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.origin))
            .header("cookie", &self.cookie)
            .header("origin", &self.origin)
    }
    async fn op(&self, name: &str, input: Value) -> Value {
        let reply = self
            .request(reqwest::Method::POST, &format!("/api/v1/op/{name}"))
            .header("content-type", "application/json")
            .header("idempotency-key", format!("test-{}", Id::new_v4()))
            .body(input.to_string())
            .send()
            .await
            .unwrap();
        let (status, body) = (reply.status(), reply.text().await.unwrap());
        assert_eq!(status, 200, "{name} {input}: {body}");
        serde_json::from_str::<Value>(&body).unwrap()["data"].take()
    }
    /// An issue by its title and whatever else its fields should be.
    async fn issue(&self, title: &str, more: Value) -> String {
        let id = Id::new_v4().to_string();
        let mut fields = json!({ "title": title });
        for (name, value) in more.as_object().unwrap() {
            fields[name] = value.clone();
        }
        let input = json!({ "id": id, "fields": fields, "mode": "commit" });
        self.op("issue.create", input).await;
        id
    }
    async fn comment(&self, issue: &str, body: &str) {
        let input = json!({ "id": Id::new_v4(), "issue": issue, "body": body });
        self.op("issue.comment", input).await;
    }
    async fn page(&self, slug: &str, title: &str, markdown: &str, more: Value) -> String {
        let id = Id::new_v4().to_string();
        let mut input = json!({ "id": id, "expected": "0", "slug": slug, "title": title,
            "markdown": markdown, "purpose": "knowledge", "scope": "workspace" });
        for (name, value) in more.as_object().unwrap() {
            input[name] = value.clone();
        }
        self.op("page.save", input).await;
        id
    }
}

struct Stack {
    _server: Child,
    log: Log,
    origin: String,
    ws: Id,
    pool: PgPool,
    http: reqwest::Client,
}
impl Stack {
    async fn new() -> Self {
        let admin = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
        let pool = PgPool::connect(&admin).await.unwrap();
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&pool, &migrations).await.unwrap();
        let ws = Id::new_v4();
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
            .bind(ws)
            .bind(format!("w1d-export-{ws}"))
            .execute(&pool)
            .await
            .unwrap();
        let mark = if admin.contains('?') { '&' } else { '?' };
        let mut server = Command::new(server_binary().await)
            .env_clear()
            .env(
                "DATABASE_URL",
                format!("{admin}{mark}options[role]=zack_runtime"),
            )
            .env("MIGRATION_DATABASE_URL", &admin)
            .env("MIGRATIONS_DIR", &migrations)
            .env("ZACK_WORKSPACE_ID", ws.to_string())
            .env(
                "ZACK_REQUEST_SECRET_KEY",
                "c2V2ZW4tc2V2ZW4tc2V2ZW4tc2V2ZW4tc2V2ZW4tIT8=",
            )
            // Sign-in codes go to the log instead of a mail provider.
            .env("ZACK_DEV_MODE", "1")
            .env("ZACK_BIND_ADDR", "127.0.0.1:0")
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let log = Log::default();
        follow(server.stdout.take().unwrap(), log.clone());
        follow(server.stderr.take().unwrap(), log.clone());
        let address = until("the server address", || {
            let log = log.lock().unwrap();
            after(&log[log.find("listening")?..], "address=")
        })
        .await;
        Self {
            _server: server,
            log,
            origin: format!("http://{address}"),
            ws,
            pool,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap(),
        }
    }
    /// The first person becomes the owner of the empty workspace, later ones are invited.
    async fn sign_in(&self, email: &str) -> Person {
        let post = |path: &str, body: Value| {
            self.http
                .post(format!("{}{path}", self.origin))
                .header("origin", &self.origin)
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
        };
        let sent = post("/api/auth/email", json!({ "email": email }))
            .await
            .unwrap();
        assert_eq!(sent.status(), 200);
        let sent: Value = serde_json::from_str(&sent.text().await.unwrap()).unwrap();
        let line = format!("Sign-in code for {email}: ");
        let code = until("the sign-in code", || {
            after(&self.log.lock().unwrap(), &line)
        })
        .await;
        let answer = json!({ "challenge_id": sent["challenge_id"], "code": code });
        let done = post("/api/auth/verify", answer).await.unwrap();
        assert_eq!(done.status(), 200);
        let cookie = done.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let actor: Id =
            sqlx::query_scalar("SELECT id FROM actors WHERE workspace_id=$1 AND verified_email=$2")
                .bind(self.ws)
                .bind(email)
                .fetch_one(&self.pool)
                .await
                .unwrap();
        Person {
            origin: self.origin.clone(),
            http: self.http.clone(),
            cookie,
            actor: actor.to_string(),
        }
    }
    async fn invite(&self, name: &str, email: &str) -> Person {
        sqlx::query(
            "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
             VALUES($1,$2,$2,'human','member',$3)",
        )
        .bind(self.ws)
        .bind(name)
        .bind(email)
        .execute(&self.pool)
        .await
        .unwrap();
        self.sign_in(email).await
    }
    /// `zack connect` in a home of its own, approved by this person in the browser.
    async fn cli(&self, person: &Person, label: &str, private: bool) -> Cli {
        let home = Temp::new();
        fs::create_dir(home.0.join(".claude")).unwrap();
        let cli = Cli { home };
        let args = [
            "connect",
            "--url",
            &self.origin,
            "--label",
            label,
            "--no-daemon",
        ];
        let mut child = cli.command(&args).spawn().unwrap();
        let log = Log::default();
        follow(child.stdout.take().unwrap(), log.clone());
        follow(child.stderr.take().unwrap(), log.clone());
        let link = until("the approval link", || after(&log.lock().unwrap(), "Open ")).await;
        let path = link.strip_prefix(&self.origin).expect("the pinned origin");
        let page = person.request(reqwest::Method::GET, path).send().await;
        let page = page.unwrap().text().await.unwrap();
        let csrf = after(&page, "name=\"csrf\" value=\"").expect("csrf");
        // The person types the code the terminal shows.
        let code = until("the code", || after(&log.lock().unwrap(), "Code ")).await;
        let mut fields = vec![("csrf", &*csrf), ("action", "approve"), ("code", &*code)];
        if private {
            fields.push(("private", "1"));
        }
        let url = reqwest::Url::parse_with_params("http://x/", &fields).unwrap();
        let done = person
            .request(reqwest::Method::POST, path)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(url.query().unwrap().to_owned())
            .send()
            .await
            .unwrap();
        assert_eq!(done.status(), 303);
        assert!(child.wait().await.unwrap().success(), "{log:?}");
        cli
    }
}

/// One installation of the `zack` binary.
struct Cli {
    home: Temp,
}
impl Cli {
    fn command(&self, args: &[&str]) -> Command {
        self.command_of(Path::new(env!("CARGO_BIN_EXE_zack")), args)
    }
    fn command_of(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home.0)
            .env("ZACK_HOME", self.home.0.join("zack"))
            .env("ZACK_TEST_HOME", &self.home.0)
            .current_dir(&self.home.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }
    async fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().await.unwrap()
    }
    async fn export(&self, args: &[&str]) -> String {
        let output = self.run(&[&["export"], args].concat()).await;
        assert!(output.status.success(), "{}", text(&output.stderr));
        text(&output.stdout)
    }
    /// The refusal of an export that must not happen.
    async fn refused(&self, args: &[&str]) -> String {
        let output = self.run(&[&["export"], args].concat()).await;
        assert!(!output.status.success(), "{}", text(&output.stdout));
        text(&output.stderr)
    }
    fn profile(&self) -> PathBuf {
        let profiles = self.home.0.join("zack/profiles");
        fs::read_dir(profiles)
            .unwrap()
            .map(|e| e.unwrap().path().join("profile.json"))
            .find(|p| p.is_file())
            .unwrap()
    }
    fn client(&self) -> Client {
        let store = Store::open(self.home.0.join("zack")).unwrap();
        let id = store.select(None).unwrap();
        Client::open(store, &id).unwrap()
    }
    /// Sends every later request of this installation to another address.
    fn point_at(&self, origin: &str) {
        let path = self.profile();
        let mut profile: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        profile["origin"] = origin.into();
        fs::write(path, serde_json::to_vec(&profile).unwrap()).unwrap();
    }
}
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Every file below a folder with its bytes.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                found.insert(name.to_owned(), fs::read(&path).unwrap());
            }
        }
    }
    found
}
/// Follows every relative link of every Markdown file and returns how many there were.
fn links_lead_to_files(root: &Path) -> usize {
    let mut count = 0;
    for (name, bytes) in files(root) {
        if !name.ends_with(".md") {
            continue;
        }
        let content = text(&bytes);
        let mut rest = content.as_str();
        while let Some(at) = rest.find("](") {
            let escaped = rest[..at].ends_with('\\');
            rest = &rest[at + 2..];
            if escaped {
                continue;
            }
            let href = &rest[..rest
                .find(')')
                .unwrap_or_else(|| panic!("{name}: open link"))];
            if href.starts_with("http") {
                continue;
            }
            let target = root
                .join(&name)
                .parent()
                .unwrap()
                .join(href.replace("%20", " "));
            assert!(target.is_file(), "{name} leads nowhere: {href}");
            count += 1;
        }
    }
    count
}
fn read(root: &Path, start: &str) -> (String, String) {
    let all = files(root);
    let mut found = all.keys().filter(|name| name.starts_with(start));
    let name = found
        .next()
        .unwrap_or_else(|| panic!("nothing starts with {start}: {:?}", all.keys()));
    assert!(found.next().is_none(), "more than one {start}");
    (name.clone(), text(&all[name]))
}
/// The target and the unfinished folder beside it.
fn beside(home: &Path) -> Vec<String> {
    fs::read_dir(home)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("backup"))
        .collect()
}

#[tokio::test]
async fn the_folder_reads_without_zack_and_is_complete() {
    let stack = Stack::new().await;
    let mara = stack.sign_in(OWNER).await;
    let ben = stack.invite("ben", OTHER).await;
    let cli = stack.cli(&mara, "Laptop", true).await;

    let project = Id::new_v4().to_string();
    mara.op(
        "project.save",
        json!({ "id": project, "expected": "0", "name": "Website", "slug": "website", "tier": "produkt",
            "goal": "A site people trust. Plan: [[ops/deploy]]", "lead_id": mara.actor,
            "start_date": "2027-01-04", "target_date": "2027-03-01", "health": "on_track", "archived": false }),
    )
    .await;
    let milestone = Id::new_v4().to_string();
    mara.op(
        "milestone.save",
        json!({ "id": milestone, "expected": "0", "project": project, "name": "Launch", "due_on": "2027-02-15" }),
    )
    .await;
    mara.op(
        "cycle.save",
        json!({ "id": Id::new_v4(), "expected": "0", "project": project, "name": "Sprint 1",
            "start": "2027-01-04", "end": "2027-01-15" }),
    )
    .await;
    let label = Id::new_v4().to_string();
    mara.op(
        "label.save",
        json!({ "id": label, "expected": "0", "name": "office", "color": "#888888" }),
    )
    .await;

    let office = mara.issue("Office", json!({ "project": project })).await;
    let printer = mara
        .issue(
            "Fix the printer",
            json!({ "project": project, "parent": office, "priority": "high", "assignee": mara.actor,
                "labels": [label], "milestone": milestone, "due_on": "2027-01-05",
                "body": "Toner is in [[ops/deploy|the runbook]]. Part of {Z-1}. Code: `[[ops/deploy]]`" }),
        )
        .await;
    mara.comment(&printer, "Ordered a drum, see [[ops/deploy]].")
        .await;
    mara.comment(&printer, "It arrives Friday.").await;
    let paper = mara.issue("Buy paper", json!({})).await;
    mara.op(
        "issue.relate",
        json!({ "id": paper, "expected": "1", "to": printer, "relation": "blocks", "remove": false }),
    )
    .await;

    // Titles from hell. The server takes at most 180 characters.
    let hell = [
        "../../x".to_owned(),
        "/etc/passwd".to_owned(),
        "CON".to_owned(),
        "a/b".to_owned(),
        "x".repeat(180),
        "🚀".repeat(180),
        "🚀🚀".to_owned(),
        "Same title".to_owned(),
        "Same title".to_owned(),
        "שלום \u{202e}txt.exe".to_owned(),
        "a](b) <script>".to_owned(),
        "Über die Maße".to_owned(),
    ];
    for title in &hell {
        mara.issue(title, json!({})).await;
    }
    mara.issue("Mara keeps this", json!({ "scope": "private" }))
        .await;
    ben.issue("Ben keeps this", json!({ "scope": "private" }))
        .await;
    ben.page(
        "bens-notes",
        "Ben's notes",
        "Only Ben.",
        json!({ "scope": "private" }),
    )
    .await;

    let page = mara
        .page(
            "ops/deploy",
            "Deploy",
            "# Deploy\n\nSee {Z-2} and [[con]].\n",
            json!({ "project": project }),
        )
        .await;
    mara.page(
        "con",
        "CON",
        "Back to [[ops/deploy]] and [[Z-2]].",
        json!({}),
    )
    .await;
    mara.page(
        "ops",
        "Ops",
        "---\ntags: [office]\n---\n# Ops\n\n```\n[[con]]\n```\nand [[nowhere]]",
        json!({}),
    )
    .await;
    mara.op(
        "fact.record",
        json!({ "id": Id::new_v4(), "page": page, "kind": "decision", "text": "Deploys happen on Tuesdays, see {Z-2}.",
            "source_ref": "Z-2", "valid_from": "2027-01-04T09:00:00Z" }),
    )
    .await;

    // A key whose value the export must not know.
    let agent = cli.client().profile().actor_id.to_string();
    mara.op(
        "key.collection",
        json!({ "id": Id::new_v4(), "expected": "0", "slug": "mail", "purpose": "Outgoing mail",
            "visible_to": [agent], "writers": [agent], "approvers": [mara.actor] }),
    )
    .await;
    let mut set = cli.command(&["keys", "set", "mail/MAIL_API_KEY"]);
    let mut child = set.stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(SECRET.as_bytes()).await.unwrap();
    drop(stdin);
    assert!(child.wait().await.unwrap().success());

    let home = &cli.home.0;
    let said = cli.export(&["zack-backup"]).await;
    let out = home.join("zack-backup");
    assert!(
        said.starts_with("16 issues, 1 project, 3 pages in zack-backup\n"),
        "{said}"
    );
    assert!(said.contains("Not in it: history, key values"), "{said}");

    // An issue, its comments and the linked page, as a person finds them.
    let (name, issue) = read(&out, "projects/website/Z-2 ");
    assert_eq!(name, "projects/website/Z-2 fix-the-printer.md");
    for line in [
        "# Z-2 Fix the printer\n",
        "- Status: ",
        "- Priority: High\n",
        "- Person: ",
        "- Project: [Website](README.md)\n",
        "- Labels: office\n",
        "- Due: 2027-01-05\n",
        "- Milestone: Launch\n",
        "- Parent: [Z-1 Office](Z-1%20office.md)\n",
        "Toner is in [the runbook](../../wiki/ops/deploy.md). Part of [Z-1 Office](Z-1%20office.md). Code: `[[ops/deploy]]`",
        "- Blocked by [Z-3 Buy paper](../../issues/Z-3%20buy-paper.md)\n",
        "## Comments\n",
        "Ordered a drum, see [Deploy](../../wiki/ops/deploy.md).",
    ] {
        assert!(issue.contains(line), "{line} missing in\n{issue}");
    }
    let drum = issue.find("Ordered a drum").unwrap();
    assert!(drum < issue.find("It arrives Friday.").unwrap(), "{issue}");
    let (_, parent) = read(&out, "projects/website/Z-1 ");
    assert!(
        parent.contains("## Sub-issues\n\n- [Z-2 Fix the printer](Z-2%20fix-the-printer.md) · "),
        "{parent}"
    );
    let (_, page) = read(&out, "wiki/ops/deploy.md");
    assert!(
        page.contains("See [Z-2 Fix the printer](../../projects/website/Z-2%20fix-the-printer.md) and [CON](../con_.md)."),
        "{page}"
    );
    assert_eq!(page.matches("# Deploy\n").count(), 1, "{page}");
    let (_, ops) = read(&out, "wiki/ops.md");
    assert!(ops.contains("```\n[[con]]\n```\nand [[nowhere]]"), "{ops}");
    // Front matter opens the file, and the title under it stands once.
    assert!(
        ops.starts_with("---\ntags: [office]\n---\n# Ops\n"),
        "{ops}"
    );
    assert_eq!(ops.matches("# Ops\n").count(), 1, "{ops}");
    let (_, project_readme) = read(&out, "projects/website/README.md");
    for line in [
        "Plan: [Deploy](../../wiki/ops/deploy.md)",
        "- Start: 2027-01-04\n",
        "- Target: 2027-03-01\n",
        "- Launch · due 2027-02-15\n",
        "- Sprint 1 · 2027-01-04 to 2027-01-15\n",
        "[Z-2 Fix the printer](Z-2%20fix-the-printer.md)",
    ] {
        assert!(project_readme.contains(line), "{line}\n{project_readme}");
    }
    let (_, facts) = read(&out, "memory/facts.md");
    for line in [
        "## [Deploy](../wiki/ops/deploy.md)",
        "- **Decision** · ",
        "Deploys happen on Tuesdays",
        "  Source: [Z-2 Fix the printer](../projects/website/Z-2%20fix-the-printer.md)",
    ] {
        assert!(facts.contains(line), "{line}\n{facts}");
    }
    let (_, readme) = read(&out, "README.md");
    for line in [
        "16 issues, 1 project, 3 pages. Newest change: ",
        "Not in it: history, key values, linked files, archived items, other people's private",
    ] {
        assert!(readme.contains(line), "{line}\n{readme}");
    }
    assert!(links_lead_to_files(&out) > 25);

    // Names are safe on every system, and every issue kept its own file.
    let all = files(&out);
    let mut lower = BTreeSet::new();
    let mut issues = 0;
    for name in all.keys() {
        assert!(lower.insert(name.to_lowercase()), "twice: {name}");
        for part in name.split('/') {
            assert!(part.chars().count() <= 80 && part.len() <= 255, "{part}");
            assert!(
                !part.contains(['<', '>', ':', '"', '\\', '|', '?', '*', '\u{202e}']),
                "{part}"
            );
            assert!(!part.ends_with(['.', ' ']), "{part}");
        }
        issues += usize::from(name.rsplit('/').next().unwrap().starts_with("Z-"));
    }
    assert_eq!(issues, 16);

    // Private things: her own are in, his are nowhere. No value of a key anywhere.
    let everything: String = all.values().map(|bytes| text(bytes)).collect();
    assert!(everything.contains("Mara keeps this"));
    assert!(!everything.contains("Ben keeps this"));
    assert!(!everything.contains("Ben's notes"));
    assert!(!everything.contains(SECRET));
    assert!(everything.contains("mail/MAIL_API_KEY"), "the name stays");

    // Only the owner of this machine reads it.
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&out), 0o700);
    assert_eq!(mode(&out.join("projects/website")), 0o700);
    assert_eq!(mode(&out.join(&name)), 0o600);
    assert_eq!(mode(&out.join("data/issue.json")), 0o600);

    // Per kind as many rows as the server hands this connection, each one unchanged.
    let client = cli.client();
    let mut served: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut target = "/api/v1/sync?since=0&limit=500".to_owned();
    loop {
        let page: Value = serde_json::from_slice(&client.get(&target).await.unwrap()).unwrap();
        for row in page["objects"].as_array().unwrap() {
            let kind = row["kind"].as_str().unwrap().to_owned();
            served.entry(kind).or_default().push(row.clone());
        }
        if page["more"] != true {
            break;
        }
        let cursor = page["cursor"].as_str().unwrap();
        target = format!("/api/v1/sync?since=0&limit=500&cursor={cursor}");
    }
    for kind in REPLICA_KINDS.split_whitespace() {
        let written: Vec<Value> =
            serde_json::from_slice(&all[&format!("data/{kind}.json")]).unwrap();
        let served = served.remove(kind).unwrap_or_default();
        assert_eq!(written, served, "{kind}");
    }
    assert!(served.is_empty(), "{:?}", served.keys());
    for (kind, sql) in [
        (
            "project",
            "SELECT count(*) FROM projects WHERE workspace_id=$1",
        ),
        (
            "page",
            "SELECT count(*) FROM pages WHERE workspace_id=$1 AND (scope='workspace' OR slug<>'bens-notes')",
        ),
        (
            "issue",
            "SELECT count(*) FROM issues WHERE workspace_id=$1 AND title<>'Ben keeps this'",
        ),
        (
            "comment",
            "SELECT count(*) FROM comments WHERE workspace_id=$1",
        ),
    ] {
        let there: i64 = sqlx::query_scalar(sql)
            .bind(stack.ws)
            .fetch_one(&stack.pool)
            .await
            .unwrap();
        let written: Vec<Value> =
            serde_json::from_slice(&all[&format!("data/{kind}.json")]).unwrap();
        assert_eq!(written.len() as i64, there, "{kind}");
    }

    // The same data gives the same bytes, so the folder can live in git.
    cli.export(&["again"]).await;
    let again = files(&home.join("again"));
    assert_eq!(
        again.keys().collect::<Vec<_>>(),
        all.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in &again {
        assert_eq!(text(bytes), text(&all[name]), "{name}");
    }

    // Who may not read her private things gets none.
    let plain = stack.cli(&mara, "Server", false).await;
    plain.export(&["zack-backup"]).await;
    let without: String = files(&plain.home.0.join("zack-backup"))
        .values()
        .map(|bytes| text(bytes))
        .collect();
    assert!(!without.contains("Mara keeps this"));
    assert!(without.contains("Fix the printer"));
}

/// What the gate between `zack` and the server does with the second page of the list.
#[derive(Clone, Copy, PartialEq)]
enum Gate {
    Hold,
    SignOut,
}

/// Forwards to the server, and on the second page does what `gate` says.
async fn gate(stack: &Stack, gate: Gate) -> (String, Arc<Mutex<bool>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let reached = Arc::new(Mutex::new(false));
    let (upstream, http, pool, ws) = (
        stack.origin.clone(),
        stack.http.clone(),
        stack.pool.clone(),
        stack.ws,
    );
    let seen = reached.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (upstream, http, pool, seen) =
                (upstream.clone(), http.clone(), pool.clone(), seen.clone());
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                while let Some((method, target, headers, body)) = receive(&mut stream).await {
                    if target.contains("cursor=") {
                        *seen.lock().unwrap() = true;
                        if gate == Gate::Hold {
                            std::future::pending::<()>().await;
                        }
                        sqlx::query(
                            "UPDATE connections SET revoked_at=now() WHERE workspace_id=$1",
                        )
                        .bind(ws)
                        .execute(&pool)
                        .await
                        .unwrap();
                    }
                    let mut request = http.request(method, format!("{upstream}{target}"));
                    for (name, value) in headers {
                        if !["host", "content-length", "connection"].contains(&name.as_str()) {
                            request = request.header(name, value);
                        }
                    }
                    let reply = request.body(body).send().await.unwrap();
                    let status = reply.status().as_u16();
                    let body = reply.bytes().await.unwrap();
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        body.len()
                    );
                    let sent = stream.get_mut().write_all(head.as_bytes()).await;
                    if sent.is_err() || stream.get_mut().write_all(&body).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (origin, reached)
}
type Received = (reqwest::Method, String, Vec<(String, String)>, Vec<u8>);
async fn receive(stream: &mut BufReader<TcpStream>) -> Option<Received> {
    let mut line = String::new();
    if stream.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut first = line.split(' ');
    let method = first.next()?.parse().ok()?;
    let target = first.next()?.to_owned();
    let mut headers = vec![];
    let mut length = 0;
    loop {
        line.clear();
        stream.read_line(&mut line).await.ok()?;
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            break;
        };
        let name = name.to_ascii_lowercase();
        if name == "content-length" {
            length = value.parse().ok()?;
        }
        headers.push((name, value.to_owned()));
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    Some((method, target, headers, body))
}

#[tokio::test]
async fn a_half_export_never_takes_the_final_name() {
    let stack = Stack::new().await;
    let mara = stack.sign_in(OWNER).await;
    let cli = stack.cli(&mara, "Laptop", false).await;
    // More than one page of the list.
    let body = "A line that takes some room on the disk. ".repeat(20);
    for batch in 0..21 {
        let mut tasks = tokio::task::JoinSet::new();
        for n in 0..10 {
            let (mara, body) = (mara.clone(), body.clone());
            tasks.spawn(async move {
                mara.issue(&format!("Issue {batch}-{n}"), json!({ "body": body }))
                    .await
            });
        }
        tasks.join_all().await;
    }
    let home = cli.home.0.clone();

    // Disk full: no file may grow beyond one block.
    let zack = env!("CARGO_BIN_EXE_zack");
    let script = "trap '' XFSZ; ulimit -f 1; exec \"$0\" export zack-backup";
    let full = cli
        .command_of(Path::new("sh"), &["-c", script, zack])
        .output()
        .await
        .unwrap();
    assert!(!full.status.success());
    assert!(
        text(&full.stderr).contains("data: "),
        "{}",
        text(&full.stderr)
    );
    assert_eq!(beside(&home), Vec::<String>::new());

    // Killed halfway: nothing has the final name, and the next run says what is in the way.
    let (origin, reached) = gate(&stack, Gate::Hold).await;
    cli.point_at(&origin);
    let mut child = cli.command(&["export", "zack-backup"]).spawn().unwrap();
    until("the second page", || reached.lock().unwrap().then_some(())).await;
    // A second export while the first one runs is turned away the same way.
    let why = cli.refused(&["zack-backup"]).await;
    assert!(why.contains("zack-backup.unfinished"), "{why}");
    child.kill().await.unwrap();
    assert_eq!(beside(&home), ["zack-backup.unfinished"]);
    let unfinished = home.join("zack-backup.unfinished");
    let mode = fs::metadata(&unfinished).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    cli.point_at(&stack.origin);
    let why = cli.refused(&["zack-backup"]).await;
    assert!(why.contains("Delete it"), "{why}");
    fs::remove_dir_all(&unfinished).unwrap();

    // An empty folder is as good as none. One with something in it stays as it is.
    fs::create_dir(home.join("zack-backup")).unwrap();
    let said = cli.export(&["zack-backup"]).await;
    assert!(
        said.starts_with("210 issues, 0 projects, 0 pages"),
        "{said}"
    );
    let before = files(&home.join("zack-backup"));
    let why = cli.refused(&["zack-backup"]).await;
    assert!(why.contains("zack-backup is not empty."), "{why}");
    assert!(files(&home.join("zack-backup")) == before);
    fs::write(home.join("backup-file"), "keep").unwrap();
    cli.refused(&["backup-file"]).await;
    assert_eq!(
        fs::read_to_string(home.join("backup-file")).unwrap(),
        "keep"
    );
    assert!(cli.refused(&["."]).await.contains("folder of its own"));

    // Signed out halfway. This ends the sign-in, so it comes last.
    fs::remove_dir_all(home.join("zack-backup")).unwrap();
    fs::remove_file(home.join("backup-file")).unwrap();
    let (origin, reached) = gate(&stack, Gate::SignOut).await;
    cli.point_at(&origin);
    let why = cli.refused(&["zack-backup"]).await;
    assert!(*reached.lock().unwrap());
    assert!(why.contains("Sign-in has ended"), "{why}");
    assert_eq!(beside(&home), Vec::<String>::new());
}
