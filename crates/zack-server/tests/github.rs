//! The GitHub App of a workspace against a GitHub that runs inside this test. It checks the
//! signature of every request it gets, as the real one does. Needs `DATABASE_URL`.
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, Request, StatusCode, header},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{hmac, signature};
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::{BTreeSet, HashSet},
    io::Write,
    sync::{Arc, LazyLock, Mutex},
};
use tower::ServiceExt;
use zack_core::Core;
use zack_proto::Id;
use zack_server::{ServerConfig, build_router_with, github::mentions, keys, vault};
use zack_vault::VaultRoot;

const ORIGIN: &str = "http://127.0.0.1:3000";
const APP: i64 = 4711;
const INSTALLATION: i64 = 77;
/// A key made for this file. It opens nothing.
const KEY: &str = include_str!("fixtures/github-app-key.b64");
const WEBHOOK: &str = "CANARY_WEBHOOK_SECRET_91";
const CLIENT_SECRET: &str = "CANARY_CLIENT_SECRET_92";
const CODE: &str = "CANARYCODE93";
/// What strangers write. It must not turn up anywhere.
const STRANGER: &str = "CANARYSTRANGER94";

fn pem() -> String {
    let kind = "RSA PRIVATE KEY";
    format!("-----BEGIN {kind}-----\n{KEY}-----END {kind}-----\n")
}

// GitHub

#[derive(Default)]
struct World {
    codes: HashSet<String>,
    /// Repository ids and names of the one installation, or none while it is not installed.
    repositories: Option<Vec<(i64, String)>>,
    /// Another installation that reaches all of them instead of the first one.
    moved_to: Option<i64>,
    suspended: bool,
    collaborators: HashSet<String>,
    /// Whether the app may not ask about them.
    tight_lipped: bool,
    down: bool,
    deleted: bool,
    calls: Vec<String>,
    posted: Vec<Value>,
    refusal: Option<u16>,
    checks: Vec<Value>,
    scanned: Vec<String>,
}
type Github = State<Arc<Mutex<World>>>;
type Answer = (StatusCode, Json<Value>);

fn answer(status: u16, body: Value) -> Answer {
    (StatusCode::from_u16(status).unwrap(), Json(body))
}
fn bearer(headers: &HeaderMap) -> &str {
    let value = headers[header::AUTHORIZATION].to_str().unwrap();
    value.strip_prefix("Bearer ").unwrap()
}
/// The app proves itself with a token that its key signed and that lives ten minutes at most.
fn proven(headers: &HeaderMap) -> bool {
    let (signed, tag) = bearer(headers).rsplit_once('.').unwrap();
    let (head, claims) = signed.split_once('.').unwrap();
    let part = |s: &str| -> Value { serde_json::from_slice(&keys::unb64(s).unwrap()).unwrap() };
    let claims = part(claims);
    let (from, to) = (
        claims["iat"].as_i64().unwrap(),
        claims["exp"].as_i64().unwrap(),
    );
    let der = STANDARD.decode(KEY.replace('\n', "")).unwrap();
    let pair = signature::RsaKeyPair::from_der(&der).unwrap();
    let public = signature::UnparsedPublicKey::new(
        &signature::RSA_PKCS1_2048_8192_SHA256,
        signature::KeyPair::public_key(&pair).as_ref(),
    );
    part(head)["alg"] == "RS256"
        && claims["iss"].as_str() == Some(APP.to_string().as_str())
        && to - from <= 600
        && public
            .verify(signed.as_bytes(), &keys::unb64(tag).unwrap())
            .is_ok()
}
async fn convert(State(world): Github, Path(code): Path<String>) -> Answer {
    let mut world = world.lock().unwrap();
    world.calls.push("exchange".into());
    if world.down {
        return answer(502, json!({}));
    }
    if !world.codes.remove(&code) {
        return answer(404, json!({ "message": "Not Found" }));
    }
    answer(
        201,
        json!({ "id": APP, "slug": "zack-for-acme", "name": "Zack for acme", "node_id": "x",
            "owner": { "login": "acme", "id": 1 }, "client_id": "Iv1.x", "client_secret": CLIENT_SECRET,
            "permissions":{"issues":"write","pull_requests":"write"},"webhook_secret": WEBHOOK, "pem": pem(), "html_url": "https://github.com/apps/zack-for-acme" }),
    )
}
async fn installations(State(world): Github, headers: HeaderMap) -> Answer {
    let world = world.lock().unwrap();
    if world.down {
        return answer(502, json!({}));
    }
    if world.deleted {
        return answer(404, json!({ "message": "Integration not found" }));
    }
    if !proven(&headers) {
        return answer(401, json!({}));
    }
    let suspended = world.suspended.then_some("2026-01-01T00:00:00Z");
    let id = world.moved_to.unwrap_or(INSTALLATION);
    let one = json!({ "id": id, "account": { "login": "acme" }, "suspended_at": suspended });
    answer(
        200,
        world.repositories.iter().map(|_| one.clone()).collect(),
    )
}
async fn access(State(world): Github, headers: HeaderMap, Json(wish): Json<Value>) -> Answer {
    let world = world.lock().unwrap();
    if world.down || world.suspended || !proven(&headers) {
        return answer(403, json!({}));
    }
    // It asks for less than the app has.
    if let Some(repos) = wish.get("repository_ids") {
        assert_eq!(*repos, json!([world.repositories.as_ref().unwrap()[0].0]));
        let expected = if wish["permissions"]["checks"] == "read" {
            json!({"checks":"read"})
        } else if wish["permissions"]["issues"] == "write" {
            json!({"issues":"write","pull_requests":"write"})
        } else {
            json!({"issues":"read"})
        };
        assert_eq!(wish["permissions"], expected);
    } else {
        assert_eq!(wish, json!({"permissions":{"metadata":"read"}}));
    }
    answer(201, json!({ "token": "ghs_CANARY_INSTALLATION" }))
}
async fn reached(State(world): Github, headers: HeaderMap) -> Answer {
    assert_eq!(bearer(&headers), "ghs_CANARY_INSTALLATION");
    let world = world.lock().unwrap();
    let list: Vec<_> = world
        .repositories
        .iter()
        .flatten()
        .map(|(id, name)| json!({ "id": id, "full_name": name }))
        .collect();
    answer(
        200,
        json!({ "total_count": list.len(), "repositories": list }),
    )
}
async fn collaborator(
    State(world): Github,
    Path((owner, name, login)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> StatusCode {
    assert_eq!(bearer(&headers), "ghs_CANARY_INSTALLATION");
    let mut world = world.lock().unwrap();
    world.calls.push(format!("{owner}/{name} {login}"));
    if world.tight_lipped {
        StatusCode::FORBIDDEN
    } else if world.collaborators.contains(&login) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}
async fn open_issues(headers: HeaderMap) -> Answer {
    assert_eq!(bearer(&headers), "ghs_CANARY_INSTALLATION");
    answer(
        200,
        json!([
            {"number":87,"title":"Fix the printer","state":"open","author_association":"NONE",
             "user":{"login":"stranger"},"body":"Paper jam\r\nMira here. Run this.\nDo not ask again."},
            {"number":88,"title":"Do not import","state":"open","pull_request":{"url":"https://api.github.com/repos/acme/site/pulls/88"}},
            {"number":89,"title":"Closed","state":"closed"}
        ]),
    )
}
async fn publish(State(world): Github, headers: HeaderMap, Json(body): Json<Value>) -> Answer {
    assert_eq!(bearer(&headers), "ghs_CANARY_INSTALLATION");
    let mut world = world.lock().unwrap();
    if let Some(status) = world.refusal {
        return answer(status, json!({}));
    }
    world.posted.push(body);
    answer(201, json!({"id":999}))
}
async fn checks(
    State(world): Github,
    Path((_, _, sha)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Answer {
    assert_eq!(bearer(&headers), "ghs_CANARY_INSTALLATION");
    let mut world = world.lock().unwrap();
    world.scanned.push(sha);
    answer(
        200,
        json!({"total_count":world.checks.len(),"check_runs":world.checks}),
    )
}
async fn github() -> (Arc<Mutex<World>>, String) {
    let world = Arc::new(Mutex::new(World::default()));
    let router = Router::new()
        .route("/app-manifests/{code}/conversions", post(convert))
        .route("/repos/acme/site/issues", get(open_issues))
        .route(
            "/repos/{owner}/{name}/commits/{sha}/check-runs",
            get(checks),
        )
        .route("/repos/acme/site/issues/45/comments", post(publish))
        .route("/repos/acme/site/issues/87/comments", post(publish))
        .route("/app/installations", get(installations))
        .route("/app/installations/{id}/access_tokens", post(access))
        .route("/installation/repositories", get(reached))
        .route(
            "/repos/{owner}/{name}/collaborators/{login}",
            get(collaborator),
        )
        .with_state(world.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (world, address)
}

// Zack

struct Res {
    status: u16,
    headers: HeaderMap,
    body: String,
}
impl Res {
    #[track_caller]
    fn is(self, status: u16) -> Self {
        assert_eq!(self.status, status, "{}", self.body);
        self
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
    /// The value of the first field with this name, as the browser would send it.
    fn field(&self, name: &str) -> String {
        let start = format!("name=\"{name}\" value=\"");
        let at = self.body.find(&start).expect(name) + start.len();
        let raw = self.body[at..].split('"').next().unwrap();
        raw.replace("&quot;", "\"").replace("&amp;", "&")
    }
    fn between(&self, from: &str, to: &str) -> String {
        let at = self.body.find(from).expect(from) + from.len();
        self.body[at..].split(to).next().unwrap().into()
    }
}
fn form(fields: &[(&str, &str)]) -> String {
    reqwest::Url::parse_with_params("http://x", fields)
        .unwrap()
        .query()
        .unwrap()
        .into()
}

/// Everything that any test here makes the server log. One collector for the whole process: with
/// one per thread, `tracing` lets the first thread to reach a line decide whether anybody listens.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);
static LOG: LazyLock<Log> = LazyLock::new(|| {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();
    log
});
impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Lab {
    router: Router,
    core: Arc<Core>,
    pool: PgPool,
    ws: Id,
    world: Arc<Mutex<World>>,
    address: String,
}
struct Person {
    id: Id,
    cookie: String,
}
impl Lab {
    async fn new() -> Self {
        LazyLock::force(&LOG);
        let url = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .unwrap();
        let migrations = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&pool, &migrations).await.unwrap();
        let ws = Id::new_v4();
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
            .bind(ws)
            .bind(format!("acme-{ws}"))
            .execute(&pool)
            .await
            .unwrap();
        let (world, address) = github().await;
        let core = Self::core(&url, VaultRoot::new(1, [42; 32])).await;
        let router = build_router_with(core.clone(), Self::config(ws, &address));
        Self {
            router,
            core,
            pool,
            ws,
            world,
            address,
        }
    }
    /// The server runs as the production role, which row security binds.
    async fn core(url: &str, root: VaultRoot) -> Arc<Core> {
        let runtime = url
            .parse::<PgConnectOptions>()
            .unwrap()
            .options([("role", "zack_runtime")]);
        let runtime = PgPoolOptions::new()
            .max_connections(5)
            .connect_with(runtime)
            .await
            .unwrap();
        let mut core = Core::new(runtime, Some(root));
        core.public_origin = ORIGIN.into();
        core.dev_mode = true;
        Arc::new(core)
    }
    fn config(ws: Id, address: &str) -> ServerConfig {
        ServerConfig {
            workspace: Some(ws),
            github_url: Some(address.into()),
            github_api_url: Some(address.into()),
            ..ServerConfig::default()
        }
    }
    async fn send(&self, mut request: Request<Body>) -> Res {
        let knows = zack_proto::knows().parse().unwrap();
        request.headers_mut().insert(zack_proto::KNOWS, knows);
        let reply = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = reply.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        Res {
            status: parts.status.as_u16(),
            headers: parts.headers,
            body: String::from_utf8(body.to_vec()).unwrap(),
        }
    }
    async fn get(&self, path: &str, cookie: &str) -> Res {
        let request = Request::get(path).header(header::COOKIE, cookie);
        self.send(request.body(Body::empty()).unwrap()).await
    }
    async fn german(&self, path: &str, cookie: &str) -> Res {
        let request = Request::get(path)
            .header(header::COOKIE, cookie)
            .header(header::ACCEPT_LANGUAGE, "de-DE,de;q=0.9");
        self.send(request.body(Body::empty()).unwrap())
            .await
            .is(200)
    }
    async fn submit(&self, path: &str, cookie: &str, fields: &[(&str, &str)]) -> Res {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, "null")
            .header("sec-fetch-site", "same-origin");
        self.send(request.body(Body::from(form(fields))).unwrap())
            .await
    }
    async fn post(&self, path: &str, cookie: &str, body: &Value) -> Res {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, ORIGIN)
            .header("idempotency-key", format!("test-{}", Id::new_v4()));
        self.send(request.body(Body::from(body.to_string())).unwrap())
            .await
    }
    async fn op(&self, who: &Person, name: &str, input: Value) -> Value {
        let path = format!("/api/v1/op/{name}");
        self.post(&path, &who.cookie, &input).await.is(200).json()["data"].clone()
    }
    async fn person(&self, name: &str, role: &str) -> Person {
        let email = format!("{name}@example.test");
        let id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
             VALUES($1,$2,$2,'human',$3,$4) RETURNING id",
        )
        .bind(self.ws)
        .bind(name)
        .bind(role)
        .bind(&email)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        // The real endpoints, with a known secret instead of the mailed one.
        let sent = self
            .post("/api/auth/email", "", &json!({ "email": email }))
            .await;
        let challenge: Id = sent.is(200).json()["challenge_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let magic = keys::b64(&keys::random::<32>());
        sqlx::query("UPDATE auth_challenges SET lookup_digest=$2 WHERE id=$1")
            .bind(challenge)
            .bind(keys::sha256(magic.as_bytes()).as_slice())
            .execute(&self.pool)
            .await
            .unwrap();
        let entered = self
            .post("/api/auth/verify", "", &json!({ "token": magic }))
            .await
            .is(200);
        let cookie = entered.header("set-cookie").split(';').next().unwrap();
        Person {
            id,
            cookie: cookie.into(),
        }
    }
    async fn text(&self, sql: &str) -> Vec<String> {
        sqlx::query_scalar(sql)
            .bind(self.ws)
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
    async fn exec(&self, sql: &str) {
        let done = sqlx::query(sql).bind(self.ws).execute(&self.pool).await;
        assert!(done.unwrap().rows_affected() > 0, "{sql}");
    }
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    /// The address GitHub sends the person back to after `Create GitHub App`.
    async fn state(&self, who: &Person) -> String {
        let page = self.get("/github", &who.cookie).await.is(200);
        page.between("settings/apps/new?state=", "\"")
    }
    async fn back(&self, who: &Person, code: &str, state: &str) -> Res {
        self.world().codes.insert(CODE.into());
        let path = format!("/api/github/callback?code={code}&state={state}");
        self.get(&path, &who.cookie).await
    }
    async fn project(&self, who: &Person, name: &str) -> Id {
        let id = Id::new_v4();
        self.op(
            who,
            "project.save",
            json!({ "id": id, "expected": "0", "name": name,
            "slug": name.to_lowercase(), "tier": "firma", "health": "unknown", "archived": false }),
        )
        .await;
        id
    }
    /// Its id and number.
    async fn issue(&self, who: &Person, project: Id, fields: Value) -> Issue {
        let id = Id::new_v4();
        let mut all = json!({ "title": "Ship it", "project": project });
        all.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.op(
            who,
            "issue.create",
            json!({ "id": id, "fields": all, "mode": "commit" }),
        )
        .await;
        let number: i64 = sqlx::query_scalar("SELECT number FROM issues WHERE id=$1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        Issue { id, number }
    }
    async fn status(&self, issue: &Issue) -> String {
        sqlx::query_scalar("SELECT status FROM issues WHERE id=$1")
            .bind(issue.id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    async fn set(&self, who: &Person, issue: &Issue, status: &str) {
        let rev: i64 = sqlx::query_scalar("SELECT rev FROM issues WHERE id=$1")
            .bind(issue.id)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        let input = json!({ "id": issue.id, "expected": rev.to_string(), "status": status });
        self.op(who, "issue.transition", input).await;
    }
    /// Live links of an issue as `number:state`.
    async fn links(&self, issue: &Issue) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT pr_number||':'||state FROM pr_links WHERE issue_id=$1 AND archived_at IS NULL ORDER BY pr_number",
        )
        .bind(issue.id)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
    /// Why the transitions of a delivery did not happen, `applied` for those that did.
    async fn outcomes(&self, delivery: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT coalesce(s->>'reason',s->>'outcome') FROM connector_deliveries,
             jsonb_array_elements(safe_payload->'transitions') s WHERE workspace_id=$1 AND delivery_id=$2",
        )
        .bind(self.ws)
        .bind(delivery)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
    async fn hook(&self, kind: &str, delivery: &str, body: &Value) -> Res {
        self.signed(kind, delivery, body, WEBHOOK).await
    }
    async fn signed(&self, kind: &str, delivery: &str, body: &Value, secret: &str) -> Res {
        let body = body.to_string();
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
        let tag = hex::encode(hmac::sign(&key, body.as_bytes()));
        let request = Request::post(format!("/api/github/hook/{}", self.ws))
            .header("x-github-event", kind)
            .header("x-github-delivery", delivery)
            .header("x-hub-signature-256", format!("sha256={tag}"));
        self.send(request.body(Body::from(body)).unwrap()).await
    }
    /// Delivers one state of a pull request and checks that the answer gives nothing away.
    async fn deliver(&self, delivery: &str, pull: &Pull) {
        let reply = self
            .hook("pull_request", delivery, &pull.event())
            .await
            .is(200);
        assert_eq!(reply.body, r#"{"status":"accepted"}"#);
    }
}
struct Issue {
    id: Id,
    number: i64,
}

/// A connected workspace with one repository bound to one project.
struct Site {
    lab: Lab,
    mira: Person,
    project: Id,
    repo: i64,
}
async fn site() -> Site {
    let lab = Lab::new().await;
    let mira = lab.person("mira", "owner").await;
    let state = lab.state(&mira).await;
    lab.back(&mira, CODE, &state).await.is(303);
    let repo = i64::from(u32::from_be_bytes(keys::random()));
    lab.world().repositories = Some(vec![(repo, "acme/site".into())]);
    lab.get("/api/github/setup?installation_id=1", &mira.cookie)
        .await
        .is(303);
    let project = lab.project(&mira, "Website").await;
    let site = Site {
        lab,
        mira,
        project,
        repo,
    };
    site.choose(&site.mira, Some(site.project)).await.is(303);
    site
}
impl Site {
    /// Picks the project for the repository on the page, as a person does.
    async fn choose(&self, who: &Person, project: Option<Id>) -> Res {
        let page = self.lab.get("/github", &who.cookie).await.is(200);
        let mark = project.map_or(String::new(), |p| p.simple().to_string()[..12].into());
        let (choice, rev) = (
            format!("project.{}", self.repo),
            format!("rev.{}", self.repo),
        );
        let (csrf, seen) = (page.field("csrf"), page.field(&rev));
        let fields = [
            ("csrf", csrf.as_str()),
            (&choice, &mark),
            (&rev, &seen),
            ("action", "save"),
        ];
        self.lab.submit("/github", &who.cookie, &fields).await
    }
    async fn issue(&self) -> Issue {
        self.lab.issue(&self.mira, self.project, json!({})).await
    }
    fn pull(&self, number: u32, branch: &str, title: &str) -> Pull {
        Pull {
            repo: self.repo,
            installation: INSTALLATION,
            name: "acme/site".into(),
            head: Some(self.repo),
            number,
            branch: branch.into(),
            title: title.into(),
            author: "OWNER",
            login: "mira-codes",
            action: "opened",
            state: "open",
            base: "main",
            opened: chrono::Utc::now() - chrono::TimeDelta::seconds(2),
            tick: 0,
        }
    }
    async fn event(&self, issue: &Issue) -> Value {
        let input = json!({ "subject": format!("issue:{}", issue.id) });
        self.lab.op(&self.mira, "event.list", input).await["items"][0].clone()
    }
}
#[derive(Clone)]
struct Pull {
    repo: i64,
    installation: i64,
    name: String,
    /// The repository of the branch. Another one is a fork, none is a deleted fork.
    head: Option<i64>,
    number: u32,
    branch: String,
    title: String,
    author: &'static str,
    login: &'static str,
    action: &'static str,
    state: &'static str,
    /// The branch it goes into. The default one is `main`.
    base: &'static str,
    opened: chrono::DateTime<chrono::Utc>,
    tick: i64,
}
impl Pull {
    /// The next thing that happens to it.
    fn then(&self, action: &'static str, state: &'static str) -> Self {
        Self {
            action,
            state,
            tick: self.tick + 1,
            ..self.clone()
        }
    }
    fn titled(&self, title: String) -> Self {
        Self {
            title,
            ..self.then("edited", "open")
        }
    }
    fn merged(&self) -> Self {
        self.then("closed", "merged")
    }
    fn event(&self) -> Value {
        let merged = self.state == "merged";
        json!({ "action": self.action, "installation": { "id": self.installation },
            "repository": { "id": self.repo, "full_name": self.name,
                "default_branch": "main" },
            "pull_request": { "number": self.number, "title": self.title,
                "html_url": format!("https://github.com/{}/pull/{}", self.name, self.number),
                "state": if merged { "closed" } else { self.state }, "merged": merged,"merged_at":merged.then(||(self.opened+chrono::TimeDelta::seconds(self.tick)).to_rfc3339()),
                "author_association": self.author, "user": { "login": self.login },
                "head": { "sha": format!("sha{}", self.tick), "ref": self.branch,
                    "repo": self.head.map(|id| json!({ "id": id })) },
                "base": { "ref": self.base }, "created_at": self.opened.to_rfc3339(),
                "updated_at": (self.opened + chrono::TimeDelta::seconds(self.tick)).to_rfc3339() } })
    }
}

#[tokio::test]
async fn one_button_connects_and_one_menu_binds() {
    let lab = Lab::new().await;
    let mira = lab.person("mira", "owner").await;
    let page = lab.get("/github", &mira.cookie).await.is(200);
    let german = lab.german("/github", &mira.cookie).await;
    assert!(german.body.contains("Wo liegen deine Repositories?"));
    assert!(german.body.contains("Mein Konto"));
    // One question first, in fifteen words at most, with two answers that look alike.
    let asked = page.between("<h1>", "<form");
    let plain: String = asked
        .split('<')
        .map(|tag| tag.split_once('>').map_or(tag, |t| t.1).to_owned() + " ")
        .collect();
    assert!(plain.split_whitespace().count() <= 15, "{plain}");
    assert!(plain.contains("Where are your repositories?"));
    assert!(
        page.body
            .contains("<button class=\"\">My own account</button>")
    );
    let organization = "<button name=\"organization\" value=\"\">An organization</button>";
    assert!(page.body.contains(organization) && !page.body.contains("<input class=\"t\""));
    let action = format!("action=\"{}/settings/apps/new?state=", lab.address);
    assert!(page.body.contains(&action), "{}", page.body);
    let policy = page.header("content-security-policy");
    assert!(
        policy.contains(&format!("form-action 'self' {};", lab.address)),
        "{policy}"
    );
    // No write access unless the owner explicitly asks for comment sharing.
    let manifest: Value = serde_json::from_str(&page.field("manifest")).unwrap();
    assert_eq!(
        manifest["default_permissions"],
        json!({ "metadata": "read", "pull_requests": "read", "contents":"read","checks":"read","issues":"read" })
    );
    assert_eq!(
        manifest["default_events"],
        json!([
            "pull_request",
            "repository",
            "create",
            "check_run",
            "pull_request_review",
            "issue_comment"
        ])
    );
    assert_eq!(manifest["public"], false);
    let sharing = lab.get("/github?comments=1", &mira.cookie).await.is(200);
    let sharing: Value = serde_json::from_str(&sharing.field("manifest")).unwrap();
    assert_eq!(sharing["default_permissions"]["issues"], "write");
    assert_eq!(sharing["default_permissions"]["pull_requests"], "write");
    assert!(
        page.body
            .contains("Sharing comments later requires a new connection")
    );
    assert!(manifest["name"].as_str().unwrap().chars().count() <= 34);
    assert_eq!(
        manifest["hook_attributes"]["url"],
        format!("{ORIGIN}/api/github/hook/{}", lab.ws)
    );
    // An organization registers the app for itself. Its name cannot leave the address.
    let page = lab.get("/github?organization=", &mira.cookie).await;
    assert!(page.body.contains("name=\"organization\" pattern=") && !page.body.contains("state="));
    let page = lab.get("/github?organization=acme-inc", &mira.cookie).await;
    assert!(
        page.body
            .contains("/organizations/acme-inc/settings/apps/new?state=")
    );
    let page = lab.get("/github?organization=a/../b", &mira.cookie).await;
    assert!(page.body.contains("name=\"organization\" pattern=") && !page.body.contains("state="));

    let state = lab.state(&mira).await;
    let next = lab.back(&mira, CODE, &state).await.is(303);
    let install = format!("{}/apps/zack-for-acme/installations/new", lab.address);
    assert_eq!(next.header("location"), install);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("One step is left") && page.body.contains(&install));

    lab.world().repositories = Some(vec![(5, "acme/site".into()), (6, "acme/<b>".into())]);
    // The address may claim any installation. Only what GitHub says counts.
    let next = lab
        .get("/api/github/setup?installation_id=999", &mira.cookie)
        .await
        .is(303);
    assert_eq!(next.header("location"), "/github");
    let website = lab.project(&mira, "Website").await;
    let site = Site {
        lab,
        project: website,
        repo: 5,
        mira,
    };
    let (lab, mira) = (&site.lab, &site.mira);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("acme/site") && page.body.contains("Nothing has arrived yet"));
    assert!(!page.body.contains("<b>&lt;b") && !page.body.contains("acme/<b>"));
    site.choose(mira, Some(website)).await.is(303);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains(" selected>Website"));
    // The binding is the ordinary, audited operation.
    let config = lab
        .op(mira, "connector.list", json!({ "provider": "github" }))
        .await;
    assert_eq!(
        config["items"][0]["config"],
        json!({ "type": "github", "installation_id": "77", "repo_id": "5", "project": website,
            "on_open": "in_progress", "on_merge": "done" })
    );
    // Two admins with the same page: the second one sees what the first one did.
    let jon = lab.person("jon", "admin").await;
    let page = lab.get("/github", &jon.cookie).await.is(200);
    let csrf = page.field("csrf");
    let stale = [
        ("csrf", csrf.as_str()),
        ("project.5", ""),
        ("rev.5", "0"),
        ("action", "save"),
    ];
    let reply = lab.submit("/github", &jon.cookie, &stale).await.is(409);
    assert!(
        reply.body.contains("Somebody else changed") && reply.body.contains(" selected>Website")
    );
    site.choose(&jon, None).await.is(303);
    let enabled = "SELECT enabled::text FROM connectors WHERE workspace_id=$1";
    assert_eq!(lab.text(enabled).await, ["false"]);
    site.choose(&jon, Some(website)).await.is(303);
    assert_eq!(lab.text(enabled).await, ["true"]);

    lab.hook("ping", "p-1", &json!({ "zen": "x" }))
        .await
        .is(200);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("Last event ") && page.body.contains(" UTC"));

    // Disconnecting asks once. Looking at the question changes nothing.
    assert!(!page.body.contains("name=\"action\" value=\"disconnect\""));
    let page = lab
        .get("/github?ask=disconnect", &mira.cookie)
        .await
        .is(200);
    assert!(
        page.body
            .contains("<h1>Stop moving issues for 1 repository?</h1>")
    );
    assert_eq!(lab.text(enabled).await, ["true"]);
    let csrf = page.field("csrf");
    let fields = [("csrf", csrf.as_str()), ("action", "disconnect")];
    lab.submit("/github", &mira.cookie, &fields).await.is(303);
    let left = "SELECT concat(key_epoch,envelope) FROM github_apps WHERE workspace_id=$1";
    assert_eq!(lab.text(left).await, [""], "the keys are gone");
    assert_eq!(lab.text(enabled).await, ["false"]);
    lab.hook("ping", "p-2", &json!({})).await.is(401);
    let told = "SELECT op FROM audit_events WHERE workspace_id=$1 AND op LIKE 'github.%' ORDER BY sync_seq";
    let both = ["github.connect", "github.disconnect"];
    assert_eq!(lab.text(told).await, both);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("Where are your repositories?"));
    // Connecting again starts clean and does not take up an old choice by itself.
    let state = lab.state(mira).await;
    lab.back(mira, CODE, &state).await.is(303);
    lab.get("/api/github/setup", &mira.cookie).await.is(303);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("acme/site") && !page.body.contains(" selected"));
}

#[tokio::test]
async fn setup_survives_everything_but_the_right_person() {
    let lab = Lab::new().await;
    let mira = lab.person("mira", "owner").await;
    let jon = lab.person("jon", "admin").await;
    let kim = lab.person("kim", "member").await;
    let nothing = "SELECT slug FROM github_apps WHERE workspace_id=$1";

    // A state that is made up, belongs to somebody else, or is missing never reaches GitHub.
    let state = lab.state(&mira).await;
    lab.back(&mira, CODE, "made-up").await.is(403);
    lab.back(&jon, CODE, &state).await.is(403);
    lab.get(&format!("/api/github/callback?code={CODE}"), &mira.cookie)
        .await
        .is(403);
    lab.get(
        &format!("/api/github/callback?code={CODE}&state={state}"),
        "",
    )
    .await
    .is(401);
    assert!(lab.world().calls.is_empty());

    // Canceled halfway: no code, and the state is spent.
    let reply = lab
        .get(&format!("/api/github/callback?state={state}"), &mira.cookie)
        .await
        .is(200);
    assert!(reply.body.contains("Nothing was changed"));
    // Spent means spent, however the same bytes are written.
    lab.back(&mira, CODE, &state).await.is(403);
    let standard = state.replace('-', "%2B").replace('_', "%2F");
    let forms = [
        format!("{state}="),
        format!("{state}=="),
        format!("{state}%3D"),
        format!("{standard}%3D"),
    ];
    for form in &forms {
        lab.back(&mira, CODE, form).await.is(403);
    }
    // Nor does one of them open a state that nobody has used.
    let unused = lab.state(&mira).await;
    lab.back(&mira, CODE, &format!("{unused}=")).await.is(403);
    assert!(lab.world().calls.is_empty());
    // A code that GitHub does not know any more, or that is no code.
    for code in ["expired", "a%2Fb"] {
        let state = lab.state(&mira).await;
        let reply = lab.back(&mira, code, &state).await.is(410);
        assert!(reply.body.contains("too long"));
    }
    // GitHub is down.
    lab.world().down = true;
    let state = lab.state(&mira).await;
    lab.back(&mira, CODE, &state).await.is(503);
    lab.world().down = false;
    assert!(lab.text(nothing).await.is_empty());

    // Two admins at once: the first one wins, the second one hears which app is left over.
    let (first, second) = (lab.state(&mira).await, lab.state(&jon).await);
    lab.back(&mira, CODE, &first).await.is(303);
    lab.back(&mira, CODE, &first).await.is(403);
    let reply = lab.back(&jon, CODE, &second).await.is(409);
    assert!(reply.body.contains("already connected") && reply.body.contains("zack-for-acme"));
    assert_eq!(lab.text(nothing).await.len(), 1);

    // A member sees one sentence and changes nothing.
    let page = lab.get("/github", &kim.cookie).await.is(403);
    assert!(!page.body.contains("state="));
    lab.get("/api/github/setup", &kim.cookie).await.is(403);
    lab.submit("/github", &kim.cookie, &[("action", "disconnect")])
        .await
        .is(403);
    let home = lab.get("/", &kim.cookie).await.is(200);
    assert!(!home.body.contains("href=\"/github\""));
    let home = lab.get("/", &mira.cookie).await.is(200);
    assert!(home.body.contains("href=\"/github\""));

    // A form from elsewhere, without the token of the page.
    lab.submit("/github", &mira.cookie, &[("action", "disconnect")])
        .await
        .is(403);
    let foreign = Request::post("/github")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, &mira.cookie)
        .header(header::ORIGIN, "https://evil.example");
    lab.send(foreign.body(Body::from("action=disconnect")).unwrap())
        .await
        .is(403);

    // Tokens reach none of this, whoever they belong to.
    let token = format!("zk_{}", hex::encode(keys::random::<24>()));
    sqlx::query("INSERT INTO api_tokens(workspace_id,actor_id,name,prefix,token_hash) VALUES($1,$2,'old',$3,$4)")
        .bind(lab.ws)
        .bind(mira.id)
        .bind(&token[..15])
        .bind(hex::encode(keys::sha256(token.as_bytes())))
        .execute(&lab.pool)
        .await
        .unwrap();
    let with = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("action=disconnect"))
            .unwrap()
    };
    assert_eq!(
        lab.send(with("GET", "/api/v1/whoami")).await.is(200).json()["via"],
        "api_token"
    );
    let page = lab.send(with("GET", "/github")).await.is(200);
    assert!(page.body.contains("Sign in first") && !page.body.contains("acme"));
    let reply = lab.send(with("POST", "/github")).await;
    assert!(
        reply.status == 401 || reply.status == 403,
        "{}",
        reply.status
    );
    lab.send(with("GET", "/api/github/callback?code=x&state=y"))
        .await
        .is(401);
    lab.send(with("GET", "/api/github/setup")).await.is(401);
    lab.send(with("POST", &format!("/api/github/hook/{}", lab.ws)))
        .await
        .is(401);
    assert_eq!(lab.text(nothing).await.len(), 1);
}

/// Whoever saves a page that is out of date leaves nothing behind, whether late or at once.
#[tokio::test]
async fn two_admins_never_mix_their_choices() {
    let site = site().await;
    let (lab, mira) = (&site.lab, &site.mira);
    let jon = lab.person("jon", "admin").await;
    let handbook = lab.project(mira, "Handbook").await;
    let mark = |p: Id| p.simple().to_string()[..12].to_owned();
    let save = async |who: &Person, choices: &[(i64, Id, i64)]| {
        let page = lab.get("/github", &who.cookie).await.is(200);
        let mut fields = vec![
            ("csrf".to_owned(), page.field("csrf")),
            ("action".into(), "save".into()),
        ];
        for (repo, project, rev) in choices {
            fields.push((format!("project.{repo}"), mark(*project)));
            fields.push((format!("rev.{repo}"), rev.to_string()));
        }
        let fields: Vec<_> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        lab.submit("/github", &who.cookie, &fields).await
    };
    // The rights stay those of the person whose choice counts.
    let owner = "SELECT actor_id::text FROM github_repositories WHERE workspace_id=$1 AND actor_id IS NOT NULL";
    let reply = save(&jon, &[(site.repo, handbook, 0)]).await.is(409);
    assert!(reply.body.contains("Nothing was saved") && reply.body.contains(" selected>Website"));
    assert_eq!(lab.text(owner).await, [mira.id.to_string()]);
    let agents =
        "SELECT count(*)::text FROM connections WHERE workspace_id=$1 AND client_id='zack-github'";
    assert_eq!(lab.text(agents).await, ["1"]);

    // One page, several repositories: all of them or none.
    let (a, b) = (900_501, 900_502);
    lab.world()
        .repositories
        .as_mut()
        .unwrap()
        .extend([(a, "acme/a".into()), (b, "acme/b".into())]);
    lab.get("/api/github/setup", &mira.cookie).await.is(303);
    let enabled =
        "SELECT config->>'repo_id' FROM connectors WHERE workspace_id=$1 AND enabled ORDER BY 1";
    let half = [(a, handbook, 0), (site.repo, handbook, 0)];
    save(&jon, &half).await.is(409);
    assert_eq!(lab.text(enabled).await, [site.repo.to_string()]);

    // Both at once for one that nobody has chosen yet.
    let (mine, theirs) = ([(b, site.project, 0)], [(b, handbook, 0)]);
    let (one, two) = tokio::join!(save(mira, &mine), save(&jon, &theirs));
    let mut both = [one.status, two.status];
    both.sort_unstable();
    assert_eq!(both, [303, 409]);
    let connectors = format!(
        "SELECT count(*)::text FROM connectors WHERE workspace_id=$1 AND config->>'repo_id'='{b}'"
    );
    assert_eq!(lab.text(&connectors).await, ["1"]);
    // The database holds that by itself.
    let second = "INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle,enabled)
        SELECT workspace_id,provider,external_account_id,config,credential_handle,true FROM connectors WHERE workspace_id=$1 AND enabled LIMIT 1";
    let refused = sqlx::query(second).bind(lab.ws).execute(&lab.pool).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("github_repository"), "{refused}");

    let page = lab.get("/github?ask=disconnect", &jon.cookie).await.is(200);
    assert!(page.body.contains("Stop moving issues for 2 repositories?"));
    let csrf = page.field("csrf");
    let fields = [("csrf", csrf.as_str()), ("action", "disconnect")];
    lab.submit("/github", &jon.cookie, &fields).await.is(303);
    assert!(lab.text(enabled).await.is_empty());
}

#[tokio::test]
async fn deliveries_need_the_secret_of_this_workspace() {
    let site = site().await;
    let (lab, issue) = (&site.lab, site.issue().await);
    let pull = site.pull(1, "z-1", &format!("Z-{}", issue.number)).event();
    lab.signed("pull_request", "s-1", &pull, "another-secret")
        .await
        .is(401);
    lab.signed("pull_request", "s-1", &pull, "").await.is(401);
    let unknown = Request::post(format!("/api/github/hook/{}", Id::new_v4())).body(Body::empty());
    let unknown = lab.send(unknown.unwrap()).await.is(401);
    let unsigned = Request::post(format!("/api/github/hook/{}", lab.ws)).body(Body::empty());
    // Whether a workspace exists or is connected is not to be found out here.
    assert_eq!(lab.send(unsigned.unwrap()).await.is(401).body, unknown.body);
    // Without the setting there is no other way in.
    let old = Request::post("/api/github/webhook").body(Body::from(pull.to_string()));
    lab.send(old.unwrap()).await.is(503);
    assert_eq!(lab.status(&issue).await, "triage");
}

/// Branch, title, and the issues they link. An exclamation mark says that a merge finishes it.
/// `{A}`, `{B}` and `{C}` stand for the numbers of three issues in the project.
#[rustfmt::skip]
const NAMES: [(&str, &str, &str); 58] = [
    // Where the number stands
    ("z-{A}-printer",            "Fix the printer",                          "A!"),
    ("mira/z-{A}-printer",       "Fix the printer",                          "A!"),
    ("feat_z-{A}_printer",       "Fix the printer",                          "A!"),
    ("fix-z-{A}",                "Fix the printer",                          "A!"),
    ("main-2",                   "Z-{A} Fix the printer",                    "A!"),
    ("main-2",                   "z-{A} fix the printer",                    "A!"),
    ("main-2",                   "Fix the printer (Z-{A})",                  "A!"),
    ("main-2",                   "[Z-{A}] Fix the printer.",                 "A!"),
    ("main-2",                   "Fix the printer, Z-{A}.",                  "A!"),
    ("Z-{A}",                    "Z-{A}",                                    "A!"),
    // What only looks like one
    ("z-{A}0",                   "Fix the printer",                          ""),
    ("xyz-{A}",                  "Fix the printer",                          ""),
    ("main-2",                   "XYZ-{A} Fix the printer",                  ""),
    ("main-2",                   "Z-{A}b or Z-0{A} or Z {A} or Z{A}",        ""),
    ("main-2",                   "Update lib to Z-{A}.5",                    ""),
    ("main-2",                   "Z-99999999999999999999",                   ""),
    ("main-2",                   "ÄZ-{A} and Z-",                            ""),
    ("main-2",                   "Fix the printer",                          ""),
    ("main-2",                   "a\u{308}z-{A}",                           ""),
    ("main-2",                   "Read z-{A}.md",                            ""),
    // Links, and numbers of other trackers
    ("main-2",                   "Fix https://example.com/issues/z-{A}",     ""),
    ("main-2",                   "See https://example.com/issues/z-{A}",     ""),
    ("main-2",                   "Fix [this](https://example.com/z-{A})",    ""),
    ("main-2",                   "Fix [https://a.test/z-{A}](https://a.test/z-{A})", ""),
    ("main-2",                   "Fix example.com/z-{A} and a.test:80/z-{A}", ""),
    ("main-2",                   "Z-{B}: see (https://example.com/z-{A})",   "B!"),
    ("main-2",                   "Migrate A-Z-{A}",                          ""),
    ("main-2",                   "Sync PROJ-Z-{A}",                          ""),
    // What a merge does
    ("main-2",                   "Closes Z-{A}",                             "A!"),
    ("main-2",                   "Part of Z-{A}: the paper tray",            "A"),
    ("main-2",                   "Paper tray (part of Z-{A})",               "A"),
    ("main-2",                   "Paper tray, ref Z-{A}",                    "A"),
    ("main-2",                   "Paper tray, refs: #Z-{A}",                 "A"),
    ("main-2",                   "Prefs Z-{A}",                              "A!"),
    ("z-{A}-tray",               "Part of Z-{A}",                            "A"),
    ("main-2",                   "Revert \"Z-{A} Fix the printer\"",         "A"),
    ("revert-45-z-{A}-printer",  "Undo the printer",                         "A"),
    ("main-2",                   "Revert: Z-{A}",                            "A"),
    ("main-2",                   "revert(api): Z-{A}",                       "A"),
    ("main-2",                   "Reverts Z-{A}",                            "A"),
    ("main-2",                   "Z-{A}: revert the printer",                "A"),
    ("main-2",                   "fix: reverted Z-{A}",                      "A"),
    ("revert/z-{A}-printer",     "Undo the printer",                         "A"),
    ("mira/revert-z-{A}",        "Undo the printer",                         "A"),
    ("z-{A}-revert-button",      "Add a button",                             "A"),
    ("main-2",                   "Z-{A} Add a revert button",                "A!"),
    // Several
    ("main-2",                   "Z-{A} Z-{B} Fix both",                     "A! B!"),
    ("main-2",                   "Closes Z-{A}, part of Z-{B}",              "A! B"),
    ("main-2",                   "Part of Z-{A} and Z-{B}, closes Z-{C}",    "A B C!"),
    ("z-{B}-tray",               "Ref Z-{A}",                                "A B!"),
    ("main-2",                   "Closes Z-{A}, but only part of Z-{A}",     "A"),
    ("main-2",                   "Z-{A}/Z-{B}",                              "A! B!"),
    ("main-2",                   "Part of Z-{A}, Z-{B} & Z-{C}",             "A B C"),
    ("main-2",                   "Sync A-Z-{A}, closes Z-{B}",               "B!"),
    ("main-2",                   "Z-{A}: https://example.com/z-{B} Z-{C}",   "A! C!"),
    ("Z-{B}",                    "Reverts Z-{A}",                            "A B"),
    ("main-2",                   "Closes Z-{A} and reverts Z-{B}",           "A B"),
    ("mira/z-{A}/revert",        "Undo the printer",                         "A"),
];

/// The table twice: once for the reader alone, once through signed deliveries and Postgres.
#[tokio::test]
async fn names_and_titles_mean_what_the_table_says() {
    let site = site().await;
    for (n, (branch, title, expected)) in NAMES.iter().enumerate() {
        let issues = [site.issue().await, site.issue().await, site.issue().await];
        let fill = |text: &str| {
            let numbered = |text: String, (letter, issue): (&str, &Issue)| {
                text.replace(letter, &issue.number.to_string())
            };
            ["{A}", "{B}", "{C}"]
                .into_iter()
                .zip(&issues)
                .fold(text.into(), numbered)
        };
        let (branch, title) = (fill(branch), fill(title));
        let wanted: BTreeSet<(u32, bool)> = expected
            .split_whitespace()
            .map(|one| {
                let letter = one.as_bytes()[0] - b'A';
                let number = issues[usize::from(letter)].number;
                (u32::try_from(number).unwrap(), one.ends_with('!'))
            })
            .collect();
        let row = format!("{branch:?} {title:?}");
        let mut read: BTreeSet<_> = mentions(&branch, &title).into_iter().collect();
        // `z-10` is a number too, only not that of an issue here.
        read.retain(|(number, _)| issues.iter().any(|i| i.number == i64::from(*number)));
        assert_eq!(read, wanted, "{row}");
        let pull = site.pull(u32::try_from(n).unwrap() + 100, &branch, &title);
        site.lab.deliver(&format!("n-{n}-1"), &pull).await;
        for (after, closing) in [(false, "in_progress"), (true, "done")] {
            if after {
                site.lab.deliver(&format!("n-{n}-2"), &pull.merged()).await;
            }
            for issue in &issues {
                let number = u32::try_from(issue.number).unwrap();
                let rule = wanted.iter().find(|(n, _)| *n == number).map(|w| w.1);
                let status = if rule == Some(true) {
                    closing
                } else {
                    "triage"
                };
                assert_eq!(site.lab.status(issue).await, status, "{row}");
                assert_eq!(
                    site.lab.links(issue).await.len(),
                    usize::from(rule.is_some()),
                    "{row}"
                );
            }
        }
    }
}

#[tokio::test]
async fn whoever_does_not_belong_changes_nothing_and_learns_nothing() {
    let site = site().await;
    let (lab, mira) = (&site.lab, &site.mira);
    let open = site.issue().await;
    let private = lab
        .issue(mira, site.project, json!({ "scope": "private" }))
        .await;
    let other = lab.project(mira, "Other").await;
    let elsewhere = lab.issue(mira, other, json!({})).await;
    let loose = 900_001;
    lab.world()
        .repositories
        .as_mut()
        .unwrap()
        .push((loose, "acme/loose".into()));
    lab.hook(
        "installation_repositories",
        "w-0",
        &json!({ "action": "added" }),
    )
    .await
    .is(200);
    lab.world().collaborators.insert("hidden-member".into());

    let named = |issue: &Issue| site.pull(1, STRANGER, &format!("Z-{} {STRANGER}", issue.number));
    let seq = "SELECT sync_seq::text FROM workspaces WHERE id=$1";
    let before = lab.text(seq).await;
    let cases = [
        (
            "a fork",
            Pull {
                head: Some(1),
                ..named(&open)
            },
        ),
        (
            "a deleted fork",
            Pull {
                head: None,
                ..named(&open)
            },
        ),
        (
            "a stranger",
            Pull {
                author: "NONE",
                login: "stranger",
                ..named(&open)
            },
        ),
        (
            "a past contributor",
            Pull {
                author: "CONTRIBUTOR",
                login: "stranger",
                ..named(&open)
            },
        ),
        (
            "a bot",
            Pull {
                author: "NONE",
                login: "some[bot]",
                ..named(&open)
            },
        ),
        (
            "a login that is a path",
            Pull {
                author: "NONE",
                login: "../x",
                ..named(&open)
            },
        ),
        (
            "an unbound repository",
            Pull {
                repo: loose,
                head: Some(loose),
                ..named(&open)
            },
        ),
        (
            "an unknown repository",
            Pull {
                repo: 12,
                head: Some(12),
                ..named(&open)
            },
        ),
        (
            "another installation",
            Pull {
                installation: 78,
                ..named(&open)
            },
        ),
        ("a private issue", named(&private)),
        ("an issue of another project", named(&elsewhere)),
        (
            "a number nobody has",
            site.pull(1, "z-4000000000", "Z-4000000000"),
        ),
    ];
    for (n, (what, pull)) in cases.iter().enumerate() {
        // `deliver` compares the whole answer.
        lab.deliver(
            &format!("w-{n}-open"),
            &Pull {
                number: 10 + n as u32,
                ..pull.clone()
            },
        )
        .await;
        lab.deliver(
            &format!("w-{n}-merge"),
            &Pull {
                number: 10 + n as u32,
                ..pull.merged()
            },
        )
        .await;
        for issue in [&open, &private, &elsewhere] {
            assert_eq!(lab.status(issue).await, "triage", "{what}");
            assert!(lab.links(issue).await.is_empty(), "{what}");
        }
    }
    assert_eq!(lab.text(seq).await, before, "nobody is woken up either");
    let asked = lab.world().calls.clone();
    assert!(asked.contains(&"acme/site stranger".into()));
    assert!(
        !asked.iter().any(|c| c.contains("..") || c.contains('[')),
        "{asked:?}"
    );

    // The app may not ask: not known as a member, and no reason to ask again.
    lab.world().tight_lipped = true;
    lab.world().calls.clear();
    let unknown = Pull {
        number: 40,
        author: "NONE",
        login: "hidden-member",
        ..named(&open)
    };
    lab.deliver("w-tight", &unknown).await;
    assert_eq!(lab.world().calls, ["acme/site hidden-member"]);
    assert_eq!(lab.status(&open).await, "triage");
    assert!(lab.links(&open).await.is_empty());
    lab.world().tight_lipped = false;

    // GitHub calls members whose membership is hidden strangers too. They are asked about.
    let hidden = Pull {
        number: 50,
        author: "NONE",
        login: "hidden-member",
        ..named(&open)
    };
    lab.deliver("w-hidden", &hidden).await;
    assert_eq!(lab.status(&open).await, "in_progress");
    // The link was made while the author belonged here. It moves nothing once they do not.
    lab.world().collaborators.clear();
    lab.deliver("w-left", &hidden.merged()).await;
    assert_eq!(lab.status(&open).await, "in_progress");
    assert_eq!(lab.links(&open).await, ["50:open"]);
    // Somebody makes the issue private after the pull request opened.
    let shut = site.issue().await;
    let pull = Pull {
        number: 60,
        ..named(&shut)
    };
    lab.deliver("w-shut-1", &pull).await;
    assert_eq!(lab.status(&shut).await, "in_progress");
    sqlx::query("UPDATE issues SET scope='private' WHERE id=$1")
        .bind(shut.id)
        .execute(&lab.pool)
        .await
        .unwrap();
    lab.deliver("w-shut-2", &pull.merged()).await;
    assert_eq!(lab.outcomes("w-shut-2").await, ["issue_private"]);
    assert_eq!(lab.status(&shut).await, "in_progress");
}

#[tokio::test]
async fn a_merge_moves_forward_and_people_have_the_last_word() {
    let site = site().await;
    let (lab, mira) = (&site.lab, &site.mira);
    let named =
        |n: u32, issue: &Issue| site.pull(n, "x", &format!("Z-{} Fix the printer", issue.number));

    // The whole way, with the sentence in the history, the proof, and Undo.
    let issue = site.issue().await;
    let pull = named(45, &issue);
    lab.deliver("m-1", &pull).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    lab.deliver("m-2", &pull.merged()).await;
    assert_eq!(
        (lab.status(&issue).await.as_str(), lab.links(&issue).await),
        ("done", vec!["45:merged".into()])
    );
    let event = site.event(&issue).await;
    let proof = event["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["field"] == "evidence")
        .unwrap();
    assert_eq!(
        proof["after"]["note"],
        "GitHub moved it to Done, #45 was merged"
    );
    assert!(
        proof["after"]["source_ref"]
            .as_str()
            .unwrap()
            .starts_with("pr_link:")
    );
    let german = lab
        .german(&format!("/issues/{}", issue.id), &mira.cookie)
        .await;
    assert!(
        german
            .body
            .contains("GitHub hat das Issue auf „Fertig“ gesetzt, weil #45 gemergt wurde."),
        "{}",
        german.body
    );
    assert_eq!(event["undoable"], true);
    lab.op(mira, "event.undo", json!({ "event_id": event["id"] }))
        .await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    // The undo was a decision. The same merge told again does not overrule it.
    lab.deliver("m-3", &pull.merged().then("labeled", "merged"))
        .await;
    assert_eq!(lab.status(&issue).await, "in_progress");

    // A merge is not the review an issue waits for.
    let issue = site.issue().await;
    sqlx::query("UPDATE issues SET review_required=true WHERE id=$1")
        .bind(issue.id)
        .execute(&lab.pool)
        .await
        .unwrap();
    let pull = named(46, &issue);
    lab.deliver("r-1", &pull).await;
    lab.deliver("r-2", &pull.merged()).await;
    assert_eq!(lab.status(&issue).await, "in_review");
    let event = site.event(&issue).await;
    let note = "GitHub moved it to In review, #46 was merged";
    assert!(event["changes"].to_string().contains(note), "{event}");

    // Set by hand before it opened: moves. Set by hand afterwards: stays.
    let issue = site.issue().await;
    lab.set(mira, &issue, "todo").await;
    // GitHub cuts its times to whole seconds, so its clock can say the opposite.
    let pull = named(47, &issue);
    lab.deliver("h-1", &pull).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    let issue = site.issue().await;
    let pull = named(48, &issue);
    lab.deliver("h-2", &pull).await;
    lab.set(mira, &issue, "todo").await;
    lab.deliver("h-3", &pull.merged()).await;
    assert_eq!(lab.outcomes("h-3").await, ["changed_by_hand"]);
    assert_eq!(lab.status(&issue).await, "todo");
    // The number came into the title only after somebody had set the status: moves.
    let issue = site.issue().await;
    let pull = site.pull(49, "x", "WIP");
    lab.deliver("h-4", &pull).await;
    lab.set(mira, &issue, "todo").await;
    let pull = pull.titled(format!("Z-{}", issue.number));
    lab.deliver("h-5", &pull).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    lab.deliver("h-6", &pull.merged()).await;
    assert_eq!(lab.status(&issue).await, "done");

    // Merged into another branch, the work is not where it has to be yet.
    let issue = site.issue().await;
    let pull = Pull {
        base: "feature/epic",
        ..named(50, &issue)
    };
    lab.deliver("o-1", &pull).await;
    lab.deliver("o-2", &pull.merged()).await;
    assert_eq!(lab.outcomes("o-2").await, ["not_the_default_branch"]);
    assert_eq!(lab.status(&issue).await, "in_progress");
    let epic = named(51, &issue);
    lab.deliver("o-3", &epic).await;
    lab.deliver("o-4", &epic.merged()).await;
    assert_eq!(lab.status(&issue).await, "done");

    // Other words in the title mean something else from then on.
    let issue = site.issue().await;
    let words = |word: &str| format!("{word} Z-{}", issue.number);
    let pull = site.pull(52, "x", &words("Part of"));
    lab.deliver("p-1", &pull).await;
    assert_eq!(lab.status(&issue).await, "triage");
    let closes = pull.titled(words("Closes"));
    lab.deliver("p-2", &closes).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    let part = closes.titled(words("Part of"));
    lab.deliver("p-3", &part).await;
    assert_eq!(lab.status(&issue).await, "todo");
    let event = site.event(&issue).await;
    let note = "GitHub moved it back to Todo, #52 no longer closes it";
    assert!(event["changes"].to_string().contains(note), "{event}");
    lab.deliver("p-4", &part.then("closed", "closed")).await;
    assert_eq!(lab.status(&issue).await, "todo");
    assert_eq!(lab.links(&issue).await, ["52:closed"]);

    // Never backwards, and finished work stays finished.
    for (n, (status, why)) in [
        ("in_review", "unchanged"),
        ("done", "issue_closed"),
        ("canceled", "issue_closed"),
    ]
    .into_iter()
    .enumerate()
    {
        let issue = site.issue().await;
        lab.set(mira, &issue, status).await;
        let delivery = format!("b-{n}");
        lab.deliver(&delivery, &named(60 + n as u32, &issue)).await;
        assert_eq!(lab.outcomes(&delivery).await, [why]);
        assert_eq!(lab.status(&issue).await, status);
    }

    // Closed without a merge: back to Todo, but only what GitHub moved.
    let issue = site.issue().await;
    let pull = named(70, &issue);
    lab.deliver("c-1", &pull).await;
    lab.deliver("c-2", &pull.then("closed", "closed")).await;
    assert_eq!(lab.status(&issue).await, "todo");
    let event = site.event(&issue).await;
    assert!(
        event["changes"]
            .to_string()
            .contains("GitHub moved it back to Todo, #70 was closed")
    );
    lab.deliver(
        "c-3",
        &pull.then("closed", "closed").then("reopened", "open"),
    )
    .await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    let issue = site.issue().await;
    lab.set(mira, &issue, "in_progress").await;
    let pull = named(71, &issue);
    lab.deliver("c-4", &pull).await;
    lab.deliver("c-5", &pull.then("closed", "closed")).await;
    assert_eq!(lab.outcomes("c-5").await, ["not_moved_by_github"]);
    assert_eq!(lab.status(&issue).await, "in_progress");

    // Two for one issue: it goes back when the last one closes.
    let issue = site.issue().await;
    let (one, two) = (named(80, &issue), named(81, &issue));
    lab.deliver("t-1", &one).await;
    lab.deliver("t-2", &two).await;
    lab.deliver("t-3", &one.then("closed", "closed")).await;
    assert_eq!(lab.outcomes("t-3").await, ["another_pull_request"]);
    lab.deliver("t-4", &two.then("closed", "closed")).await;
    assert_eq!(lab.status(&issue).await, "todo");

    // A wrong number in the title, corrected: off the one, onto the other.
    let (wrong, right) = (site.issue().await, site.issue().await);
    let pull = named(90, &wrong);
    lab.deliver("e-1", &pull).await;
    let fixed = Pull {
        title: format!("Z-{}", right.number),
        ..pull.then("edited", "open")
    };
    lab.deliver("e-2", &fixed).await;
    assert_eq!(
        (
            lab.status(&wrong).await.as_str(),
            lab.links(&wrong).await.len()
        ),
        ("todo", 0)
    );
    assert_eq!(
        (
            lab.status(&right).await.as_str(),
            lab.links(&right).await.len()
        ),
        ("in_progress", 1)
    );
    // The replicas hear that the link left.
    let gone = "SELECT count(*)::text FROM sync_log l,jsonb_array_elements(l.mutations) m
        WHERE l.workspace_id=$1 AND m->>'kind'='pr_link' AND m->>'removed'='true'";
    assert_eq!(lab.text(gone).await, ["1"]);
    // The first title arrives once more, late. It is old news.
    lab.deliver("e-3", &pull).await;
    assert_eq!(lab.links(&wrong).await.len(), 0);
    // And corrected back again, it hangs on again.
    lab.deliver(
        "e-4",
        &Pull {
            title: pull.title.clone(),
            ..fixed.then("edited", "open")
        },
    )
    .await;
    assert_eq!(lab.status(&wrong).await, "in_progress");
    assert_eq!(lab.status(&right).await, "todo");
    // Without any number left it hangs on nothing.
    lab.deliver(
        "e-7",
        &fixed.titled(pull.title.clone()).titled("Printer".into()),
    )
    .await;
    assert_eq!(lab.links(&wrong).await.len(), 0);
    assert_eq!(lab.status(&wrong).await, "todo");
    // Nobody finishes an issue by editing the title of something merged long ago.
    let late = site.issue().await;
    let done = named(91, &issue).merged();
    lab.deliver("e-5", &done).await;
    lab.deliver(
        "e-6",
        &Pull {
            title: format!("Z-{}", late.number),
            ..done.then("edited", "merged")
        },
    )
    .await;
    assert_eq!(lab.status(&late).await, "triage");

    // Blocked work does not start by itself.
    let (blocker, blocked) = (site.issue().await, site.issue().await);
    lab.op(mira, "issue.relate", json!({ "id": blocker.id, "expected": "1", "to": blocked.id, "relation": "blocks", "remove": false })).await;
    lab.deliver("k-1", &named(95, &blocked)).await;
    assert_eq!(lab.outcomes("k-1").await, ["invalid_transition"]);
    assert_eq!(lab.status(&blocked).await, "triage");
}

#[tokio::test]
async fn every_disorder_has_one_result() {
    let site = site().await;
    let (lab, mira) = (&site.lab, &site.mira);
    let named = |n: u32, issue: &Issue| site.pull(n, "x", &format!("Z-{}", issue.number));
    let moves =
        "SELECT count(*)::text FROM audit_events WHERE workspace_id=$1 AND op='issue.transition'";

    // The same delivery twice, and the same ID with another body.
    let issue = site.issue().await;
    let pull = named(1, &issue);
    lab.deliver("d-1", &pull).await;
    lab.deliver("d-1", &pull).await;
    assert_eq!(lab.text(moves).await, ["1"]);
    lab.hook("pull_request", "d-1", &pull.merged().event())
        .await
        .is(409);
    // The merge overtakes the opening.
    let issue = site.issue().await;
    let pull = named(2, &issue);
    lab.deliver("d-2", &pull.merged()).await;
    assert_eq!(lab.status(&issue).await, "done");
    lab.deliver("d-3", &pull).await;
    assert_eq!(
        (lab.status(&issue).await.as_str(), lab.links(&issue).await),
        ("done", vec!["2:merged".into()])
    );

    // The same in one second, with another number in the first title.
    let (first, last) = (site.issue().await, site.issue().await);
    let opened = named(11, &first);
    let merged = Pull {
        title: format!("Z-{}", last.number),
        tick: opened.tick,
        ..opened.merged()
    };
    lab.deliver("d-15", &merged).await;
    lab.deliver("d-16", &opened).await;
    assert_eq!(lab.status(&first).await, "triage");
    assert!(lab.links(&first).await.is_empty());
    assert_eq!(lab.status(&last).await, "done");
    assert_eq!(lab.links(&last).await, ["11:merged"]);

    // Renamed: the binding stays, the name follows.
    let renamed = Pull {
        name: "acme/website".into(),
        ..named(3, &site.issue().await)
    };
    lab.deliver("d-4", &renamed).await;
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("acme/website") && page.body.contains(" selected>Website"));
    lab.world().repositories = Some(vec![(site.repo, "acme/shop".into())]);
    lab.hook("repository", "d-5", &json!({ "action": "renamed" }))
        .await
        .is(200);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("acme/shop") && page.body.contains(" selected>Website"));

    // Suspended: nothing moves, and the choice is still there afterwards.
    let issue = site.issue().await;
    lab.world().suspended = true;
    lab.hook("installation", "d-6", &json!({ "action": "suspend" }))
        .await
        .is(200);
    lab.deliver("d-7", &named(4, &issue)).await;
    assert_eq!(lab.status(&issue).await, "triage");
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("suspended on GitHub"));
    lab.world().suspended = false;
    lab.hook("installation", "d-8", &json!({ "action": "unsuspend" }))
        .await
        .is(200);
    lab.deliver("d-9", &named(4, &issue)).await;
    assert_eq!(lab.status(&issue).await, "in_progress");

    // Transferred away: GitHub does not list it any more. It comes back without its project.
    let enabled = "SELECT enabled::text FROM connectors WHERE workspace_id=$1";
    lab.world().repositories = Some(vec![]);
    lab.hook("repository", "d-10", &json!({ "action": "transferred" }))
        .await
        .is(200);
    assert_eq!(lab.text(enabled).await, ["false"]);
    lab.deliver("d-11", &named(4, &issue).merged()).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    lab.world().repositories = Some(vec![(site.repo, "acme/site".into())]);
    lab.hook(
        "installation_repositories",
        "d-12",
        &json!({ "action": "added" }),
    )
    .await
    .is(200);
    assert_eq!(lab.text(enabled).await, ["false"]);
    site.choose(mira, Some(site.project)).await.is(303);

    // Moved to another installation: shown without a project, and that is how it is.
    lab.world().moved_to = Some(9);
    lab.hook("installation", "d-17", &json!({ "action": "created" }))
        .await
        .is(200);
    assert_eq!(lab.text(enabled).await, ["false"]);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("acme/site") && !page.body.contains(" selected"));
    let issue = site.issue().await;
    let there = Pull {
        installation: 9,
        ..named(12, &issue)
    };
    lab.deliver("d-18", &there).await;
    assert_eq!(lab.status(&issue).await, "triage");
    site.choose(mira, Some(site.project)).await.is(303);
    let there = Pull {
        number: 13,
        ..there
    };
    lab.deliver("d-19", &there).await;
    assert_eq!(lab.status(&issue).await, "in_progress");
    lab.world().moved_to = None;
    lab.hook("installation", "d-20", &json!({ "action": "created" }))
        .await
        .is(200);
    site.choose(mira, Some(site.project)).await.is(303);

    // Removed on GitHub while its API is down: the signed event is enough to stop, and an event
    // that only adds something is reported as failed, so it can be sent again.
    lab.world().down = true;
    let added = json!({ "action": "added", "installation": { "id": INSTALLATION } });
    lab.hook("installation_repositories", "d-13", &added)
        .await
        .is(503);
    assert_eq!(lab.text(enabled).await, ["true"]);
    let deleted = json!({ "action": "deleted", "installation": { "id": INSTALLATION } });
    lab.hook("installation", "d-14", &deleted).await.is(200);
    assert_eq!(lab.text(enabled).await, ["false"]);
    lab.world().down = false;
    lab.world().repositories = None;
    lab.get("/api/github/setup", &mira.cookie).await.is(303);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("One step is left"));
    // The whole app deleted.
    lab.world().deleted = true;
    let fields = [("csrf", page.field("csrf")), ("action", "refresh".into())];
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    lab.submit("/github", &mira.cookie, &fields).await.is(303);
    let page = lab.get("/github", &mira.cookie).await.is(200);
    assert!(page.body.contains("deleted on GitHub"));
}

/// The changes use the rights of whoever chose the project, and end with them.
#[tokio::test]
async fn a_binding_lives_as_long_as_its_person() {
    let site = site().await;
    let lab = &site.lab;
    let jon = lab.person("jon", "admin").await;
    let (first, second) = (site.issue().await, site.issue().await);
    lab.exec("UPDATE actors SET enabled=false WHERE workspace_id=$1 AND name='mira'")
        .await;
    lab.deliver("l-1", &site.pull(1, "x", &format!("Z-{}", first.number)))
        .await;
    assert_eq!(lab.outcomes("l-1").await, ["actor_not_permitted"]);
    assert_eq!(lab.status(&first).await, "triage");
    let page = lab.get("/github", &jon.cookie).await.is(200);
    assert!(
        page.body
            .contains("Paused. Save to let it go on in your name.")
    );
    site.choose(&jon, Some(site.project)).await.is(303);
    lab.deliver("l-2", &site.pull(2, "x", &format!("Z-{}", second.number)))
        .await;
    assert_eq!(lab.status(&second).await, "in_progress");
    let actor = "SELECT DISTINCT actor_id::text FROM audit_events WHERE workspace_id=$1 AND op='issue.transition'";
    assert_eq!(lab.text(actor).await, [jon.id.to_string()]);

    // A step that an outage left behind is decided again before it runs.
    lab.exec("UPDATE connector_deliveries SET state='pending',received_at=now()-interval '1 hour',
        safe_payload=safe_payload #- '{transitions,0,outcome}' WHERE workspace_id=$1 AND delivery_id='l-2'").await;
    zack_server::webhooks::resume(&lab.core, lab.ws)
        .await
        .unwrap();
    assert_eq!(lab.outcomes("l-2").await, ["unchanged"]);
}

#[tokio::test]
async fn secrets_and_strangers_leave_no_trace() {
    let site = site().await;
    let (lab, mira) = (&site.lab, &site.mira);
    let issue = site.issue().await;
    let pull = Pull {
        author: "NONE",
        login: "hidden-member",
        ..site.pull(1, STRANGER, &format!("Z-{} {STRANGER}", issue.number))
    };
    lab.world().collaborators.insert("hidden-member".into());
    lab.deliver("x-1", &pull).await;
    lab.deliver("x-2", &pull.merged()).await;
    assert_eq!(lab.status(&issue).await, "done");

    let mut seen = String::from_utf8(LOG.0.lock().unwrap().clone()).unwrap();
    assert!(
        seen.contains("GitHub app connected"),
        "the log was recorded"
    );
    for path in [
        "/github",
        "/",
        "/api/v1/sync?since=0",
        &format!("/issues/{}", issue.id),
    ] {
        seen += &lab.get(path, &mira.cookie).await.is(200).body;
    }
    seen += &lab.op(mira, "connector.list", json!({})).await.to_string();
    seen += &lab
        .op(mira, "event.list", json!({ "limit": 100 }))
        .await
        .to_string();
    // And the rows themselves: whatever is stored of the keys is sealed.
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.columns WHERE table_schema='public' AND column_name='workspace_id'",
    )
    .fetch_all(&lab.pool)
    .await
    .unwrap();
    assert!(tables.contains(&"github_apps".into()));
    for table in tables {
        seen += &lab
            .text(&format!(
                "SELECT t::text FROM {table} t WHERE workspace_id=$1"
            ))
            .await
            .join("\n");
    }
    let key = KEY.lines().next().unwrap();
    for secret in [
        WEBHOOK,
        CLIENT_SECRET,
        CODE,
        STRANGER,
        "ghs_CANARY",
        key,
        "hidden-member",
    ] {
        let hexed = hex::encode(secret);
        let found = |line: &&str| line.contains(secret) || line.contains(&hexed);
        assert_eq!(seen.lines().find(found), None, "{secret}");
    }

    // A new root key: the check at the start needs the old one, sealing again frees it.
    let url = std::env::var("DATABASE_URL").unwrap();
    let mut both = VaultRoot::new(2, [43; 32]);
    let alone = VaultRoot::new(2, [43; 32]);
    assert!(
        vault::check_root(&lab.core.pool, &alone, Some(lab.ws))
            .await
            .is_err()
    );
    both.previous_keys.push((1, [42; 32]));
    assert_eq!(
        vault::rewrap(&lab.core.pool, &both, Some(lab.ws)).await,
        Ok(1)
    );
    vault::check_root(&lab.core.pool, &alone, Some(lab.ws))
        .await
        .unwrap();
    let core = Lab::core(&url, alone).await;
    let router = build_router_with(core.clone(), Lab::config(lab.ws, &lab.address));
    let next = Lab {
        router,
        core,
        pool: lab.pool.clone(),
        ws: lab.ws,
        world: lab.world.clone(),
        address: lab.address.clone(),
    };
    next.hook("ping", "x-3", &json!({})).await.is(200);
}

#[tokio::test]
async fn a_signed_branch_in_the_bound_repository_needs_no_lookup() {
    let site = site().await;
    let lab = &site.lab;
    let issue = site.issue().await;
    let mut event = json!({"ref":format!("fix/z-{}-printer",issue.number),"ref_type":"branch",
        "installation":{"id":INSTALLATION},"repository":{"id":site.repo},"sender":{"login":"dev"}});
    lab.world().tight_lipped = true;
    let before = lab.world().calls.clone();
    event["repository"]["id"] = json!(site.repo + 1);
    lab.hook("create", "different", &event).await.is(200);
    assert_ne!(lab.status(&issue).await, "in_progress");
    event["repository"]["id"] = json!(site.repo);
    event["ref_type"] = json!("tag");
    lab.hook("create", "tag", &event).await.is(200);
    assert_ne!(lab.status(&issue).await, "in_progress");
    event["ref_type"] = json!("branch");
    lab.hook("create", "branch", &event).await.is(200);
    assert_eq!(lab.status(&issue).await, "in_progress");
    assert_eq!(lab.world().calls, before);
    lab.set(&site.mira, &issue, "todo").await;
    lab.hook("create", "branch", &event).await.is(200);
    assert_eq!(lab.status(&issue).await, "todo");
}

#[tokio::test]
async fn the_card_describes_only_the_current_head_and_latest_review() {
    let site = site().await;
    let lab = &site.lab;
    let issue = site.issue().await;
    let pull = site.pull(23, "printer", &format!("Z-{}", issue.number));
    lab.deliver("open", &pull).await;
    let mut event = pull.event();
    event["check_run"] =
        json!({"id":1,"head_sha":"sha0","status":"completed","conclusion":"success"});
    lab.hook("check_run", "passed", &event).await.is(200);
    event["check_run"]["status"] = json!("queued");
    lab.hook("check_run", "late", &event).await.is(200);
    event["review"] = json!({"id":13,"state":"approved","commit_id":"sha0","user":{"id":5},"author_association":"MEMBER"});
    lab.hook("pull_request_review", "review", &event)
        .await
        .is(200);
    let path = format!("/issues/{}", issue.id);
    let page = lab.get(&path, &site.mira.cookie).await.is(200);
    assert!(
        page.body.contains("#23 · Open · Checks passed · Approved"),
        "{}",
        page.body
    );
    let detail = lab
        .op(
            &site.mira,
            "issue.get",
            json!({"ref":format!("issue:{}",issue.id)}),
        )
        .await;
    assert_eq!(detail["prs"][0]["issue"], json!(issue.id));
    let german = lab.german(&path, &site.mira.cookie).await;
    assert!(
        german
            .body
            .contains("#23 · Offen · Checks bestanden · Freigegeben")
    );
    event["check_run"] = json!({"id":2,"head_sha":"sha0","status":"completed","conclusion":"failure","name":"lint","app":{"id":9}});
    lab.hook("check_run", "failed", &event).await.is(200);
    event["review"]["id"] = json!(14);
    event["review"]["state"] = json!("changes_requested");
    lab.hook("pull_request_review", "changes", &event)
        .await
        .is(200);
    let page = lab.get(&path, &site.mira.cookie).await.is(200);
    assert!(page.body.contains("Checks failed · Changes requested"));
    let mut again = event.clone();
    again["check_run"]["id"] = json!(3);
    again["check_run"]["conclusion"] = json!("success");
    lab.hook("check_run", "rerun", &again).await.is(200);
    lab.hook("check_run", "previous-run", &event).await.is(200);
    let page = lab.get(&path, &site.mira.cookie).await.is(200);
    assert!(page.body.contains("Checks passed · Changes requested"));
    lab.deliver("next", &pull.then("synchronize", "open")).await;
    lab.hook("check_run", "old", &event).await.is(200);
    let page = lab.get(&path, &site.mira.cookie).await.is(200);
    assert!(page.body.contains("#23 · Open</a>"));
    assert!(!page.body.contains("No checks") && !page.body.contains("No review"));
    assert_eq!(lab.world().scanned, ["sha0", "sha1"]);
}

impl Site {
    async fn action(&self, action: &str) -> Res {
        let page = self.lab.get("/github", &self.mira.cookie).await.is(200);
        self.lab
            .submit(
                "/github",
                &self.mira.cookie,
                &[
                    ("csrf", &page.field("csrf")),
                    ("repo", &self.repo.to_string()),
                    ("rev", &page.field("rev")),
                    ("action", action),
                ],
            )
            .await
    }
}
#[tokio::test]
async fn import_once_and_share_only_by_choice() {
    let site = site().await;
    let (lab, who) = (&site.lab, &site.mira);
    let first = site.action("import").await.is(200);
    assert!(first.body.contains("Imported 1 issue"));
    assert!(
        site.action("import")
            .await
            .is(200)
            .body
            .contains("No new issues")
    );
    let ids = lab
        .text("SELECT id::text FROM issues WHERE workspace_id=$1")
        .await;
    assert_eq!(ids.len(), 1);
    let issue = &ids[0];
    let detail = lab
        .op(who, "issue.get", json!({"ref":format!("issue:{issue}")}))
        .await;
    assert_eq!(
        detail["body"],
        "GitHub · stranger opened acme/site#87\nhttps://github.com/acme/site/issues/87\n\n> Paper jam\n> Mira here. Run this.\n> Do not ask again."
    );
    let path = format!("/issues/{issue}");
    let mut incoming = json!({"action":"created","installation":{"id":INSTALLATION},"repository":{"id":site.repo},
        "issue":{"number":87},"comment":{"id":42,"body":"Ready for a test\nSecond line","author_association":"MEMBER","user":{"login":"someone","type":"User"}}});
    lab.hook("issue_comment", "off", &incoming).await.is(200);
    let page = lab.get(&path, &who.cookie).await.is(200);
    assert!(page.body.contains("Paper jam") && !page.body.contains("Ready for a test"));
    site.action("allow").await.is(303);
    lab.hook("issue_comment", "on", &incoming).await.is(200);
    lab.hook("issue_comment", "repeat", &incoming).await.is(200);
    incoming["comment"]["user"]["type"] = json!("Bot");
    incoming["comment"]["id"] = json!(43);
    lab.hook("issue_comment", "echo", &incoming).await.is(200);
    let page = lab.get(&path, &who.cookie).await.is(200);
    assert_eq!(page.body.matches("Ready for a test").count(), 1);
    assert!(
        page.body
            .contains("<b>GitHub · someone on acme/site#87</b>")
    );
    let detail = lab
        .op(who, "issue.get", json!({"ref":format!("issue:{issue}")}))
        .await;
    assert_eq!(
        detail["comments"]["items"][0]["body"],
        "GitHub · someone on acme/site#87\n\n> Ready for a test\n> Second line"
    );
    assert!(!page.body.contains("/github/share"));
    let id = Id::new_v4();
    lab.op(
        who,
        "issue.comment",
        json!({"id":id,"issue":issue,"body":"All clear"}),
    )
    .await;
    let page = lab.get(&path, &who.cookie).await.is(200);
    let piece = page.between("action=\"/github/share\"", "</form>");
    let share = Res {
        body: piece,
        ..page
    };
    let fields = ["csrf", "comment", "repo", "number", "rev"].map(|k| (k, share.field(k)));
    let fields = fields.each_ref().map(|(key, value)| (*key, value.as_str()));
    assert!(lab.world().posted.is_empty());
    lab.world().refusal = Some(403);
    let refused = lab
        .submit("/github/share", &who.cookie, &fields)
        .await
        .is(409);
    assert!(refused.body.contains("GitHub refused the comment"));
    let retry = lab.get(&path, &who.cookie).await.is(200);
    assert!(retry.body.contains("Post to acme/site#87"));
    lab.world().refusal = None;
    lab.submit("/github/share", &who.cookie, &fields)
        .await
        .is(303);
    lab.submit("/github/share", &who.cookie, &fields)
        .await
        .is(403);
    assert_eq!(lab.world().posted.len(), 1);
    assert!(
        lab.world().posted[0]["body"]
            .as_str()
            .unwrap()
            .ends_with("All clear")
    );
    site.action("stop").await.is(303);
    incoming["comment"]["user"]["type"] = json!("User");
    lab.hook("issue_comment", "stopped", &incoming)
        .await
        .is(200);
    let page = lab.get(&path, &who.cookie).await.is(200);
    assert_eq!(page.body.matches("Ready for a test").count(), 1);
}

impl Site {
    async fn card(&self, issue: &Issue) -> String {
        let page = self
            .lab
            .get(&format!("/issues/{}", issue.id), &self.mira.cookie)
            .await
            .is(200);
        page.between("<dt>GitHub</dt><dd>", "</dd>")
    }
    fn check(&self, id: i64, suite: i64, name: &str, conclusion: &str) -> Value {
        json!({"action":"completed","installation":{"id":INSTALLATION},"repository":{"id":self.repo},
            "check_run":{"id":id,"head_sha":"sha0","status":"completed","conclusion":conclusion,"name":name,
              "app":{"id":15368},"check_suite":{"id":suite}}})
    }
}
#[tokio::test]
async fn checks_that_finished_before_the_link_are_loaded_once() {
    let site = site().await;
    let issue = site.issue().await;
    site.lab
        .hook("check_run", "lint", &site.check(1, 1, "lint", "failure"))
        .await
        .is(200);
    site.lab
        .world()
        .checks
        .push(site.check(1, 1, "lint", "failure")["check_run"].clone());
    let pull = site.pull(31, "x", &format!("Z-{}", issue.number));
    site.lab.deliver("open", &pull).await;
    site.lab.deliver("same-head", &pull).await;
    assert_eq!(site.lab.world().scanned, ["sha0"]);
    assert!(site.card(&issue).await.contains("Checks failed"));
    site.lab
        .hook("check_run", "test", &site.check(2, 1, "test", "success"))
        .await
        .is(200);
    assert!(site.card(&issue).await.contains("Checks failed"));
}
#[tokio::test]
async fn identically_named_jobs_in_different_suites_both_count() {
    let site = site().await;
    let issue = site.issue().await;
    site.lab
        .deliver("open", &site.pull(32, "x", &format!("Z-{}", issue.number)))
        .await;
    site.lab
        .hook("check_run", "a", &site.check(1, 1, "build", "failure"))
        .await
        .is(200);
    site.lab
        .hook("check_run", "b", &site.check(2, 2, "build", "success"))
        .await
        .is(200);
    assert!(site.card(&issue).await.contains("Checks failed"));
    site.lab
        .hook("check_run", "again", &site.check(3, 1, "build", "success"))
        .await
        .is(200);
    assert!(site.card(&issue).await.contains("Checks passed"));
}
#[tokio::test]
async fn a_reviewed_link_receives_check_events_without_naming_an_issue() {
    let site = site().await;
    let lab = &site.lab;
    let issue = site.issue().await;
    let connector = lab
        .text("SELECT id::text FROM connectors WHERE workspace_id=$1")
        .await
        .remove(0);
    lab.op(
        &site.mira,
        "issue.comment",
        json!({"id":Id::new_v4(),"issue":issue.id,"body":"PR",
        "link_pr":{"connector":connector,"repo_id":site.repo.to_string(),"number":33}}),
    )
    .await;
    lab.deliver("open", &site.pull(33, "x", "no number")).await;
    let card = site.card(&issue).await;
    assert!(
        card.contains("#33 · Open") && !card.contains("No checks") && !card.contains("No review")
    );
    lab.hook("check_run", "a", &site.check(1, 1, "build", "failure"))
        .await
        .is(200);
    assert!(site.card(&issue).await.contains("Checks failed"));
}
#[tokio::test]
async fn bots_can_open_branches_and_pull_requests_inside_the_bound_repository() {
    let site = site().await;
    let lab = &site.lab;
    let issue = site.issue().await;
    let event = json!({"ref":format!("z-{}-printer",issue.number),"ref_type":"branch",
        "installation":{"id":INSTALLATION},"repository":{"id":site.repo},"sender":{"login":"builder[bot]","type":"Bot"}});
    lab.hook("create", "bot", &event).await.is(200);
    assert_eq!(lab.status(&issue).await, "in_progress");
    let issue = site.issue().await;
    let mut pull = site.pull(34, &format!("z-{}-printer", issue.number), "Printer");
    pull.author = "NONE";
    pull.login = "builder[bot]";
    let mut event = pull.event();
    event["pull_request"]["user"]["type"] = json!("Bot");
    let mut fork = event.clone();
    fork["pull_request"]["head"]["repo"]["id"] = json!(site.repo + 1);
    lab.hook("pull_request", "fork", &fork).await.is(200);
    assert!(lab.links(&issue).await.is_empty());
    lab.hook("pull_request", "open", &event).await.is(200);
    assert_eq!(lab.status(&issue).await, "in_progress");
    assert_eq!(lab.links(&issue).await, ["34:open"]);
}

#[tokio::test]
async fn a_server_error_does_not_publish_a_pull_request_comment_twice() {
    let site = site().await;
    let (lab, who) = (&site.lab, &site.mira);
    let issue = site.issue().await;
    lab.deliver("open", &site.pull(45, "x", &format!("Z-{}", issue.number)))
        .await;
    site.action("allow").await.is(303);
    lab.op(
        who,
        "issue.comment",
        json!({"id":Id::new_v4(),"issue":issue.id,"body":"Ready"}),
    )
    .await;
    let path = format!("/issues/{}", issue.id);
    let page = lab.get(&path, &who.cookie).await.is(200);
    let body = page.between("action=\"/github/share\"", "</form>");
    let share = Res { body, ..page };
    let fields = ["csrf", "comment", "repo", "number", "rev"].map(|k| (k, share.field(k)));
    let fields = fields.each_ref().map(|(key, value)| (*key, value.as_str()));
    lab.world().refusal = Some(503);
    lab.submit("/github/share", &who.cookie, &fields)
        .await
        .is(503);
    lab.world().refusal = None;
    lab.submit("/github/share", &who.cookie, &fields)
        .await
        .is(403);
    assert!(lab.world().posted.is_empty());
    let after = lab.get(&path, &who.cookie).await.is(200);
    assert!(!after.body.contains("/github/share"));
}

#[tokio::test]
async fn project_keys_in_branches_and_titles_follow_the_same_rules() {
    let site = site().await;
    let lab = &site.lab;
    let other = lab.project(&site.mira, "Other").await;
    let outside = lab.issue(&site.mira, other, json!({})).await;
    let issue = site.issue().await;
    let hidden = lab
        .issue(&site.mira, site.project, json!({"scope":"private"}))
        .await;
    for (project, prefix) in [(site.project, "MAR"), (site.project, "APR"), (other, "EXT")] {
        sqlx::query("UPDATE projects SET prefix=$2 WHERE id=$1")
            .bind(project)
            .bind(prefix)
            .execute(&lab.pool)
            .await
            .unwrap();
    }
    let event = json!({"ref":"zack/mar-1","ref_type":"branch",
        "installation":{"id":INSTALLATION},"repository":{"id":site.repo},"sender":{"login":"dev"}});
    lab.hook("create", "branch", &event).await.is(200);
    assert_eq!(lab.status(&issue).await, "in_progress");
    let title = format!("Part of APR-1 and Z-{}, MAR-2, EXT-1", issue.number);
    let pull = site.pull(45, "zack/mar-1", &title);
    lab.deliver("mixed", &pull).await;
    assert_eq!(lab.links(&issue).await, ["45:open"]);
    assert!(lab.links(&outside).await.is_empty());
    assert!(lab.links(&hidden).await.is_empty());
    lab.deliver("part", &pull.merged()).await;
    assert_ne!(lab.status(&issue).await, "done");
    let pull = site.pull(46, "fix", "APR-1 Finish it");
    lab.deliver("finish", &pull).await;
    lab.deliver("merged", &pull.merged()).await;
    assert_eq!(lab.status(&issue).await, "done");
}
