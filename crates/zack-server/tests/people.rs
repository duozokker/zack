//! The first owner and everybody after: links, roles and removal, and every way to abuse them.
//! Each test owns a database, because a first start happens once per database. Needs a
//! `DATABASE_URL` that may create databases.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use sqlx::{
    PgPool, Row,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tower::ServiceExt;
use zack_core::Core;
use zack_proto::{Id, proof};
use zack_server::{ServerConfig, build_router_with, html::PAGE_LIMIT, keys, people};
use zack_vault::VaultRoot;

#[path = "people/mail.rs"]
mod mail;
#[path = "people/smtp.rs"]
mod smtp;

const ORIGIN: &str = "http://127.0.0.1:3000";
const VERIFIER: &str = "a-pkce-verifier-of-sufficient-length-0123456789";
const DEVICE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const FORM: &str = "application/x-www-form-urlencoded";

struct Res {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}
impl Res {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
    #[track_caller]
    fn is(self, status: u16) -> Self {
        assert_eq!(self.status.as_u16(), status, "{}", self.body);
        self
    }
    #[track_caller]
    fn says(self, text: &str) -> Self {
        assert!(self.body.contains(text), "no {text:?} in {}", self.body);
        self
    }
    fn cookie(&self, name: &str) -> String {
        self.headers
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().split(';').next().unwrap())
            .find(|v| v.starts_with(name))
            .unwrap_or_else(|| panic!("no cookie {name}: {}", self.body))
            .into()
    }
    fn hidden(&self, name: &str) -> String {
        let start = format!("name=\"{name}\" value=\"");
        let at = self.body.find(&start).expect(name) + start.len();
        self.body[at..].split('"').next().unwrap().into()
    }
    /// The path of the link that the page shows once.
    fn link(&self) -> String {
        let start = format!("{ORIGIN}/join/");
        let at = self.body.find(&start).expect("a link") + ORIGIN.len();
        self.body[at..].split(['<', '"']).next().unwrap().into()
    }
}

struct Lab {
    router: Router,
    pool: PgPool,
    admin: String,
    database: String,
    ws: Id,
}
/// An empty database of its own, migrated, and the login that prepares fixtures.
async fn database() -> (String, String, PgPool) {
    let admin = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
    let name = format!("zack_people_{}", Id::new_v4().simple());
    let root = PgPool::connect(&admin).await.unwrap();
    // Two at once would fight over the template.
    let mut one = root.acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(40)")
        .execute(&mut *one)
        .await
        .unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut *one)
        .await
        .unwrap();
    let options = admin.parse::<PgConnectOptions>().unwrap().database(&name);
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect_with(options)
        .await
        .unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    zack_core::run_migrations(&pool, &migrations).await.unwrap();
    sqlx::query("SELECT pg_advisory_unlock(40)")
        .execute(&mut *one)
        .await
        .unwrap();
    (admin, name, pool)
}
impl Lab {
    async fn new() -> Self {
        Self::with(ServerConfig::default(), false).await
    }
    async fn with(config: ServerConfig, dev: bool) -> Self {
        let (admin, database, pool) = database().await;
        let runtime = admin
            .parse::<PgConnectOptions>()
            .unwrap()
            .database(&database)
            .options([("role", "zack_runtime")]);
        let runtime = PgPoolOptions::new()
            .max_connections(6)
            .connect_with(runtime)
            .await
            .unwrap();
        // The login that serves requests finds its workspace on its own.
        let ws = people::home(&runtime).await.unwrap();
        let mut core = Core::new(runtime, Some(VaultRoot::new(1, [42; 32])));
        core.public_origin = ORIGIN.into();
        core.dev_mode = dev;
        let config = ServerConfig {
            workspace: Some(ws),
            ..config
        };
        Self {
            router: build_router_with(Arc::new(core), config),
            pool,
            admin,
            database,
            ws,
        }
    }
    async fn done(self) {
        let Self {
            router,
            pool,
            admin,
            database,
            ..
        } = self;
        drop(router);
        pool.close().await;
        let root = PgPool::connect(&admin).await.unwrap();
        sqlx::query(&format!("DROP DATABASE {database} WITH (FORCE)"))
            .execute(&root)
            .await
            .unwrap();
    }
    async fn send(&self, request: Request<Body>) -> Res {
        let mut request = request;
        let knows = zack_proto::knows().parse().unwrap();
        request.headers_mut().insert(zack_proto::KNOWS, knows);
        let peer: std::net::SocketAddr = "127.0.0.1:40000".parse().unwrap();
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
        let reply = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = reply.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        Res {
            status: parts.status,
            headers: parts.headers,
            body: String::from_utf8(body.to_vec()).unwrap(),
        }
    }
    async fn get(&self, path: &str, cookie: &str) -> Res {
        let request = Request::get(path).header(header::COOKIE, cookie);
        self.send(request.body(Body::empty()).unwrap()).await
    }
    async fn submit(&self, path: &str, cookie: &str, fields: &[(&str, &str)]) -> Res {
        self.submit_from(path, cookie, fields, "null", "same-origin")
            .await
    }
    async fn submit_from(
        &self,
        path: &str,
        cookie: &str,
        fields: &[(&str, &str)],
        origin: &str,
        site: &str,
    ) -> Res {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, FORM)
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, origin)
            .header("sec-fetch-site", site);
        self.send(request.body(Body::from(form(fields))).unwrap())
            .await
    }
    async fn start_link(&self) -> String {
        let link = people::start_link(&self.runtime().await, ORIGIN, self.ws)
            .await
            .unwrap()
            .expect("nobody is here yet");
        link.strip_prefix(ORIGIN).unwrap().into()
    }
    async fn runtime(&self) -> PgPool {
        let options = self
            .admin
            .parse::<PgConnectOptions>()
            .unwrap()
            .database(&self.database)
            .options([("role", "zack_runtime")]);
        PgPoolOptions::new()
            .max_connections(6)
            .connect_with(options)
            .await
            .unwrap()
    }
    /// Opens a link as a new browser and sends its form.
    async fn join(&self, path: &str, fields: &[(&str, &str)]) -> Res {
        let page = self.get(path, "").await.is(200);
        self.join_from(&page, path, fields).await
    }
    async fn join_from(&self, page: &Res, path: &str, fields: &[(&str, &str)]) -> Res {
        let csrf = page.hidden("csrf");
        let mut all = vec![("csrf", csrf.as_str()), ("action", "join")];
        all.extend_from_slice(fields);
        self.submit(path, &page.cookie("zack_pre"), &all).await
    }
    async fn owner(&self) -> String {
        let path = self.start_link().await;
        let fields = [("name", "Mara"), ("email", "Mara@Example.test")];
        self.join(&path, &fields)
            .await
            .is(303)
            .cookie("zack_session")
    }
    /// One form of the people pages, with a fresh token from the page itself.
    async fn act(&self, path: &str, cookie: &str, fields: &[(&str, &str)]) -> Res {
        let csrf = self.get(path, cookie).await.is(200).hidden("csrf");
        let mut all = vec![("csrf", csrf.as_str())];
        all.extend_from_slice(fields);
        self.submit(path, cookie, &all).await
    }
    async fn invite(&self, cookie: &str, name: &str, role: &str, email: &str) -> String {
        let fields = [
            ("action", "invite"),
            ("name", name),
            ("role", role),
            ("email", email),
        ];
        self.act("/people", cookie, &fields).await.is(200).link()
    }
    /// Invites somebody and joins as them, in a browser of their own.
    async fn colleague(&self, owner: &str, name: &str, role: &str) -> (Id, String) {
        let path = self.invite(owner, name, role, "").await;
        let email = format!("{}@example.test", name.to_lowercase());
        let cookie = self
            .join(&path, &[("email", &email)])
            .await
            .is(303)
            .cookie("zack_session");
        (self.person(name).await, cookie)
    }
    async fn person(&self, name: &str) -> Id {
        sqlx::query_scalar("SELECT id FROM actors WHERE name=$1 AND kind='human'")
            .bind(name)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    /// The owner opens the page of this person and removes them.
    async fn remove(&self, id: Id, by: &str) {
        let path = format!("/people/{id}");
        self.act(&path, by, &[("action", "remove")]).await.is(303);
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.pool).await.unwrap();
    }
    async fn ask_device(&self, key: &Ed25519KeyPair) -> Res {
        let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
        let key = keys::b64(key.public_key().as_ref());
        let fields = [
            ("client_id", "zack-cli"),
            ("label", "laptop"),
            ("proof_public_key", &key),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
        self.send(request.body(Body::from(form(&fields))).unwrap())
            .await
    }
    /// The whole device grant of one agent of this person.
    async fn agent(&self, cookie: &str) -> Agent {
        let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
        let asked = self.ask_device(&key).await.is(200).json();
        let path = card_of(&asked);
        let typed = asked["user_code"].as_str().unwrap();
        self.act(&path, cookie, &[("action", "approve"), ("code", typed)])
            .await
            .is(303);
        let code = asked["device_code"].as_str().unwrap();
        let body = form(&[
            ("grant_type", DEVICE),
            ("client_id", "zack-cli"),
            ("device_code", code),
            ("code_verifier", VERIFIER),
        ]);
        let tokens = self
            .proven(&key, "/oauth/token", FORM, body, "", "")
            .await
            .is(200)
            .json();
        Agent { key, tokens }
    }
    async fn proven(
        &self,
        key: &Ed25519KeyPair,
        target: &str,
        kind: &str,
        body: String,
        token: &str,
        bearer: &str,
    ) -> Res {
        let (time, nonce) = (
            chrono::Utc::now().timestamp().to_string(),
            keys::b64(&keys::random::<16>()),
        );
        let message = proof::message("POST", target, body.as_bytes(), token, &time, &nonce);
        let mut request = Request::post(target)
            .header(header::CONTENT_TYPE, kind)
            .header("x-zack-timestamp", time)
            .header("x-zack-nonce", nonce)
            .header(
                "x-zack-proof",
                keys::b64(key.sign(message.as_bytes()).as_ref()),
            );
        if !bearer.is_empty() {
            request = request
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .header("idempotency-key", format!("people-{}", Id::new_v4()));
        }
        self.send(request.body(Body::from(body)).unwrap()).await
    }
    async fn op(&self, agent: &Agent, name: &str, input: Value) -> Res {
        let token = agent.token();
        let target = format!("/api/v1/op/{name}");
        self.proven(
            &agent.key,
            &target,
            "application/json",
            input.to_string(),
            token,
            token,
        )
        .await
    }
    /// An operation of somebody who is signed in in a browser.
    async fn own_op(&self, cookie: &str, name: &str, input: Value) -> Res {
        let request = Request::post(format!("/api/v1/op/{name}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header("idempotency-key", format!("people-{}", Id::new_v4()));
        self.send(request.body(Body::from(input.to_string())).unwrap())
            .await
    }
    /// Everything that could tell whether somebody changed the people of this server.
    async fn roster(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT concat_ws(' ',name,role,enabled,verified_email,rev) FROM actors WHERE kind='human'
             UNION ALL SELECT concat_ws(' ','invite',actor_id,revoked_at,accepted_at) FROM invites ORDER BY 1",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}
struct Agent {
    key: Ed25519KeyPair,
    tokens: Value,
}
impl Agent {
    fn token(&self) -> &str {
        self.tokens["access_token"].as_str().unwrap()
    }
}

/// The path of the page where this request is approved, as the asking computer shows it.
fn card_of(asked: &Value) -> String {
    let link = asked["verification_uri_complete"].as_str().unwrap();
    link.strip_prefix(ORIGIN).unwrap().into()
}
fn form(fields: &[(&str, &str)]) -> String {
    let escape = |text: &str| -> String {
        text.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    char::from(b).to_string()
                }
                b => format!("%{b:02X}"),
            })
            .collect()
    };
    let pairs = fields
        .iter()
        .map(|(k, v)| format!("{}={}", escape(k), escape(v)));
    pairs.collect::<Vec<_>>().join("&")
}
#[track_caller]
fn check_page(name: &str, page: &Res) {
    assert!(page.body.len() < PAGE_LIMIT, "{name}: {}", page.body.len());
    let low = page.body.to_lowercase();
    for bad in ["<script", "javascript:", " onclick", " onload", "<img"] {
        assert!(!low.contains(bad), "{name} contains {bad}");
    }
    assert_eq!(page.header("cache-control"), "no-store", "{name}");
    assert_eq!(page.header("referrer-policy"), "no-referrer", "{name}");
    assert_eq!(page.header("x-frame-options"), "DENY", "{name}");
}
/// People who have joined.
const JOINED: &str = "SELECT count(*) FROM actors WHERE verified_email IS NOT NULL";
const GONE: &str = "This link does not work";
const ME: [(&str, &str); 2] = [("name", "Mara"), ("email", "mara@example.test")];

// The first owner

#[tokio::test]
async fn whoever_opens_the_start_link_is_the_owner() {
    let lab = Lab::new().await;
    let path = lab.start_link().await;
    let page = lab.get(&path, "").await.is(200);
    check_page("start", &page);
    let done = lab.join_from(&page, &path, &ME).await.is(303);
    assert_eq!(done.header("location"), "/download");
    let set = done.header("set-cookie");
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax"));
    let cookie = done.cookie("zack_session");
    lab.get("/", &cookie)
        .await
        .is(200)
        .says("Signed in as <b>Mara</b>");
    lab.get("/api/v1/ops", &cookie).await.is(200);
    let row = sqlx::query("SELECT role,kind,verified_email FROM actors")
        .fetch_all(&lab.pool)
        .await
        .unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].get::<&str, _>("role"), "owner");
    assert_eq!(row[0].get::<&str, _>("verified_email"), "mara@example.test");
    // The route is gone for good, and a new start prints nothing.
    lab.get(&path, "").await.is(404).says(GONE);
    let none = people::start_link(&lab.runtime().await, ORIGIN, lab.ws).await;
    assert!(none.unwrap().is_none());
    lab.done().await;
}

#[tokio::test]
async fn two_first_owners_at_once_make_one() {
    let lab = Lab::new().await;
    for _ in 0..3 {
        let path = lab.start_link().await;
        let mut pages = vec![];
        for _ in 0..6 {
            pages.push(lab.get(&path, "").await.is(200));
        }
        let emails: Vec<String> = (0..6).map(|n| format!("p{n}@example.test")).collect();
        let fields: Vec<_> = emails
            .iter()
            .map(|e| [("name", "Mara"), ("email", e.as_str())])
            .collect();
        let tries = pages
            .iter()
            .zip(&fields)
            .map(|(page, fields)| lab.join_from(page, &path, fields));
        let mut tries: Vec<_> = tries.map(Box::pin).collect();
        // Polled together, so they meet at the lock.
        let (a, b, c, d, e, f) = {
            let mut next = || tries.pop().unwrap();
            tokio::join!(next(), next(), next(), next(), next(), next())
        };
        let all = [a, b, c, d, e, f].map(|r| r.status.as_u16());
        assert_eq!(all.iter().filter(|s| **s == 303).count(), 1, "{all:?}");
        assert_eq!(all.iter().filter(|s| **s == 404).count(), 5, "{all:?}");
        assert_eq!(lab.count("SELECT count(*) FROM actors").await, 1);
        assert_eq!(lab.count("SELECT count(*) FROM connections").await, 1);
        lab.exec("TRUNCATE actors,connections,invites,token_families,audit_events CASCADE")
            .await;
    }
    lab.done().await;
}

#[tokio::test]
async fn a_start_link_ends_after_an_hour_and_with_the_next_start() {
    let lab = Lab::new().await;
    let old = lab.start_link().await;
    let page = lab.get(&old, "").await.is(200);
    let path = lab.start_link().await;
    assert_ne!(old, path);
    lab.get(&old, "").await.is(404).says(GONE);
    // A form opened before does not help either.
    lab.join_from(&page, &old, &ME).await.is(404).says(GONE);

    let page = lab.get(&path, "").await.is(200);
    let hour: bool = sqlx::query_scalar(
        "SELECT expires_at BETWEEN now()+interval '59 minutes' AND now()+interval '1 hour' FROM invites WHERE revoked_at IS NULL",
    )
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    assert!(hour);
    lab.exec("UPDATE invites SET expires_at=now()-interval '1 second' WHERE revoked_at IS NULL")
        .await;
    lab.get(&path, "").await.is(404).says(GONE);
    lab.join_from(&page, &path, &ME).await.is(404).says(GONE);
    assert_eq!(lab.count(JOINED).await, 0);
    lab.done().await;
}

#[tokio::test]
async fn guessing_and_scanning_use_nothing_up() {
    let lab = Lab::new().await;
    let path = lab.start_link().await;
    // A mail scanner or a chat preview opens every link it sees, some more than once.
    for method in ["GET", "GET", "HEAD", "OPTIONS", "PUT", "DELETE"] {
        let request = Request::builder().method(method).uri(&path);
        lab.send(request.body(Body::empty()).unwrap()).await;
    }
    // Some follow the form without our cookie, token or fields.
    lab.submit(&path, "", &[("action", "join"), ME[0], ME[1]])
        .await
        .is(403);
    assert_eq!(lab.count(JOINED).await, 0);
    let digest: Vec<u8> = sqlx::query_scalar("SELECT lookup_digest FROM invites")
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let id: Id = sqlx::query_scalar("SELECT id FROM invites")
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    // What the database holds opens nothing, and neither do near misses.
    for guess in [
        keys::b64(&digest),
        hex::encode(&digest),
        id.to_string(),
        keys::b64(&keys::random::<32>()),
        "x".into(),
        "%00".into(),
        "a".repeat(5000),
        path.trim_start_matches("/start/")[..42].to_owned(),
        path.trim_start_matches("/start/").to_uppercase(),
    ] {
        for route in ["start", "join"] {
            let page = lab.get(&format!("/{route}/{guess}"), "").await;
            assert_eq!(page.status, 404, "{route} {guess}");
        }
    }
    // Nobody can try for long.
    let mut last = 200;
    for _ in 0..200 {
        let guess = keys::b64(&keys::random::<32>());
        last = lab.get(&format!("/join/{guess}"), "").await.status.as_u16();
    }
    assert_eq!(last, 429);
    lab.done().await;
}

#[tokio::test]
async fn a_second_press_gets_the_same_owner_and_nobody_else_does() {
    let lab = Lab::new().await;
    let path = lab.start_link().await;
    let page = lab.get(&path, "").await.is(200);
    let other = lab.get(&path, "").await.is(200);
    // A browser drops the answer to the first of two presses, and its cookie with it.
    lab.join_from(&page, &path, &ME).await.is(303);
    let cookie = lab
        .join_from(&page, &path, &ME)
        .await
        .is(303)
        .cookie("zack_session");
    lab.get("/api/v1/ops", &cookie).await.is(200);
    lab.join_from(&other, &path, &ME).await.is(404).says(GONE);
    assert_eq!(lab.count("SELECT count(*) FROM actors").await, 1);
    // A minute later it is only a used link.
    lab.exec("UPDATE invites SET accepted_at=accepted_at-interval '2 minutes'")
        .await;
    lab.join_from(&page, &path, &ME).await.is(404).says(GONE);
    lab.done().await;
}

#[tokio::test]
async fn an_empty_server_says_where_its_link_is() {
    let lab = Lab::new().await;
    let front = lab.get("/", "").await.is(200).says("log");
    assert!(!front.body.contains("name=\"email\""));
    check_page("front, nobody yet", &front);
    lab.owner().await;
    let front = lab.get("/", "").await.is(200);
    assert!(front.body.contains("name=\"email\""));
    lab.done().await;
}

/// Managed databases hand out a login that owns the tables and is bound by row security.
#[tokio::test]
async fn the_server_finds_the_workspace_with_people() {
    let (admin, name, pool) = database().await;
    let runtime = admin
        .parse::<PgConnectOptions>()
        .unwrap()
        .database(&name)
        .options([("role", "zack_runtime")]);
    let runtime = PgPool::connect_with(runtime).await.unwrap();
    let (a, b) = tokio::join!(people::home(&runtime), people::home(&runtime));
    let made = a.unwrap();
    assert_eq!(b.unwrap(), made, "two starts at once make one");
    assert!(
        people::start_link(&runtime, ORIGIN, made)
            .await
            .unwrap()
            .is_some()
    );
    let add = async |slug: &str| {
        let id: Id = sqlx::query_scalar("INSERT INTO workspaces(slug) VALUES($1) RETURNING id")
            .bind(slug)
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO actors(workspace_id,name,handle,kind) VALUES($1,'a','a','human')")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        id
    };
    // An import fills another one while the first still waits for its owner: that one is meant, and
    // it never gets an owner by a link.
    let imported = add("imported").await;
    for login in [&pool, &runtime] {
        assert_eq!(people::home(login).await.unwrap(), imported);
        assert!(
            people::start_link(login, ORIGIN, imported)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            people::start_link(login, ORIGIN, Id::new_v4())
                .await
                .unwrap()
                .is_none()
        );
    }
    // With two in use nobody can tell, so the server does not pick one.
    add("second").await;
    for login in [&pool, &runtime] {
        let error = people::home(login).await.unwrap_err();
        assert!(error.contains("ZACK_WORKSPACE_ID"), "{error}");
    }
    runtime.close().await;
    pool.close().await;
    let root = PgPool::connect(&admin).await.unwrap();
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&root)
        .await
        .unwrap();
}

// Colleagues

#[tokio::test]
async fn a_colleague_joins_with_one_link() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    check_page("people", &lab.get("/people", &owner).await.is(200));
    let fields = [
        ("action", "invite"),
        ("name", "Noor <b>"),
        ("role", "member"),
        ("email", ""),
    ];
    let shown = lab.act("/people", &owner, &fields).await.is(200);
    check_page("people, link", &shown);
    let path = shown.link();
    // Work can wait for them before they have ever been here.
    let noor = lab.person("Noor <b>").await;
    let issue = json!({ "id": Id::new_v4(), "mode": "commit",
        "fields": { "title": "Call the bakery", "assignee": noor } });
    lab.own_op(&owner, "issue.create", issue).await.is(200);

    let page = lab.get(&path, "").await.is(200).says("Noor &lt;b&gt;");
    check_page("join", &page);
    let done = lab
        .join_from(&page, &path, &[("email", "noor@example.test")])
        .await
        .is(303);
    assert_eq!(done.header("location"), "/download");
    let cookie = done.cookie("zack_session");
    lab.get("/find", &cookie)
        .await
        .is(200)
        .says("Call the bakery");
    lab.get(&path, "").await.is(404).says(GONE);
    let row = sqlx::query("SELECT role,verified_email FROM actors WHERE id=$1")
        .bind(noor)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(row.get::<&str, _>("role"), "member");
    assert_eq!(row.get::<&str, _>("verified_email"), "noor@example.test");
    // A member sees who is here and can change nothing.
    let people = lab.get("/people", &cookie).await.is(200).says("Mara");
    assert!(!people.body.contains("name=\"action\" value=\"invite\""));
    lab.done().await;
}

#[tokio::test]
async fn one_form_is_one_invitation() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let page = lab.get("/people", &owner).await.is(200);
    let (csrf, number) = (page.hidden("csrf"), page.hidden("challenge"));
    let fields = [
        ("csrf", csrf.as_str()),
        ("challenge", number.as_str()),
        ("action", "invite"),
        ("name", "Noor"),
        ("role", "member"),
        ("email", "noor@example.test"),
    ];
    let first = lab.submit("/people", &owner, &fields).await.is(200).link();
    let second = lab.submit("/people", &owner, &fields).await.is(200).link();
    // The link in the mail still works, and there is only this one invitation.
    assert_eq!(first, second);
    lab.get(&first, "").await.is(200);
    let invites = "SELECT count(*) FROM invites WHERE created_by IS NOT NULL";
    assert_eq!(lab.count(invites).await, 1);
    let humans = "SELECT count(*) FROM actors WHERE kind='human'";
    assert_eq!(lab.count(humans).await, 2);
    // Somebody makes a new link, and then the old form comes once more.
    let noor = format!("/people/{}", lab.person("Noor").await);
    let newer = lab.act(&noor, &owner, &[("action", "link")]).await.link();
    let late = lab.submit("/people", &owner, &fields).await.is(409);
    late.says("There is a newer link");
    lab.get(&newer, "").await.is(200);
    assert_eq!(lab.count(invites).await, 2);
    lab.join(&newer, &[("email", "noor@example.test")])
        .await
        .is(303);
    lab.submit("/people", &owner, &fields).await.is(404);
    // Another colleague of the same name is another person.
    let other = lab.invite(&owner, "Noor", "member", "").await;
    assert_ne!(first, other);
    assert_eq!(lab.count(humans).await, 3);
    lab.done().await;
}

#[tokio::test]
async fn used_expired_and_revoked_links_answer_alike() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let email = [("email", "x@example.test")];
    let unknown = lab
        .get(&format!("/join/{}", keys::b64(&keys::random::<32>())), "")
        .await
        .is(404)
        .body;

    let used = lab.invite(&owner, "Used", "member", "").await;
    let page = lab.get(&used, "").await.is(200);
    lab.join(&used, &[("email", "used@example.test")])
        .await
        .is(303);
    assert_eq!(
        lab.join_from(&page, &used, &email).await.is(404).body,
        unknown
    );

    let expired = lab.invite(&owner, "Late", "member", "").await;
    let page = lab.get(&expired, "").await.is(200);
    let week: bool = sqlx::query_scalar(
        "SELECT expires_at BETWEEN now()+interval '167 hours' AND now()+interval '7 days'
         FROM invites WHERE accepted_at IS NULL",
    )
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    assert!(week);
    lab.exec("UPDATE invites SET expires_at=now()-interval '1 second' WHERE accepted_at IS NULL")
        .await;
    assert_eq!(
        lab.join_from(&page, &expired, &email).await.is(404).body,
        unknown
    );
    assert_eq!(lab.get(&expired, "").await.is(404).body, unknown);

    // A new link for the same person ends the one before.
    let late = lab.person("Late").await;
    let own = format!("/people/{late}");
    let first = lab.act(&own, &owner, &[("action", "link")]).await.link();
    let page = lab.get(&first, "").await.is(200);
    let second = lab.act(&own, &owner, &[("action", "link")]).await.link();
    assert_eq!(
        lab.join_from(&page, &first, &email).await.is(404).body,
        unknown
    );
    // Taking the person off the list ends the link too.
    let page = lab.get(&second, "").await.is(200);
    lab.act(&own, &owner, &[("action", "remove")]).await.is(303);
    assert_eq!(
        lab.join_from(&page, &second, &email).await.is(404).body,
        unknown
    );
    assert_eq!(
        lab.count("SELECT count(*) FROM actors WHERE verified_email='x@example.test'")
            .await,
        0
    );
    lab.done().await;
}

#[tokio::test]
async fn one_link_lets_one_person_in() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let path = lab.invite(&owner, "Noor", "admin", "").await;
    let (a, b) = (lab.get(&path, "").await, lab.get(&path, "").await);
    let (a, b) = tokio::join!(
        lab.join_from(&a, &path, &[("email", "a@example.test")]),
        lab.join_from(&b, &path, &[("email", "b@example.test")])
    );
    let mut both = [a.status.as_u16(), b.status.as_u16()];
    both.sort();
    assert_eq!(both, [303, 404]);
    assert_eq!(
        lab.count("SELECT count(*) FROM connections WHERE client_id='zack-web'")
            .await,
        2
    );
    lab.done().await;
}

#[tokio::test]
async fn a_link_never_opens_somebody_elses_account() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let path = lab.invite(&owner, "Noor", "member", "").await;
    // The address of the owner is no way in, however it is spelled.
    for email in ["mara@example.test", " MARA@example.TEST "] {
        let refused = lab.join(&path, &[("email", email)]).await.is(409);
        assert!(!refused.header("set-cookie").contains("zack_session"));
    }
    // A link made for one address takes no other.
    let bound = lab
        .invite(&owner, "Finn", "member", "Finn@example.test")
        .await;
    lab.join(&bound, &[("email", "thief@example.test")])
        .await
        .is(303);
    let finn = lab.person("Finn").await;
    let email: String = sqlx::query_scalar("SELECT verified_email FROM actors WHERE id=$1")
        .bind(finn)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(email, "finn@example.test", "the form cannot change it");
    // Nobody is invited twice.
    for taken in ["finn@example.test", "MARA@example.test"] {
        let fields = [
            ("action", "invite"),
            ("name", "Again"),
            ("role", "owner"),
            ("email", taken),
        ];
        lab.act("/people", &owner, &fields).await.is(409);
    }
    // Nor can it be promised to one person and used by another.
    lab.invite(&owner, "Bob", "member", "bob@example.test")
        .await;
    lab.join(&path, &[("email", "bob@example.test")])
        .await
        .is(409);
    // An owner gets no link that signs in as somebody who has joined.
    lab.act(&format!("/people/{finn}"), &owner, &[("action", "link")])
        .await
        .is(404);
    // Before they join, nobody can sign in as an invited person.
    assert_eq!(
        lab.count("SELECT count(*) FROM actors WHERE name='Noor' AND verified_email IS NULL")
            .await,
        1
    );
    lab.done().await;
}

/// Signed in, a link for somebody else is only passed on.
#[tokio::test]
async fn the_owner_does_not_become_the_colleague() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let path = lab.invite(&owner, "Noor", "member", "").await;
    let page = lab.get(&path, &owner).await.is(200);
    check_page("for somebody else", &page);
    assert!(
        !page
            .says("This link is for Noor")
            .body
            .contains("value=\"join\"")
    );
    lab.join(&path, &[("email", "noor@example.test")])
        .await
        .is(303);
    lab.done().await;
}

/// The server of a company has a certificate, and its cookies have other names than a local one.
#[tokio::test]
async fn joining_works_over_https() {
    let mut lab = Lab::new().await;
    let start = lab.start_link().await;
    let mut core = Core::new(lab.runtime().await, Some(VaultRoot::new(1, [42; 32])));
    core.public_origin = "https://zack.example.test".into();
    let config = ServerConfig {
        workspace: Some(lab.ws),
        ..ServerConfig::default()
    };
    lab.router = build_router_with(Arc::new(core), config);
    let join = async |path: &str, fields: &[(&str, &str)]| {
        let page = lab.get(path, "").await.is(200);
        let csrf = page.hidden("csrf");
        let mut all = vec![("csrf", csrf.as_str()), ("action", "join")];
        all.extend_from_slice(fields);
        let done = lab
            .submit(path, &page.cookie("__Host-zack_pre"), &all)
            .await;
        done.is(303).cookie("__Host-zack_session")
    };
    let owner = join(&start, &ME).await;
    let fields = [
        ("action", "invite"),
        ("name", "Noor"),
        ("role", "member"),
        ("email", ""),
    ];
    let page = lab.act("/people", &owner, &fields).await.is(200);
    let link = "https://zack.example.test/join/";
    let at = page.body.find(link).expect("a link") + link.len();
    let token = page.body[at..].split(['<', '"']).next().unwrap();
    let noor = join(&format!("/join/{token}"), &[("email", "noor@example.test")]).await;
    lab.get("/people", &noor).await.is(200);
    lab.done().await;
}

// Roles and removal

#[tokio::test]
async fn only_an_owner_changes_who_is_here() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (mara, (noor, member), (finn, admin)) = (
        lab.person("Mara").await,
        lab.colleague(&owner, "Noor", "member").await,
        lab.colleague(&owner, "Finn", "admin").await,
    );
    let owners_form = lab.get("/people", &owner).await.hidden("csrf");
    let before = lab.roster().await;
    for cookie in [&member, &admin] {
        for target in [mara, noor, finn] {
            let path = format!("/people/{target}");
            lab.get(&path, cookie).await.is(403);
            // Their own valid token, and the one of the owner.
            let own = lab.get("/", cookie).await.hidden("csrf");
            for csrf in [&own, &owners_form] {
                for action in ["role", "remove", "link"] {
                    let fields = [
                        ("csrf", csrf.as_str()),
                        ("action", action),
                        ("role", "owner"),
                    ];
                    lab.submit(&path, cookie, &fields).await.is(403);
                }
            }
        }
        for csrf in [&owners_form, &lab.get("/", cookie).await.hidden("csrf")] {
            let fields = [
                ("csrf", csrf.as_str()),
                ("action", "invite"),
                ("name", "Evil"),
                ("role", "owner"),
            ];
            lab.submit("/people", cookie, &fields).await.is(403);
        }
    }
    assert_eq!(lab.roster().await, before);
    lab.done().await;
}

#[tokio::test]
async fn an_agent_never_changes_who_is_here() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let agent = lab.agent(&owner).await;
    // Even the token of the person's own app, and a v1 token of the owner, are not a browser.
    let old = format!("zk_{}", hex::encode(keys::random::<24>()));
    sqlx::query("INSERT INTO api_tokens(workspace_id,actor_id,name,prefix,token_hash) VALUES($1,$2,'old',$3,$4)")
        .bind(lab.ws)
        .bind(lab.person("Mara").await)
        .bind(&old[..15])
        .bind(hex::encode(keys::sha256(old.as_bytes())))
        .execute(&lab.pool)
        .await
        .unwrap();
    let mara = format!("/people/{}", lab.person("Mara").await);
    let join = lab.invite(&owner, "Noor", "member", "").await;
    let noor = format!("/people/{}", lab.person("Noor").await);
    let csrf = lab.get("/people", &owner).await.hidden("csrf");
    let before = lab.roster().await;
    for token in [agent.token(), &old] {
        for path in ["/people", &mara, &noor, &join, "/start/x"] {
            for cookie in ["", owner.as_str()] {
                let bearer = format!("Bearer {token}");
                let request = Request::get(path)
                    .header(header::AUTHORIZATION, &bearer)
                    .header(header::COOKIE, cookie);
                let page = lab.send(request.body(Body::empty()).unwrap()).await;
                // The list of people is for people.
                assert!(!page.body.contains("mara@example.test"), "{path}");
                for action in ["invite", "role", "link", "remove"] {
                    let fields = [
                        ("csrf", csrf.as_str()),
                        ("action", action),
                        ("name", "Evil"),
                        ("role", "owner"),
                        ("email", "evil@example.test"),
                    ];
                    let request = Request::post(path)
                        .header(header::AUTHORIZATION, &bearer)
                        .header(header::COOKIE, cookie)
                        .header(header::CONTENT_TYPE, FORM);
                    let reply = lab
                        .send(request.body(Body::from(form(&fields))).unwrap())
                        .await;
                    assert!(reply.status.as_u16() >= 400, "{path} {action}");
                }
            }
        }
    }
    assert_eq!(lab.roster().await, before);
    // No operation does it either, and none is called like it could.
    let ops = lab.get("/api/v1/ops", &owner).await.is(200).body;
    for word in [
        "person.", "people", "invite", "actor.", "role", "mail.", "smtp.",
    ] {
        assert!(!ops.contains(&format!("\"name\":\"{word}")), "{word}");
    }
    for op in ["person.invite", "person.role", "person.remove", "mail.test"] {
        lab.op(&agent, op, json!({}))
            .await
            .is(400)
            .says("is not an operation");
    }
    lab.done().await;
}

#[tokio::test]
async fn forged_forms_change_nothing() {
    let lab = Lab::new().await;
    let start = lab.start_link().await;
    let page = lab.get(&start, "").await.is(200);
    let (pre, csrf) = (page.cookie("zack_pre"), page.hidden("csrf"));
    let fields = [("csrf", csrf.as_str()), ("action", "join"), ME[0], ME[1]];
    let evil = ["https://evil.example", "http://127.0.0.1:3000.evil.example"];
    for origin in evil {
        lab.submit_from(&start, &pre, &fields, origin, "cross-site")
            .await
            .is(403);
    }
    lab.submit_from(&start, &pre, &fields, "null", "cross-site")
        .await
        .is(403);
    // The token belongs to this browser and to this link.
    lab.submit(&start, "zack_pre=AAAAAAAAAAAAAAAAAAAAAA", &fields)
        .await
        .is(403);
    assert_eq!(lab.count(JOINED).await, 0);

    let owner = lab.owner().await;
    let (noor, noors) = lab.colleague(&owner, "Noor", "member").await;
    let own = format!("/people/{noor}");
    let list = lab.get("/people", &owner).await.hidden("csrf");
    let person = lab.get(&own, &owner).await.hidden("csrf");
    let foreign = lab.get("/people", &noors).await.is(200);
    assert!(!foreign.body.contains("name=\"csrf\""));
    let before = lab.roster().await;
    for (path, csrf) in [("/people", &list), (own.as_str(), &person)] {
        for action in ["invite", "role", "link", "remove"] {
            let fields = |csrf| {
                [
                    ("csrf", csrf),
                    ("action", action),
                    ("name", "Evil"),
                    ("role", "owner"),
                ]
            };
            for origin in evil {
                lab.submit_from(path, &owner, &fields(csrf), origin, "cross-site")
                    .await
                    .is(403);
            }
            lab.submit(path, &owner, &fields("AAAA")).await.is(403);
            lab.submit(path, &owner, &fields("")).await.is(403);
            // A token of another page is not one for this.
            let other = if path == "/people" { &person } else { &list };
            lab.submit(path, &owner, &fields(other)).await.is(403);
        }
    }
    assert_eq!(lab.roster().await, before);
    lab.done().await;
}

#[tokio::test]
async fn the_last_owner_stays() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let mara = format!("/people/{}", lab.person("Mara").await);
    lab.invite(&owner, "Never came", "owner", "").await;
    lab.get(&mara, &owner).await.is(200).says("The only owner");
    let path = lab.invite(&owner, "Noor", "owner", "").await;
    let noors = lab
        .join(&path, &[("email", "noor@example.test")])
        .await
        .is(303)
        .cookie("zack_session");
    let noor = format!("/people/{}", lab.person("Noor").await);
    // A form from when there were two of them. An invited owner who never came does not count.
    let old = lab.get(&mara, &owner).await.is(200).hidden("csrf");
    lab.act(&noor, &owner, &[("action", "role"), ("role", "member")])
        .await
        .is(303);
    let before = lab.roster().await;
    for fields in [
        &[("csrf", old.as_str()), ("action", "remove")][..],
        &[
            ("csrf", old.as_str()),
            ("action", "role"),
            ("role", "member"),
        ],
    ] {
        lab.submit(&mara, &owner, fields).await.is(409);
    }
    assert_eq!(lab.roster().await, before);
    lab.act(&noor, &owner, &[("action", "role"), ("role", "owner")])
        .await
        .is(303);
    // Two owners who remove each other at the same moment: one of them stays.
    let (a, b) = (
        lab.get(&noor, &owner).await.hidden("csrf"),
        lab.get(&mara, &noors).await.hidden("csrf"),
    );
    let (a, b) = ([("csrf", a.as_str())], [("csrf", b.as_str())]);
    let (a, b) = ([a[0], ("action", "remove")], [b[0], ("action", "remove")]);
    let (a, b) = tokio::join!(lab.submit(&noor, &owner, &a), lab.submit(&mara, &noors, &b));
    let mut both = [a.status.as_u16(), b.status.as_u16()];
    both.sort();
    assert_eq!(both, [303, 403]);
    assert_eq!(
        lab.count("SELECT count(*) FROM actors WHERE role='owner' AND enabled AND verified_email IS NOT NULL")
            .await,
        1
    );
    lab.done().await;
}

#[tokio::test]
async fn a_role_changes_at_once() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (noor, noors) = lab.colleague(&owner, "Noor", "member").await;
    let own = format!("/people/{noor}");
    lab.get(&own, &noors).await.is(403);
    lab.act(&own, &owner, &[("action", "role"), ("role", "owner")])
        .await
        .is(303);
    lab.get(&own, &noors).await.is(200);
    // What she hands out as an owner ends when she no longer is one.
    let path = lab.invite(&noors, "Friend", "owner", "").await;
    let page = lab.get(&path, "").await.is(200);
    // Forms she opened as an owner, with tokens that stay valid for her session.
    let list = lab.get("/people", &noors).await.hidden("csrf");
    let single = lab.get(&own, &noors).await.hidden("csrf");
    lab.act(&own, &owner, &[("action", "role"), ("role", "member")])
        .await
        .is(303);
    let before = lab.roster().await;
    for (path, csrf) in [("/people", &list), (own.as_str(), &single)] {
        let actions: &[&str] = match path {
            "/people" => &["invite"],
            _ => &["role", "link", "remove"],
        };
        for action in actions {
            let fields = [
                ("csrf", csrf.as_str()),
                ("action", *action),
                ("name", "Evil"),
                ("role", "owner"),
            ];
            lab.submit(path, &noors, &fields).await.is(403);
        }
    }
    assert_eq!(lab.roster().await, before);
    lab.join_from(&page, &path, &[("email", "friend@example.test")])
        .await
        .is(404)
        .says(GONE);
    for role in ["", "root", "Owner"] {
        lab.act(&own, &owner, &[("action", "role"), ("role", role)])
            .await
            .is(400);
    }
    // A name that reads as another one.
    for name in ["No\u{200B}or", "\u{202E}rooN", "Noor\nMara"] {
        let fields = [("action", "invite"), ("name", name), ("role", "member")];
        lab.act("/people", &owner, &fields).await.is(409);
    }
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT op FROM audit_events WHERE op LIKE 'person.role%' ORDER BY sync_seq",
    )
    .fetch_all(&lab.pool)
    .await
    .unwrap();
    assert_eq!(roles, ["person.role.owner", "person.role.member"]);
    lab.done().await;
}

/// One press agrees to the computer the browser is on. The program there comes for its answer a
/// moment later, and in between that person can be removed.
#[tokio::test]
async fn a_press_from_before_a_removal_connects_nothing() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (noor, session) = lab.colleague(&owner, "Noor", "member").await;
    let state = "s".repeat(43);
    let mut tries = vec![];
    for _ in 0..2 {
        let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
        let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
        let public = keys::b64(key.public_key().as_ref());
        let fields = [
            ("client_id", "zack-cli"),
            ("label", "laptop"),
            ("proof_public_key", public.as_str()),
            ("code_challenge", &challenge),
            ("redirect_uri", "http://127.0.0.1:41000/zack"),
            ("state", &state),
        ];
        let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
        let request = request.body(Body::from(form(&fields))).unwrap();
        let asked = lab.send(request).await.is(200).json();
        let page = lab
            .act(&card_of(&asked), &session, &[("action", "approve")])
            .await
            .is(200);
        let code = page.body.split("?code=").nth(1).expect("a way back");
        let code = code.split('&').next().unwrap().to_owned();
        tries.push((key, asked, code));
    }
    let redeem = async |(key, asked, code): &(Ed25519KeyPair, Value, String)| {
        let body = form(&[
            ("grant_type", DEVICE),
            ("client_id", "zack-cli"),
            ("device_code", asked["device_code"].as_str().unwrap()),
            ("code_verifier", VERIFIER),
            ("code", code),
        ]);
        lab.proven(key, "/oauth/token", FORM, body, "", "").await
    };
    // It works while nothing happens to her.
    redeem(&tries[0]).await.is(200);
    lab.remove(noor, &owner).await;
    let back = lab
        .invite(&owner, "Noor", "member", "noor@example.test")
        .await;
    lab.join(&back, &[]).await.is(303);
    redeem(&tries[1]).await.is(400);
    lab.done().await;
}

/// Up to 1.1.0 the command waited for a browser at its own computer although an agent had started it
/// where nobody sits. The browser of the person must not be sent to a program that is not there.
#[tokio::test]
async fn an_old_command_on_another_computer_is_approved_with_its_code() {
    // Everything here has one address, as behind a proxy that does not say who asks.
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let state = "s".repeat(43);
    let ask = async |version: &str| {
        let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
        let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
        let public = keys::b64(key.public_key().as_ref());
        let fields = [
            ("client_id", "zack-cli"),
            ("label", "server"),
            ("proof_public_key", public.as_str()),
            ("code_challenge", &challenge),
            ("redirect_uri", "http://127.0.0.1:41000/zack"),
            ("state", &state),
        ];
        let request = Request::post("/oauth/device/code")
            .header(header::CONTENT_TYPE, FORM)
            .header(header::USER_AGENT, format!("zack-cli/{version}"));
        let request = request.body(Body::from(form(&fields))).unwrap();
        (key, lab.send(request).await.is(200).json())
    };
    let approve = [("action", "approve")];
    let field = "name=\"code\"";
    for version in ["1.0.0", "1.0.1", "1.1.0"] {
        let (key, asked) = ask(version).await;
        let path = card_of(&asked);
        assert!(lab.get(&path, &owner).await.is(200).body.contains(field));
        // Approving without the code says so and leads nowhere, however often.
        for _ in 0..2 {
            let page = lab.act(&path, &owner, &approve).await.is(403);
            assert!(page.body.contains(field) && !page.body.contains("127.0.0.1:41000"));
        }
        let redeem = async || {
            let body = form(&[
                ("grant_type", DEVICE),
                ("client_id", "zack-cli"),
                ("device_code", asked["device_code"].as_str().unwrap()),
                ("code_verifier", VERIFIER),
            ]);
            lab.proven(&key, "/oauth/token", FORM, body, "", "").await
        };
        redeem().await.is(400);
        let typed = asked["user_code"].as_str().unwrap();
        lab.act(&path, &owner, &[("action", "approve"), ("code", typed)])
            .await
            .is(303);
        redeem().await.is(200);
        // Once.
        redeem().await.is(400);
    }

    // A newer one waits only for a browser that it opened itself.
    let (_, asked) = ask("1.1.1").await;
    let path = card_of(&asked);
    assert!(!lab.get(&path, &owner).await.is(200).body.contains(field));
    let page = lab.act(&path, &owner, &approve).await.is(200);
    assert!(page.body.contains("127.0.0.1:41000"));
    lab.done().await;
}

#[tokio::test]
async fn a_removed_person_is_out_at_once_and_their_work_stays() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (noor, session) = lab.colleague(&owner, "Noor", "owner").await;
    let agent = lab.agent(&session).await;
    let issue =
        json!({ "id": Id::new_v4(), "mode": "commit", "fields": { "title": "Written by Noor" } });
    lab.own_op(&session, "issue.create", issue).await.is(200);
    // A device she approved but that has not fetched its token yet.
    let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
    let waiting = lab.ask_device(&key).await.is(200).json();
    let path = card_of(&waiting);
    let typed = waiting["user_code"].as_str().unwrap();
    lab.act(&path, &session, &[("action", "approve"), ("code", typed)])
        .await
        .is(303);
    // A way back in that she prepared, and a form she still has open.
    let back = lab.invite(&session, "Noor again", "owner", "").await;
    let back_page = lab.get(&back, "").await.is(200);
    let form_open = lab.get("/people", &session).await.hidden("csrf");
    let mut stream = {
        let request = Request::get("/api/v1/stream")
            .header(header::COOKIE, &session)
            .extension(axum::extract::ConnectInfo::<std::net::SocketAddr>(
                "127.0.0.1:1".parse().unwrap(),
            ));
        let reply = lab
            .router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        reply.into_body()
    };
    lab.exec("UPDATE actors SET slack_user_id='U1' WHERE name='Noor'")
        .await;
    lab.get("/api/v1/ops", &session).await.is(200);
    // An app that is up to date, and still shows her agent as somebody to give work to.
    let page = lab.get("/api/v1/sync?limit=500", &owner).await.is(200);
    let page = page.json();
    let word = |name: &str| page[name].as_str().unwrap().to_owned();
    let next = format!(
        "/api/v1/sync?since={}&epoch={}",
        word("high_water"),
        word("epoch")
    );
    lab.get(&next, &owner).await.is(200);
    lab.remove(noor, &owner).await;
    lab.get(&next, &owner).await.is(410).says("cursor_expired");

    // Browser, agent, refresh, the open stream, the approved device and the prepared link.
    lab.get("/api/v1/ops", &session).await.is(401);
    let fields = [
        ("csrf", form_open.as_str()),
        ("action", "invite"),
        ("name", "Evil"),
        ("role", "owner"),
    ];
    let late = lab.submit("/people", &session, &fields).await;
    assert!(late.status.as_u16() >= 400);
    lab.op(&agent, "directory", json!({})).await.is(401);
    let refresh = agent.tokens["refresh_token"].as_str().unwrap();
    let body = form(&[("grant_type", "refresh_token"), ("refresh_token", refresh)]);
    lab.proven(&agent.key, "/oauth/token", FORM, body, refresh, "")
        .await
        .is(400);
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        use axum::body::HttpBody;
        while std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_frame(cx))
            .await
            .is_some()
        {}
    });
    ended.await.expect("the open stream ends by itself");
    let body = form(&[
        ("grant_type", DEVICE),
        ("client_id", "zack-cli"),
        ("device_code", waiting["device_code"].as_str().unwrap()),
        ("code_verifier", VERIFIER),
    ]);
    lab.proven(&key, "/oauth/token", FORM, body, "", "")
        .await
        .is(400);
    lab.join_from(&back_page, &back, &[("email", "noor2@example.test")])
        .await
        .is(404);
    let live = "SELECT count(*) FROM connections c JOIN actors a ON a.id=c.actor_id
        WHERE c.revoked_at IS NULL AND (a.name='Noor' OR a.owner_id=(SELECT id FROM actors WHERE name='Noor'))";
    assert_eq!(lab.count(live).await, 0);
    assert_eq!(
        lab.count("SELECT count(*) FROM actors a JOIN actors o ON o.id=a.owner_id WHERE o.name='Noor' AND a.enabled").await,
        0
    );

    // The work stays. An old button in Slack does not answer for her.
    let kept = "SELECT count(*) FROM issues WHERE title='Written by Noor' AND archived_at IS NULL";
    assert_eq!(lab.count(kept).await, 1);
    let ready = "SELECT count(*) FROM actors WHERE name='Noor' AND (enabled OR slack_user_id IS NOT NULL OR verified_email IS NOT NULL)";
    assert_eq!(lab.count(ready).await, 0);
    lab.get(&format!("/people/{noor}"), &owner).await.is(404);
    let list = lab.get("/people", &owner).await.is(200);
    assert!(!list.body.contains("<b>Noor</b>"));
    lab.done().await;
}

/// What only the old one could see stays closed, for the new one and for everybody.
#[tokio::test]
async fn the_same_address_is_a_new_person_who_sees_nothing_old() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (noor, session) = lab.colleague(&owner, "Noor", "admin").await;
    let agent = lab.agent(&session).await;
    let (issue, page) = (Id::new_v4(), Id::new_v4());
    for (op, input) in [
        (
            "issue.create",
            json!({ "id": issue, "mode": "commit",
            "fields": { "title": "Medical note", "body": "diagnosis", "scope": "private" } }),
        ),
        (
            "page.save",
            json!({ "id": page, "expected": "0", "slug": "noor-diary", "title": "Diary",
            "markdown": "diagnosis", "purpose": "knowledge", "scope": "private" }),
        ),
        (
            "key.collection",
            json!({ "id": Id::new_v4(), "expected": "0", "slug": "noor-personal",
            "purpose": "own", "visible_to": [], "writers": [noor], "approvers": [noor] }),
        ),
        (
            "view.save",
            json!({ "id": Id::new_v4(), "expected": "0", "name": "Doctors", "filter": {},
            "layout": "list", "visibility": "private" }),
        ),
    ] {
        let done = lab.own_op(&session, op, input).await;
        assert_eq!(done.status, 200, "{op}: {}", done.body);
    }
    // Every way a person reads, each with its own answer.
    let seen = async |cookie: &str| {
        let mut all = vec![
            ("issues", lab.get("/find", cookie).await.body),
            ("wiki", lab.get("/find?show=wiki", cookie).await.body),
            (
                "sync",
                lab.get("/api/v1/sync?since=0&limit=500", cookie).await.body,
            ),
        ];
        for (op, input) in [
            ("issue.get", json!({ "ref": format!("issue:{issue}") })),
            ("page.get", json!({ "ref": format!("page:{page}") })),
            ("key.list", json!({})),
            ("search", json!({ "query": "diagnosis" })),
        ] {
            let found = lab.own_op(cookie, op, input).await.body;
            all.push((op, found));
        }
        all
    };
    let old = ["Medical note", "Diary", "noor-personal", "Doctors"];
    for (way, found) in seen(&session).await {
        assert!(
            old.iter().any(|word| found.contains(word)),
            "{way}: {found}"
        );
    }
    lab.get(&format!("/people/{noor}"), &owner)
        .await
        .is(200)
        .says("1 key collection that only they can open stays closed.");
    lab.remove(noor, &owner).await;

    let path = lab
        .invite(&owner, "Noor", "admin", "noor@example.test")
        .await;
    let again = lab.join(&path, &[]).await.is(303).cookie("zack_session");
    lab.get("/", &again)
        .await
        .is(200)
        .says("Signed in as <b>Noor</b>");
    let new = "SELECT count(*) FROM actors WHERE verified_email='noor@example.test' AND enabled";
    assert_eq!(lab.count(new).await, 1);
    for cookie in [&again, &owner] {
        for (way, found) in seen(cookie).await {
            for word in old {
                assert!(!found.contains(word), "{way} shows {word}: {found}");
            }
        }
    }
    // Neither the old browser nor the old agent wakes up with the address.
    lab.get("/api/v1/ops", &session).await.is(401);
    lab.op(&agent, "directory", json!({})).await.is(401);
    lab.done().await;
}

/// The import knows people who were removed in version 1. Their old sessions stay closed too.
#[tokio::test]
async fn an_address_removed_before_the_import_comes_back_as_somebody_new() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (old, session) = lab.colleague(&owner, "Gone", "owner").await;
    lab.exec("INSERT INTO removed_logins(workspace_id,email) SELECT id,'Gone@example.test' FROM workspaces")
        .await;
    lab.exec("UPDATE actors SET verified_email='Gone@Example.test' WHERE name='Gone'")
        .await;
    lab.get("/api/v1/ops", &session).await.is(401);
    lab.get(&format!("/people/{old}"), &owner).await.is(404);
    let path = lab.invite(&owner, "New", "member", "").await;
    let cookie = lab
        .join(&path, &[("email", "gone@example.test")])
        .await
        .is(303)
        .cookie("zack_session");
    lab.get("/api/v1/ops", &cookie).await.is(200);
    lab.get("/api/v1/ops", &session).await.is(401);
    lab.done().await;
}

/// Without mail no code reaches anybody. The machine of the server helps.
#[tokio::test]
async fn whoever_runs_the_server_lets_a_locked_out_person_back_in() {
    let lab = Lab::new().await;
    let pool = lab.runtime().await;
    let link = async |who: &str| {
        let link = people::sign_in_link(&pool, ORIGIN, lab.ws, who).await;
        Some(link.unwrap()?.strip_prefix(ORIGIN).unwrap().to_owned())
    };
    let owner = lab.owner().await;
    let (noor, _) = lab.colleague(&owner, "Noor", "member").await;
    lab.exec("UPDATE token_families SET expires_at=now()-interval '1 second'")
        .await;
    // The page where they get stuck names the way out.
    let front = lab.get("/", &owner).await.is(200);
    let csrf = front.hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "email"),
        ("email", "mara@example.test"),
    ];
    let stuck = lab.submit("/", &front.cookie("zack_pre"), &fields).await;
    check_page("locked out", &stuck);
    stuck.is(503).says("zack-server --sign-in-link");

    // A newer link ends the one before, and an hour ends any.
    let old = link("mara@example.test").await.unwrap();
    let path = link(" Mara@example.test ").await.unwrap();
    lab.get(&old, "").await.is(404).says(GONE);
    let hour = "SELECT count(*) FROM invites WHERE expires_at<=now()+interval '1 hour' AND accepted_at IS NULL AND revoked_at IS NULL";
    assert_eq!(lab.count(hour).await, 1);
    let page = lab.get(&path, "").await.is(200).says("Sign in as Mara");
    check_page("sign in again", &page);
    // The form cannot change who they are.
    let other = [("name", "Evil"), ("email", "evil@example.test")];
    let back = lab.join_from(&page, &path, &other).await.is(303);
    let owner = back.cookie("zack_session");
    lab.get("/", &owner)
        .await
        .is(200)
        .says("Signed in as <b>Mara</b>");
    lab.get(&path, "").await.is(404).says(GONE);
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM actors WHERE verified_email='mara@example.test' AND role='owner'"
        )
        .await,
        1
    );

    assert!(link("stranger@example.test").await.is_none());
    let path = link("noor@example.test").await.unwrap();
    lab.remove(noor, &owner).await;
    lab.get(&path, "").await.is(404).says(GONE);
    assert!(link("noor@example.test").await.is_none());
    lab.done().await;
}

#[tokio::test]
async fn what_waited_for_a_removed_person_ends() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (noor, session) = lab.colleague(&owner, "Noor", "member").await;
    lab.exec("UPDATE actors SET capabilities='{print}'").await;
    let (question, work, named) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let until = "2099-01-01T00:00:00Z";
    let handoff = |id: Id, more: Value| {
        let mut input = json!({ "id": id, "domain": "print", "need": "a poster", "reason": "fair",
            "success": "it hangs", "form": "text", "deadline": until });
        for (key, value) in more.as_object().unwrap() {
            input[key] = value.clone();
        }
        input
    };
    let ask = json!({ "id": question, "to": noor, "question": "Approve?", "deadline": until });
    lab.own_op(&owner, "request.ask", ask).await.is(200);
    for input in [
        handoff(work, json!({ "capability": "print" })),
        handoff(named, json!({ "target": noor })),
    ] {
        lab.own_op(&owner, "request.handoff", input).await.is(200);
    }
    // She took one of them.
    let input = json!({ "id": work, "expected": "1" });
    let taken = lab.own_op(&session, "request.claim", input).await.is(200);
    assert_eq!(taken.json()["data"]["state"], "released");
    // What her agent suggests waits for her.
    let agent = lab.agent(&session).await;
    let source = Id::new_v4();
    let input = json!({ "id": source, "mode": "commit", "fields": { "title": "Source" } });
    lab.own_op(&session, "issue.create", input).await.is(200);
    let input = json!({ "id": Id::new_v4(), "mode": "draft", "fields": { "title": "Suggested" },
        "evidence": { "note": "Seen", "source_ref": format!("issue:{source}") } });
    lab.op(&agent, "issue.create", input).await.is(202);
    let suggested = "SELECT count(*) FROM proposals WHERE state='pending'";
    assert_eq!(lab.count(suggested).await, 1);
    // An agent that was switched off before still counts as hers.
    lab.exec("UPDATE actors SET enabled=false WHERE kind='agent'")
        .await;
    lab.remove(noor, &owner).await;
    lab.op(&agent, "directory", json!({})).await.is(401);
    let live = "SELECT count(*) FROM connections c JOIN actors a ON a.id=c.actor_id
        WHERE c.revoked_at IS NULL AND a.kind='agent'";
    assert_eq!(lab.count(live).await, 0);
    assert_eq!(lab.count(suggested).await, 0);

    let list = lab
        .own_op(&owner, "request.list", json!({ "limit": 100 }))
        .await
        .is(200)
        .json();
    let find = |id: Id| {
        let all = list["data"]["items"].as_array().unwrap();
        all.iter()
            .find(|r| r["id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} in {list}"))
            .clone()
    };
    for id in [question, named, work] {
        assert_eq!(find(id)["state"], "expired");
    }
    lab.done().await;
}

// The real process

struct Server {
    child: tokio::process::Child,
    /// Held open, because the server goes on writing to its log.
    _log: (
        tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
        tokio::process::ChildStderr,
    ),
    link: Option<String>,
    origin: String,
}
/// The program with the settings of a server, and nothing else from around it.
fn program(admin: &str, database: &str) -> tokio::process::Command {
    let mut url = reqwest::Url::parse(admin).unwrap();
    url.set_path(database);
    let url = url.as_str();
    let mark = if url.contains('?') { '&' } else { '?' };
    let mut program = tokio::process::Command::new(env!("CARGO_BIN_EXE_zack-server"));
    program
        .env_clear()
        .env(
            "DATABASE_URL",
            format!("{url}{mark}options[role]=zack_runtime"),
        )
        .env("MIGRATION_DATABASE_URL", url)
        .env(
            "ZACK_REQUEST_SECRET_KEY",
            "KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=",
        )
        .env("ZACK_BIND_ADDR", "127.0.0.1:0")
        .env("NO_COLOR", "1")
        // Whoever turns the log down still has to be able to start.
        .env("RUST_LOG", "zack_server=info,warn")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    program
}
async fn boot(admin: &str, database: &str) -> Server {
    start(program(admin, database)).await
}
async fn start(mut program: tokio::process::Command) -> Server {
    let mut child = program.spawn().unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut errors = child.stderr.take().unwrap();
    let origin = tokio::time::timeout(Duration::from_secs(60), async {
        let mut all = String::new();
        while let Some(line) = said.next_line().await.unwrap() {
            if let Some((_, address)) = line.split_once("listening address=") {
                return format!("http://{}", address.trim());
            }
            all += &format!("{line}\n");
        }
        panic!("it did not start:\n{all}");
    })
    .await
    .unwrap();
    // The link comes before the server says that it listens.
    let mut bytes = vec![0; 4096];
    let n = tokio::time::timeout(Duration::from_millis(500), errors.read(&mut bytes))
        .await
        .map_or(0, Result::unwrap);
    let text = String::from_utf8_lossy(&bytes[..n]).into_owned();
    let link = text
        .split_whitespace()
        .find(|word| word.contains("/start/"))
        .map(str::to_owned);
    Server {
        child,
        _log: (said, errors),
        link,
        origin,
    }
}

#[tokio::test]
async fn an_empty_database_becomes_a_server_with_an_owner() {
    let (admin, database, pool) = database().await;
    let server = boot(&admin, &database).await;
    let first = server.link.expect("a link in the log");
    assert!(first.starts_with(&format!("{}/start/", server.origin)));
    drop(server.child);
    // A new start replaces it.
    let server = boot(&admin, &database).await;
    let link = server.link.clone().expect("a new link");
    assert_ne!(link.rsplit('/').next(), first.rsplit('/').next());
    let http = zack_proto::http::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let old = format!(
        "{}/start/{}",
        server.origin,
        first.rsplit('/').next().unwrap()
    );
    assert_eq!(http.get(old).send().await.unwrap().status(), 404);
    let page = http.get(&link).send().await.unwrap();
    assert_eq!(page.status(), 200);
    let pre = page.headers()["set-cookie"].to_str().unwrap();
    let pre = pre.split(';').next().unwrap().to_owned();
    let body = page.text().await.unwrap();
    let csrf = body
        .split("name=\"csrf\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let fields = [("csrf", csrf.as_str()), ("action", "join"), ME[0], ME[1]];
    let done = http
        .post(&link)
        .header("cookie", pre)
        .header("origin", &server.origin)
        .header("content-type", FORM)
        .body(form(&fields))
        .send()
        .await
        .unwrap();
    assert_eq!(done.status(), 303);
    drop(server.child);
    // Once somebody is there, no start prints a link.
    let server = boot(&admin, &database).await;
    assert_eq!(server.link, None);
    // The same program next to it lets the owner back in. The running server knows the link.
    let said = program(&admin, &database)
        .args(["--sign-in-link", "mara@example.test"])
        .output()
        .await
        .unwrap();
    let link = String::from_utf8(said.stdout).unwrap();
    assert!(said.status.success(), "{link}");
    assert_eq!(link.lines().count(), 1, "nothing but the link: {link}");
    let path = link.trim().rsplit_once("/join/").expect("a link").1;
    let page = http.get(format!("{}/join/{path}", server.origin));
    let page = page.send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert!(page.text().await.unwrap().contains("Sign in as Mara"));
    let said = program(&admin, &database)
        .args(["--sign-in-link", "nobody@example.test"])
        .output()
        .await
        .unwrap();
    assert!(!said.status.success() && said.stdout.is_empty());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    drop(server.child);
    pool.close().await;
    let root = PgPool::connect(&admin).await.unwrap();
    sqlx::query(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&root)
        .await
        .unwrap();
}

/// Managed databases hand out a login that owns the tables and is bound by row security. It used to
/// stop at the second start, once a key was stored and no workspace was named.
#[tokio::test]
async fn a_server_starts_again_with_stored_keys_and_a_plain_login() {
    let (admin, other, pool) = database().await;
    pool.close().await;
    let root = PgPool::connect(&admin).await.unwrap();
    let id = Id::new_v4().simple().to_string();
    let (name, role) = (format!("zack_managed_{id}"), format!("zack_own_{id}"));
    for sql in [
        format!("CREATE ROLE {role} LOGIN PASSWORD 'own' NOSUPERUSER NOBYPASSRLS"),
        format!("GRANT zack_runtime TO {role}"),
        format!("CREATE DATABASE {name} OWNER {role}"),
    ] {
        sqlx::query(&sql).execute(&root).await.unwrap();
    }
    let plain = || {
        let whole = program(&admin, &name);
        let url = whole.as_std().get_envs();
        let url = url.filter(|(key, _)| *key == "MIGRATION_DATABASE_URL");
        let url = url.last().unwrap().1.unwrap().to_str().unwrap();
        let (_, at) = url.split_once('@').unwrap();
        let url = format!("postgres://{role}:own@{at}");
        let mark = if url.contains('?') { '&' } else { '?' };
        let mut plain = program(&admin, &name);
        plain
            .env(
                "DATABASE_URL",
                format!("{url}{mark}options[role]=zack_runtime"),
            )
            .env("MIGRATION_DATABASE_URL", url);
        plain
    };
    let first = start(plain()).await.link.expect("a link in the log");
    // Any value that was ever stored makes the start look for the workspace.
    let options = admin.parse::<PgConnectOptions>().unwrap().database(&name);
    let pool = PgPool::connect_with(options).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    for sql in [
        "SET LOCAL session_replication_role=replica",
        "INSERT INTO one_use_secrets(workspace_id,request_id,recipient_connection_id,key_epoch,salt,
           wrapping_nonce,data_nonce,expires_at,revoked_at)
         SELECT id,id,id,1,'',decode(repeat('00',12),'hex'),decode(repeat('00',12),'hex'),now(),now()
         FROM workspaces",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let again = start(plain()).await.link.expect("a new link");
    assert_ne!(first, again);
    pool.close().await;
    for sql in [
        format!("DROP DATABASE {name} WITH (FORCE)"),
        format!("DROP DATABASE {other} WITH (FORCE)"),
        format!("DROP ROLE {role}"),
    ] {
        sqlx::query(&sql).execute(&root).await.unwrap();
    }
}

/// Whoever becomes an admin sees everybody's hours and what they cost, and whoever is none any more
/// has nothing of it left. A copy that is half loaded or up to date hears of it either way.
#[tokio::test]
async fn a_new_role_loads_the_hours_again() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (id, noor) = lab.colleague(&owner, "Noor", "admin").await;
    for n in 0..3 {
        let entry = json!({"entry":{"id":Id::new_v4(),"expected":"0","note":format!("Hers {n}"),
            "start":"2026-11-10T09:00:00Z","end":"2026-11-10T10:00:00Z","zone":"UTC"}});
        lab.own_op(&owner, "time.save", entry).await.is(200);
    }
    // A whole copy, page by page, the way to its second page and where it stands afterwards.
    let load = async |cookie: &str| {
        let (mut text, mut ways) = (String::new(), vec![]);
        let mut path = "/api/v1/sync?since=0&limit=1".to_string();
        loop {
            let res = lab.get(&path, cookie).await.is(200);
            let page = res.json();
            text += &res.body;
            let word = |name: &str| page[name].as_str().map(String::from);
            match word("cursor") {
                Some(next) => path = format!("/api/v1/sync?since=0&limit=1&cursor={next}"),
                None => {
                    let (at, epoch) = (word("high_water").unwrap(), word("epoch").unwrap());
                    ways.push(format!("/api/v1/sync?since={at}&epoch={epoch}"));
                    return (text, ways);
                }
            }
            if ways.is_empty() {
                ways.push(path.clone());
            }
        }
    };
    let mut known = true;
    for role in ["member", "admin"] {
        let (text, ways) = load(&noor).await;
        assert_eq!(text.contains("Hers"), known, "before {role}");
        assert_eq!(ways.len(), 2);
        let path = format!("/people/{id}");
        lab.act(&path, &owner, &[("action", "role"), ("role", role)])
            .await
            .is(303);
        for way in ways {
            lab.get(&way, &noor).await.is(410).says("cursor_expired");
        }
        known = !known;
        assert_eq!(load(&noor).await.0.contains("Hers"), known, "after {role}");
    }
    lab.done().await;
}

/// Nobody could stop the timer of somebody who left, and it would cost more every day.
#[tokio::test]
async fn removing_somebody_ends_their_timer() {
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (id, noor) = lab.colleague(&owner, "Noor", "member").await;
    let start = chrono::Utc::now() - chrono::Duration::hours(1);
    let entry = json!({"entry":{"id":Id::new_v4(),"expected":"0","start":start,"zone":"UTC"}});
    lab.own_op(&noor, "time.save", entry).await.is(200);
    lab.remove(id, &owner).await;
    // A day later it is still one hour.
    lab.exec("UPDATE time_entries SET started_at=started_at-interval '1 day',ended_at=ended_at-interval '1 day'")
        .await;
    let all = lab.own_op(&owner, "time.list", json!({"team":true})).await;
    let all = all.is(200).json()["data"].clone();
    assert!(all["items"][0]["end"].is_string(), "{all}");
    let spent = all["sums"][0]["seconds"].as_i64().unwrap();
    assert!((3540..=3660).contains(&spent), "{spent}");
    lab.done().await;
}
