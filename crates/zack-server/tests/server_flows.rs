//! Live flows through the real router and Postgres. Every test owns a fresh
//! workspace. Needs `DATABASE_URL`.
use axum::{
    Router,
    body::{Body, HttpBody, to_bytes},
    extract::ConnectInfo,
    http::{HeaderMap, Request, StatusCode, header},
};
use chrono::{TimeDelta, Utc};
use ring::{
    hmac,
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{collections::HashSet, net::SocketAddr, path::Path, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::JoinSet,
};
use tower::ServiceExt;
use zack_core::Core;
use zack_proto::{
    BASE_SKILL_MD, HOUSE, House, Id, MCP_TOOLS_LIST_JSON, OWN_BYTES, TEAM_BYTES, described,
    instructions, proof,
};
use zack_server::{ServerConfig, build_router_with, html::PAGE_LIMIT, keys, mcp::INLINE_LIMIT};
use zack_vault::VaultRoot;

#[path = "flows/ends.rs"]
mod ends;
#[path = "flows/files.rs"]
mod files;
#[path = "flows/hub.rs"]
mod hub;
mod key_calls;
#[path = "flows/key_doors.rs"]
mod key_doors;
#[path = "flows/phone.rs"]
mod phone;
#[path = "flows/rights_table.rs"]
mod rights_table;
#[path = "flows/rooms.rs"]
mod rooms;
#[path = "flows/trust.rs"]
mod trust;
#[path = "flows/visibility.rs"]
mod visibility;

const ORIGIN: &str = "http://127.0.0.1:3000";
const GITHUB: &str = "github-test-secret";
const SLACK: &str = "slack-test-secret";
const VERIFIER: &str = "a-pkce-verifier-of-sufficient-length-0123456789";
#[path = "server_flows/agent_rights.rs"]
mod agent_rights;
#[path = "server_flows/company.rs"]
mod company;
#[path = "server_flows/crm_agents.rs"]
mod crm_agents;
#[path = "server_flows/crm_mail.rs"]
mod crm_mail;
#[path = "server_flows/crm_phone.rs"]
mod crm_phone;
#[path = "server_flows/feedback.rs"]
mod feedback;
#[path = "server_flows/help.rs"]
mod help;
#[path = "server_flows/house.rs"]
mod house;
#[path = "server_flows/mentions.rs"]
mod mentions;
#[path = "server_flows/now.rs"]
mod now;
#[path = "server_flows/nudge.rs"]
mod nudge;
#[path = "server_flows/old_files.rs"]
mod old_files;
#[path = "server_flows/originals.rs"]
mod originals;
#[path = "server_flows/ready.rs"]
mod ready;
#[path = "server_flows/runner.rs"]
mod runner;
#[path = "server_flows/web.rs"]
mod web;

const DEVICE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const FORM: &str = "application/x-www-form-urlencoded";
const CANARY: &str = "CANARY_SERVER_SECRET_5512";

fn root() -> VaultRoot {
    VaultRoot::new(1, [42; 32])
}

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
    /// The cookie pair a browser would send back.
    fn cookie(&self) -> String {
        self.header("set-cookie").split(';').next().unwrap().into()
    }
    fn hidden(&self, name: &str) -> String {
        let start = format!("name=\"{name}\" value=\"");
        let at = self.body.find(&start).expect(name) + start.len();
        self.body[at..].split('"').next().unwrap().into()
    }
}

struct Lab {
    router: Router,
    core: Arc<Core>,
    pool: PgPool,
    ws: Id,
}
impl Lab {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .unwrap();
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&pool, &migrations).await.unwrap();
        let ws = Id::new_v4();
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
            .bind(ws)
            .bind(format!("w1d-{ws}"))
            .execute(&pool)
            .await
            .unwrap();
        // The server runs as the production role, which row security binds.
        // The privileged pool only prepares and inspects fixtures.
        let runtime = url
            .parse::<PgConnectOptions>()
            .unwrap()
            .options([("role", "zack_runtime")]);
        let runtime = PgPoolOptions::new()
            .max_connections(5)
            .connect_with(runtime)
            .await
            .unwrap();
        let bypass: bool = sqlx::query_scalar(
            "SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname=current_user",
        )
        .fetch_one(&runtime)
        .await
        .unwrap();
        assert!(!bypass);
        let mut core = Core::new(runtime, Some(root()));
        core.public_origin = ORIGIN.into();
        core.dev_mode = true;
        let core = Arc::new(core);
        let config = ServerConfig {
            workspace: Some(ws),
            github_webhook_secret: Some(GITHUB.into()),
            slack_signing_secret: Some(SLACK.into()),
            slack_client_id: Some("123.456".into()),
            ..ServerConfig::default()
        };
        let router = build_router_with(core.clone(), config);
        Self {
            router,
            core,
            pool,
            ws,
        }
    }
    /// The same workspace behind another process.
    fn restarted(&self, core: Core, config: ServerConfig) -> Self {
        let core = Arc::new(core);
        Self {
            router: build_router_with(
                core.clone(),
                ServerConfig {
                    workspace: Some(self.ws),
                    ..config
                },
            ),
            core,
            pool: self.pool.clone(),
            ws: self.ws,
        }
    }
    /// A v1 token of this person.
    async fn v1_token(&self, actor: Id) -> String {
        let token = format!("zk_{}", hex::encode(keys::random::<24>()));
        sqlx::query("INSERT INTO api_tokens(workspace_id,actor_id,name,prefix,token_hash) VALUES($1,$2,'old',$3,$4)")
            .bind(self.ws)
            .bind(actor)
            .bind(&token[..15])
            .bind(hex::encode(keys::sha256(token.as_bytes())))
            .execute(&self.pool)
            .await
            .unwrap();
        token
    }
    /// An operation with a bearer and nothing that proves who holds it.
    async fn bare_op(&self, token: &str, name: &str, input: &Value) -> Res {
        let request = Request::post(format!("/api/v1/op/{name}"))
            .header(zack_proto::KNOWS, zack_proto::knows())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", format!("bare-{}", Id::new_v4()));
        self.send(request.body(Body::from(input.to_string())).unwrap())
            .await
    }
    /// An operation as a page of our own origin would send it.
    async fn browser_op(&self, cookie: &str, name: &str, input: &Value) -> Res {
        let request = Request::post(format!("/api/v1/op/{name}"))
            .header(zack_proto::KNOWS, zack_proto::knows())
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, "null")
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", format!("page-{}", Id::new_v4()));
        self.send(request.body(Body::from(input.to_string())).unwrap())
            .await
    }
    async fn exec(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.ws)
            .execute(&self.pool)
            .await
            .unwrap();
    }
    /// Sends it from this computer, unless the test names another one.
    async fn send(&self, mut request: Request<Body>) -> Res {
        let peer = ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000)));
        request.extensions_mut().get_or_insert(peer);
        self.send_as_is(request).await
    }
    async fn send_as_is(&self, request: Request<Body>) -> Res {
        let reply = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = reply.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        Res {
            status: parts.status,
            headers: parts.headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }
    async fn get(&self, path: &str, cookie: &str) -> Res {
        let request = Request::get(path)
            .header(header::COOKIE, cookie)
            .header(zack_proto::KNOWS, zack_proto::knows());
        self.send(request.body(Body::empty()).unwrap()).await
    }
    async fn post_json(&self, path: &str, body: Value) -> Res {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header("sec-fetch-site", "same-origin");
        self.send(request.body(Body::from(body.to_string())).unwrap())
            .await
    }
    /// Posts a page form as a browser does under `no-referrer`.
    async fn submit(&self, path: &str, cookie: &str, fields: &[(&str, &str)]) -> Res {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, FORM)
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, "null")
            .header("sec-fetch-site", "same-origin");
        self.send(request.body(Body::from(form(fields))).unwrap())
            .await
    }
    /// Fills in the page where a person adds a key.
    async fn add_key(&self, cookie: &str, key: &str, value: &str) -> Res {
        let csrf = self.get("/keys", cookie).await.is(200).hidden("csrf");
        let (collection, name) = key.split_once('/').unwrap();
        let fields = [
            ("csrf", csrf.as_str()),
            ("action", "save"),
            ("collection", collection),
            ("name", name),
            ("value", value),
        ];
        self.submit("/keys", cookie, &fields).await
    }
    async fn human(&self, name: &str, role: &str) -> (Id, String) {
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
        (id, email)
    }
    /// Signs in through the real endpoints. Only the mailed secret is replaced
    /// by a known one, since the database holds nothing but digests.
    async fn sign_in(&self, email: &str) -> String {
        let sent = self
            .post_json("/api/auth/email", json!({ "email": email }))
            .await
            .is(200);
        let magic = keys::b64(&keys::random::<32>());
        self.plant(&sent.json()["challenge_id"], &magic).await;
        self.post_json("/api/auth/verify", json!({ "token": magic }))
            .await
            .is(200)
            .cookie()
    }
    async fn plant(&self, challenge: &Value, magic: &str) {
        let id: Id = challenge.as_str().unwrap().parse().unwrap();
        let done = sqlx::query("UPDATE auth_challenges SET lookup_digest=$2 WHERE id=$1")
            .bind(id)
            .bind(keys::sha256(magic.as_bytes()).as_slice())
            .execute(&self.pool)
            .await
            .unwrap();
        assert_eq!(done.rows_affected(), 1);
    }
    async fn owner(&self) -> (Id, String) {
        let (id, email) = self.human("mara", "owner").await;
        (id, self.sign_in(&email).await)
    }
    async fn request_device(&self, key: &Ed25519KeyPair, label: &str, client: &str) -> Value {
        let asked = self.request_device_with(key, label, client, None).await;
        asked.is(200).json()
    }
    async fn request_device_with(
        &self,
        key: &Ed25519KeyPair,
        label: &str,
        client: &str,
        offers: Option<&str>,
    ) -> Res {
        let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
        let key = keys::b64(key.public_key().as_ref());
        let mut fields = vec![
            ("client_id", client),
            ("label", label),
            ("proof_public_key", &*key),
            ("code_challenge", &*challenge),
            ("code_challenge_method", "S256"),
        ];
        fields.extend(offers.map(|offers| ("offers", offers)));
        let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
        self.send(request.body(Body::from(form(&fields))).unwrap())
            .await
    }
    async fn poll(&self, key: &Ed25519KeyPair, client: &str, code: &str, verifier: &str) -> Res {
        let body = form(&[
            ("grant_type", DEVICE),
            ("client_id", client),
            ("device_code", code),
            ("code_verifier", verifier),
        ]);
        self.proven(key, "POST", "/oauth/token", FORM, body, "", &[])
            .await
    }
    async fn refresh(&self, key: &Ed25519KeyPair, token: &str) -> Res {
        let body = form(&[("grant_type", "refresh_token"), ("refresh_token", token)]);
        self.proven(key, "POST", "/oauth/token", FORM, body, token, &[])
            .await
    }
    #[expect(clippy::too_many_arguments)]
    async fn proven(
        &self,
        key: &Ed25519KeyPair,
        method: &str,
        target: &str,
        kind: &str,
        body: String,
        token: &str,
        extra: &[(&str, &str)],
    ) -> Res {
        let mut request = Request::builder()
            .method(method)
            .uri(target)
            .header(header::CONTENT_TYPE, kind);
        for (name, value) in prove(key, method, target, body.as_bytes(), token) {
            request = request.header(name, value);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        self.send(request.body(Body::from(body)).unwrap()).await
    }
    /// The whole device grant: request, approval page, redemption.
    async fn connect(&self, cookie: &str, label: &str, client: &'static str) -> Device {
        let key = keypair();
        let asked = self.request_device(&key, label, client).await;
        let path = link(&asked);
        let page = self.get(&path, cookie).await.is(200);
        let csrf = page.hidden("csrf");
        let user = asked["user_code"].as_str().unwrap();
        let press = [("csrf", &*csrf), ("action", "approve"), ("code", user)];
        self.submit(&path, cookie, &press).await.is(303);
        let code = asked["device_code"].as_str().unwrap();
        let tokens = self.poll(&key, client, code, VERIFIER).await.is(200).json();
        Device { key, tokens }
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.ws)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}
struct Device {
    key: Ed25519KeyPair,
    tokens: Value,
}
impl Device {
    fn text(&self, name: &str) -> &str {
        self.tokens[name].as_str().unwrap()
    }
    fn id(&self, name: &str) -> Id {
        self.text(name).parse().unwrap()
    }
    fn bearer(&self) -> String {
        format!("Bearer {}", self.text("access_token"))
    }
    async fn mcp(&self, lab: &Lab, path: &str, body: Value) -> Res {
        self.mcp_with(lab, path, body, &[]).await
    }
    async fn mcp_with(&self, lab: &Lab, path: &str, body: Value, extra: &[(&str, &str)]) -> Res {
        let mut request = Request::post(path)
            .header(header::AUTHORIZATION, self.bearer())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        lab.send(request.body(Body::from(body.to_string())).unwrap())
            .await
    }
    /// The `result` of one JSON-RPC call.
    async fn rpc(&self, lab: &Lab, path: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.mcp(lab, path, body).await.is(200).json()
    }
    /// The parsed text of one tool call, and whether it is an error.
    async fn tool(&self, lab: &Lab, path: &str, name: &str, arguments: Value) -> (Value, bool) {
        let params = json!({ "name": name, "arguments": arguments });
        let reply = self.rpc(lab, path, "tools/call", params).await;
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        (
            serde_json::from_str(text).unwrap(),
            result["isError"].as_bool().unwrap(),
        )
    }
    /// Like `tool`, but follows an offloaded result to its private resource.
    async fn tool_full(
        &self,
        lab: &Lab,
        path: &str,
        name: &str,
        arguments: Value,
    ) -> (Value, bool) {
        let (value, error) = self.tool(lab, path, name, arguments).await;
        let Some(uri) = value["file"].as_str() else {
            return (value, error);
        };
        let params = json!({ "uri": format!("{uri}?limit=262144") });
        let page = self.rpc(lab, path, "resources/read", params).await;
        let text = page["result"]["contents"][0]["text"].as_str().unwrap();
        (serde_json::from_str(text).unwrap(), error)
    }
    async fn op(&self, lab: &Lab, name: &str, input: Value, idem: &str) -> Res {
        self.op_knowing(lab, name, input, idem, &zack_proto::knows())
            .await
    }
    /// The same from a program that names only this in the header.
    async fn op_knowing(
        &self,
        lab: &Lab,
        name: &str,
        input: Value,
        idem: &str,
        known: &str,
    ) -> Res {
        let target = format!("/api/v1/op/{name}");
        let (bearer, body) = (self.bearer(), input.to_string());
        let extra = [
            ("authorization", bearer.as_str()),
            ("idempotency-key", idem),
            (zack_proto::KNOWS, known),
        ];
        let token = self.text("access_token");
        lab.proven(
            &self.key,
            "POST",
            &target,
            "application/json",
            body,
            token,
            &extra,
        )
        .await
    }
    async fn read(&self, lab: &Lab, path: &str) -> Res {
        self.read_knowing(lab, path, &zack_proto::knows()).await
    }
    /// The same from a program that names only this in the header.
    async fn read_knowing(&self, lab: &Lab, path: &str, known: &str) -> Res {
        let request = Request::get(path)
            .header(header::AUTHORIZATION, self.bearer())
            .header(zack_proto::KNOWS, known);
        lab.send(request.body(Body::empty()).unwrap()).await
    }
}

/// The path of the page where this request is approved, as the asking computer shows it.
fn link(asked: &Value) -> String {
    let link = asked["verification_uri_complete"].as_str().unwrap();
    link.strip_prefix(ORIGIN).unwrap().into()
}
fn keypair() -> Ed25519KeyPair {
    let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap()
}
fn prove(
    key: &Ed25519KeyPair,
    method: &str,
    target: &str,
    body: &[u8],
    token: &str,
) -> [(&'static str, String); 3] {
    let (time, nonce) = (
        Utc::now().timestamp().to_string(),
        keys::b64(&keys::random::<16>()),
    );
    let message = proof::message(method, target, body, token, &time, &nonce);
    let proof = keys::b64(key.sign(message.as_bytes()).as_ref());
    [
        ("x-zack-timestamp", time),
        ("x-zack-nonce", nonce),
        ("x-zack-proof", proof),
    ]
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
fn hmac_hex(secret: &str, parts: &[&[u8]]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hex::encode(hmac::sign(&key, &parts.concat()))
}
/// Size, no script, no foreign resource, and the headers every page carries.
#[track_caller]
fn check_page(name: &str, page: &Res) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    println!("BYTES {name}: {}", page.body.len());
    assert!(page.body.len() < PAGE_LIMIT, "{name}: {}", page.body.len());
    assert!(!page.body.contains("page is too large"), "{name}");
    // The pages that need one have a single script of ours, and their policy lets no other one run.
    // Its words come in the language of the page, as `data-` attributes and nothing else.
    let ours = page.body.split_once("<script").map(|(_, rest)| {
        let rest = rest.split("</script>").next().unwrap();
        let (words, script) = rest.split_once('>').unwrap();
        let mut more = words.strip_suffix('"').unwrap_or(words).split("\" ");
        assert!(
            words.is_empty() || more.all(|word| word.trim_start().starts_with("data-")),
            "{name}: {words}"
        );
        let hash = STANDARD.encode(keys::sha256(script.as_bytes()));
        let policy = page.header("content-security-policy");
        assert!(policy.ends_with(&format!("; script-src 'sha256-{hash}'")));
        format!("<script{rest}</script>")
    });
    assert_eq!(
        ours.is_some(),
        [
            "<h1>Add key</h1>",
            "<h1>Get Zack",
            "<section data-view=",
            "<script data-room=\"\">",
            "id=\"road\"",
            "id=\"access\"",
        ]
        .iter()
        .any(|mark| page.body.contains(mark)),
        "{name}"
    );
    let low = page
        .body
        .replacen(&ours.unwrap_or_default(), "", 1)
        // The one picture of ours: what the browser of an agent showed. It comes from Zack itself.
        .replace("<img src=\"/agents/browser/", "")
        .to_lowercase();
    for bad in [
        "<script",
        "javascript:",
        " onclick",
        " onload",
        "<img",
        "@import",
    ] {
        assert!(!low.contains(bad), "{name} contains {bad}");
    }
    assert_eq!(page.header("cache-control"), "no-store", "{name}");
    assert_eq!(page.header("referrer-policy"), "no-referrer", "{name}");
    assert_eq!(page.header("x-content-type-options"), "nosniff", "{name}");
    if page.header("content-type").starts_with("text/html") {
        assert!(low.starts_with("<!doctype html>"), "{name}");
        assert!(low.contains("</html>"), "{name}");
        assert!(
            low.contains("aria-label=\"zack\""),
            "{name} lacks the wordmark"
        );
        let policy = page.header("content-security-policy");
        assert!(policy.starts_with("default-src 'none'; style-src 'sha256-"));
    }
}

// Health

#[tokio::test]
async fn health_tells_the_truth() {
    let lab = Lab::new().await;
    let up = lab.get("/api/health", "").await.is(200);
    assert_eq!(up.header("content-type"), "application/json");
    let body = up.json();
    let pgvector = lab.core.pgvector_enabled;
    let meta = json!({ "version": env!("CARGO_PKG_VERSION"), "commit": "unknown", "pgvector": pgvector, "search_model": null, "web": false, "browser": false,
        "slack":{"running":false,"oldest_due_seconds":null,"invalid_audience":false,"audience_mismatch":false} });
    assert_eq!(body, json!({ "status": "ok", "meta": meta }));

    // A queued write can occupy every request slot. Readiness still checks the database.
    let mut held = Vec::new();
    for _ in 0..lab.core.pool.options().get_max_connections() {
        held.push(lab.core.pool.acquire().await.unwrap());
    }
    lab.get("/api/health", "").await.is(200);
    drop(held);

    // Shadow the migrated table on every probe connection without disturbing other tests.
    for schema in [
        "CREATE TEMP TABLE page_versions(id uuid)",
        "CREATE TEMP TABLE pages(id uuid)",
    ] {
        let old = PgPoolOptions::new()
            .max_connections(1)
            .after_connect(move |conn, _| {
                Box::pin(async move {
                    sqlx::query(schema).execute(conn).await?;
                    Ok(())
                })
            })
            .connect(&std::env::var("DATABASE_URL").unwrap())
            .await
            .unwrap();
        lab.restarted(Core::new(old, None), ServerConfig::default())
            .get("/api/health", "")
            .await
            .is(503);
    }

    let dead = PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(300))
        .connect_lazy("postgres://nobody:x@127.0.0.1:1/none")
        .unwrap();
    let router = build_router_with(Arc::new(Core::new(dead, None)), ServerConfig::default());
    let request = Request::get("/api/health").body(Body::empty()).unwrap();
    let down = router.oneshot(request).await.unwrap();
    assert_eq!(down.status(), 503);

    // The database answers, but it is not a migrated one.
    let empty = std::env::var("DATABASE_URL")
        .unwrap()
        .parse::<PgConnectOptions>()
        .unwrap()
        .options([("search_path", "nowhere")]);
    let empty = PgPoolOptions::new().connect_lazy_with(empty);
    let bare = lab.restarted(Core::new(empty, None), ServerConfig::default());
    let down = bare.get("/api/health", "").await.is(503).json();
    let meta = json!({ "version": env!("CARGO_PKG_VERSION"), "commit": "unknown", "pgvector": false,
        "search_model": null, "web": false, "browser": false, "slack":{"running":false,"oldest_due_seconds":null,"invalid_audience":false,"audience_mismatch":false} });
    assert_eq!(down, json!({ "status": "unavailable", "meta": meta }));
}

// Boundaries

#[tokio::test]
async fn only_a_person_decides() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let legacy = lab.v1_token(p.owner).await;
    let (id, target) = (Id::new_v4(), p.batch["target"].clone());
    let answer = |reply: Value| json!({ "id": id, "expected": "1", "reply": reply });
    let grant = json!({ "id": p.batch["id"], "expected": p.batch["rev"], "decision": "approve",
        "target": target, "minutes": 60 });
    let mut refuse = grant.clone();
    refuse["decision"] = json!("reject");
    let decisions = [
        ("key.grant", refuse),
        ("key.revoke", json!({ "id": id, "expected": "1" })),
        (
            "proposal.resolve",
            json!({ "id": id, "expected": "1", "decision": "approve" }),
        ),
        ("request.answer", answer(json!({ "type": "approve" }))),
        (
            "request.answer",
            answer(json!({ "type": "answer", "text": "Yes" })),
        ),
    ];
    for (n, (name, input)) in decisions.iter().enumerate() {
        // The v1 token and the app token belong to the approver, but neither proves it.
        let agent = p
            .agent
            .op(&lab, name, input.clone(), &format!("agent-decides-{n:04}"))
            .await;
        for reply in [
            lab.bare_op(&legacy, name, input).await,
            lab.bare_op(p.app.text("access_token"), name, input).await,
            agent,
        ] {
            let error = reply.is(403).json()["error"].clone();
            assert_eq!(error["code"], "forbidden", "{name}");
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("signed-in person"), "{name}: {message}");
        }
    }
    // MCP takes the same way.
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "zack_write",
        "arguments": { "op": "key.grant", "input": grant, "idempotency_key": "mcp-grant-000001" } } });
    let request = Request::post("/mcp")
        .header(header::AUTHORIZATION, format!("Bearer {legacy}"))
        .header(header::CONTENT_TYPE, "application/json");
    let reply = lab
        .send(request.body(Body::from(call.to_string())).unwrap())
        .await
        .is(200);
    assert!(reply.body.contains("forbidden"), "{}", reply.body);
    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1";
    assert_eq!(lab.count(leases).await, 0);

    // Ordinary work still goes through, and so does the person's signed decision to say no.
    let label = json!({ "id": id, "expected": "0", "name": "Bug", "color": "#6B84A8" });
    lab.bare_op(&legacy, "label.save", &label).await.is(200);
    let (name, refuse) = decisions[0].clone();
    let refused = p.app.op(&lab, name, refuse, "person-decides-01").await;
    assert_eq!(refused.is(200).json()["data"]["state"], "rejected");
    assert_eq!(lab.count(leases).await, 0);
}

/// Every operation that leaves keys alone, and why the ones that look like it are fine for the
/// sign-in that the app saves. A new operation has to be put here or into the test below.
const NOTHING_ABOUT_KEYS: &[&str] = &[
    "feedback.send",
    // These end access.
    "key.revoke",
    "request.stop",
    // These ask. Somebody still has to release it in the browser.
    "key.request",
    "request.handoff",
    "request.claim",
    // These take only what was released or sent to this very connection.
    "key.redeem",
    "key.receive",
    // It sends a value that the sender has already.
    "request.deliver",
    // A proposal holds an issue or a page, and only their events can be undone.
    "proposal.resolve",
    "event.undo",
    // GitHub and Slack. A button in Slack answers questions, nothing else.
    "connector.save",
    "prime",
    "ops",
    "search",
    "directory",
    "session.beat",
    "inbox.list",
    "event.list",
    "project.list",
    "project.save",
    "milestone.save",
    "cycle.save",
    "label.save",
    "view.save",
    // A person outside of the workspace. No field of a contact or its notes names a key, and
    // `contacts.rs` writes to no table of keys, collections or access.
    "contact.list",
    "contact.save",
    "note.save",
    "note.list",
    "company.list",
    "company.save",
    "deal.list",
    "deal.save",
    "crm.setup",
    "crm.save",
    "crm.merge",
    "crm.import",
    // Hours and what they are worth. `time.rs` writes to its own three tables only.
    "time.list",
    "time.save",
    "issue.list",
    "issue.get",
    "issue.create",
    "issue.update",
    "issue.transition",
    "issue.relate",
    "issue.comment",
    // The computer takes keys out before it sends what was said, and the vault is not asked.
    "talk.read",
    "proposal.list",
    "page.get",
    "page.save",
    "page.review",
    "page.list",
    "page.due",
    "page.history",
    "fact.list",
    "fact.record",
    "request.list",
    "request.ask",
    "request.wait",
    "key.list",
    "key.get",
    "connector.list",
    // The sign-in that a call uses is given out in the browser, and no answer has it.
    "tool.find",
    "tool.call",
    // The same for folders. What is in a file is read by whoever its owner opened it to.
    "file.find",
    "file.read",
];

/// The app keeps the person's sign-in with its proof key in a file. Every agent of the same user
/// can read it, so it decides nothing about keys. The browser session does.
#[tokio::test]
async fn the_saved_sign_in_of_the_app_decides_nothing_about_keys() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let worker = lab.connect(&p.cookie, "Claude", "zack-cli").await;
    let agents = [&p.agent, &worker].map(|d| d.text("actor_id").to_owned());
    let data = |reply: Res| reply.is(200).json()["data"].clone();

    // A handoff that waits for its key, and an SSH key that waits for an admin.
    let collection =
        data(lab.browser_op(&p.cookie, "key.list", &json!({})).await)["items"][0].clone();
    let sharing = json!({ "id": collection["id"], "expected": collection["rev"], "slug": "payments",
        "purpose": "Card payments", "visible_to": agents, "writers": [], "approvers": [p.owner] });
    let grant = json!({ "id": p.batch["id"], "expected": p.batch["rev"], "decision": "approve",
        "target": p.batch["target"], "minutes": 60 });
    let ssh_id = Id::new_v4();
    let wire = [
        b"\0\0\0\x0bssh-ed25519\0\0\0\x20".as_slice(),
        keypair().public_key().as_ref(),
    ]
    .concat();
    let public_key = {
        use base64::{Engine, engine::general_purpose::STANDARD};
        format!("ssh-ed25519 {}", STANDARD.encode(wire))
    };
    let ssh = |expected: &str, verified: bool| {
        json!({ "id": ssh_id, "expected": expected, "actor": agents[0], "public_key": public_key,
            "verified": verified })
    };
    let upload = p
        .agent
        .op(&lab, "key.ssh", ssh("0", false), "ssh-upload-000001");
    upload.await.is(200);

    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1";
    let mut decided = HashSet::new();
    let mut n = 0;
    // Refuses the app and MCP with the app's sign-in, then lets the browser do the same.
    let mut check = async |name: &'static str, input: Value, says: &str, next: String| {
        n += 1;
        decided.insert(name);
        let before = lab.count(leases).await;
        let key = format!("app-decides-{n:06}");
        let app = p.app.op(&lab, name, input.clone(), &key).await;
        let error = app.is(403).json()["error"].clone();
        assert_eq!(error["code"], "forbidden", "{name}");
        assert_eq!(error["message"], says, "{name}");
        assert_eq!(error["next_step"], next, "{name}");
        // Over MCP nobody proves an installation.
        let key = format!("mcp-decides-{n:06}");
        let call = json!({ "op": name, "input": input, "idempotency_key": key });
        let (reply, failed) = p.app.tool(&lab, "/mcp", "zack_write", call).await;
        assert!(failed, "{name}: {reply}");
        assert_eq!(reply["error"]["code"], "forbidden", "{name}");
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(message.contains(says), "{name}: {message}");
        assert_eq!(reply["error"]["next_step"], next, "{name}");
        assert_eq!(lab.count(leases).await, before, "{name}");
        let done = lab.browser_op(&p.cookie, name, &input).await;
        data(done)
    };
    let released = "Keys are released in the browser, by a signed-in person.";
    let page = |id: &Value| {
        let id = id.as_str().unwrap();
        format!("Release keys in the browser: {ORIGIN}/approve/{id}")
    };

    // Making a collection names who approves, just like changing it.
    let next = format!("Make or change the collection in the browser: {ORIGIN}/keys");
    let says = "A saved sign-in cannot decide who releases a key.";
    let mut fresh = sharing.clone();
    (fresh["id"], fresh["expected"]) = (json!(Id::new_v4()), json!("0"));
    fresh["slug"] = json!("mail");
    let legacy = lab.v1_token(p.owner).await;
    for input in [&fresh, &sharing] {
        let old = lab.bare_op(&legacy, "key.collection", input).await.is(403);
        assert_eq!(old.json()["error"]["message"], says);
    }
    check("key.collection", fresh, says, next.clone()).await;
    check("key.collection", sharing, says, next).await;

    let next = page(&p.batch["id"]);
    let batch = check("key.grant", grant, released, next).await;
    let lease = &batch["leases"][0];
    assert_eq!(lease["state"], "active", "{batch}");

    let extend = json!({ "id": lease["id"], "expected": lease["rev"], "target": lease["target"],
        "minutes": 30 });
    let next =
        "Ask for the key with key.request. The answer names the page where a person releases it.";
    let longer = check("key.extend", extend, released, next.into()).await;
    assert_ne!(longer["expires_at"], lease["expires_at"]);

    let next = format!("Ask a person to decide it with a browser session at {ORIGIN}.");
    let says = "Only a person who is signed in in the browser can decide this about keys.";
    let verified = check("key.ssh", ssh("1", true), says, next).await;
    assert_eq!(verified["verified"], true);

    let id = json!(Id::new_v4());
    let handoff = json!({ "id": id, "target": agents[1], "domain": "payments", "need": "Refund it",
        "reason": "The key is there", "success": "It is refunded", "form": "text",
        "deadline": Utc::now() + TimeDelta::hours(1),
        "key_batch": { "refs": p.batch["refs"], "minutes": 60 } });
    let sent = p
        .agent
        .op(&lab, "request.handoff", handoff, "handoff-00000001");
    sent.await.is(200);
    let claim = json!({ "id": id, "expected": "1" });
    let claimed = data(
        worker
            .op(&lab, "request.claim", claim, "claim-0000000001")
            .await,
    );
    assert_eq!(claimed["state"], "pending_release");
    let release = json!({ "id": id, "expected": claimed["rev"],
        "reply": { "type": "release_with_key", "minutes": 60 } });
    let says = "Keys are released and access is given in the browser, by a signed-in person.";
    let next = format!(
        "Decide it in the browser: {ORIGIN}/approve/{}",
        id.as_str().unwrap()
    );
    check("request.answer", release, says, next).await;
    assert_eq!(lab.count(leases).await, 2);

    // A key is stored on a page, since no other operation takes a value from a browser.
    let versions = "SELECT count(*) FROM secret_versions WHERE workspace_id=$1";
    let stored = lab.count(versions).await;
    for (key, expected) in [
        ("payments/NEW_KEY", "0"),
        ("payments/STRIPE_RESTRICTED_KEY", "1"),
    ] {
        let input = json!({ "ref": key, "expected": expected, "value": CANARY });
        let refused = p
            .app
            .op(&lab, "key.set", input.clone(), "app-stores-00001")
            .await;
        let error = refused.is(403).json()["error"].clone();
        assert_eq!(error["code"], "forbidden");
        let says = "A person stores keys in the browser, not with a saved sign-in.";
        assert_eq!(error["message"], says);
        let next = format!("Store the key in the browser: {ORIGIN}/keys");
        assert_eq!(error["next_step"], next);
        for token in [&legacy, p.app.text("access_token")] {
            lab.bare_op(token, "key.set", &input).await.is(403);
        }
        let call =
            json!({ "op": "key.set", "input": input, "idempotency_key": "mcp-stores-000001" });
        let (reply, failed) = p.app.tool(&lab, "/mcp", "zack_write", call).await;
        assert!(failed && !reply.to_string().contains(CANARY));
    }
    assert_eq!(lab.count(versions).await, stored);
    lab.add_key(&p.cookie, "payments/NEW_KEY", CANARY)
        .await
        .is(303);
    assert_eq!(lab.count(versions).await, stored + 1);
    decided.insert("key.set");

    // Nothing is left out.
    let all: HashSet<&str> = zack_proto::OPERATIONS.iter().map(|op| op.name).collect();
    let mut known: HashSet<&str> = NOTHING_ABOUT_KEYS.iter().copied().collect();
    assert!(known.is_disjoint(&decided));
    known.extend(&decided);
    assert_eq!(known, all);

    // The app still ends access.
    let (id, rev) = (&longer["id"], &longer["rev"]);
    let end = json!({ "id": id, "expected": rev });
    let ended = data(p.app.op(&lab, "key.revoke", end, "app-revokes-0001").await);
    assert_eq!(ended["state"], "revoked");

    // It opens no page that decides, so it neither presses a button nor lets another device in.
    let key = keypair();
    let asked = lab.request_device(&key, "Another app", "zack-app").await;
    let connect = asked["verification_uri_complete"].as_str().unwrap();
    let connect = connect.strip_prefix(ORIGIN).unwrap();
    for path in [
        connect.to_owned(),
        "/keys".into(),
        format!("/approve/{}", p.batch["id"].as_str().unwrap()),
    ] {
        let shown = p.app.read(&lab, &path).await;
        assert!(
            shown.body.contains("Your email<input"),
            "{path}: {}",
            shown.body
        );
        assert!(
            !shown.body.contains("name=\"action\" value=\"approve\""),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_person_stores_a_key_in_the_browser() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let (_, email) = lab.human("noor", "member").await;
    let noor = lab.sign_in(&email).await;
    let version = async |name: &str| -> Option<i64> {
        let sql = "SELECT current_version FROM secrets WHERE workspace_id=$1 AND name=$2";
        let row = sqlx::query_scalar(sql).bind(lab.ws).bind(name);
        row.fetch_optional(&lab.pool).await.unwrap()
    };
    check_page("keys, sign in", &lab.get("/keys", "").await.is(200));
    let page = lab.get("/keys", &p.cookie).await.is(200);
    check_page("keys", &page);
    assert!(page.body.contains("value=\"payments\" required"));

    // The same form twice stores one version, and the name is written the way agents ask for it.
    let csrf = page.hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "save"),
        ("collection", "payments"),
        ("name", "mail api-key"),
        ("value", CANARY),
    ];
    for _ in 0..2 {
        let done = lab.submit("/keys", &p.cookie, &fields).await.is(303);
        let done = lab.get(done.header("location"), &p.cookie).await.is(200);
        check_page("keys, saved", &done);
        assert!(done.body.contains("payments/MAIL_API_KEY"));
        assert!(!done.body.contains(CANARY));
    }
    assert_eq!(version("MAIL_API_KEY").await, Some(1));

    // An existing key is replaced only when the person says so.
    let key = "payments/MAIL_API_KEY";
    let again = lab.add_key(&p.cookie, key, CANARY).await.is(409);
    check_page("keys, exists", &again);
    assert!(again.body.contains("exists already"), "{}", again.body);
    assert!(!again.body.contains(CANARY));
    assert_eq!(version("MAIL_API_KEY").await, Some(1));
    let (csrf, rev) = (again.hidden("csrf"), again.hidden("rev"));
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "save"),
        ("collection", "payments"),
        ("name", "MAIL_API_KEY"),
        ("value", CANARY),
        ("rev", &rev),
    ];
    lab.submit("/keys", &p.cookie, &fields).await.is(303);
    assert_eq!(version("MAIL_API_KEY").await, Some(2));

    // No value, an old page, somebody else's collection.
    let refused = [
        (lab.add_key(&p.cookie, "payments/EMPTY", "").await, 400),
        (lab.add_key(&p.cookie, "payments/--", CANARY).await, 400),
        (lab.add_key(&noor, "payments/FOREIGN", CANARY).await, 403),
    ];
    for (reply, status) in refused {
        assert!(!reply.is(status).body.contains(CANARY));
    }
    let mut fields = fields;
    (fields[0].1, fields[3].1) = ("old", "OLD_PAGE");
    lab.submit("/keys", &p.cookie, &fields).await.is(403);
    for name in ["EMPTY", "FOREIGN", "OLD_PAGE"] {
        assert_eq!(version(name).await, None, "{name}");
    }
    let page = lab.get("/keys", &noor).await.is(200);
    assert!(page.body.contains("no key collection yet"));
}

#[tokio::test]
async fn cleartext_from_elsewhere_is_refused() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let serve = |trust_proxy: bool| {
        let mut core = Core::new(lab.core.pool.clone(), Some(root()));
        core.public_origin = "https://zack.example.test".into();
        let config = ServerConfig {
            trust_proxy,
            ..ServerConfig::default()
        };
        lab.restarted(core, config)
    };
    let (direct, proxied) = (serve(false), serve(true));
    let remote = Some("203.0.113.9:4000");
    for (server, peer, proto, status) in [
        (&direct, remote, None, 403),
        (&direct, None, None, 403),
        // Anybody can send this header.
        (&direct, remote, Some("https"), 403),
        (&direct, Some("127.0.0.1:4000"), None, 200),
        (&direct, Some("[::1]:4000"), None, 200),
        (&direct, Some("[::ffff:127.0.0.1]:4000"), None, 200),
        // A proxy on this machine that took the request in the clear.
        (&direct, Some("127.0.0.1:4000"), Some("http"), 403),
        (&proxied, remote, Some("https"), 200),
        (&proxied, remote, Some("http"), 403),
        (&proxied, remote, None, 403),
        // The proxy appends, so the client's own claim comes first.
        (&proxied, remote, Some("https, http"), 403),
    ] {
        let ask = |path: &str| {
            let mut request = Request::get(path).header(header::AUTHORIZATION, device.bearer());
            if let Some(proto) = proto {
                request = request.header("x-forwarded-proto", proto);
            }
            if let Some(peer) = peer {
                request = request.extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
            }
            server.send_as_is(request.body(Body::empty()).unwrap())
        };
        let reply = ask("/api/v1/ops?limit=1").await;
        assert_eq!(reply.status, status, "{peer:?} {proto:?}: {}", reply.body);
        if status == 403 {
            assert_eq!(reply.json()["error"]["code"], "forbidden");
            assert!(reply.body.contains("HTTPS only"));
            assert_eq!(reply.header("connection"), "close");
        }
        ask("/api/health").await.is(200);
    }
}

/// In a container the peer is the network of Docker, never loopback.
#[tokio::test]
async fn a_port_for_this_machine_only_opens_the_first_page() {
    let lab = Lab::new().await;
    let serve = |origin: &str, local_only: bool| {
        let mut core = Core::new(lab.core.pool.clone(), Some(root()));
        core.public_origin = origin.into();
        let config = ServerConfig {
            local_only,
            ..ServerConfig::default()
        };
        lab.restarted(core, config)
    };
    let open = serve("http://localhost:3100", true);
    let silent = serve("http://localhost:3100", false);
    let public = serve("https://zack.example.test", true);
    let bridge = "172.18.0.1:4000";
    for (server, host, proto, status) in [
        (&open, Some("localhost:3100"), None, 200),
        (&open, Some("127.0.0.1:3100"), None, 200),
        (&open, Some("[::1]:3100"), None, 200),
        // Without the setting nothing changes.
        (&silent, Some("localhost:3100"), None, 403),
        // A server with a public address has a proxy for that.
        (&public, Some("localhost:3100"), None, 403),
        (&public, Some("zack.example.test"), Some("https"), 403),
        // Another container, a web page with a name of its own, or nobody knows.
        (&open, Some("zack:3000"), None, 403),
        (&open, Some("rebind.example.test:3100"), None, 403),
        (&open, Some("localhost.example.test"), None, 403),
        (&open, None, None, 403),
        // A proxy that took the request in the clear.
        (&open, Some("localhost:3100"), Some("http"), 403),
    ] {
        for path in ["/", "/setup.md", "/download"] {
            let mut request =
                Request::get(path).extension(ConnectInfo(bridge.parse::<SocketAddr>().unwrap()));
            if let Some(host) = host {
                request = request.header(header::HOST, host);
            }
            if let Some(proto) = proto {
                request = request.header("x-forwarded-proto", proto);
            }
            let reply = server.send(request.body(Body::empty()).unwrap()).await;
            assert_eq!(reply.status, status, "{path} {host:?} {proto:?}");
        }
    }
}

#[tokio::test]
async fn a_new_server_key_keeps_everybody_signed_in() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let encoded = |key: [u8; 32]| {
        use base64::{Engine, engine::general_purpose::STANDARD};
        STANDARD.encode(key)
    };
    let (old, new) = (encoded([42; 32]), encoded([43; 32]));
    let serve = |root: VaultRoot| {
        let mut core = Core::new(lab.core.pool.clone(), Some(root));
        core.public_origin = ORIGIN.into();
        core.dev_mode = true;
        lab.restarted(core, ServerConfig::default())
    };
    let rotated = serve(keys::vault_root(&new, Some(&old), Some("2")).unwrap());
    let replaced = serve(keys::vault_root(&new, None, Some("2")).unwrap());

    // A proof spent before the change stays spent.
    let (path, token) = ("/api/v1/ops?limit=1", p.agent.text("access_token"));
    let headers = prove(&p.agent.key, "GET", path, b"", token);
    let send = |lab: &Lab| {
        let mut request = Request::get(path).header(header::AUTHORIZATION, p.agent.bearer());
        for (name, value) in headers.clone() {
            request = request.header(name, value);
        }
        let (router, request) = (lab.router.clone(), request.body(Body::empty()).unwrap());
        async move { router.oneshot(request).await.unwrap().status() }
    };
    assert_eq!(send(&lab).await, 200);
    assert_eq!(send(&rotated).await, 401);

    // Browser, access token and a mailed code from before.
    rotated.get("/api/v1/ops", &p.cookie).await.is(200);
    p.agent.read(&rotated, "/api/v1/ops").await.is(200);
    replaced.get("/api/v1/ops", &p.cookie).await.is(401);
    p.agent.read(&replaced, "/api/v1/ops").await.is(401);
    let ask = json!({ "email": "mara@example.test" });
    let sent = lab.post_json("/api/auth/email", ask).await.is(200).json();
    let id: Id = sent["challenge_id"].as_str().unwrap().parse().unwrap();
    let tag = keys::KeyRing::new(Some(&root())).mac("otp", &[id.as_bytes(), b"123456"]);
    sqlx::query("UPDATE auth_challenges SET verifier_digest=$2 WHERE id=$1")
        .bind(id)
        .bind(tag.as_slice())
        .execute(&lab.pool)
        .await
        .unwrap();
    let answer = json!({ "challenge_id": id, "code": "123456" });
    rotated.post_json("/api/auth/verify", answer).await.is(200);

    // A retry of a refresh from before gets the pair that was sealed back then.
    let first = p.agent.text("refresh_token");
    replaced.refresh(&p.agent.key, first).await.is(400);
    let before = lab.refresh(&p.agent.key, first).await.is(200);
    let after = rotated.refresh(&p.agent.key, first).await.is(200);
    assert_eq!(before.body, after.body);
    // The key itself still opens.
    let grant = json!({ "id": p.batch["id"], "expected": p.batch["rev"], "decision": "approve",
        "target": p.batch["target"], "minutes": 60 });
    rotated
        .browser_op(&p.cookie, "key.grant", &grant)
        .await
        .is(200);
    let lease: Id = sqlx::query_scalar("SELECT id FROM key_leases WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let redeem = json!({ "refs": p.batch["refs"], "leases": [lease] });
    let value = p
        .agent
        .op(&rotated, "key.redeem", redeem, "rotated-redeem-001")
        .await
        .is(200);
    assert!(value.body.contains(CANARY));
}

/// The real process with one or two root keys. It answers with its exit and everything it
/// said, or stops it once it listens.
async fn boot(ws: Id, args: &[&str], keys: &[(&str, String)]) -> (Option<i32>, String, String) {
    let admin = std::env::var("DATABASE_URL").unwrap();
    let mark = if admin.contains('?') { '&' } else { '?' };
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_zack-server"))
        .args(args)
        .env_clear()
        .env(
            "DATABASE_URL",
            format!("{admin}{mark}options[role]=zack_runtime"),
        )
        .env("MIGRATION_DATABASE_URL", &admin)
        .env("ZACK_WORKSPACE_ID", ws.to_string())
        .env("ZACK_BIND_ADDR", "127.0.0.1:0")
        .env("NO_COLOR", "1")
        .envs(keys.iter().map(|(name, value)| (name, value)))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut errors = child.stderr.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let (mut said, mut buffer) = (Vec::new(), [0; 4096]);
    let run = async {
        loop {
            let n = output.read(&mut buffer).await.unwrap();
            said.extend_from_slice(&buffer[..n]);
            if n == 0 {
                return child.wait().await.unwrap().code();
            }
            if String::from_utf8_lossy(&said).contains("listening") {
                child.kill().await.unwrap();
                return None;
            }
        }
    };
    let code = tokio::time::timeout(Duration::from_secs(40), run)
        .await
        .expect("the server neither listens nor ends");
    let mut wrong = String::new();
    errors.read_to_string(&mut wrong).await.unwrap();
    (code, String::from_utf8(said).unwrap(), wrong)
}

/// A root key can go only once nothing stored needs it, and the command gets it there.
#[tokio::test]
async fn an_old_root_retires_only_after_the_rewrap() {
    use zack_vault::crypto::{Binding, seal};
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let (request, recipient): (Id, Id) = (
        p.batch["id"].as_str().unwrap().parse().unwrap(),
        p.agent.id("connection_id"),
    );
    // A one-use value waits next to the stored key.
    let id = Id::new_v4();
    let binding = Binding {
        workspace: lab.ws,
        collection: request,
        object: id,
        name: &recipient.to_string(),
        version: 1,
        r#use: None,
    };
    let sealed = seal(
        &root(),
        &binding,
        &zack_proto::Secret::new(CANARY.to_owned()).unwrap(),
    )
    .unwrap();
    sqlx::query(
        "INSERT INTO one_use_secrets(workspace_id,id,request_id,recipient_connection_id,key_epoch,salt,
           wrapping_nonce,wrapped_dek,data_nonce,ciphertext,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,now()+interval '1 hour')",
    )
    .bind(lab.ws)
    .bind(id)
    .bind(request)
    .bind(recipient)
    .bind(sealed.epoch)
    .bind(sealed.salt)
    .bind(sealed.wrapping_nonce)
    .bind(sealed.wrapped_dek)
    .bind(sealed.data_nonce)
    .bind(sealed.ciphertext)
    .execute(&lab.pool)
    .await
    .unwrap();
    let epochs = async || -> Vec<i64> {
        sqlx::query_scalar(
            "SELECT key_epoch FROM secret_versions WHERE workspace_id=$1
             UNION ALL SELECT key_epoch FROM one_use_secrets WHERE workspace_id=$1",
        )
        .bind(lab.ws)
        .fetch_all(&lab.pool)
        .await
        .unwrap()
    };
    let key = |name: &'static str, byte: u8| (name, keys::b64(&[byte; 32]));
    let epoch = |n: &str| ("ZACK_KEY_EPOCH", n.to_owned());
    let current = |byte| key("ZACK_REQUEST_SECRET_KEY", byte);
    let previous = |byte| key("ZACK_PREVIOUS_REQUEST_SECRET_KEY", byte);
    let quiet = |text: &str| {
        for secret in [CANARY, &keys::b64(&[42; 32]), &keys::b64(&[43; 32])] {
            assert!(!text.contains(secret), "{text}");
        }
    };

    // Too early: the old key is gone while both values still need it.
    let alone = [current(43), epoch("2")];
    let (code, said, _) = boot(lab.ws, &[], &alone).await;
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("root key of epoch 1, which is not configured"),
        "{said}"
    );
    assert!(!said.contains("listening"));
    quiet(&said);
    // The right number with the wrong key is no better.
    let (code, said, _) = boot(lab.ws, &[], &[current(43)]).await;
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("configured for epoch 1 does not open"),
        "{said}"
    );
    // Nor does the command guess: without the old key, or with a wrong one, nothing changes.
    let both = [current(43), previous(42), epoch("2")];
    let wrong = [current(43), previous(41), epoch("2")];
    for keys in [&alone[..], &wrong[..]] {
        let (code, said, error) = boot(lab.ws, &["--rewrap-root"], keys).await;
        assert_eq!((code, said.as_str()), (Some(1), ""), "{error}");
        quiet(&error);
    }
    assert_eq!(boot(lab.ws, &["--rewrap"], &both).await.0, Some(2));
    assert_eq!(epochs().await, [1, 1]);

    // With both keys the server runs, and the command moves everything over, once.
    let (code, said, _) = boot(lab.ws, &[], &both).await;
    assert_eq!(code, None, "{said}");
    for count in [2, 0] {
        let (code, said, error) = boot(lab.ws, &["--rewrap-root"], &both).await;
        assert_eq!(code, Some(0), "{error}");
        assert_eq!(
            (said, error),
            (format!("rewrapped rows: {count}\n"), String::new())
        );
    }
    assert_eq!(epochs().await, [2, 2]);
    // The start opens stored values, so this also proves the new key reads them.
    let (code, said, _) = boot(lab.ws, &[], &alone).await;
    assert_eq!(code, None, "{said}");
    let (code, said, _) = boot(lab.ws, &[], &[current(42)]).await;
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("root key of epoch 2"), "{said}");
}

/// Counts requests by the address the proxy saw, or together when it names none.
#[tokio::test]
async fn attempts_are_limited_behind_a_proxy() {
    let lab = Lab::new().await;
    let mut core = Core::new(lab.core.pool.clone(), Some(root()));
    core.public_origin = "https://zack.example.test".into();
    let config = ServerConfig {
        trust_proxy: true,
        ..ServerConfig::default()
    };
    let lab = lab.restarted(core, config);
    let attempt = |forwarded: Option<String>| {
        let mut request = Request::post("/api/auth/verify")
            .header(header::CONTENT_TYPE, "application/json")
            .header("sec-fetch-site", "same-origin")
            .header("x-forwarded-proto", "https");
        if let Some(forwarded) = forwarded {
            request = request.header("x-forwarded-for", forwarded);
        }
        let body = json!({ "token": "wrong" }).to_string();
        lab.send(request.body(Body::from(body)).unwrap())
    };
    for n in 0..60 {
        // The client's part changes each time. Only the last address counts.
        let mapped = if n % 2 == 0 { "::ffff:" } else { "" };
        let one = format!("10.0.0.{n}, {mapped}203.0.113.9");
        attempt(Some(one)).await.is(401);
        attempt((n % 2 == 0).then(|| format!("junk-{n}")))
            .await
            .is(401);
    }
    attempt(Some("203.0.113.9".into())).await.is(429);
    attempt(None).await.is(429);
    attempt(Some("other junk".into())).await.is(429);
    attempt(Some("203.0.113.10".into())).await.is(401);
}

// MCP

#[tokio::test]
async fn mcp_sends_the_frozen_texts() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let call = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" });
    let list = device.mcp(&lab, "/mcp", call).await.is(200);
    let sent = format!(r#"{{"jsonrpc":"2.0","id":7,"result":{MCP_TOOLS_LIST_JSON}}}"#);
    assert_eq!(list.body, sent);
    let version = json!({ "protocolVersion": "2025-03-26" });
    let hello = device.rpc(&lab, "/mcp", "initialize", version).await;
    assert_eq!(hello["result"]["instructions"], instructions(false));
    let anonymous = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let refused = lab.post_json("/mcp", anonymous).await.is(401);
    assert!(refused.header("www-authenticate").starts_with("Bearer"));
}

#[tokio::test]
async fn mcp_sessions_are_bound_to_their_caller() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let other = lab.connect(&cookie, "Claude", "zack-cli").await;
    let hello = |version: &str| {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } })
    };
    for (asked, answered) in [
        ("2025-03-26", "2025-03-26"),
        ("2024-11-05", "2024-11-05"),
        ("2099-01-01", "2025-03-26"),
    ] {
        let reply = device.mcp(&lab, "/mcp", hello(asked)).await.is(200);
        assert_eq!(reply.json()["result"]["protocolVersion"], answered);
        let server = json!({ "name": "zack", "version": env!("CARGO_PKG_VERSION") });
        assert_eq!(reply.json()["result"]["serverInfo"], server);
    }
    let opened = device.mcp(&lab, "/mcp", hello("2025-03-26")).await;
    let session = opened.header("mcp-session-id").to_owned();
    assert!(session.parse::<Id>().is_ok());
    let ping = json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" });
    let with = [("mcp-session-id", session.as_str())];
    device
        .mcp_with(&lab, "/mcp", ping.clone(), &with)
        .await
        .is(200);
    // Another connection and another origin do not own it.
    other
        .mcp_with(&lab, "/mcp", ping.clone(), &with)
        .await
        .is(404);
    let local = [with[0], ("origin", ORIGIN)];
    device
        .mcp_with(&lab, "/mcp", ping.clone(), &local)
        .await
        .is(404);
    let foreign = [("origin", "https://evil.example")];
    device
        .mcp_with(&lab, "/mcp", ping.clone(), &foreign)
        .await
        .is(403);
    // A notification has no answer.
    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let none = device.mcp_with(&lab, "/mcp", ready, &with).await.is(202);
    assert!(none.body.is_empty());
    let end = Request::delete("/mcp")
        .header(header::AUTHORIZATION, device.bearer())
        .header("mcp-session-id", &session);
    lab.send(end.body(Body::empty()).unwrap()).await.is(204);
    device.mcp_with(&lab, "/mcp", ping, &with).await.is(404);
}

#[tokio::test]
async fn mcp_keeps_to_the_negotiated_protocol() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } });
    let opened = device.mcp(&lab, "/mcp", hello).await.is(200);
    let session = ("mcp-session-id", opened.header("mcp-session-id"));
    let ping = json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" });
    for (extra, status) in [
        (vec![session], 200),
        (vec![session, ("mcp-protocol-version", "2025-03-26")], 200),
        // Known to the server, but not what this session settled on.
        (vec![session, ("mcp-protocol-version", "2024-11-05")], 400),
        (vec![session, ("mcp-protocol-version", "2099-01-01")], 400),
        (vec![("mcp-protocol-version", "2024-11-05")], 200),
        (vec![("mcp-protocol-version", "2099-01-01")], 400),
    ] {
        let reply = device.mcp_with(&lab, "/mcp", ping.clone(), &extra).await;
        assert_eq!(reply.status, status, "{extra:?}: {}", reply.body);
        if status == 400 {
            assert!(reply.body.contains("Use MCP protocol 2025-03-26 here."));
        }
    }
}

#[tokio::test]
async fn mcp_keeps_reads_apart_and_private_operations_out() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let args = json!({ "op": "ops", "input": { "name": "issue.update" } });
    let (found, error) = device.tool(&lab, "/mcp", "zack_read", args.clone()).await;
    assert!(!error);
    assert_eq!(found["data"]["name"], "issue.update");
    let (wrong, error) = device.tool(&lab, "/mcp", "zack_write", args).await;
    assert!(error);
    assert!(
        wrong["error"]["next_step"]
            .as_str()
            .unwrap()
            .contains("zack_read")
    );
    // Who may read without asking cannot write that way.
    let label = json!({ "id": Id::new_v4(), "expected": "0", "name": "Bug", "color": "#6B84A8" });
    let args = json!({ "op": "label.save", "input": label });
    let (wrong, error) = device.tool(&lab, "/mcp", "zack_read", args).await;
    assert!(error);
    let next = wrong["error"]["next_step"].as_str().unwrap();
    assert!(next.contains("zack_write"), "{wrong}");
    // The tool list does not hold every name, so a guess is told where they are.
    for tool in ["zack_read", "zack_write"] {
        let args =
            json!({ "op": "issue.close", "input": {}, "idempotency_key": "a-guess-0000000001" });
        let (guess, error) = device.tool(&lab, "/mcp", tool, args).await;
        assert!(error);
        assert_eq!(
            guess["error"]["message"],
            "issue.close is not an operation."
        );
        let next = guess["error"]["next_step"].as_str().unwrap();
        assert!(next.starts_with("Read ops"), "{guess}");
    }
    let labels = "SELECT count(*) FROM labels WHERE workspace_id=$1";
    assert_eq!(lab.count(labels).await, 0);
    for (op, input) in [
        (
            "key.set",
            json!({ "ref": "pay/KEY", "expected": "0", "value": CANARY }),
        ),
        ("key.redeem", json!({ "leases": [], "refs": [] })),
        ("key.receive", json!({ "id": Id::new_v4() })),
    ] {
        let args = json!({ "op": op, "input": input, "idempotency_key": "private-op-0000001" });
        let (refused, error) = device.tool(&lab, "/mcp", "zack_write", args).await;
        assert!(error, "{op}");
        assert_eq!(refused["error"]["code"], "forbidden", "{op}");
        assert!(!refused.to_string().contains(CANARY));
    }
    // Without an input nothing is asked for in particular.
    let args = json!({ "op": "ops" });
    let (all, _) = device.tool(&lab, "/mcp", "zack_read", args).await;
    let all = all.to_string();
    assert!(all.contains("key.request"), "{all}");
    for name in ["key.set", "key.redeem", "key.receive"] {
        assert!(!all.contains(name), "{name}");
    }
    // A prompt or a list from before still names the old tools.
    let old = json!({ "name": "zack_workspace", "arguments": { "op": "prime" } });
    let old = device.rpc(&lab, "/mcp", "tools/call", old).await;
    assert_eq!(old["error"]["message"], zack_proto::OLD_TOOL);
    // What an answer looks like comes when it is asked for.
    let target = "/api/v1/ops?name=issue.get&output=true&limit=100";
    let told = device.read(&lab, target).await.is(200).json();
    assert!(told["data"]["items"][0]["output_schema"]["properties"].is_object());
    // The proof of a page: `ops` and both refusals say the same.
    let args = json!({ "op": "ops", "input": { "name": "page.save" } });
    let (told, _) = device.tool(&lab, "/mcp", "zack_read", args).await;
    let proof = zack_proto::PAGE_PROOF;
    assert!(told.to_string().contains(proof), "{told}");
    let mut page = json!({ "id": Id::new_v4(), "expected": "0", "slug": "plan", "title": "Plan",
        "markdown": "Text", "purpose": "knowledge", "scope": "workspace" });
    let request = json!({ "note": "Answered", "source_ref": format!("request:{}", Id::new_v4()) });
    for (evidence, code) in [(None, "invalid_input"), (Some(request), "not_found")] {
        if let Some(evidence) = evidence {
            page["evidence"] = evidence;
        }
        let key = format!("page-without-{code}");
        let args = json!({ "op": "page.save", "input": page, "idempotency_key": key });
        let (refused, _) = device.tool(&lab, "/mcp", "zack_write", args).await;
        assert_eq!(refused["error"]["code"], code, "{refused}");
        assert_eq!(refused["error"]["next_step"], proof);
    }
    // Agents guess `id` where a read says `ref`, and that is the same.
    let app = lab.connect(&cookie, "Desktop", "zack-app").await;
    let issue = Id::new_v4();
    let create = json!({ "id": issue, "mode": "commit", "fields": { "title": "Refunds" } });
    let made = app.op(&lab, "issue.create", create, "a-refund-issue-0001");
    let made = made.await.is(200).json();
    for id in [
        json!(format!("Z-{}", made["data"]["value"]["number"])),
        json!(issue),
    ] {
        let args = json!({ "op": "issue.get", "input": { "id": id } });
        let (read, error) = device.tool(&lab, "/mcp", "zack_read", args).await;
        assert!(!error && read.to_string().contains("Refunds"), "{read}");
    }
    // Zack did not start this session, so it has no whole issue to give, and it is told so.
    let hand = json!({ "id": Id::new_v4(), "issue": issue, "target": app.text("actor_id"),
        "gives_issue": true, "domain": "payments", "need": "Go on", "reason": "Not mine",
        "success": "Done", "form": "text", "deadline": Utc::now() + TimeDelta::hours(1) });
    let args =
        json!({ "op": "request.handoff", "input": hand, "idempotency_key": "gives-all-00000001" });
    let (refused, _) = device.tool(&lab, "/mcp", "zack_write", args).await;
    let error = &refused["error"];
    assert_eq!(error["code"], "invalid_transition", "{refused}");
    assert_eq!(
        error["message"],
        "Only a session that Zack started for this issue can send gives_issue."
    );
    assert_eq!(
        error["next_step"],
        "Send the handoff again without gives_issue."
    );
}

/// Every session of every agent pays for these texts. All of their limits stand here, in bytes.
#[tokio::test]
async fn what_an_agent_reads_stays_small() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let person = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let list = agent.rpc(&lab, "/mcp", "tools/list", json!({})).await;
    let version = json!({ "protocolVersion": "2025-03-26" });
    let hello = agent.rpc(&lab, "/mcp", "initialize", version).await;
    let sent = hello["result"]["instructions"].as_str().unwrap().len();
    let tools = list["result"].to_string().len();
    let instruction = sent.max(instructions(true).len());
    let skill = BASE_SKILL_MD.len();
    assert!(BASE_SKILL_MD.contains("`zack keys call "));
    // The text of the tool result, which is what the model gets.
    let read = async |op: &str, input: Value| -> usize {
        let args = json!({ "op": op, "input": input });
        let params = json!({ "name": "zack_read", "arguments": args });
        let reply = agent.rpc(&lab, "/mcp", "tools/call", params).await;
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            !text.contains("\"error\"") && !text.contains("zack://"),
            "{text}"
        );
        text.len()
    };
    // Everything that can wait for an agent waits, with the longest and widest titles.
    let wide = "Ü🦀".repeat(90);
    for n in 1..=12 {
        let issue = lab.put_issue(owner, n, &wide, "workspace").await;
        sqlx::query("UPDATE issues SET assignee_id=$2,status='todo',stand=$3 WHERE id=$1")
            .bind(issue)
            .bind(agent.id("actor_id"))
            .bind(json!({ "goal": wide, "done": wide, "next": wide, "where": wide, "open": wide }))
            .execute(&lab.pool)
            .await
            .unwrap();
        let id = Id::new_v4();
        let mut ask = json!({ "id": id, "to": owner, "question": wide, "deadline": Utc::now() + TimeDelta::hours(1) });
        if n % 2 == 0 {
            ask["issue"] = json!(issue);
        }
        let key = format!("asks-a-lot-{n:06}");
        agent.op(&lab, "request.ask", ask, &key).await.is(200);
        let yes = json!({ "id": id, "expected": "1", "reply": { "type": "answer", "text": wide } });
        let key = format!("answers-a-lot-{n:06}");
        person.op(&lab, "request.answer", yes, &key).await.is(200);
    }
    let prime = read("prime", json!({})).await;
    let since = read("prime", json!({ "since": "1" })).await;
    // House rules come on top of all of this, and only for who writes some: at most their budgets.
    let own = House::Own(owner).slug();
    for (slug, most) in [(HOUSE, TEAM_BYTES), (&own, OWN_BYTES)] {
        let rules = json!({"id":Id::new_v4(),"expected":"0","slug":slug,"title":"How we work",
            "markdown":"x".repeat(most),"purpose":"procedure","scope":"workspace"});
        lab.browser_op(&cookie, "page.save", &rules).await.is(200);
    }
    let version = json!({ "protocolVersion": "2025-03-26" });
    let ruled = agent.rpc(&lab, "/mcp", "initialize", version).await;
    let ruled = ruled["result"]["instructions"].as_str().unwrap().len();
    // All of it together, with the longer words of a session that can be woken.
    let longest = tools + skill + ruled - sent + instruction;
    assert!(
        longest <= 2_000 + TEAM_BYTES + OWN_BYTES,
        "{longest} with both rules full: tool list {tools}, skill {skill}, instructions {ruled}"
    );
    let names = read("ops", json!({})).await;
    let mut largest = (0, "");
    for op in described().filter(|op| op.tool().is_some()) {
        largest = largest.max((read("ops", json!({ "name": op.name })).await, op.name));
    }
    for part in [
        "crm.save.field",
        "crm.save.pipeline",
        "crm.save.settings",
        "crm.import.start",
        "crm.import.rows",
        "crm.import.run",
    ] {
        for output in [false, true] {
            largest = largest.max((
                read("ops", json!({"name":part, "output":output})).await,
                part,
            ));
        }
    }
    let start = tools + instruction;
    let told = format!(
        "tool list {tools} + instruction {instruction} = {start} of 1600, with skill {skill} of 400 = {} of 2000, \
         prime {prime} and {since} of 1200, ops {names}, largest operation {largest:?} of 3000",
        start + skill
    );
    println!("BYTES {told}");
    assert!(
        start <= 1_600 && skill <= 400 && start + skill <= 2_000,
        "{told}"
    );
    assert!(prime.max(since) <= 1_200, "{told}");
    assert!(names.max(largest.0) <= 3_000, "{told}");
}

#[tokio::test]
async fn mcp_applies_a_repeated_write_once() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let label = |name: &str| {
        json!({ "op": "label.save", "idempotency_key": "save-one-label-0001", "input": {
            "id": Id::new_v4(), "expected": "0", "name": name, "color": "#6B84A8" } })
    };
    let bug = label("Bug");
    let (first, error) = device.tool(&lab, "/mcp", "zack_write", bug.clone()).await;
    assert!(!error, "{first}");
    assert_eq!(first["data"]["name"], "Bug");
    let (again, error) = device.tool(&lab, "/mcp", "zack_write", bug).await;
    assert!(!error, "{again}");
    assert_eq!(first, again);
    // Same key, other content.
    let (clash, error) = device.tool(&lab, "/mcp", "zack_write", label("Idea")).await;
    assert!(error);
    assert_eq!(clash["error"]["code"], "idempotency_conflict");
    let labels = "SELECT count(*) FROM labels WHERE workspace_id=$1";
    assert_eq!(lab.count(labels).await, 1);
}

#[tokio::test]
async fn large_results_move_to_a_private_resource() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let other = lab.connect(&cookie, "Claude", "zack-cli").await;
    for n in 1..=60 {
        lab.put_issue(owner, n, &format!("Issue {n}"), "workspace")
            .await;
    }
    let list = json!({ "op": "issue.list", "input": { "limit": 100 } });
    let params = json!({ "name": "zack_read", "arguments": list });
    let reply = device.rpc(&lab, "/mcp", "tools/call", params).await;
    let wire = reply["result"].to_string();
    println!("BYTES offloaded tool result: {}", wire.len());
    assert!(wire.len() <= INLINE_LIMIT);
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    let compact: Value = serde_json::from_str(text).unwrap();
    let uri = compact["file"].as_str().unwrap().to_owned();
    assert!(uri.starts_with("zack://results/"));
    assert!(compact["count"] == 60);
    assert!(
        compact["fields"]
            .as_array()
            .unwrap()
            .contains(&json!("title"))
    );
    assert!(!compact["preview_rows"].as_array().unwrap().is_empty());

    // The owner reads it in chunks until nothing is left.
    let (mut full, mut next) = (String::new(), Some(uri.clone() + "?limit=9000"));
    while let Some(uri) = next {
        let page = device
            .rpc(&lab, "/mcp", "resources/read", json!({ "uri": uri }))
            .await;
        let content = &page["result"]["contents"][0];
        full += content["text"].as_str().unwrap();
        next = content["_meta"]["next"].as_str().map(str::to_owned);
    }
    println!("BYTES full stored result: {}", full.len());
    assert!(full.len() > INLINE_LIMIT);
    let full: Value = serde_json::from_str(&full).unwrap();
    assert_eq!(
        full["data"]["items"].as_array().unwrap().len() as u64,
        compact["count"]
    );

    // Another agent of the same person gets exactly what a wrong ID gets.
    let foreign = other
        .rpc(&lab, "/mcp", "resources/read", json!({ "uri": uri }))
        .await;
    assert_eq!(foreign["error"]["data"]["status"], 404);
    // The same caller in another MCP session does not own it either.
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } });
    let opened = device.mcp(&lab, "/mcp", hello).await.is(200);
    let read =
        json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": uri } });
    let session = [("mcp-session-id", opened.header("mcp-session-id"))];
    let elsewhere = device.mcp_with(&lab, "/mcp", read, &session).await.is(200);
    assert_eq!(elsewhere.json()["error"], foreign["error"]);
    let absent = format!("zack://results/{}", Id::new_v4());
    let absent = device
        .rpc(&lab, "/mcp", "resources/read", json!({ "uri": absent }))
        .await;
    assert_eq!(foreign["error"], absent["error"]);
}

/// A stored result is no copy that outlives the right to read its source.
#[tokio::test]
async fn stored_results_follow_their_source() {
    let lab = Lab::new().await;
    let (noor, email) = lab.human("noor", "member").await;
    let writer = lab.sign_in(&email).await;
    let app = lab.connect(&writer, "Zack for Mac", "zack-app").await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    assert_ne!(app.id("actor_id"), device.id("actor_id"));
    let missing = format!("zack://results/{}", Id::new_v4());
    let missing = device
        .rpc(&lab, "/mcp", "resources/read", json!({ "uri": missing }))
        .await;
    for (slug, withdraw, restore) in [
        (
            "runbook",
            "UPDATE pages SET archived_at=now() WHERE workspace_id=$1",
            "UPDATE pages SET archived_at=NULL WHERE workspace_id=$1",
        ),
        (
            "handbook",
            "UPDATE pages SET scope='private' WHERE workspace_id=$1",
            "UPDATE pages SET scope='workspace' WHERE workspace_id=$1",
        ),
    ] {
        let id = Id::new_v4();
        let page = json!({ "id": id, "expected": "0", "slug": slug, "title": "Runbook",
            "markdown": "Restart the worker. ".repeat(1000), "purpose": "knowledge", "scope": "workspace" });
        app.op(&lab, "page.save", page, &format!("save-{slug}-000001"))
            .await
            .is(200);
        let owner: Id = sqlx::query_scalar("SELECT owner_id FROM pages WHERE id=$1")
            .bind(id)
            .fetch_one(&lab.pool)
            .await
            .unwrap();
        assert_eq!(owner, noor);
        let args = json!({ "op": "page.get", "input": { "ref": format!("page:{id}") } });
        let (stored, error) = device.tool(&lab, "/mcp", "zack_read", args).await;
        assert!(!error, "{stored}");
        let uri = stored["file"].as_str().expect("an offloaded page");
        let read = || device.rpc(&lab, "/mcp", "resources/read", json!({ "uri": uri }));
        let text = read().await.to_string();
        assert!(text.contains("Restart the worker."), "{text}");
        lab.exec(withdraw).await;
        assert_eq!(read().await["error"], missing["error"], "{slug}");
        // It is gone for good, not only hidden.
        lab.exec(restore).await;
        assert_eq!(read().await["error"], missing["error"], "{slug}");
    }
}

// Sign-in

#[tokio::test]
async fn a_code_that_expires_during_the_check_is_refused() {
    let lab = Arc::new(Lab::new().await);
    let (_, email) = lab.human("mara", "owner").await;
    let sent = lab
        .post_json("/api/auth/email", json!({ "email": email }))
        .await
        .is(200)
        .json();
    let magic = keys::b64(&keys::random::<32>());
    lab.plant(&sent["challenge_id"], &magic).await;
    let id: Id = sent["challenge_id"].as_str().unwrap().parse().unwrap();
    // The check counts the attempt first and then consumes the code. This lines up
    // behind the count, so the consuming statement is the one that has to wait.
    let mut first = lab.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM auth_challenges WHERE id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *first)
        .await
        .unwrap();
    let verify = tokio::spawn({
        let lab = lab.clone();
        async move {
            lab.post_json("/api/auth/verify", json!({ "token": magic }))
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mut second = lab.pool.begin().await.unwrap();
    let queued = tokio::spawn(async move {
        let row: (i32,) = sqlx::query_as("UPDATE auth_challenges SET expires_at=clock_timestamp()+interval '400 milliseconds' WHERE id=$1 RETURNING attempts::int")
            .bind(id)
            .fetch_one(&mut *second)
            .await
            .unwrap();
        (second, row.0)
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    first.commit().await.unwrap();
    let (second, attempts) = queued.await.unwrap();
    assert_eq!(attempts, 1, "the attempt was counted before");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!verify.is_finished());
    second.commit().await.unwrap();
    verify.await.unwrap().is(401);
    let sessions =
        "SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='zack-web'";
    assert_eq!(lab.count(sessions).await, 0);
}

#[tokio::test]
async fn otp_works_once_and_locks_after_five_attempts() {
    let lab = Lab::new().await;
    // The first person of an empty development workspace becomes its owner.
    let ask = json!({ "email": "First@Example.test" });
    let sent = lab
        .post_json("/api/auth/email", ask.clone())
        .await
        .is(200)
        .json();
    let id: Id = sent["challenge_id"].as_str().unwrap().parse().unwrap();
    let digest: Vec<u8> =
        sqlx::query_scalar("SELECT verifier_digest FROM auth_challenges WHERE id=$1")
            .bind(id)
            .fetch_one(&lab.pool)
            .await
            .unwrap();
    // Only the holder of the server root can search the codes.
    let ring = keys::KeyRing::new(Some(&root()));
    let code = (0..1_000_000)
        .map(|n| format!("{n:06}"))
        .find(|code| ring.mac("otp", &[id.as_bytes(), code.as_bytes()]) == digest[..])
        .expect("a six-digit code");
    let answer = json!({ "challenge_id": id, "code": code });
    let done = lab
        .post_json("/api/auth/verify", answer.clone())
        .await
        .is(200);
    let cookie = done.header("set-cookie");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    let role: String = sqlx::query_scalar("SELECT role FROM actors WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(role, "owner");
    lab.post_json("/api/auth/verify", answer).await.is(401);

    // Five wrong codes use the challenge up, so its magic link is dead too.
    let sent = lab.post_json("/api/auth/email", ask).await.is(200).json();
    let magic = keys::b64(&keys::random::<32>());
    lab.plant(&sent["challenge_id"], &magic).await;
    for _ in 0..5 {
        let wrong = json!({ "challenge_id": sent["challenge_id"], "code": "12345x" });
        lab.post_json("/api/auth/verify", wrong).await.is(401);
    }
    lab.post_json("/api/auth/verify", json!({ "token": magic }))
        .await
        .is(401);
}

#[tokio::test]
async fn removed_logins_stay_out() {
    let lab = Lab::new().await;
    let (_, email) = lab.human("mara", "owner").await;
    let (_, gone) = lab.human("noor", "member").await;
    let cookie = lab.sign_in(&gone).await;
    lab.get("/api/v1/ops", &cookie).await.is(200);
    sqlx::query("INSERT INTO removed_logins(workspace_id,email) VALUES($1,$2)")
        .bind(lab.ws)
        .bind(&gone)
        .execute(&lab.pool)
        .await
        .unwrap();
    // The open session ends, and no new code is issued. The answer looks alike.
    lab.get("/api/v1/ops", &cookie).await.is(401);
    let otps = "SELECT count(*) FROM auth_challenges WHERE workspace_id=$1 AND kind='otp'";
    let before = lab.count(otps).await;
    let refused = lab
        .post_json("/api/auth/email", json!({ "email": gone }))
        .await
        .is(200);
    let stranger = json!({ "email": "stranger@example.test" });
    let unknown = lab.post_json("/api/auth/email", stranger).await.is(200);
    assert_eq!(lab.count(otps).await, before);
    assert_eq!(refused.body.len(), unknown.body.len());
    lab.sign_in(&email).await;
}

// OAuth

#[tokio::test]
async fn device_grant_needs_approval_pkce_and_proof() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let key = keypair();
    let asked = lab.request_device(&key, "Mara's MacBook", "zack-cli").await;
    assert_eq!(asked["interval"], 2);
    assert_eq!(asked["expires_in"], 600);
    let user = asked["user_code"].as_str().unwrap();
    let path = link(&asked);
    assert!(path.starts_with("/connect/") && !path.contains(user));
    let code = asked["device_code"].as_str().unwrap();
    let pending = lab.poll(&key, "zack-cli", code, VERIFIER).await.is(400);
    assert_eq!(pending.json()["error"], "authorization_pending");

    // Signed out, the page offers only a sign-in.
    let page = lab.get(&path, "").await.is(200);
    assert!(!page.body.contains("MacBook") && !page.body.contains(user));
    assert!(!page.body.contains("Approve connection"));
    let page = lab.get(&path, &cookie).await.is(200);
    assert!(page.body.contains("Mara&#39;s MacBook") && !page.body.contains(user));
    assert!(page.body.contains("Approve connection") && page.body.contains(">Deny<"));
    let csrf = page.hidden("csrf");
    let approve = [
        ("csrf", csrf.as_str()),
        ("action", "approve"),
        ("code", user),
    ];
    // A forged token and a foreign origin decide nothing.
    let forged = [("csrf", "AAAA"), ("action", "approve")];
    lab.submit(&path, &cookie, &forged).await.is(403);
    let cross = Request::post(&path)
        .header(header::CONTENT_TYPE, FORM)
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, "https://evil.example");
    lab.send(cross.body(Body::from(form(&approve))).unwrap())
        .await
        .is(403);
    let still = lab.poll(&key, "zack-cli", code, VERIFIER).await;
    assert_eq!(still.json()["error"], "authorization_pending");
    let done = lab.submit(&path, &cookie, &approve).await.is(303);
    assert_eq!(done.header("location"), path);
    assert!(
        lab.get(&path, &cookie)
            .await
            .is(200)
            .body
            .contains("Approved")
    );

    let wrong = lab
        .poll(&key, "zack-cli", code, &"x".repeat(43))
        .await
        .is(400);
    assert_eq!(wrong.json()["error"], "invalid_grant");
    lab.poll(&keypair(), "zack-cli", code, VERIFIER)
        .await
        .is(401);
    lab.poll(&key, "other", code, VERIFIER).await.is(401);
    let tokens = lab.poll(&key, "zack-cli", code, VERIFIER).await.is(200);
    assert_eq!(tokens.header("cache-control"), "no-store");
    let tokens = tokens.json();
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["expires_in"], 900);
    assert_eq!(tokens["workspace_id"], lab.ws.to_string());
    lab.poll(&key, "zack-cli", code, VERIFIER).await.is(400);

    // It acts as an agent of the person who approved it.
    let device = Device { key, tokens };
    let (kind, accountable): (String, Option<Id>) =
        sqlx::query_as("SELECT kind,owner_id FROM actors WHERE id=$1")
            .bind(device.id("actor_id"))
            .fetch_one(&lab.pool)
            .await
            .unwrap();
    assert_eq!((kind.as_str(), accountable), ("agent", Some(owner)));
    device.read(&lab, "/api/v1/ops").await.is(200);

    // A denied request ends with access_denied.
    let key = keypair();
    let asked = lab.request_device(&key, "Unknown", "zack-cli").await;
    let path = link(&asked);
    let csrf = lab.get(&path, &cookie).await.hidden("csrf");
    lab.submit(&path, &cookie, &[("csrf", &csrf), ("action", "deny")])
        .await
        .is(303);
    let code = asked["device_code"].as_str().unwrap();
    let denied = lab.poll(&key, "zack-cli", code, VERIFIER).await.is(400);
    assert_eq!(denied.json()["error"], "access_denied");
    sqlx::query(
        "UPDATE auth_challenges SET state='pending',expires_at=now() WHERE lookup_digest=$1",
    )
    .bind(keys::sha256(code.as_bytes()).as_slice())
    .execute(&lab.pool)
    .await
    .unwrap();
    let expired = lab.poll(&key, "zack-cli", code, VERIFIER).await.is(400);
    assert_eq!(expired.json()["error"], "expired_token");
}

#[tokio::test]
async fn people_sign_in_on_the_connect_page() {
    let lab = Lab::new().await;
    let (_, email) = lab.human("mara", "owner").await;
    let asked = lab.request_device(&keypair(), "Codex", "zack-cli").await;
    let path = link(&asked);
    let page = lab.get(&path, "").await.is(200);
    let pre = page.cookie();
    let mail = [
        ("csrf", page.hidden("csrf")),
        ("action", "email".into()),
        ("email", email),
    ];
    let mail: Vec<_> = mail.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // The form belongs to the browser that loaded it.
    lab.submit(&path, "", &mail).await.is(403);
    let page = lab.submit(&path, &pre, &mail).await.is(200);
    check_page("connect, code entry", &page);
    // A late mail or a typo has a way on.
    assert!(page.body.contains(">Send a new code</button>"));
    assert!(
        page.body
            .contains(&format!("<a href=\"{path}\">Use a different email</a>"))
    );
    let challenge = page.hidden("challenge");
    let magic = keys::b64(&keys::random::<32>());
    lab.plant(&json!(challenge), &magic).await;
    // Opening the mailed link signs nobody in, pressing its button does.
    let link = format!("{path}?m={magic}");
    let page = lab.get(&link, &pre).await.is(200);
    assert!(!page.body.contains("Approve connection"));
    let (csrf, magic) = (page.hidden("csrf"), page.hidden("magic"));
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "verify"),
        ("magic", &magic),
    ];
    let done = lab.submit(&path, &pre, &fields).await.is(303);
    assert_eq!(done.header("location"), path);
    let page = lab.get(&path, &done.cookie()).await.is(200);
    assert!(page.body.contains("Approve connection"));
    lab.submit(&path, &pre, &fields).await.is(401);
}

/// `with` names the waiting request of the agents on the same computer.
async fn request_app(lab: &Lab, key: &Ed25519KeyPair, with: &str) -> Res {
    let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
    let key = keys::b64(key.public_key().as_ref());
    let fields = form(&[
        ("client_id", "zack-app"),
        ("label", "Mara's MacBook"),
        ("proof_public_key", &key),
        ("code_challenge", &challenge),
        ("with", with),
    ]);
    let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
    lab.send(request.body(Body::from(fields)).unwrap()).await
}

#[tokio::test]
async fn one_approval_connects_the_app_and_the_agents() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let (cli, app) = (keypair(), keypair());
    for private in [false, true] {
        let agents = lab.request_device(&cli, "Mara's MacBook", "zack-cli").await;
        let with = agents["device_code"].as_str().unwrap();
        let asked = request_app(&lab, &app, with).await.is(200).json();
        assert_eq!(asked["linked"], true);
        let path = link(&asked);
        let page = lab.get(&path, &cookie).await.is(200);
        check_page("connect, app and agents", &page);
        for text in [
            "Acts as you",
            "Act as <i class=\"mk mk-agent\" aria-hidden=\"true\"></i>Mara&#39;s MacBook, your agent",
            "Approve connection",
        ] {
            assert!(page.body.contains(text), "{text}");
        }
        assert_eq!(page.body.matches("class=\"p\"").count(), 1);
        let csrf = page.hidden("csrf");
        let user = asked["user_code"].as_str().unwrap();
        let mut press = vec![
            ("csrf", csrf.as_str()),
            ("action", "approve"),
            ("code", user),
        ];
        press.extend(private.then_some(("private", "1")));
        // A second tap changes nothing.
        let (a, b) = tokio::join!(
            lab.submit(&path, &cookie, &press),
            lab.submit(&path, &cookie, &press)
        );
        for reply in [a, b] {
            assert!(
                [200, 303].contains(&reply.status.as_u16()),
                "{}",
                reply.body
            );
        }
        let code = asked["device_code"].as_str().unwrap();
        let person = lab.poll(&app, "zack-app", code, VERIFIER).await.is(200);
        let agent = lab.poll(&cli, "zack-cli", with, VERIFIER).await.is(200);
        assert_eq!(person.json()["actor_id"], owner.to_string());
        let scopes = async |tokens: &Res| -> (String, Vec<String>) {
            sqlx::query_as(
                "SELECT a.kind,c.scopes FROM connections c JOIN actors a ON a.id=c.actor_id WHERE c.id=$1",
            )
            .bind(tokens.json()["connection_id"].as_str().unwrap().parse::<Id>().unwrap())
            .fetch_one(&lab.pool)
            .await
            .unwrap()
        };
        let (kind, granted) = scopes(&person).await;
        assert_eq!((kind.as_str(), granted.len()), ("human", 3));
        let (kind, granted) = scopes(&agent).await;
        assert_eq!(
            (kind.as_str(), granted.len()),
            ("agent", 3 + usize::from(private))
        );
    }

    // Deny ends both.
    let agents = lab.request_device(&cli, "Unknown", "zack-cli").await;
    let with = agents["device_code"].as_str().unwrap();
    let asked = request_app(&lab, &app, with).await.is(200).json();
    let path = link(&asked);
    let csrf = lab.get(&path, &cookie).await.hidden("csrf");
    lab.submit(&path, &cookie, &[("csrf", &csrf), ("action", "deny")])
        .await
        .is(303);
    let own = asked["device_code"].as_str().unwrap();
    for (key, client, code) in [(&app, "zack-app", own), (&cli, "zack-cli", with)] {
        let denied = lab.poll(key, client, code, VERIFIER).await.is(400);
        assert_eq!(denied.json()["error"], "access_denied");
    }
    // Only a request of agents that still waits can be answered along.
    let person = request_app(&lab, &app, "nonsense").await.is(400);
    assert_eq!(person.json()["error"], "invalid_request");
    request_app(&lab, &app, with).await.is(400);
}

/// The computer names its further places for Zack. What the person ticks goes back to it, on both
/// ways: for the agents alone, and together with the app.
#[tokio::test]
async fn the_page_asks_where_the_agents_get_zack() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let (cli, app) = (keypair(), keypair());
    let offers = json!({"t3":true,"accounts":["Claude Code: <Work>","Codex: Two"]}).to_string();
    let ask = async |offers| {
        lab.request_device_with(&cli, "Laptop", "zack-cli", offers)
            .await
    };
    for linked in [false, true] {
        let agents = ask(Some(&*offers)).await.is(200).json();
        let with = agents["device_code"].as_str().unwrap();
        let shown = match linked {
            true => request_app(&lab, &app, with).await.is(200).json(),
            false => agents.clone(),
        };
        let path = link(&shown);
        let page = lab.get(&path, &cookie).await.is(200);
        check_page("connect, places", &page);
        for n in 0..3 {
            let ticked = format!("name=\"on{n}\" value=\"1\" checked");
            assert!(page.body.contains(&ticked), "{n}");
        }
        assert!(
            page.body
                .contains("Every thread on this computer, whoever starts it")
        );
        assert!(page.body.contains("Claude Code: &lt;Work&gt;"));
        let csrf = page.hidden("csrf");
        // A wrong code shows the page again, with the ticks as they were.
        let wrong = [
            ("csrf", &*csrf),
            ("action", "approve"),
            ("code", "BBBB-0000"),
            ("on2", "1"),
        ];
        let page = lab.submit(&path, &cookie, &wrong).await.is(403);
        assert!(page.body.contains("name=\"on1\" value=\"1\"><span>"));
        assert!(page.body.contains("name=\"on2\" value=\"1\" checked"));
        let user = shown["user_code"].as_str().unwrap();
        let press = [
            ("csrf", &*csrf),
            ("action", "approve"),
            ("code", user),
            ("on2", "1"),
            ("on9", "1"),
        ];
        lab.submit(&path, &cookie, &press).await.is(303);
        let reply = lab
            .poll(&cli, "zack-cli", with, VERIFIER)
            .await
            .is(200)
            .json();
        assert_eq!(reply["chosen"], json!({"t3":false,"accounts":[1]}));
        if linked {
            // The agents may keep the sign-in that they have, and then only the app fetches one.
            let own = shown["device_code"].as_str().unwrap();
            let own = lab.poll(&app, "zack-app", own, VERIFIER).await.is(200);
            assert_eq!(own.json()["chosen"], reply["chosen"]);
        }
    }
    // What the person left out before is not ticked from the start.
    let again = json!({"t3":false,"accounts":["One","Two"],"left_out":[0]}).to_string();
    let agents = ask(Some(&*again)).await.is(200).json();
    let page = lab.get(&link(&agents), &cookie).await.is(200);
    for (n, ticked) in [(0, false), (1, false), (2, true)] {
        let line = format!(
            "name=\"on{n}\" value=\"1\"{}>",
            [" checked", ""][usize::from(!ticked)]
        );
        assert!(page.body.contains(&line), "{line}");
    }
    assert!(page.body.contains("takes out what it set up there earlier"));
    assert!(page.body.contains("outside T3 Code"));
    // Whoever does not ask hears nothing of it, and nobody is asked for them.
    let device = lab.connect(&cookie, "Old", "zack-cli").await;
    assert!(device.tokens.get("chosen").is_none());
    let old = lab.request_device(&cli, "Old", "zack-cli").await;
    let page = lab.get(&link(&old), &cookie).await.is(200);
    assert!(!page.body.contains("Set up Zack in"));
    let many = json!({"accounts":vec!["x"; 31]}).to_string();
    for wrong in [
        "{",
        "{\"accounts\":[\"\"]}",
        "{\"accounts\":[\"a\\nb\"]}",
        &many,
    ] {
        ask(Some(wrong)).await.is(400);
    }
}

#[tokio::test]
async fn a_typed_code_leads_to_its_request() {
    let lab = Lab::new().await;
    check_page("connect", &lab.get("/connect", "").await.is(200));
    let asked = lab.request_device(&keypair(), "Codex", "zack-cli").await;
    let code = asked["user_code"].as_str().unwrap();
    let (small, bare) = (code.to_lowercase(), code.replace('-', ""));
    let spaced = code.replace('-', " ");
    for typed in [code, &small, &bare, &spaced] {
        let moved = lab.submit("/connect", "", &[("code", typed)]).await.is(303);
        assert_eq!(moved.header("location"), link(&asked), "{typed}");
    }
    let wrong = lab.submit("/connect", "", &[("code", "<b>x")]).await;
    let wrong = wrong.is(404);
    check_page("connect, wrong code", &wrong);
    assert!(wrong.body.contains("name=\"code\""));
}

/// Two taps on "Send sign-in code" are one wish.
#[tokio::test]
async fn a_double_tap_mails_one_code() {
    let lab = Lab::new().await;
    let (_, email) = lab.human("mara", "owner").await;
    let page = lab.get("/", "").await.is(200);
    let (pre, csrf) = (page.cookie(), page.hidden("csrf"));
    let mail = [
        ("csrf", csrf.as_str()),
        ("action", "email"),
        ("email", &email),
    ];
    let (a, b) = tokio::join!(lab.submit("/", &pre, &mail), lab.submit("/", &pre, &mail));
    let (a, b) = (a.is(200), b.is(200));
    assert_eq!(a.hidden("challenge"), b.hidden("challenge"));
    let codes = "SELECT count(*) FROM auth_challenges WHERE workspace_id=$1 AND kind='otp'";
    assert_eq!(lab.count(codes).await, 1);
    // Asking for a new one, or for another address, is another wish.
    let fresh = a.hidden("csrf");
    let again = [
        ("csrf", fresh.as_str()),
        ("action", "email"),
        ("email", &email),
    ];
    let again = lab.submit("/", &pre, &again).await.is(200);
    assert_ne!(again.hidden("challenge"), a.hidden("challenge"));
    // So is the same page after a while.
    lab.exec(
        "UPDATE auth_challenges SET created_at=now()-interval '11 seconds' WHERE workspace_id=$1",
    )
    .await;
    let later = lab.submit("/", &pre, &mail).await.is(200);
    assert_ne!(later.hidden("challenge"), a.hidden("challenge"));
    assert_eq!(lab.count(codes).await, 3);

    // A form that the limit refused stays refused, however often it is sent.
    let mut csrf = later.hidden("csrf");
    let refused = loop {
        let mail = [
            ("csrf", csrf.as_str()),
            ("action", "email"),
            ("email", &email),
        ];
        let page = lab.submit("/", &pre, &mail).await;
        if page.status == 429 {
            break csrf;
        }
        csrf = page.is(200).hidden("csrf");
    };
    let sent = lab.count(codes).await;
    assert!(sent <= 6, "{sent}");
    let mail = [
        ("csrf", refused.as_str()),
        ("action", "email"),
        ("email", &email),
    ];
    lab.submit("/", &pre, &mail).await.is(429);
    assert_eq!(lab.count(codes).await, sent);
}

/// A browser drops the answer to the first of two presses. The second one must bring the person in.
#[tokio::test]
async fn a_double_tap_on_the_code_signs_in_once() {
    let lab = Lab::new().await;
    let (_, email) = lab.human("mara", "owner").await;
    let sessions = "SELECT count(*) FROM connections WHERE workspace_id=$1";
    let ring = keys::KeyRing::new(Some(&root()));
    // A page with a code that this test knows.
    let ready = async || {
        let page = lab.get("/", "").await.is(200);
        let (pre, csrf) = (page.cookie(), page.hidden("csrf"));
        let mail = [
            ("csrf", csrf.as_str()),
            ("action", "email"),
            ("email", &email),
        ];
        let page = lab.submit("/", &pre, &mail).await.is(200);
        let id: Id = page.hidden("challenge").parse().unwrap();
        sqlx::query("UPDATE auth_challenges SET verifier_digest=$2 WHERE id=$1")
            .bind(id)
            .bind(ring.mac("otp", &[id.as_bytes(), b"123456"]).as_slice())
            .execute(&lab.pool)
            .await
            .unwrap();
        (pre, page.hidden("csrf"), id.to_string())
    };
    let send = async |pre: &str, csrf: &str, challenge: &str, otp: &str| {
        let fields = [
            ("csrf", csrf),
            ("action", "verify"),
            ("challenge", challenge),
            ("email", &email),
            ("otp", otp),
        ];
        lab.submit("/", pre, &fields).await
    };

    // At the same time, and one after the other.
    let (pre, csrf, id) = ready().await;
    let (a, b) = tokio::join!(
        send(&pre, &csrf, &id, "123456"),
        send(&pre, &csrf, &id, "123456")
    );
    let (a, b) = (a.is(303), b.is(303));
    let c = send(&pre, &csrf, &id, "123456").await.is(303);
    let session = a.header("set-cookie").to_owned();
    assert!(session.starts_with("zack_session="));
    for tap in [&b, &c] {
        assert_eq!(tap.header("location"), "/");
        assert_eq!(tap.header("set-cookie"), session, "the same session");
    }
    assert_eq!(lab.count(sessions).await, 1);
    assert!(
        lab.get("/", &c.cookie())
            .await
            .is(200)
            .body
            .contains("mara")
    );

    // Another browser with the same code gets nothing, and neither does another code here.
    let other = lab.get("/", "").await.is(200);
    let (theirs, form) = (other.cookie(), other.hidden("csrf"));
    assert_ne!(theirs, pre);
    let refused = send(&theirs, &form, &id, "123456").await.is(401);
    assert!(!refused.header("set-cookie").contains("zack_session="));
    send(&pre, &csrf, &id, "654321").await.is(401);
    // Nor does the JSON interface, which knows no browser.
    let again = json!({ "challenge_id": id, "code": "123456" });
    lab.post_json("/api/auth/verify", again).await.is(401);
    assert_eq!(lab.count(sessions).await, 1);

    // A press that nobody waits for any more still counts, and the next one finds its answer.
    let (pre, csrf, id) = ready().await;
    let mut hold = lab.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM auth_challenges WHERE id=$1 FOR UPDATE")
        .bind(id.parse::<Id>().unwrap())
        .execute(&mut *hold)
        .await
        .unwrap();
    let first = send(&pre, &csrf, &id, "123456");
    let gone = tokio::time::timeout(Duration::from_millis(200), first).await;
    assert!(gone.is_err(), "the first press waits for the row");
    hold.rollback().await.unwrap();
    send(&pre, &csrf, &id, "123456").await.is(303);
    assert_eq!(lab.count(sessions).await, 2);
    // The answer is kept for ten seconds. Then the code is spent for this browser too.
    tokio::time::sleep(Duration::from_secs(11)).await;
    send(&pre, &csrf, &id, "123456").await.is(401);
    assert_eq!(lab.count(sessions).await, 2);
}

#[tokio::test]
async fn refresh_is_single_flight_and_reuse_ends_the_family() {
    let lab = Arc::new(Lab::new().await);
    let (_, cookie) = lab.owner().await;
    let device = Arc::new(lab.connect(&cookie, "Codex", "zack-cli").await);
    let family =
        "SELECT generation FROM token_families f JOIN connections c ON c.id=f.connection_id
        WHERE f.workspace_id=$1 AND c.client_id='zack-cli'";
    let first = device.text("refresh_token").to_owned();

    // A stolen token without the installation key changes nothing.
    lab.refresh(&keypair(), &first).await.is(401);
    let body = form(&[("grant_type", "refresh_token"), ("refresh_token", &first)]);
    let bare = Request::post("/oauth/token").header(header::CONTENT_TYPE, FORM);
    lab.send(bare.body(Body::from(body)).unwrap()).await.is(401);
    assert_eq!(lab.count(family).await, 0);

    let mut race = JoinSet::new();
    for _ in 0..12 {
        let (lab, device, first) = (lab.clone(), device.clone(), first.clone());
        race.spawn(async move { lab.refresh(&device.key, &first).await.is(200).body });
    }
    let bodies: HashSet<String> = race.join_all().await.into_iter().collect();
    assert_eq!(bodies.len(), 1, "every racer gets the same pair");
    assert_eq!(lab.count(family).await, 1);
    let successor: Value = serde_json::from_str(bodies.iter().next().unwrap()).unwrap();
    assert_ne!(successor["refresh_token"], first.as_str());
    // Late, but inside the grace window.
    let late = lab.refresh(&device.key, &first).await.is(200);
    assert!(bodies.contains(&late.body));
    assert_eq!(lab.count(family).await, 1);
    let next = Device {
        key: keypair(),
        tokens: successor.clone(),
    };
    next.read(&lab, "/api/v1/ops").await.is(200);

    // After the window the live token rotates as usual.
    let close = "UPDATE token_families SET grace_until=now()-interval '1 second' WHERE workspace_id=$1 AND grace_until IS NOT NULL";
    sqlx::query(close)
        .bind(lab.ws)
        .execute(&lab.pool)
        .await
        .unwrap();
    let second = successor["refresh_token"].as_str().unwrap();
    let third = lab.refresh(&device.key, second).await.is(200).json();
    assert_eq!(lab.count(family).await, 2);
    sqlx::query(close)
        .bind(lab.ws)
        .execute(&lab.pool)
        .await
        .unwrap();

    // A spent one ends the whole family, its connection and its access tokens.
    let spent = lab.refresh(&device.key, &first).await.is(400);
    assert_eq!(spent.json()["error"], "invalid_grant");
    let live = "SELECT count(*) FROM token_families f JOIN connections c ON c.id=f.connection_id
        WHERE f.workspace_id=$1 AND c.client_id='zack-cli' AND (f.revoked_at IS NULL OR c.revoked_at IS NULL)";
    assert_eq!(lab.count(live).await, 0);
    let newest = Device {
        key: keypair(),
        tokens: third.clone(),
    };
    newest.read(&lab, "/api/v1/ops").await.is(401);
    let dead = lab
        .refresh(&device.key, third["refresh_token"].as_str().unwrap())
        .await;
    assert_eq!(dead.is(400).json()["error"], "invalid_grant");
}

#[tokio::test]
async fn revocation_ends_access_at_once() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let token = device.text("refresh_token");
    let body = form(&[("token", token)]);
    let bare = Request::post("/oauth/revoke").header(header::CONTENT_TYPE, FORM);
    lab.send(bare.body(Body::from(body.clone())).unwrap())
        .await
        .is(401);
    device.read(&lab, "/api/v1/ops").await.is(200);
    lab.proven(&device.key, "POST", "/oauth/revoke", FORM, body, token, &[])
        .await
        .is(200);
    device.read(&lab, "/api/v1/ops").await.is(401);
    lab.refresh(&device.key, token).await.is(400);
    // The browser signs itself out without naming a token.
    lab.submit("/oauth/revoke", &cookie, &[]).await.is(200);
    lab.get("/api/v1/ops", &cookie).await.is(401);
}

#[tokio::test]
async fn proofs_are_fresh_exact_and_single_use() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let path = "/api/v1/ops?limit=1";
    let token = device.text("access_token");
    let send = |target: &'static str, headers: [(&'static str, String); 3]| {
        let mut request = Request::get(target).header(header::AUTHORIZATION, device.bearer());
        for (name, value) in headers {
            request = request.header(name, value);
        }
        lab.send(request.body(Body::empty()).unwrap())
    };
    let headers = prove(&device.key, "GET", path, b"", token);
    send(path, headers.clone()).await.is(200);
    send(path, headers).await.is(401);
    // Bound to the exact target, the method and the installation.
    send(
        "/api/v1/ops?limit=2",
        prove(&device.key, "GET", path, b"", token),
    )
    .await
    .is(401);
    send(path, prove(&device.key, "POST", path, b"", token))
        .await
        .is(401);
    send(path, prove(&keypair(), "GET", path, b"", token))
        .await
        .is(401);
    let mut old = prove(&device.key, "GET", path, b"", token);
    old[0].1 = (Utc::now().timestamp() - 61).to_string();
    let message = proof::message("GET", path, b"", token, &old[0].1, &old[1].1);
    old[2].1 = keys::b64(device.key.sign(message.as_bytes()).as_ref());
    send(path, old).await.is(401);
}

#[tokio::test]
async fn fresh_and_cached_tokens_need_only_one_slot() {
    let lab = Lab::new().await;
    let (owner, _) = lab.owner().await;
    let token = lab.v1_token(owner).await;
    let pool = zack_server::pool::runtime()
        .max_connections(1)
        .connect_with((*lab.core.pool.connect_options()).clone())
        .await
        .unwrap();
    let mut core = Core::new(pool, Some(root()));
    core.dev_mode = true;
    let one = lab.restarted(core, ServerConfig::default());
    for _ in 0..2 {
        one.bare_op(&token, "project.list", &json!({}))
            .await
            .is(200);
    }
}

#[tokio::test]
async fn v1_api_tokens_still_work() {
    let lab = Lab::new().await;
    let (owner, _) = lab.owner().await;
    let agent: Id = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,owner_id) VALUES($1,'old','old','agent',$2) RETURNING id",
    )
    .bind(lab.ws)
    .bind(owner)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    let token = lab.v1_token(agent).await;
    let ask = |token: &str| {
        let request =
            Request::get("/api/v1/ops").header("authorization", format!("Bearer {token}"));
        lab.send(request.body(Body::empty()).unwrap())
    };
    ask(&token).await.is(200);
    let last = if token.ends_with('0') { '1' } else { '0' };
    let near = format!("{}{last}", &token[..token.len() - 1]);
    let odd = format!("{}!", &token[..token.len() - 1]);
    for bad in [&near, &odd, "zk_", "zk_short", "ghp_x"] {
        ask(bad).await.is(401);
    }
    // Every way out closes the door, also for the agents of a removed person.
    for (off, on) in [
        (
            "UPDATE api_tokens SET revoked_at=now() WHERE workspace_id=$1",
            "UPDATE api_tokens SET revoked_at=NULL WHERE workspace_id=$1",
        ),
        (
            "UPDATE actors SET enabled=false WHERE workspace_id=$1 AND kind='agent'",
            "UPDATE actors SET enabled=true WHERE workspace_id=$1",
        ),
        (
            "INSERT INTO removed_logins(workspace_id,email) SELECT $1,verified_email FROM actors WHERE workspace_id=$1 AND role='owner'",
            "DELETE FROM removed_logins WHERE workspace_id=$1",
        ),
    ] {
        for (sql, status) in [(off, 401), (on, 200)] {
            sqlx::query(sql)
                .bind(lab.ws)
                .execute(&lab.pool)
                .await
                .unwrap();
            ask(&token).await.is(status);
        }
    }
}

/// A client learns which connection its own credential stands for, whatever its kind.
#[tokio::test]
async fn whoami_names_the_connection_of_this_very_credential() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let path = "/api/v1/whoami";
    let exact = |actor: Id, connection: &str, via: &str| json!({ "workspace": lab.ws, "actor": actor, "connection": connection, "via": via });

    // An agent and the app of its owner, each with a proof of its own.
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let other = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    assert_ne!(device.text("connection_id"), other.text("connection_id"));
    let signed = async |device: &Device, key: &Ed25519KeyPair| {
        let (bearer, token) = (device.bearer(), device.text("access_token"));
        let extra = [("authorization", bearer.as_str())];
        lab.proven(key, "GET", path, "text/plain", String::new(), token, &extra)
            .await
    };
    for device in [&device, &other] {
        let reply = signed(device, &device.key).await.is(200);
        assert_eq!(reply.header("cache-control"), "no-store");
        assert_eq!(reply.header("content-type"), "application/json");
        assert_eq!(reply.header("x-content-type-options"), "nosniff");
        assert_eq!(
            reply.json(),
            exact(
                device.id("actor_id"),
                device.text("connection_id"),
                "bearer"
            )
        );
    }
    // The key of another installation, or of nobody, proves nothing.
    for key in [&other.key, &keypair()] {
        let refused = signed(&device, key).await.is(401);
        assert_eq!(refused.json()["error"]["code"], "unauthenticated");
        assert!(refused.header("www-authenticate").starts_with("Bearer"));
    }

    // Two old tokens of the same person, asked in turns.
    let ask = async |token: &str| {
        let request = Request::get(path).header(header::AUTHORIZATION, format!("Bearer {token}"));
        lab.send(request.body(Body::empty()).unwrap()).await
    };
    let tokens = [lab.v1_token(owner).await, lab.v1_token(owner).await];
    let mut own = Vec::new();
    for token in &tokens {
        let id: Id = sqlx::query_scalar("SELECT id FROM api_tokens WHERE token_hash=$1")
            .bind(hex::encode(keys::sha256(token.as_bytes())))
            .fetch_one(&lab.pool)
            .await
            .unwrap();
        own.push(id.to_string());
    }
    assert_ne!(own[0], own[1]);
    for _ in 0..2 {
        for (token, id) in tokens.iter().zip(&own) {
            assert_eq!(
                ask(token).await.is(200).json(),
                exact(owner, id, "api_token")
            );
        }
    }
    let live = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='zack-v1-token' AND revoked_at IS NULL";
    assert_eq!(lab.count(live).await, 2, "both are live at the same time");

    // The browser session has a connection of its own as well.
    let page = lab.get(path, &cookie).await.is(200).json();
    let session = page["connection"].as_str().unwrap();
    assert_eq!(page, exact(owner, session, "cookie"));
    for taken in [
        device.text("connection_id"),
        other.text("connection_id"),
        &own[0],
        &own[1],
    ] {
        assert_ne!(session, taken);
    }

    // Nothing, nonsense, and what was revoked. The other token keeps its answer.
    let bare = lab.send(Request::get(path).body(Body::empty()).unwrap());
    let refused = bare.await.is(401);
    assert_eq!(refused.json()["error"]["code"], "unauthenticated");
    assert_eq!(refused.header("cache-control"), "no-store");
    ask("zk_short").await.is(401);
    ask("zack_at_nonsense").await.is(401);
    sqlx::query("UPDATE api_tokens SET revoked_at=now() WHERE workspace_id=$1 AND id=$2::uuid")
        .bind(lab.ws)
        .bind(&own[0])
        .execute(&lab.pool)
        .await
        .unwrap();
    ask(&tokens[0]).await.is(401);
    assert_eq!(
        ask(&tokens[1]).await.is(200).json(),
        exact(owner, &own[1], "api_token")
    );
    let token = device.text("refresh_token");
    let body = form(&[("token", token)]);
    lab.proven(&device.key, "POST", "/oauth/revoke", FORM, body, token, &[])
        .await
        .is(200);
    signed(&device, &device.key).await.is(401);
    signed(&other, &other.key).await.is(200);
}

/// Everything that changes a sign-in takes the workspace first and only then the
/// family. Waiting for the workspace while holding a family could deadlock.
#[tokio::test]
async fn sign_ins_wait_without_holding_a_family() {
    let lab = Arc::new(Lab::new().await);
    let (_, cookie) = lab.owner().await;
    for step in ["refresh", "redeem", "revoke", "sign out"] {
        let device = lab.connect(&cookie, step, "zack-cli").await;
        let asked = lab.request_device(&device.key, step, "zack-cli").await;
        let path = link(&asked);
        let csrf = lab.get(&path, &cookie).await.is(200).hidden("csrf");
        let user = asked["user_code"].as_str().unwrap();
        let press = [("csrf", &*csrf), ("action", "approve"), ("code", user)];
        lab.submit(&path, &cookie, &press).await.is(303);
        let mut held = lab.pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
            .bind(lab.ws)
            .execute(&mut *held)
            .await
            .unwrap();
        let work = tokio::spawn({
            let (lab, cookie) = (lab.clone(), cookie.clone());
            async move {
                let token = device.text("refresh_token");
                match step {
                    "refresh" => lab.refresh(&device.key, token).await,
                    "redeem" => {
                        let code = asked["device_code"].as_str().unwrap();
                        lab.poll(&device.key, "zack-cli", code, VERIFIER).await
                    }
                    "revoke" => {
                        let body = form(&[("token", token)]);
                        lab.proven(&device.key, "POST", "/oauth/revoke", FORM, body, token, &[])
                            .await
                    }
                    _ => lab.submit("/oauth/revoke", &cookie, &[]).await,
                }
            }
        });
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!work.is_finished(), "{step} did not wait");
        sqlx::query("SELECT id FROM token_families WHERE workspace_id=$1 FOR UPDATE NOWAIT")
            .bind(lab.ws)
            .execute(&mut *held)
            .await
            .unwrap_or_else(|e| panic!("{step} holds a family: {e}"));
        held.commit().await.unwrap();
        work.await.unwrap().is(200);
    }
}

#[tokio::test]
async fn a_pinned_server_connects_its_own_workspace_only() {
    let lab = Lab::new().await;
    let other = Id::new_v4();
    sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
        .bind(other)
        .bind(format!("w1d-{other}"))
        .execute(&lab.pool)
        .await
        .unwrap();
    let key = keys::b64(keypair().public_key().as_ref());
    let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
    for (workspace, status) in [(lab.ws, 200), (other, 400), (Id::new_v4(), 400)] {
        let body = form(&[
            ("client_id", "zack-cli"),
            ("label", "Codex"),
            ("proof_public_key", &key),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("workspace", &workspace.to_string()),
        ]);
        let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
        let reply = lab.send(request.body(Body::from(body)).unwrap()).await;
        let reply = reply.is(status);
        if status == 400 {
            assert_eq!(reply.json()["error"], "invalid_request");
        }
    }
    let started: i64 =
        sqlx::query_scalar("SELECT count(*) FROM auth_challenges WHERE workspace_id=$1")
            .bind(other)
            .fetch_one(&lab.pool)
            .await
            .unwrap();
    assert_eq!(started, 0);
}

// REST, sync and live hints

#[tokio::test]
async fn queued_writes_check_the_restore_counter_but_committed_retries_still_replay() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Desktop", "zack-app").await;
    let original = lab
        .count("SELECT restores FROM workspaces WHERE id=$1")
        .await
        .to_string();
    let issue = Id::new_v4();
    let create = json!({"id":issue,"mode":"commit","fields":{"title":"Restored"}});
    device
        .op(&lab, "issue.create", create, "create-before-restore")
        .await
        .is(200);
    let send = async |key: &str, counters: &[&str], expected: &str| {
        let bearer = device.bearer();
        let mut headers = vec![("authorization", bearer.as_str()), ("idempotency-key", key)];
        headers.extend(counters.iter().map(|counter| ("if-zack-restore", *counter)));
        lab.proven(
            &device.key,
            "POST",
            "/api/v1/op/issue.update",
            "application/json",
            json!({"id":issue,"expected":expected,"patch":{"title":key}}).to_string(),
            device.text("access_token"),
            &headers,
        )
        .await
    };
    // A colleague narrows visibility while this client's edit is offline.
    // The cursor expires, but the edit to an unrelated issue must still land.
    let (_, email) = lab.human("other", "member").await;
    let other = lab.sign_in(&email).await;
    let other = lab.connect(&other, "Other", "zack-app").await;
    let theirs = Id::new_v4();
    other
        .op(
            &lab,
            "issue.create",
            json!({"id":theirs,"mode":"commit","fields":{"title":"Private soon"}}),
            "another-issue-00001",
        )
        .await
        .is(200);
    let access = lab
        .count("SELECT access_epoch FROM workspaces WHERE id=$1")
        .await;
    other
        .op(
            &lab,
            "issue.update",
            json!({"id":theirs,"expected":"1","patch":{"scope":"private"}}),
            "make-private-00001",
        )
        .await
        .is(200);
    assert!(
        lab.count("SELECT access_epoch FROM workspaces WHERE id=$1")
            .await
            > access
    );
    let first = send("original-write-0001", &[&original], "1")
        .await
        .is(200)
        .json();
    lab.exec("UPDATE workspaces SET access_epoch=access_epoch+1, restores=restores+1 WHERE id=$1")
        .await;
    assert_eq!(
        send("original-write-0001", &[&original], "1")
            .await
            .is(200)
            .json(),
        first
    );
    let pending = "queued-write-000002";
    send(pending, &["bad"], "2").await.is(400);
    send(pending, &[&original, &original], "2").await.is(400);
    let stale = send(pending, &[&original], "2").await.is(410).json();
    assert_eq!(stale["error"]["code"], "cursor_expired");
    assert_eq!(
        lab.count("SELECT rev FROM issues WHERE workspace_id=$1 AND title='original-write-0001'")
            .await,
        2
    );
    // Installed clients that supply no precondition retain the old behavior.
    send(pending, &[], "2").await.is(200);
}

/// Count SQLx executions in this request future, independent of other
/// workspaces, pool maintenance and machine speed. Never record query text.
async fn within_budget<T>(name: &str, max: usize, request: impl Future<Output = T>) -> T {
    use std::{cell::Cell, sync::Once};
    use tracing_subscriber::{
        Layer, Registry,
        filter::Targets,
        layer::{Context, SubscriberExt},
        util::SubscriberInitExt,
    };

    tokio::task_local! { static QUERIES: Cell<usize>; }
    struct Count;
    impl Layer<Registry> for Count {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, Registry>) {
            if event.metadata().target() == "sqlx::query" {
                let _ = QUERIES.try_with(|n| n.set(n.get() + 1));
            }
        }
    }

    // SQLx checks both the log facade and tracing before emitting a
    // statement event. Register once and scope only the count to this task.
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        Registry::default()
            .with(Count)
            .with(Targets::new().with_target("sqlx::query", tracing::Level::DEBUG))
            .init();
    });
    let (response, used) = QUERIES
        .scope(Cell::new(0), async {
            (request.await, QUERIES.with(Cell::get))
        })
        .await;
    eprintln!("{name} executed {used} statements (budget {max})");
    assert!(
        (1..=max).contains(&used),
        "{name} executed {used} statements (budget {max})"
    );
    response
}

#[tokio::test]
async fn database_round_trips_stay_within_operation_budgets() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let app = lab.connect(&cookie, "Desktop", "zack-app").await;
    let id = Id::new_v4();
    within_budget(
        "issue.create",
        60,
        app.op(
            &lab,
            "issue.create",
            json!({"id":id,"mode":"commit","fields":{"title":"First"}}),
            "create-for-budget-01",
        ),
    )
    .await
    .is(200);
    within_budget(
        "issue.comment",
        48,
        app.op(
            &lab,
            "issue.comment",
            json!({"id":Id::new_v4(),"issue":id,"body":"Count this"}),
            "comment-for-budget-01",
        ),
    )
    .await
    .is(200);
    // A real, offloaded MCP page catches an authorization lookup per item.
    sqlx::query("INSERT INTO issues(workspace_id,id,number,title,body,creator_id)
        SELECT $1,gen_random_uuid(),n,'Issue '||n,repeat('body ',100),$2 FROM generate_series(2,60) n")
        .bind(lab.ws).bind(owner).execute(&lab.pool).await.unwrap();
    let list = within_budget(
        "issue.list",
        18,
        app.op(
            &lab,
            "issue.list",
            json!({"limit":50}),
            "read-for-budget-01",
        ),
    )
    .await
    .is(200)
    .json();
    assert_eq!(list["data"]["items"].as_array().unwrap().len(), 50);
    let args = json!({"op":"issue.list","input":{"limit":50}});
    let (result, error) = within_budget(
        "MCP issue.list",
        20,
        app.tool(&lab, "/mcp", "zack_read", args),
    )
    .await;
    assert!(!error && result["file"].is_string(), "{result}");
    within_budget(
        "event.list",
        20,
        app.op(&lab, "event.list", json!({}), "events-for-budget-01"),
    )
    .await
    .is(200);
    within_budget(
        "search",
        20,
        app.op(
            &lab,
            "search",
            json!({"query":"First"}),
            "search-for-budget-01",
        ),
    )
    .await
    .is(200);
}

#[tokio::test]
async fn rest_operations_answer_with_exact_codes() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let id = Id::new_v4();
    let label = json!({ "id": id, "expected": "0", "name": "Bug", "color": "#6B84A8" });
    let key = "rest-label-000001";
    let first = device
        .op(&lab, "label.save", label.clone(), key)
        .await
        .is(200);
    assert_eq!(first.header("cache-control"), "no-store");
    let first = first.json();
    assert_eq!(first["data"]["name"], "Bug");
    assert!(first["event_id"].is_string() && first["seq"].is_string());
    let again = device
        .op(&lab, "label.save", label.clone(), key)
        .await
        .is(200);
    assert_eq!(first, again.json());

    let mut changed = label.clone();
    changed["name"] = "Idea".into();
    let clash = device
        .op(&lab, "label.save", changed.clone(), key)
        .await
        .is(409)
        .json();
    assert_eq!(clash["error"]["code"], "idempotency_conflict");
    let stale = device
        .op(&lab, "label.save", changed.clone(), "rest-label-000002")
        .await;
    let stale = stale.is(409).json();
    assert_eq!(stale["error"]["code"], "stale_revision");
    assert_eq!(stale["error"]["current_rev"], first["data"]["rev"]);
    for (name, input, key) in [
        ("issue.destroy", json!({}), "rest-label-000003"),
        ("label.save", json!({ "surprise": 1 }), "rest-label-000004"),
        ("label.save", changed, "short"),
    ] {
        let bad = device.op(&lab, name, input, key).await.is(400).json();
        assert_eq!(bad["error"]["code"], "invalid_input");
        assert!(!bad["error"]["next_step"].as_str().unwrap().is_empty());
    }
    // A value never comes back in an error.
    let private = json!({ "ref": "pay/KEY", "expected": "0", "value": CANARY, "extra": 1 });
    let refused = device
        .op(&lab, "key.set", private, "rest-label-000005")
        .await;
    assert!(refused.status.is_client_error() && !refused.body.contains(CANARY));

    let page = device
        .read(&lab, "/api/v1/ops?limit=2")
        .await
        .is(200)
        .json();
    assert_eq!(page["data"]["items"].as_array().unwrap().len(), 2);
    let cursor = page["data"]["cursor"].as_str().unwrap();
    let next = format!("/api/v1/ops?limit=2&cursor={cursor}");
    let next = device.read(&lab, &next).await.is(200).json();
    assert_ne!(page["data"]["items"], next["data"]["items"]);
    let other = format!("/api/v1/ops?kind=read&cursor={cursor}");
    device.read(&lab, &other).await.is(410);
    device.read(&lab, "/nowhere").await.is(404);
}

/// The agent's record in a sync reply, snapshot or delta. The last one wins.
fn record(reply: &Value, id: &str) -> Option<Value> {
    match reply {
        Value::Object(fields) if reply["kind"] == "actor" && reply["id"] == id => {
            fields.get("data").cloned()
        }
        Value::Object(fields) => fields.values().rev().find_map(|v| record(v, id)),
        Value::Array(items) => items.iter().rev().find_map(|v| record(v, id)),
        _ => None,
    }
}

/// One machine, one agent, two programs: its record names the one last at work, for its logo. A
/// person gets none, and only agents carry a logo on the server pages.
#[tokio::test]
async fn the_agent_carries_the_program_it_was_last_at_work_in() {
    let lab = Lab::new().await;
    let (mara, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "build-01", "zack-cli").await;
    let agent = device.text("actor_id").to_owned();
    let beat = async |who: &Device, session: Id, state: &str, client: Option<&str>| {
        let mut input = json!({"session_id":session,"state":state,"listener":true});
        if let Some(client) = client {
            input["client"] = json!(client);
        }
        let key = format!("beat-{}", Id::new_v4());
        who.op(&lab, "session.beat", input, &key).await.status
    };
    let sync = async |since: &str| {
        let path = format!("/api/v1/sync?since={since}&limit=500");
        device.read(&lab, &path).await.is(200).json()
    };
    let now = async |id: &str| record(&sync("0").await, id).unwrap()["client"].clone();
    let (codex, claude) = (Id::new_v4(), Id::new_v4());

    // A released program sends none.
    assert_eq!(beat(&device, codex, "idle", None).await, 200);
    assert_eq!(now(&agent).await, Value::Null);
    let first = sync("0").await;
    let epoch = first["epoch"].as_str().unwrap();
    let since = format!("{}&epoch={epoch}", first["high_water"].as_str().unwrap());
    assert_eq!(beat(&device, codex, "working", Some("codex")).await, 200);
    // A replica that is already there learns it too.
    assert_eq!(
        record(&sync(&since).await, &agent).unwrap()["client"],
        "codex"
    );
    assert_eq!(beat(&device, claude, "working", Some("claude")).await, 200);
    // Neither an unchanged heartbeat of the other window nor its end is a use of it.
    assert_eq!(beat(&device, codex, "working", Some("codex")).await, 200);
    assert_eq!(beat(&device, codex, "idle", Some("codex")).await, 200);
    assert_eq!(now(&agent).await, "claude");
    assert_eq!(beat(&device, codex, "working", Some("codex")).await, 200);
    assert_eq!(now(&agent).await, "codex");
    // Only the three programs can be named, so nothing from outside is kept.
    for bad in ["newtool", "<script>", &"x".repeat(400)] {
        assert_eq!(beat(&device, claude, "working", Some(bad)).await, 400);
    }
    let app = lab.connect(&cookie, "laptop", "zack-app").await;
    assert_eq!(
        beat(&app, Id::new_v4(), "working", Some("codex")).await,
        200
    );
    assert_eq!(now(&mara.to_string()).await, Value::Null);

    // The pages draw it, though the agent's name says nothing. A person called like a tool gets
    // no logo.
    let id = Id::new_v4();
    let ask = json!({"id":id,"to":mara,"question":"Ship it?",
        "deadline":Utc::now() + TimeDelta::minutes(60)});
    device
        .op(&lab, "request.ask", ask, "tool-ask-00000001")
        .await
        .is(200);
    let mark = "<i class=\"mk mk-codex\" aria-hidden=\"true\"></i>";
    let card = lab.get(&format!("/approve/{id}"), &cookie).await.is(200);
    assert!(card.body.contains(&format!("<b>{mark}build-01</b>")));
    let home = lab.get("/", &cookie).await.is(200);
    assert!(home.body.contains(&format!("{mark}From build-01")));
    let agents = lab.get("/agents", &cookie).await.is(200);
    assert!(agents.body.contains(&format!("<b>{mark}build-01</b>")));
    sqlx::query("UPDATE actors SET kind='human',owner_id=NULL WHERE id=$1")
        .bind(agent.parse::<Id>().unwrap())
        .execute(&lab.pool)
        .await
        .unwrap();
    let card = lab.get(&format!("/approve/{id}"), &cookie).await.is(200);
    assert!(card.body.contains("<b>build-01</b>"));
    let drawing = lab.get("/marks/codex.svg", "").await.is(200);
    assert_eq!(drawing.header("content-type"), "image/svg+xml");
    // A page with a logo names the sheet that knows the drawings, any other page does without.
    let sheet = agents.body.split_once("href=\"/marks.css").unwrap().1;
    let sheet = format!("/marks.css{}", sheet.split('"').next().unwrap());
    let sheet = lab.get(&sheet, "").await.is(200);
    assert!(sheet.header("content-type").starts_with("text/css"));
    assert!(sheet.body.contains(".mk-codex{--mk:url(/marks/codex.svg)}"));
}

/// The released app and command name nothing in the header. They stop at a field they do not know.
#[tokio::test]
async fn an_older_program_gets_and_saves_only_what_it_knows() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let (view, who) = (Id::new_v4(), device.text("actor_id"));
    let firm = Id::new_v4();
    let new = json!({"id": firm, "expected": "0", "name": "Flowers"});
    let new = device.op(&lab, "company.save", new, "older-firm-0000001");
    new.await.is(200);
    let mut input = json!({"id": view, "expected": "0", "name": "Mine", "layout": "list",
        "visibility": "workspace", "filter": {"assignees": [who], "due": "week", "ready": true,
            "customer": true, "customers": [firm]},
        "display": {"sort": "manual", "group": "customer"}, "icon": "bolt"});
    let made = device.op(&lab, "view.save", input.clone(), "older-view-0000001");
    assert_eq!(made.await.is(200).json()["data"]["icon"], "bolt");

    // It saves what it can show, which is less than there is.
    input["expected"] = json!("1");
    input["name"] = json!("Renamed");
    input["filter"] = json!({"status": ["todo"]});
    for field in ["icon", "display"] {
        input.as_object_mut().unwrap().remove(field);
    }
    let path = "/api/v1/op/view.save";
    let (bearer, body) = (device.bearer(), input.to_string());
    let extra = [
        ("authorization", bearer.as_str()),
        ("idempotency-key", "older-view-0000002"),
    ];
    // Sent twice, as after an answer that was lost.
    for _ in 0..2 {
        let token = device.text("access_token");
        let kind = "application/json";
        let sent = lab.proven(&device.key, "POST", path, kind, body.clone(), token, &extra);
        let sent = sent.await.is(200);
        assert_eq!(sent.header(zack_proto::KNOWS), zack_proto::knows());
        let saved = sent.json()["data"].take();
        assert_eq!(saved["filter"], json!({"status": ["todo"]}), "{saved}");
        assert!(saved.get("icon").is_none() && saved.get("display").is_none());
    }
    let sync = "/api/v1/sync?since=0&limit=500";
    let row = |page: Value| {
        let mut rows = page["objects"].as_array().unwrap().iter();
        let row = rows.find(|r| r["id"] == json!(view));
        row.expect("the view")["data"].clone()
    };
    let old = device.read_knowing(&lab, sync, "").await.is(200).json();
    let old = row(old);
    assert_eq!(old["filter"], json!({"status": ["todo"]}));
    assert!(old.get("icon").is_none() && old.get("display").is_none());
    // Naming the newest addition alone does not include the fields of key-call.
    let partial = device.read_knowing(&lab, sync, zack_proto::NEWEST).await;
    assert!(row(partial.is(200).json())["filter"].get("ready").is_none());
    let new = row(device.read(&lab, sync).await.is(200).json());
    assert_eq!(
        new["filter"],
        json!({"status": ["todo"], "assignees": [who], "due": "week", "ready": true,
            "customer": true, "customers": [firm]})
    );
    assert_eq!(
        (&new["name"], &new["icon"]),
        (&json!("Renamed"), &json!("bolt"))
    );
    assert_eq!(
        new["display"],
        json!({"sort": "manual", "group": "customer"})
    );
}

#[tokio::test]
async fn sync_serves_a_snapshot_then_deltas() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let snapshot = device
        .read(&lab, "/api/v1/sync?since=0&limit=500")
        .await
        .is(200);
    assert_eq!(snapshot.header("cache-control"), "no-store");
    assert!(!snapshot.body.contains("example.test/secret"));
    let snapshot = snapshot.json();
    assert_eq!(snapshot["mode"], "snapshot");
    let agent = device.text("actor_id");
    assert!(snapshot.to_string().contains(agent));
    let (epoch, through) = (
        snapshot["epoch"].as_str().unwrap(),
        snapshot["high_water"].as_str().unwrap(),
    );
    let label = json!({ "id": Id::new_v4(), "expected": "0", "name": "Bug", "color": "#6B84A8" });
    device
        .op(&lab, "label.save", label.clone(), "sync-label-000001")
        .await
        .is(200);
    // A new connection replicates its agent as well.
    let second = lab.connect(&cookie, "Claude", "zack-cli").await;
    let path = format!("/api/v1/sync?since={through}&epoch={epoch}");
    let delta = device.read(&lab, &path).await.is(200).json();
    assert_eq!(delta["mode"], "delta");
    let text = delta.to_string();
    assert!(text.contains(label["id"].as_str().unwrap()), "{text}");
    assert!(text.contains(second.text("actor_id")), "{text}");
    let stale = format!("/api/v1/sync?since={through}&epoch=999");
    let stale = device.read(&lab, &stale).await.is(410).json();
    assert_eq!(stale["error"]["code"], "cursor_expired");
    // The restored sequence can catch up to a client's old position. Exercise
    // the operator's epoch step against a copy isolated from concurrent labs.
    let mut tx = lab.pool.begin().await.unwrap();
    sqlx::query("CREATE TEMP TABLE restored ON COMMIT DROP AS SELECT id,access_epoch FROM workspaces WHERE id=$1")
        .bind(lab.ws).execute(&mut *tx).await.unwrap();
    let reset = include_str!("../../../scripts/restore-epoch.sql")
        .replace("public.workspaces", "pg_temp.restored");
    sqlx::raw_sql(&reset).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE workspaces w SET access_epoch=r.access_epoch FROM pg_temp.restored r WHERE w.id=r.id")
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let expired = device.read(&lab, &path).await.is(410).json();
    assert_eq!(expired["error"]["code"], "cursor_expired");
    let fresh = device.read(&lab, "/api/v1/sync").await.is(200).json();
    assert_ne!(fresh["epoch"], epoch);
    assert_eq!(fresh["mode"], "snapshot");
    assert!(fresh.to_string().contains(label["id"].as_str().unwrap()));
    device.read(&lab, "/api/v1/sync?surprise=1").await.is(400);
    lab.get("/api/v1/sync", "").await.is(401);
}

#[tokio::test]
async fn streams_end_when_the_server_stops() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let (stop, stopping) = tokio::sync::watch::channel(false);
    let config = ServerConfig {
        workspace: Some(lab.ws),
        stopping: Some(stopping),
        ..ServerConfig::default()
    };
    let request = Request::get("/api/v1/stream")
        .header(header::COOKIE, &cookie)
        .header(header::ACCEPT, "text/event-stream");
    let mut body = build_router_with(lab.core.clone(), config)
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .into_body();
    assert!(frame(&mut body).await.starts_with("event: change"));
    stop.send(true).unwrap();
    let rest = tokio::time::timeout(Duration::from_secs(2), to_bytes(body, 1000)).await;
    assert_eq!(
        &rest.expect("a closed stream").unwrap()[..],
        b": closed\n\n"
    );
}

async fn frame(body: &mut Body) -> String {
    let next = std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx));
    let frame = tokio::time::timeout(Duration::from_secs(5), next)
        .await
        .expect("a live event")
        .unwrap()
        .unwrap();
    String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
}
#[tokio::test]
async fn sse_reports_the_head_and_every_change() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let head = lab
        .count("SELECT sync_seq FROM workspaces WHERE id=$1")
        .await;
    let open = |last: Option<i64>| {
        let mut request = Request::get("/api/v1/stream")
            .header(header::AUTHORIZATION, device.bearer())
            .header(header::ACCEPT, "text/event-stream");
        if let Some(last) = last {
            request = request.header("last-event-id", last.to_string());
        }
        lab.router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
    };
    let event = |seq: i64| {
        format!("event: change\nid: {seq}\ndata: {{\"through\":\"{seq}\",\"epoch\":\"1\"}}\n\n")
    };
    let reply = open(None).await.unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()["content-type"], "text/event-stream");
    let mut body = reply.into_body();
    assert_eq!(frame(&mut body).await, event(head));
    // A listener that is up to date hears only what comes next.
    let mut current = open(Some(head)).await.unwrap().into_body();
    let label = json!({ "id": Id::new_v4(), "expected": "0", "name": "Bug", "color": "#6B84A8" });
    device
        .op(&lab, "label.save", label, "sse-label-0000001")
        .await
        .is(200);
    assert_eq!(frame(&mut body).await, event(head + 1));
    assert_eq!(frame(&mut current).await, event(head + 1));
}

/// The end of a v1 token, by hand or by 30 idle days, closes what it had opened.
#[tokio::test]
async fn a_v1_stream_ends_with_its_token() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    for (n, end) in [
        "UPDATE api_tokens SET revoked_at=now() WHERE workspace_id=$1",
        "UPDATE api_tokens SET app_session=true,last_used_at=now()-interval '31 days' WHERE workspace_id=$1",
    ]
    .into_iter()
    .enumerate()
    {
        let token = lab.v1_token(owner).await;
        let request = Request::get("/api/v1/stream")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "text/event-stream");
        let reply = lab
            .router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        let mut body = reply.into_body();
        assert!(frame(&mut body).await.starts_with("event: change"));
        let change = |name: String| {
            let label =
                json!({ "id": Id::new_v4(), "expected": "0", "name": name, "color": "#6B84A8" });
            let key = format!("v1-stream-{name}");
            let (device, lab) = (&device, &lab);
            async move { device.op(lab, "label.save", label, &key).await.is(200) }
        };
        change(format!("before-{n}-0001")).await;
        assert!(frame(&mut body).await.starts_with("event: change"));
        lab.exec(end).await;
        change(format!("after-{n}-00001")).await;
        assert_eq!(frame(&mut body).await, ": closed\n\n");
    }
}

#[tokio::test]
async fn websocket_carries_the_same_hints() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Codex", "zack-cli").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(axum::serve(listener, lab.router.clone()).into_future());
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    let hello = format!(
        "GET /api/v1/stream HTTP/1.1\r\nHost: {address}\r\nAuthorization: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        device.bearer()
    );
    socket.write_all(hello.as_bytes()).await.unwrap();
    let mut seen = Vec::new();
    let until = |seen: &[u8], text: &str| String::from_utf8_lossy(seen).contains(text);
    let head = lab
        .count("SELECT sync_seq FROM workspaces WHERE id=$1")
        .await;
    let mut changed = false;
    let work = async {
        loop {
            let mut chunk = [0; 1024];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "closed: {}", String::from_utf8_lossy(&seen));
            seen.extend_from_slice(&chunk[..n]);
            if !changed && until(&seen, &format!("\"through\":\"{head}\"")) {
                changed = true;
                let label = json!({ "id": Id::new_v4(), "expected": "0", "name": "Bug", "color": "#6B84A8" });
                device
                    .op(&lab, "label.save", label, "ws-label-00000001")
                    .await
                    .is(200);
            }
            if until(&seen, &format!("\"through\":\"{}\"", head + 1)) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .expect("live frames");
    assert!(String::from_utf8_lossy(&seen).starts_with("HTTP/1.1 101"));
    server.abort();
}

// Pages

#[tokio::test]
async fn every_page_is_small_and_scriptless() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let hostile = "<script>alert(1)</script>\"'&";
    let asked = lab.request_device(&keypair(), hostile, "zack-cli").await;
    let path = link(&asked);
    let page = lab.get(&path, "").await.is(200);
    check_page("connect, signed out", &page);
    let page = lab.get(&path, &cookie).await.is(200);
    assert!(page.body.contains("&lt;script&gt;"));
    check_page("connect, signed in", &page);
    check_page(
        "connect, unknown",
        &lab.get("/connect/ZZZZ-0000", "").await.is(404),
    );
    let missing = format!("/approve/{}", Id::new_v4());
    let page = lab.get(&missing, "").await.is(200);
    check_page("approve, signed out", &page);
    assert!(page.body.contains("Sign in to decide"));
    check_page(
        "approve, unknown",
        &lab.get(&missing, &cookie).await.is(404),
    );
    let page = lab.get("/download", "").await.is(200);
    assert!(!page.body.contains("<pre>"), "every command looks the same");
    check_page("download", &page);
    let setup = lab.get("/setup.md", "").await.is(200);
    assert!(setup.header("content-type").starts_with("text/markdown"));
    assert!(setup.body.contains("zack connect --url"));
    assert!(setup.body.contains("Idempotency-Key"));
    check_page("setup.md", &setup);
    let script = lab.get("/install.sh", "").await.is(200);
    let short = lab.get("/install", "").await.is(200);
    assert_eq!(short.body, script.body);
    assert_eq!(short.header("content-type"), script.header("content-type"));
    assert!(script.body.starts_with("#!/bin/sh\n"));
    assert!(!script.body.contains('@') || !script.body.contains("@BASE@"));
    check_page("install.sh", &script);
    let script = lab.get("/install.ps1", "").await.is(200);
    assert!(script.header("content-type").starts_with("text/plain"));
    // Windows PowerShell 5.1 guesses the encoding of anything else.
    assert!(script.body.is_ascii() && !script.body.contains("@BASE@"));
    check_page("install.ps1", &script);
}

// The front page

impl Lab {
    /// Runs a statement that takes the workspace as $1 and one more value.
    async fn exec_with(&self, sql: &str, id: Id) {
        sqlx::query(sql)
            .bind(self.ws)
            .bind(id)
            .execute(&self.pool)
            .await
            .unwrap();
    }
    async fn put_issue(&self, creator: Id, number: i64, title: &str, scope: &str) -> Id {
        sqlx::query_scalar(
            "INSERT INTO issues(workspace_id,number,title,body,creator_id,status,scope)
             VALUES($1,$2,$3,$4,$5,'todo',$6) RETURNING id",
        )
        .bind(self.ws)
        .bind(number)
        .bind(title)
        .bind(format!("Body of {title}"))
        .bind(creator)
        .bind(scope)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn put_page(&self, owner: Id, slug: &str, title: &str, scope: &str, text: &str) -> Id {
        sqlx::query_scalar(
            "INSERT INTO pages(workspace_id,slug,owner_id,author_id,scope,purpose,title,markdown)
             VALUES($1,$2,$3,$3,$4,'knowledge',$5,$6) RETURNING id",
        )
        .bind(self.ws)
        .bind(slug)
        .bind(owner)
        .bind(scope)
        .bind(title)
        .bind(text)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn put_fact(&self, page: Id, author: Id, text: &str, source: &str) -> Id {
        sqlx::query_scalar(
            "INSERT INTO memory_facts(workspace_id,page_id,author_id,text,kind,source_ref,valid_from)
             VALUES($1,$2,$3,$4,'decision',$5,now()-interval '1 day') RETURNING id",
        )
        .bind(self.ws)
        .bind(page)
        .bind(author)
        .bind(text)
        .bind(source)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn put_comment(&self, issue: Id, author: Id, text: &str) {
        sqlx::query(
            "INSERT INTO comments(workspace_id,issue_id,author_id,body) VALUES($1,$2,$3,$4)",
        )
        .bind(self.ws)
        .bind(issue)
        .bind(author)
        .bind(text)
        .execute(&self.pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn people_sign_in_and_out_on_the_front_page() {
    let lab = Lab::new().await;
    let (mara, email) = lab.human("mara", "owner").await;
    let page = lab.get("/", "").await.is(200);
    check_page("home, signed out", &page);
    assert!(page.header("content-type").starts_with("text/html"));
    for text in [
        "Sign in to Zack",
        "name=\"email\"",
        "Send sign-in code",
        "href=\"/download\"",
        "rel=\"icon\"",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    let policy = page.header("content-security-policy");
    assert!(policy.contains("; img-src 'self'; form-action 'self';"));
    check_page("login, signed out", &lab.get("/login", "").await.is(200));

    let pre = page.cookie();
    let csrf = page.hidden("csrf");
    let mail = [
        ("csrf", csrf.as_str()),
        ("action", "email"),
        ("email", &email),
    ];
    lab.submit("/", "", &mail).await.is(403);
    let page = lab.submit("/", &pre, &mail).await.is(200);
    check_page("home, code entry", &page);
    assert!(page.body.contains("one-time-code") && page.body.contains("Send a new code"));
    // Another code needs nothing but the button.
    let again = [
        ("csrf", page.hidden("csrf")),
        ("email", page.hidden("email")),
        ("otp", String::new()),
        ("action", "email".into()),
    ];
    let again: Vec<_> = again.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let page = lab.submit("/", &pre, &again).await.is(200);
    // The mailed code is replaced by a known one.
    let challenge = page.hidden("challenge");
    let id: Id = challenge.parse().unwrap();
    let ring = keys::KeyRing::new(Some(&root()));
    sqlx::query("UPDATE auth_challenges SET verifier_digest=$2 WHERE id=$1")
        .bind(id)
        .bind(ring.mac("otp", &[id.as_bytes(), b"123456"]).as_slice())
        .execute(&lab.pool)
        .await
        .unwrap();
    let csrf = page.hidden("csrf");
    let code = |otp: &'static str| {
        [
            ("csrf", csrf.clone()),
            ("action", "verify".into()),
            ("challenge", challenge.clone()),
            ("email", email.clone()),
            ("otp", otp.into()),
        ]
    };
    let send = async |fields: [(&str, String); 5]| {
        let fields: Vec<_> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        lab.submit("/", &pre, &fields).await
    };
    let wrong = send(code("000000")).await.is(401);
    check_page("home, wrong code", &wrong);
    assert_eq!(wrong.hidden("email"), email);
    let done = send(code("123456")).await.is(303);
    assert_eq!(done.header("location"), "/");
    let session = done.header("set-cookie");
    assert!(session.starts_with("zack_session=") && session.contains("HttpOnly"));
    let cookie = done.cookie();

    let page = lab.get("/", &cookie).await.is(200);
    check_page("home, empty", &page);
    for text in [
        "Signed in as <b>mara</b>",
        "All clear. Nothing waiting on you.",
        "action=\"/logout\"",
        "href=\"/download\"",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    assert!(!page.body.contains("name=\"email\""));

    // Only the own page of this very browser signs it out.
    let csrf = page.hidden("csrf");
    lab.submit("/logout", &cookie, &[("csrf", "AAAA")])
        .await
        .is(403);
    let foreign = Request::post("/logout")
        .header(header::CONTENT_TYPE, FORM)
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, "https://evil.example")
        .body(Body::from(form(&[("csrf", &csrf)])))
        .unwrap();
    lab.send(foreign).await.is(403);
    let live = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND revoked_at IS NULL";
    assert_eq!(lab.count(live).await, 1);
    let gone = lab
        .submit("/logout", &cookie, &[("csrf", &csrf)])
        .await
        .is(303);
    assert_eq!(gone.header("location"), "/");
    let cleared = gone.header("set-cookie");
    assert!(cleared.starts_with("zack_session=;") && cleared.contains("Max-Age=0"));
    assert_eq!(lab.count(live).await, 0);
    let page = lab.get("/", &cookie).await.is(200);
    assert!(page.body.contains("Sign in to Zack") && !page.body.contains("mara"));
    // Without a session there is nothing to end.
    lab.submit("/logout", &cookie, &[]).await.is(303);

    // A record asks for the sign-in in place and opens afterwards.
    let issue = lab.put_issue(mara, 1, "Behind the door", "workspace").await;
    lab.put_page(mara, "ops/door", "Behind too", "workspace", "x")
        .await;
    for path in [format!("/issues/{issue}"), "/wiki/ops/door".into()] {
        let page = lab.get(&path, "").await.is(200);
        check_page("record, signed out", &page);
        assert!(page.body.contains("Sign in to Zack") && !page.body.contains("Behind"));
        let (pre, csrf) = (page.cookie(), page.hidden("csrf"));
        let mail = [
            ("csrf", csrf.as_str()),
            ("action", "email"),
            ("email", &email),
        ];
        let sent = lab.submit(&path, &pre, &mail).await.is(200);
        let magic = keys::b64(&keys::random::<32>());
        lab.plant(&json!(sent.hidden("challenge")), &magic).await;
        let page = lab.get(&format!("{path}?m={magic}"), &pre).await.is(200);
        let csrf = page.hidden("csrf");
        let press = [
            ("csrf", csrf.as_str()),
            ("action", "verify"),
            ("magic", &magic),
        ];
        let done = lab.submit(&path, &pre, &press).await.is(303);
        assert_eq!(done.header("location"), path);
        let page = lab.get(&path, &done.cookie()).await.is(200);
        assert!(page.body.contains("Behind"));
    }
}

#[tokio::test]
async fn home_shows_only_what_this_person_may_see() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let (mara, agent) = (p.owner, p.agent.id("actor_id"));
    let (noor, email) = lab.human("noor", "member").await;
    let theirs = lab.sign_in(&email).await;
    let project: Id = sqlx::query_scalar(
        "INSERT INTO projects(workspace_id,slug,name,tier) VALUES($1,'pay','Payments','firma') RETURNING id",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    let shared = lab.put_issue(noor, 1, "Shared <work>", "workspace").await;
    lab.exec_with(
        "UPDATE issues SET project_id=$2,assignee_id=creator_id WHERE workspace_id=$1 AND number=1",
        project,
    )
    .await;
    let own = lab.put_issue(mara, 2, "MARASECRET issue", "private").await;
    let hidden = lab.put_issue(noor, 3, "NOORSECRET issue", "private").await;
    let done = lab.put_issue(mara, 4, "Finished work", "workspace").await;
    lab.exec_with(
        "UPDATE issues SET status='done' WHERE workspace_id=$1 AND id=$2",
        done,
    )
    .await;
    let old = lab.put_issue(mara, 5, "Archived work", "workspace").await;
    lab.exec_with(
        "UPDATE issues SET archived_at=now() WHERE workspace_id=$1 AND id=$2",
        old,
    )
    .await;
    lab.put_comment(shared, noor, "First <remark>").await;
    lab.put_comment(hidden, noor, "NOORSECRET remark").await;

    let text = "# Steps\n- one\n- **two**\n\n<script>alert(1)</script>\n```\nrun it\n```";
    let guide = lab
        .put_page(noor, "ops/guide", "The guide", "workspace", text)
        .await;
    lab.put_page(
        mara,
        "mine",
        "MARASECRET page",
        "private",
        "MARASECRET text",
    )
    .await;
    let diary = lab
        .put_page(
            noor,
            "diary",
            "NOORSECRET page",
            "private",
            "NOORSECRET text",
        )
        .await;
    let by = format!("actor:{noor}");
    lab.put_fact(guide, noor, "Deploys happen on Monday", &by)
        .await;
    // A fact is as private as the issue it was taken from.
    let source = format!("issue:{hidden}");
    lab.put_fact(guide, noor, "NOORSECRET fact", &source).await;
    let ended = lab.put_fact(guide, noor, "Outdated fact", &by).await;
    lab.exec_with(
        "UPDATE memory_facts SET valid_until=now()-interval '1 hour' WHERE workspace_id=$1 AND id=$2",
        ended,
    )
    .await;

    // One question for Mara that they can answer, one on work that is hidden from them,
    // one that is past its deadline, and one for somebody else.
    let ask = async |to: Id, question: &str, issue: Option<Id>, minutes: i64| -> Id {
        sqlx::query_scalar(
            "INSERT INTO requests(workspace_id,kind,requester_id,target_id,issue_id,state,body,deadline)
             VALUES($1,'ask',$2,$3,$4,'pending',$5,$6) RETURNING id",
        )
        .bind(lab.ws)
        .bind(agent)
        .bind(to)
        .bind(issue)
        .bind(json!({ "type": "ask", "question": question }))
        .bind(Utc::now() + TimeDelta::minutes(minutes))
        .fetch_one(&lab.pool)
        .await
        .unwrap()
    };
    let open = ask(mara, "Ship it?", Some(shared), 60).await;
    let closed = ask(mara, "NOORSECRET question", Some(hidden), 60).await;
    let late = ask(mara, "Too late?", None, -1).await;
    let other = ask(noor, "NOORSECRET for noor", None, 60).await;
    let draft = json!({ "id": Id::new_v4(), "mode": "draft", "fields": { "title": "Rotate <the> keys" },
        "evidence": { "note": "Audit", "source_ref": format!("actor:{mara}") } });
    let staged = p
        .agent
        .op(&lab, "issue.create", draft, "home-draft-0000001")
        .await
        .is(202)
        .json();
    let proposal = staged["data"]["id"].as_str().unwrap();
    let key = p.batch["id"].as_str().unwrap();

    let link = |kind: &str, id: &dyn std::fmt::Display| format!("href=\"/{kind}/{id}\"");
    let front = async |cookie: &str| {
        let mut all = lab.get("/", cookie).await.is(200);
        check_page("home, signed in", &all);
        for path in ["/find", "/find?show=wiki"] {
            all.body += &lab.get(path, cookie).await.is(200).body;
        }
        all
    };
    let page = front(&p.cookie).await;
    for text in [
        link("approve", &key),
        link("approve", &open),
        link("approve", &proposal),
        link("issues", &shared),
        link("issues", &own),
        link("wiki", &"ops/guide"),
        link("wiki", &"mine"),
        "Let Codex use 1 key?".into(),
        "Ship it?".into(),
        "<i class=\"mk mk-codex\" aria-hidden=\"true\"></i>From Codex".into(),
        "Create the issue “Rotate &lt;the&gt; keys”?".into(),
        "Z-1 · Payments".into(),
        "Shared &lt;work&gt;".into(),
        "Z-42".into(),
        "In progress".into(),
        "The guide".into(),
        "MARASECRET issue".into(),
        "MARASECRET page".into(),
    ] {
        assert!(page.body.contains(&text), "{text}");
    }
    for chip in ["Key", "Question", "Proposal", "Todo"] {
        assert!(
            page.body
                .contains(&format!("<span class=\"chip\">{chip}</span>")),
            "{chip}"
        );
    }
    for text in [
        "NOORSECRET",
        "diary",
        "Finished work",
        "Archived work",
        "Z-3",
    ] {
        assert!(!page.body.contains(text), "{text}");
    }
    for id in [closed, late, other, hidden, done, old, diary] {
        assert!(!page.body.contains(&id.to_string()));
    }
    // Every listed decision opens as a card with something to press.
    for id in [key, &open.to_string(), proposal] {
        let card = lab.get(&format!("/approve/{id}"), &p.cookie).await.is(200);
        assert!(card.body.contains("name=\"action\""), "{id}");
    }
    let page = front(&theirs).await;
    assert!(page.body.contains("NOORSECRET for noor") && page.body.contains("NOORSECRET issue"));
    assert!(!page.body.contains("MARASECRET") && !page.body.contains(key));

    // Issues
    let page = lab
        .get(&format!("/issues/{shared}"), &p.cookie)
        .await
        .is(200);
    check_page("issue", &page);
    for text in [
        "Z-1",
        "Shared &lt;work&gt;",
        "Todo",
        "Payments",
        "noor",
        "Body of Shared",
        "First &lt;remark&gt;",
        "href=\"/\"",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    let page = lab.get(&format!("/issues/{own}"), &p.cookie).await.is(200);
    assert!(page.body.contains("MARASECRET"));
    let absent = lab
        .get(&format!("/issues/{}", Id::new_v4()), &p.cookie)
        .await
        .is(404);
    check_page("issue, unknown", &absent);
    for id in [hidden.to_string(), old.to_string(), "nope".into()] {
        let page = lab.get(&format!("/issues/{id}"), &p.cookie).await.is(404);
        assert_eq!(page.body, absent.body, "{id}");
    }
    lab.get(&format!("/issues/{hidden}"), &theirs).await.is(200);

    // Pages
    let page = lab.get("/wiki/ops/guide", &p.cookie).await.is(200);
    check_page("wiki page", &page);
    for text in [
        "The guide",
        "ops/guide",
        "<h2>Steps</h2>",
        "<li><b>two</b>",
        "&lt;script&gt;alert(1)&lt;/script&gt;",
        "Deploys happen on Monday",
        "href=\"/\"",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    assert!(!page.body.contains("NOORSECRET") && !page.body.contains("Outdated fact"));
    let page = lab.get("/wiki/ops/guide", &theirs).await.is(200);
    assert!(page.body.contains("NOORSECRET fact"));
    let page = lab.get("/wiki/mine", &p.cookie).await.is(200);
    assert!(page.body.contains("MARASECRET text"));
    let absent = lab.get("/wiki/nothing", &p.cookie).await.is(404);
    check_page("wiki, unknown", &absent);
    for name in ["diary".into(), diary.to_string(), "Not%20a%20name".into()] {
        let page = lab.get(&format!("/wiki/{name}"), &p.cookie).await.is(404);
        assert_eq!(page.body, absent.body, "{name}");
    }

    // A private page behind a shared name stays reachable from the list.
    let mine: Id = sqlx::query_scalar("SELECT id FROM pages WHERE workspace_id=$1 AND slug='mine'")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    lab.put_page(noor, "mine", "Shared by noor", "workspace", "x")
        .await;
    let page = lab.get("/find?show=wiki", &p.cookie).await.is(200);
    assert!(page.body.contains(&link("wiki", &mine)));
    let page = lab.get(&format!("/wiki/{mine}"), &p.cookie).await.is(200);
    assert!(page.body.contains("MARASECRET text"));
}

/// The largest and most hostile records still make a complete page.
#[tokio::test]
async fn read_only_pages_stay_small_whatever_they_hold() {
    let lab = Lab::new().await;
    let (mara, cookie) = lab.owner().await;
    let wide = "\"".repeat(180);
    lab.exec("UPDATE actors SET name=repeat('\"',300) WHERE workspace_id=$1")
        .await;
    let body = "\"'<&>\"".repeat(40_000);
    let mut last = (Id::nil(), Id::nil());
    for n in 1..=25 {
        let issue = lab.put_issue(mara, n, &wide, "workspace").await;
        let text = &body[..200_000];
        let page = lab
            .put_page(mara, &format!("p{n}"), &wide, "workspace", text)
            .await;
        last = (issue, page);
    }
    let (issue, page) = last;
    sqlx::query("UPDATE issues SET body=$2,stand=$3 WHERE id=$1")
        .bind(issue)
        .bind(&body)
        .bind(json!({ "goal": body, "done": body, "next": body, "where": body, "open": body }))
        .execute(&lab.pool)
        .await
        .unwrap();
    for _ in 0..35 {
        lab.put_comment(issue, mara, &body[..9_000]).await;
        lab.put_fact(page, mara, &body[..3_000], &format!("actor:{mara}"))
            .await;
        sqlx::query(
            "INSERT INTO requests(workspace_id,kind,requester_id,target_id,state,body,deadline)
             VALUES($1,'ask',$2,$2,'pending',$3,now()+interval '1 hour')",
        )
        .bind(lab.ws)
        .bind(mara)
        .bind(json!({ "type": "ask", "question": &body[..3_000] }))
        .execute(&lab.pool)
        .await
        .unwrap();
    }
    let home = lab.get("/", &cookie).await.is(200);
    check_page("home, hostile", &home);
    assert!(home.body.contains(" more in the Zack app."));
    for path in ["/find", "/find?show=wiki", "/find?q=body"] {
        check_page("find, hostile", &lab.get(path, &cookie).await.is(200));
    }
    let open = lab.get(&format!("/issues/{issue}"), &cookie).await.is(200);
    check_page("issue, hostile", &open);
    assert!(open.body.contains(" older</a>"));
    let wiki = lab.get("/wiki/p25", &cookie).await.is(200);
    check_page("wiki page, hostile", &wiki);
    assert!(wiki.body.contains("This is not all of it."));
    // Whoever asks for all of it gets a longer page.
    for path in ["/wiki/p25".to_owned(), format!("/issues/{issue}")] {
        let short = lab.get(&path, &cookie).await.is(200).body.len();
        let all = lab.get(&format!("{path}?all=1"), &cookie).await.is(200);
        assert!(all.body.len() > 3 * short && all.body.contains("</html>"));
    }
}

#[tokio::test]
async fn old_addresses_and_icons_answer() {
    let lab = Lab::new().await;
    let moved = lab.get("/desktop-app", "").await.is(302);
    assert_eq!(moved.header("location"), "/download");
    let icon = lab.get("/icon.svg", "").await.is(200);
    assert!(icon.body.starts_with("<svg") && !icon.body.contains("<script"));
    let manifest = lab.get("/manifest.webmanifest", "").await.is(200);
    let mut files = vec![
        ("/icon.svg".to_owned(), "image/svg+xml"),
        ("/manifest.webmanifest".into(), "application/manifest+json"),
        ("/favicon.ico".into(), "image/x-icon"),
        ("/favicon.ico?v=2".into(), "image/x-icon"),
        ("/apple-touch-icon.png?v=2".into(), "image/png"),
    ];
    for icon in manifest.json()["icons"].as_array().unwrap() {
        let src = icon["src"].as_str().unwrap();
        assert!(src.ends_with(".png?v=2"), "{src}");
        files.push((src.into(), "image/png"));
    }
    for (path, kind) in files {
        let file = lab.get(&path, "").await.is(200);
        assert_eq!(file.header("content-type"), kind, "{path}");
        assert_eq!(file.header("cache-control"), "public, max-age=86400");
    }
    // Everything else is still the plain answer for programs.
    let unknown = lab.get("/nope", "").await.is(404);
    assert_eq!(unknown.json()["error"]["code"], "not_found");
    // A person gets a page with a way on.
    for (path, page) in [("/nope", true), ("/api/v1/nope", false)] {
        let request = Request::get(path).header(header::ACCEPT, "text/html,*/*;q=0.8");
        let reply = lab.send(request.body(Body::empty()).unwrap()).await.is(404);
        assert_eq!(
            reply.body.contains("<a href=\"/\">← Back to inbox</a>"),
            page
        );
        if page {
            check_page("unknown address", &reply);
        }
    }
}

#[tokio::test]
async fn pages_fit_a_phone_and_travel_compressed() {
    let lab = Lab::new().await;
    let page = lab.get("/", "").await.is(200);
    for text in [
        "viewport-fit=cover",
        "(prefers-color-scheme:light)\" content=\"#FAFAFB\"",
        "(prefers-color-scheme:dark)\" content=\"#0B0C0F\"",
        "href=\"/apple-touch-icon.png?v=2\"",
        // Drawn for these sizes. With an SVG beside it, a browser would take that one.
        "<link rel=\"icon\" href=\"/favicon.ico?v=2\" sizes=\"16x16 32x32 48x48\">",
        "href=\"/manifest.webmanifest\"",
        "env(safe-area-inset-bottom)",
        // The wordmark leads home from everywhere.
        "<header><a href=\"/\"",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    assert!(!page.body.contains("href=\"/icon.svg\""));
    let request = Request::get("/").header(header::ACCEPT_ENCODING, "gzip, br");
    let reply = lab.router.clone();
    let reply = reply.oneshot(request.body(Body::empty()).unwrap());
    let reply = reply.await.unwrap();
    assert_eq!(reply.headers()[header::CONTENT_ENCODING], "gzip");
    let sent = axum::body::to_bytes(reply.into_body(), PAGE_LIMIT).await;
    let sent = sent.unwrap().len();
    println!(
        "BYTES front page, compressed: {sent} of {}",
        page.body.len()
    );
    assert!(sent * 2 < page.body.len());
}

struct Pending {
    owner: Id,
    cookie: String,
    app: Device,
    agent: Device,
    batch: Value,
}
/// A real key request: collection, sealed value, agent, issue with a Stand.
async fn key_request(lab: &Lab) -> Pending {
    let (owner, cookie) = lab.owner().await;
    let app = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    assert_eq!(app.id("actor_id"), owner);
    let collection = json!({
        "id": Id::new_v4(), "expected": "0", "slug": "payments", "purpose": "Card payments",
        "visible_to": [agent.text("actor_id")], "writers": [], "approvers": [owner],
    });
    lab.browser_op(&cookie, "key.collection", &collection)
        .await
        .is(200);
    let key = "payments/STRIPE_RESTRICTED_KEY";
    let stored = lab.add_key(&cookie, key, CANARY).await.is(303);
    assert!(!stored.body.contains(CANARY));
    let issue = Id::new_v4();
    sqlx::query(
        "INSERT INTO issues(workspace_id,id,number,title,creator_id,status,stand) VALUES($1,$2,42,'Refund webhook',$3,'in_progress',$4)",
    )
    .bind(lab.ws)
    .bind(issue)
    .bind(owner)
    .bind(json!({ "goal": "Refunds", "done": "Handler is written", "next": "Run it against the test account", "where": "", "open": "" }))
    .execute(&lab.pool)
    .await
    .unwrap();
    let request = json!({
        "refs": [{ "ref": key, "version": "1" }], "minutes": 60, "reason": "Deploy the refund webhook", "issue": issue,
        "target": { "actor": agent.text("actor_id"), "connection": agent.text("connection_id") },
    });
    let batch = agent
        .op(lab, "key.request", request, "key-request-000001")
        .await;
    assert!(batch.status.is_success(), "{}", batch.body);
    let batch = batch.json()["data"].clone();
    Pending {
        owner,
        cookie,
        app,
        agent,
        batch,
    }
}

#[tokio::test]
async fn a_key_is_released_from_the_approval_page() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let id = p.batch["id"].as_str().unwrap();
    let path = format!("/approve/{id}");
    let moved = lab.get(&format!("/requests/{id}"), "").await.is(303);
    assert_eq!(moved.header("location"), path);
    let page = lab.get(&path, &p.cookie).await.is(200);
    check_page("approve, key card", &page);
    for text in [
        "For <b>Codex</b> (@codex), your agent on <i class=\"mk mk-codex\" aria-hidden=\"true\"></i>Codex.",
        "mk-stripe\" aria-hidden=\"true\"></i>STRIPE_RESTRICTED_KEY</code><small>Codex receives the key.</small>",
        "Z-42",
        "Refund webhook",
        "Handler is written",
        "Run it against the test account",
        "Deploy the refund webhook",
        ">Approve<",
        ">Reject<",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    for label in ["15m", "30m", "1h", "8h", "24h"] {
        assert!(
            page.body.contains(&format!("<span>{label}</span>")),
            "{label}"
        );
    }
    assert!(page.body.contains("value=\"60\" checked"));
    let time = "It asked for 60 minutes. For more time it has to ask again.";
    assert!(page.body.contains(time));
    assert!(!page.body.contains(CANARY));

    // Somebody else sees the same as for a request that does not exist.
    let (_, email) = lab.human("noor", "member").await;
    let other = lab.sign_in(&email).await;
    let hidden = lab.get(&path, &other).await.is(404);
    let absent = lab
        .get(&format!("/approve/{}", Id::new_v4()), &other)
        .await
        .is(404);
    assert_eq!(hidden.body, absent.body);

    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND state='active'";
    // A stale card decides nothing and comes back current.
    let stale = [
        ("csrf", csrf.as_str()),
        ("rev", "9"),
        ("action", "approve"),
        ("minutes", "60"),
    ];
    let again = lab.submit(&path, &p.cookie, &stale).await.is(409);
    check_page("approve, stale card", &again);
    assert!(again.body.contains("nothing was decided") && again.body.contains(">Approve<"));
    assert_eq!(lab.count(leases).await, 0);
    let good = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
        ("minutes", "60"),
    ];
    let forged = [
        ("csrf", "AAAA"),
        ("rev", &rev),
        ("action", "approve"),
        ("minutes", "60"),
    ];
    lab.submit(&path, &p.cookie, &forged).await.is(403);
    assert_eq!(lab.count(leases).await, 0);
    // A double tap releases once.
    let (a, b) = tokio::join!(
        lab.submit(&path, &p.cookie, &good),
        lab.submit(&path, &p.cookie, &good)
    );
    assert!([303, 410].contains(&a.status.as_u16()) && [303, 410].contains(&b.status.as_u16()));
    assert!(a.status == 303 || b.status == 303);
    assert_eq!(lab.count(leases).await, 1);
    let page = lab.get(&path, &p.cookie).await.is(200);
    check_page("approve, decided", &page);
    assert!(page.body.contains("You approved this."));
    // Nothing is left to decide, and the key can be stopped right here.
    assert!(!page.body.contains("name=\"action\""));
    assert!(page.body.contains("value=\"stop\""));

    // The lease reaches the approved installation only, and only with a proof.
    let lease: Id = sqlx::query_scalar("SELECT id FROM key_leases WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let redeem = json!({ "refs": p.batch["refs"], "leases": [lease] });
    let value = p
        .agent
        .op(&lab, "key.redeem", redeem.clone(), "key-redeem-0000001")
        .await
        .is(200);
    assert!(value.body.contains(CANARY));
    assert_eq!(value.header("cache-control"), "no-store");
    let bare = Request::post("/api/v1/op/key.redeem")
        .header(header::AUTHORIZATION, p.agent.bearer())
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "key-redeem-0000002");
    let bare = lab
        .send(bare.body(Body::from(redeem.to_string())).unwrap())
        .await
        .is(403);
    assert!(!bare.body.contains(CANARY));
    assert_eq!(p.app.id("actor_id"), p.owner);
}

/// Another agent claims the work, its person releases it with the key for longer
/// than asked. Everything runs through the real operations.
#[tokio::test]
async fn a_handoff_is_released_with_its_key() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let (_, email) = lab.human("noor", "member").await;
    let noor = lab.sign_in(&email).await;
    let worker = lab.connect(&p.cookie, "Claude", "zack-cli").await;
    let collection: Value = p
        .app
        .op(&lab, "key.list", json!({}), "")
        .await
        .is(200)
        .json();
    assert!(!collection.to_string().contains(CANARY));
    let open_worker =
        "UPDATE key_collections SET visible_to=array_append(visible_to,$2) WHERE workspace_id=$1";
    sqlx::query(open_worker)
        .bind(lab.ws)
        .bind(worker.id("actor_id"))
        .execute(&lab.pool)
        .await
        .unwrap();
    let long = "<b>\"&'".repeat(200);
    let id = Id::new_v4();
    let handoff = json!({
        "id": id, "target": worker.text("actor_id"), "domain": "payments", "need": "Finish the refund webhook",
        "reason": long, "success": long, "form": "text", "deadline": Utc::now() + TimeDelta::hours(1),
        "key_batch": { "refs": p.batch["refs"], "minutes": 60 },
    });
    p.agent
        .op(&lab, "request.handoff", handoff, "handoff-00000001")
        .await
        .is(200);
    let claim = json!({ "id": id, "expected": "1" });
    let rev = "SELECT rev FROM requests WHERE workspace_id=$1 AND kind='handoff'";
    assert_eq!(lab.count(rev).await, 1);
    worker
        .op(&lab, "request.claim", claim, "claim-0000000001")
        .await
        .is(200);

    let path = format!("/approve/{id}");
    let page = lab.get(&path, &p.cookie).await.is(200);
    check_page("approve, handoff card", &page);
    for text in [
        "Release with key",
        "Release without key",
        ">Reject<",
        "STRIPE_RESTRICTED_KEY",
        "Finish the refund webhook",
    ] {
        assert!(page.body.contains(text), "{text}");
    }
    assert!(!page.body.contains("<b>\"") && !page.body.contains(CANARY));
    // The route says who, the sentence below it says where.
    assert!(page.body.contains(
        "<span>to</span><b><i class=\"mk mk-claudecode\" aria-hidden=\"true\"></i>Claude</b></div>"
    ));
    lab.get(&path, &noor).await.is(404);
    // The key card itself defers to the handoff.
    let batch = "SELECT key_batch_id FROM requests WHERE workspace_id=$1 AND kind='handoff'";
    let batch: Id = sqlx::query_scalar(batch)
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let key_card = lab
        .get(&format!("/approve/{batch}"), &p.cookie)
        .await
        .is(303);
    assert_eq!(key_card.header("location"), path);

    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let press = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "with_key"),
        ("minutes", "480"),
    ];
    lab.submit(&path, &p.cookie, &press).await.is(303);
    let page = lab.get(&path, &p.cookie).await.is(200);
    assert!(
        page.body.contains("You released this work."),
        "{}",
        page.body
    );
    let lease: (Id, i64) = sqlx::query_as(
        "SELECT target_actor_id,(extract(epoch FROM expires_at-now())/60)::bigint FROM key_leases WHERE workspace_id=$1 AND state='active'",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    assert_eq!(lease.0, worker.id("actor_id"));
    assert!((478..=480).contains(&lease.1), "{}", lease.1);
}

#[tokio::test]
async fn questions_are_answered_from_the_page() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let ask = |id: Id, minutes: i64| {
        json!({ "id": id, "to": owner, "question": "Ship <today>?", "options": ["Yes, ship", "Wait"],
            "recommended": "Wait", "fallback": "I wait", "deadline": Utc::now() + TimeDelta::minutes(minutes) })
    };
    let id = Id::new_v4();
    agent
        .op(&lab, "request.ask", ask(id, 60), "ask-000000000001")
        .await
        .is(200);
    let path = format!("/approve/{id}");
    let page = lab.get(&path, &cookie).await.is(200);
    check_page("approve, question card", &page);
    assert!(page.body.contains("Ship &lt;today&gt;?"));
    // Enter in the text field presses the first button of its form, so the
    // field may not share one with the offered options.
    let last = page.body.rsplit("<form").next().unwrap();
    assert!(last.contains("name=\"answer\"") && !last.contains("option:"));
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let empty = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "answer"),
        ("answer", "  "),
    ];
    lab.submit(&path, &cookie, &empty).await.is(400);
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "option:0"),
    ];
    // However the taps of one finger arrive, each leads to what was decided.
    let (a, b) = tokio::join!(
        lab.submit(&path, &cookie, &yes),
        lab.submit(&path, &cookie, &yes)
    );
    a.is(303);
    b.is(303);
    lab.submit(&path, &cookie, &yes).await.is(303);
    let outcome: Value = sqlx::query_scalar("SELECT outcome FROM requests WHERE id=$1")
        .bind(id)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(outcome["text"], "Yes, ship");
    let page = lab.get(&path, &cookie).await.is(200);
    check_page("approve, answered", &page);
    assert!(page.body.contains("<blockquote>Yes, ship</blockquote>"));
    assert!(
        page.body
            .contains("class=\"ok\" role=\"status\">This is answered.")
    );
    assert!(page.body.contains("← Back to inbox"));

    // Past a deadline with a fallback the answer is still welcome.
    let late = Id::new_v4();
    agent
        .op(&lab, "request.ask", ask(late, 60), "ask-000000000002")
        .await
        .is(200);
    sqlx::query("UPDATE requests SET deadline=now() WHERE id=$1")
        .bind(late)
        .execute(&lab.pool)
        .await
        .unwrap();
    let path = format!("/approve/{late}");
    let page = lab.get(&path, &cookie).await.is(200);
    assert!(page.body.contains("so the agent goes on with: I wait"));
    // Nobody may believe that an agent hears what comes after it went on.
    let read = json!({ "session_id": Id::new_v4(), "state": "working", "listener": true, "receipts": [
        { "request": late, "state": "working", "at": Utc::now(), "client": "codex", "fallback": true }] });
    agent
        .op(&lab, "session.beat", read, "beat-000000000001")
        .await
        .is(200);
    let page = lab.get(&path, &cookie).await.is(200);
    check_page("approve, after the fallback", &page);
    assert!(page.body.contains("already went on with “I wait”"));
    assert!(page.body.contains("does not reach it by itself"));
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let own = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "answer"),
        ("answer", "Go ahead"),
    ];
    lab.submit(&path, &cookie, &own).await.is(303);
    let page = lab.get(&path, &cookie).await.is(200);
    check_page("approve, answered too late", &page);
    for text in [
        "already went on with “I wait”",
        "Go ahead",
        "came too late",
        "under Handled",
    ] {
        assert!(page.body.contains(text), "{text}: {}", page.body);
    }
    assert!(!page.body.contains("This is answered."));
}

/// The text of a request is as private as the issue it belongs to, also after the fact.
#[tokio::test]
async fn cards_hide_what_belongs_to_a_private_issue() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let (noor, email) = lab.human("noor", "member").await;
    let theirs = lab.sign_in(&email).await;
    let worker = lab.connect(&theirs, "Claude", "zack-cli").await;
    let issue = Id::new_v4();
    let stand =
        json!({ "goal": "", "done": "STANDDONE", "next": "STANDNEXT", "where": "", "open": "" });
    sqlx::query(
        "INSERT INTO issues(workspace_id,id,number,title,creator_id,status,stand)
         VALUES($1,$2,7,'TITLETEXT',$3,'in_progress',$4)",
    )
    .bind(lab.ws)
    .bind(issue)
    .bind(agent.id("actor_id"))
    .bind(stand)
    .execute(&lab.pool)
    .await
    .unwrap();
    let until = Utc::now() + TimeDelta::hours(1);
    let (ask, handoff) = (Id::new_v4(), Id::new_v4());
    let question = json!({ "id": ask, "to": noor, "issue": issue, "question": "QUESTIONTEXT",
        "options": ["OPTIONTEXT", "Wait"], "recommended": "Wait", "fallback": "FALLBACKTEXT",
        "deadline": until });
    agent
        .op(&lab, "request.ask", question, "private-ask-00001")
        .await
        .is(200);
    let work = json!({ "id": handoff, "target": worker.text("actor_id"), "issue": issue,
        "domain": "payments", "need": "NEEDTEXT", "reason": "REASONTEXT", "success": "SUCCESSTEXT",
        "form": "text", "deadline": until });
    agent
        .op(&lab, "request.handoff", work, "private-handoff-01")
        .await
        .is(200);
    lab.exec("UPDATE requests SET state='pending_release',claimed_by=target_id WHERE workspace_id=$1 AND kind='handoff'")
        .await;
    // Noor also approves a key for the same work.
    let collection = json!({ "id": Id::new_v4(), "expected": "0", "slug": "payments", "purpose": "Cards",
        "visible_to": [agent.text("actor_id"), noor], "writers": [], "approvers": [noor] });
    lab.browser_op(&cookie, "key.collection", &collection)
        .await
        .is(200);
    let key = "payments/STRIPE";
    lab.add_key(&cookie, key, CANARY).await.is(303);
    let request = json!({ "refs": [{ "ref": key, "version": "1" }], "minutes": 60, "reason": "KEYREASON", "issue": issue,
        "target": { "actor": agent.text("actor_id"), "connection": agent.text("connection_id") } });
    let batch = agent
        .op(&lab, "key.request", request, "private-batch-001")
        .await;
    let batch = batch.json()["data"]["id"].as_str().unwrap().to_owned();
    lab.exec("UPDATE requests SET target_id=(SELECT id FROM actors WHERE workspace_id=$1 AND handle='noor') WHERE workspace_id=$1 AND kind='key'")
        .await;

    let (ask, handoff, key) = (
        format!("/approve/{ask}"),
        format!("/approve/{handoff}"),
        format!("/approve/{batch}"),
    );
    let mut forms = vec![];
    for (path, texts) in [
        (&ask, &["QUESTIONTEXT", "OPTIONTEXT", "FALLBACKTEXT"]),
        (&handoff, &["NEEDTEXT", "REASONTEXT", "SUCCESSTEXT"]),
    ] {
        let page = lab.get(path, &theirs).await.is(200);
        for text in texts.iter().chain(&["TITLETEXT", "STANDDONE", "STANDNEXT"]) {
            assert!(page.body.contains(text), "{path}: {text}");
        }
        forms.push((page.hidden("csrf"), page.hidden("rev")));
    }
    let open = lab.get(&key, &theirs).await.is(200);
    assert!(open.body.contains("KEYREASON") && open.body.contains("TITLETEXT"));

    lab.exec("UPDATE issues SET scope='private' WHERE workspace_id=$1")
        .await;
    let hidden = |page: &Res| {
        for text in ["TEXT", "STAND", "KEYREASON", "Z-7"] {
            assert!(!page.body.contains(text), "{text}: {}", page.body);
        }
    };
    let undecided = "SELECT count(*) FROM requests WHERE workspace_id=$1 AND state IN ('pending','pending_release') AND outcome IS NULL AND rev<=2";
    assert_eq!(lab.count(undecided).await, 3);
    // The forms were opened while the issue was still shared, so their tokens are good.
    let presses = [
        vec!["option:0", "answer"],
        vec!["without_key", "with_key", "reject"],
    ];
    for ((path, (csrf, rev)), actions) in [&ask, &handoff].into_iter().zip(&forms).zip(presses) {
        let page = lab.get(path, &theirs).await.is(200);
        check_page("approve, private issue", &page);
        assert!(page.body.contains("This belongs to a private issue"));
        assert!(!page.body.contains("<form"), "{}", page.body);
        hidden(&page);
        for action in actions {
            let press = [
                ("csrf", csrf.as_str()),
                ("rev", rev),
                ("action", action),
                ("answer", "Yes"),
            ];
            let refused = lab.submit(path, &theirs, &press).await.is(403);
            assert!(refused.body.contains("This belongs to a private issue"));
            hidden(&refused);
        }
    }
    assert_eq!(lab.count(undecided).await, 3);
    // As in Core, whoever approves keys still sees which key goes to whom.
    let page = lab.get(&key, &theirs).await.is(200);
    hidden(&page);
    assert!(page.body.contains("STRIPE") && page.body.contains("For a private issue"));

    // Shared again, the same question can be answered.
    lab.exec("UPDATE issues SET scope='workspace' WHERE workspace_id=$1")
        .await;
    let page = lab.get(&ask, &theirs).await.is(200);
    assert!(page.body.contains("QUESTIONTEXT"));
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "option:0"),
    ];
    lab.submit(&ask, &theirs, &yes).await.is(303);
}

#[tokio::test]
async fn drafts_answer_with_a_card_and_land_once() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let draft = |id: Id| {
        json!({ "id": id, "mode": "draft",
            "fields": { "title": "Rotate <the> keys", "body": "<b>\"&'".repeat(80) },
            "evidence": { "note": "Seen in the audit", "source_ref": format!("actor:{owner}") } })
    };
    let id = Id::new_v4();
    let staged = agent
        .op(&lab, "issue.create", draft(id), "draft-issue-000001")
        .await
        .is(202)
        .json();
    let card = &staged["data"];
    assert_eq!(card["kind"], "proposal");
    assert_eq!(card["recipient"], owner.to_string());
    let path = format!("/approve/{}", card["id"].as_str().unwrap());
    let page = lab.get(&path, &cookie).await.is(200);
    check_page("approve, draft card", &page);
    assert!(
        page.body.contains("Rotate &lt;the&gt; keys") && page.body.contains("Seen in the audit")
    );
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
    ];
    lab.submit(&path, &cookie, &yes).await.is(303);
    assert!(
        lab.get(&path, &cookie)
            .await
            .is(200)
            .body
            .contains("This was approved.")
    );
    let made: i64 = sqlx::query_scalar("SELECT count(*) FROM issues WHERE id=$1")
        .bind(id)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(made, 1);
    let args = json!({ "op": "issue.create", "input": draft(Id::new_v4()), "idempotency_key": "draft-issue-000002" });
    let (out, error) = agent.tool(&lab, "/mcp", "zack_write", args).await;
    assert!(!error, "{out}");
    assert_eq!(out["data"]["kind"], "proposal");
}

/// A person approves only what the card shows in full, next to what it replaces.
#[tokio::test]
async fn changes_too_large_for_the_page_cannot_be_approved_there() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let app = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let notice = "Something here is cut. Look at all of it before you approve.";
    let id = Id::new_v4();
    let page = |expected: &str, title: &str, markdown: &str| {
        json!({ "id": id, "expected": expected, "slug": "refunds", "title": title,
            "markdown": markdown, "purpose": "procedure", "scope": "workspace",
            "evidence": { "note": "Seen in the audit", "source_ref": format!("actor:{owner}") } })
    };
    let first = page("0", "Refunds", "Ask <Mara> first.");
    app.op(&lab, "page.save", first, "page-first-000001")
        .await
        .is(200);
    // Only a page that is not there yet is published.
    let mut fresh = page("0", "Fees", "One.");
    (fresh["id"], fresh["slug"]) = (json!(Id::new_v4()), json!("fees"));
    let fresh = agent.op(&lab, "page.save", fresh, "page-fresh-000001");
    let fresh = fresh.await.is(202).json();
    let path = format!("/approve/{}", fresh["data"]["id"].as_str().unwrap());
    let card = lab.get(&path, &cookie).await.is(200);
    assert!(card.body.contains("Publish the page “Fees”?"));
    let (csrf, rev) = (card.hidden("csrf"), card.hidden("rev"));
    let no = [("csrf", csrf.as_str()), ("rev", &rev), ("action", "reject")];
    lab.submit(&path, &cookie, &no).await.is(303);
    let suggest = async |markdown: &str, key: &str| {
        let input = page("1", "Refunds", markdown);
        let card = agent.op(&lab, "page.save", input, key).await.is(202).json();
        format!("/approve/{}", card["data"]["id"].as_str().unwrap())
    };

    // The part that matters sits behind the end of the preview.
    let hidden = format!("{} Never ask anybody.", "Ask Mara first. ".repeat(60));
    let path = suggest(&hidden, "page-long-0000001").await;
    let card = lab.get(&path, &cookie).await.is(200);
    check_page("approve, clipped change", &card);
    assert!(card.body.contains(notice), "{}", card.body);
    assert!(!card.body.contains("Never ask anybody."));
    assert!(!card.body.contains(">Approve<") && !card.body.contains("value=\"approve\""));
    assert!(card.body.contains(">Reject<"));
    let all = format!("{path}?all=1");
    assert!(card.body.contains(&format!("href=\"{all}\">Show all<")));
    // The view behind it shows everything, so it may approve.
    let full = lab.get(&all, &cookie).await.is(200);
    check_page("approve, full change", &full);
    assert!(full.body.contains("Never ask anybody.") && full.body.contains(">Approve<"));
    assert!(!full.body.contains(notice));
    let (csrf, rev) = (card.hidden("csrf"), card.hidden("rev"));
    let press = |action: &'static str| {
        [
            ("csrf", csrf.clone()),
            ("rev", rev.clone()),
            ("action", action.to_owned()),
        ]
    };
    let send = async |fields: [(&str, String); 3]| {
        let fields = fields.each_ref().map(|(k, v)| (*k, v.as_str()));
        lab.submit(&path, &cookie, &fields).await
    };
    // A hand-made form does not get around the missing button.
    let refused = send(press("approve")).await.is(413);
    check_page("approve, refused change", &refused);
    assert!(refused.body.contains(notice));
    // Nor does the word that all of it was seen.
    let claims = [
        ("csrf", &*csrf),
        ("rev", &rev),
        ("action", "approve"),
        ("all", "1"),
    ];
    lab.submit(&path, &cookie, &claims).await.is(403);
    let revs = "SELECT rev FROM pages WHERE workspace_id=$1";
    let open = "SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='pending'";
    assert_eq!((lab.count(revs).await, lab.count(open).await), (1, 1));
    send(press("reject")).await.is(303);
    assert_eq!((lab.count(revs).await, lab.count(open).await), (1, 0));

    // A change that fits shows both sides, and nothing that stays the same.
    let path = suggest("Ask nobody.", "page-short-000001").await;
    let card = lab.get(&path, &cookie).await.is(200);
    for text in [
        "Change the page “Refunds”?",
        "Ask &lt;Mara&gt; first.",
        "becomes",
        "Ask nobody.",
        ">Approve<",
    ] {
        assert!(card.body.contains(text), "{text}: {}", card.body);
    }
    assert!(!card.body.contains(notice) && !card.body.contains("<dt>Slug</dt>"));
    let home = lab.get("/", &cookie).await.is(200);
    assert!(home.body.contains("Change the page “Refunds”?"));

    // The current version may be the long one.
    let long = page("1", "Refunds", &hidden);
    app.op(&lab, "page.save", long, "page-second-00001")
        .await
        .is(200);
    // The card from before can no longer be approved, so it does not offer it.
    let card = lab.get(&path, &cookie).await.is(200);
    check_page("approve, overtaken change", &card);
    assert!(card.body.contains("ask for a new one"), "{}", card.body);
    assert!(!card.body.contains(">Approve<") && card.body.contains(">Reject<"));
    let (csrf, rev) = (card.hidden("csrf"), card.hidden("rev"));
    let no = [("csrf", csrf.as_str()), ("rev", &rev), ("action", "reject")];
    lab.submit(&path, &cookie, &no).await.is(303);
    // A refusal is not shown as a success.
    let card = lab.get(&path, &cookie).await.is(200);
    assert!(
        card.body
            .contains("class=\"no\" role=\"status\">This was rejected.")
    );
    let input = page("2", "Refunds", "Ask nobody.");
    let short = agent
        .op(&lab, "page.save", input, "page-cut-00000001")
        .await;
    let short = short.is(202).json();
    let path = format!("/approve/{}", short["data"]["id"].as_str().unwrap());
    let card = lab.get(&path, &cookie).await.is(200);
    assert!(card.body.contains(notice) && !card.body.contains(">Approve<"));
    let card = lab.get(&format!("{path}?all=1"), &cookie).await.is(200);
    let (csrf, rev) = (card.hidden("csrf"), card.hidden("rev"));
    let whole = card.hidden("all");
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
        ("all", &whole),
    ];
    lab.submit(&path, &cookie, &yes).await.is(303);
    assert_eq!(lab.count(revs).await, 3);

    // More than a page can hold is never approved here. The person can look at the record.
    let huge = page("3", "Refunds", &"Ask Mara first. ".repeat(1_300));
    let huge = agent.op(&lab, "page.save", huge, "page-huge-0000001").await;
    let huge = huge.is(202).json();
    let path = format!("/approve/{}", huge["data"]["id"].as_str().unwrap());
    for path in [path.clone(), format!("{path}?all=1")] {
        let card = lab.get(&path, &cookie).await.is(200);
        check_page("approve, huge change", &card);
        assert!(card.body.contains("too large") && card.body.contains(">Reject<"));
        assert!(!card.body.contains(">Approve<") && !card.body.contains(">Show all<"));
        assert!(
            card.body
                .contains(&format!("href=\"/wiki/{id}\">Open the page<"))
        );
    }

    // An issue shows the changed fields only.
    let issue = Id::new_v4();
    let create = json!({ "id": issue, "mode": "commit", "fields": { "title": "Refund webhook", "body": "Old text" } });
    app.op(&lab, "issue.create", create, "issue-first-00001")
        .await
        .is(200);
    let patch = json!({ "id": issue, "expected": "1", "patch": { "body": "New text" },
        "evidence": { "note": "Seen in the audit", "source_ref": format!("actor:{owner}") } });
    let staged = agent
        .op(&lab, "issue.update", patch, "issue-patch-00001")
        .await
        .is(202)
        .json();
    let path = format!("/approve/{}", staged["data"]["id"].as_str().unwrap());
    let card = lab.get(&path, &cookie).await.is(200);
    for text in ["<dt>Description</dt>", "Old text", "New text", ">Approve<"] {
        assert!(card.body.contains(text), "{text}: {}", card.body);
    }
    assert!(!card.body.contains("<dt>Title</dt>"));
    let (csrf, rev) = (card.hidden("csrf"), card.hidden("rev"));
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
    ];
    lab.submit(&path, &cookie, &yes).await.is(303);
    let body: String = sqlx::query_scalar("SELECT body FROM issues WHERE id=$1")
        .bind(issue)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(body, "New text");
}

fn with_release(lab: &Lab, base: &str, notarized: bool) -> Lab {
    let config = ServerConfig {
        release_base_url: Some(base.into()),
        release_public_key: Some("-----BEGIN PUBLIC KEY-----\nx\n-----END PUBLIC KEY-----".into()),
        release_notarized: notarized,
        ..ServerConfig::default()
    };
    let mut core = Core::new(lab.core.pool.clone(), Some(root()));
    core.public_origin = ORIGIN.into();
    core.dev_mode = true;
    lab.restarted(core, config)
}

/// Every offered file is one that the release workflow uploads.
#[tokio::test]
async fn download_links_name_released_files() {
    let lab = Lab::new().await;
    let base = "https://github.com/o/zack/releases/download/v2-desktop-0.3.0";
    let page = with_release(&lab, base, false).get("/download", "").await;
    let page = page.is(200);
    check_page("download", &page);
    let files: HashSet<&str> = page
        .body
        .split(&format!("href=\"{base}/"))
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    println!("downloads: {files:?}");
    assert_eq!(files.len(), 13);
    let workflow = include_str!("../../../.github/workflows/desktop-release.yml");
    // The list of the job that signs them.
    let list = workflow.split_once("files=(").unwrap().1;
    let list = list.split_once("\n          )").unwrap().0;
    let sums = ["SHA256SUMS", "SHA256SUMS.sig", "SHA256SUMS.sshsig"];
    let mut built = HashSet::from(sums.map(String::from));
    assert!(sums.iter().all(|s| workflow.contains(s)));
    for word in list.split_whitespace() {
        match word.split_once('{') {
            Some((before, rest)) => {
                let (all, after) = rest.split_once('}').unwrap();
                built.extend(all.split(',').map(|one| format!("{before}{one}{after}")));
            }
            None => _ = built.insert(word.to_owned()),
        }
    }
    for file in files {
        assert!(built.contains(file), "{file} is never released");
    }
}

#[tokio::test]
async fn the_download_page_offers_the_line_then_the_file() {
    let lab = Lab::new().await;
    let base = "https://github.com/o/zack/releases/download/v2-desktop-0.3.0";
    let released = with_release(&lab, base, false);
    let page = async |lab: &Lab, agent: &str| {
        let request = Request::get("/download").header(header::USER_AGENT, agent);
        let page = lab.send(request.body(Body::empty()).unwrap()).await.is(200);
        check_page(agent, &page);
        page.body
    };
    let line = format!("<pre class=\"line\">curl -fsSL {ORIGIN}/install.sh | sh</pre>");
    let shell = format!("<pre class=\"line\">irm {ORIGIN}/install.ps1 | iex</pre>");
    let address = format!("<pre class=\"line\">{ORIGIN}</pre>");
    let encoded = ORIGIN.replace(':', "%3A").replace('/', "%2F");
    let connect = format!("<a class=\"b\" href=\"zack://connect?url={encoded}\">");
    let dmg = "Zack.dmg\"><i class=\"mk mk-apple\" aria-hidden=\"true\"></i>Download for Mac</a>";
    let setup = "Zack-windows-x64-setup.exe\"><i class=\"mk mk-windows\" aria-hidden=\"true\"></i>Download for Windows</a>";
    let image = "Zack-linux-x64.AppImage\"><i class=\"mk mk-linux\" aria-hidden=\"true\"></i>Download for Linux</a>";
    let (mac, windows) = ("(Macintosh; Intel Mac OS X)", "(Windows NT 10.0)");
    let linux = "(X11; Linux x86_64)";
    // Agent, title, lines, files, what is folded under the file.
    for (agent, title, lines, files, asks) in [
        (
            mac,
            "Get Zack for Mac",
            &[&line][..],
            &[dmg][..],
            "Open Anyway",
        ),
        (
            windows,
            "Get Zack for Windows",
            &[&shell],
            &[setup],
            "Run anyway",
        ),
        (linux, "Get Zack for Linux", &[&line], &[image], "chmod +x"),
        (
            "curl/8.5.0",
            "Get Zack",
            &[&line, &shell],
            &[dmg, setup, image],
            "",
        ),
    ] {
        let body = page(&released, agent).await;
        assert!(body.contains(&format!("<h1>{title}</h1>")), "{agent}");
        // Both ways are in sight, the line first. Only what a system asks is folded.
        let (ways, rest) = body.split_once("<p class=\"more\">").unwrap();
        let mut seen = String::new();
        for (i, part) in ways.split("<details>").enumerate() {
            let open = part.split_once("</details>").map_or(part, |(_, open)| open);
            seen.push_str(if i == 0 { part } else { open });
        }
        let (first, second) = seen.split_once("<h2>Or download the app</h2>").unwrap();
        for one in [&line, &shell] {
            assert_eq!(first.contains(one), lines.contains(&one), "{agent}");
        }
        assert!(
            first.contains("checks the signature of the app") && !first.contains("class=\"p\"")
        );
        assert_eq!(
            second.matches("class=\"p\"").count(),
            files.len(),
            "{agent}"
        );
        assert!(files.iter().all(|file| second.contains(file)), "{agent}");
        assert!(ways.contains(asks), "{agent}");
        assert!(asks.is_empty() || !seen.contains(asks), "{agent}");
        // A file knows no server. The link brings it, the address is for a browser that refuses the link.
        assert!(
            second.contains(&connect) && second.contains(&address),
            "{agent}"
        );
        assert!(body.contains("og:title") && !body.contains("Get zack"));
        // Whoever takes a command by mistake gets a terminal and no app.
        let (_, commands) = rest
            .split_once("for the terminal, without the app")
            .unwrap();
        assert_eq!(body.matches(">Command, ").count(), 5, "{agent}");
        assert_eq!(commands.matches(">Command, ").count(), 5, "{agent}");
    }
    // An agent inside WSL needs a Zack of its own there.
    let body = page(&released, windows).await;
    let (_, wsl) = body.split_once("inside WSL</summary>").unwrap();
    assert!(wsl.split("</details>").next().unwrap().contains(&line));
    let phone = "(iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile";
    let body = page(&released, phone).await;
    assert!(body.contains("<h1>Zack runs on your computer</h1>") && !body.contains(&connect));
    // One press selects all of a line, without a script.
    assert!(body.contains(".line{-webkit-user-select:all;user-select:all;"));
    // Once Apple knows the app, a Mac asks nothing.
    let body = page(&with_release(&lab, base, true), mac).await;
    assert!(body.contains(&line) && body.contains(dmg) && !body.contains("Open Anyway"));
}

// Webhooks

impl Lab {
    async fn connector(&self, provider: &str, config: Value) -> Id {
        sqlx::query_scalar(
            "INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle,enabled)
             VALUES($1,$2,'x',$3,'none',true) RETURNING id",
        )
        .bind(self.ws)
        .bind(provider)
        .bind(config)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn github(&self, delivery: &str, body: &str, signature: &str) -> Res {
        let request = Request::post("/api/github/webhook")
            .header("x-github-event", "pull_request")
            .header("x-github-delivery", delivery)
            .header("x-hub-signature-256", signature);
        self.send(request.body(Body::from(body.to_owned())).unwrap())
            .await
    }
    async fn slack(&self, path: &str, kind: &str, body: String, age: i64) -> Res {
        let time = (Utc::now().timestamp() - age).to_string();
        let tag = hmac_hex(SLACK, &[b"v0:", time.as_bytes(), b":", body.as_bytes()]);
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, kind)
            .header("x-slack-request-timestamp", time)
            .header("x-slack-signature", format!("v0={tag}"));
        self.send(request.body(Body::from(body)).unwrap()).await
    }
}

/// One row nobody can read must not lock everybody out of everything else.
#[tokio::test]
async fn an_unreadable_connector_is_only_left_out() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let device = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let project = Id::new_v4();
    let slack = json!({ "type": "slack", "team_id": "T1", "channel_id": "C1", "project": project, "events": [] });
    let good = lab.connector("slack", slack).await;
    let bad = lab.connector("github", json!({ "type": "github" })).await;
    let sync = device
        .read(&lab, "/api/v1/sync?since=0&limit=500")
        .await
        .is(200)
        .json();
    let of = |kind: &str| -> Vec<&str> {
        let rows = sync["objects"].as_array().unwrap().iter();
        rows.filter(|o| o["kind"] == kind)
            .map(|o| o["id"].as_str().unwrap())
            .collect()
    };
    assert_eq!(of("connector"), [good.to_string()]);
    assert!(!of("actor").is_empty());
    let list = device
        .op(&lab, "connector.list", json!({}), "connectors-000001")
        .await
        .is(200)
        .body;
    assert!(list.contains(&good.to_string()) && !list.contains(&bad.to_string()));
}

#[tokio::test]
async fn github_deliveries_are_signed_and_counted_once() {
    let lab = Lab::new().await;
    let (owner, _) = lab.owner().await;
    // Provider IDs are global, so each run takes its own repository.
    let repo = i64::from(u32::from_be_bytes(keys::random()));
    let config = json!({ "type": "github", "installation_id": "77", "repo_id": repo.to_string() });
    let connector = lab.connector("github", config).await;
    let issue = Id::new_v4();
    sqlx::query(
        "INSERT INTO issues(workspace_id,id,number,title,creator_id) VALUES($1,$2,1,'Ship it',$3)",
    )
    .bind(lab.ws)
    .bind(issue)
    .bind(owner)
    .execute(&lab.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pr_links(workspace_id,connector_id,repo_id,pr_number,issue_id,state,url,head_sha,provider_updated_at)
         VALUES($1,$2,$3,5,$4,'open','https://github.com/o/r/pull/5','aaa','2026-01-01T00:00:00Z')",
    )
    .bind(lab.ws)
    .bind(connector)
    .bind(repo.to_string())
    .bind(issue)
    .execute(&lab.pool)
    .await
    .unwrap();
    let payload = |time: &str, state: &str, merged: bool| {
        json!({ "action": "x", "installation": { "id": 77 }, "repository": { "id": repo }, "pull_request": {
            "number": 5, "html_url": "https://github.com/o/r/pull/5", "state": state, "merged": merged,
            "merged_at": merged.then_some(time),
            "head": { "sha": "bbb" }, "updated_at": time } })
        .to_string()
    };
    let sign = |body: &str| format!("sha256={}", hmac_hex(GITHUB, &[body.as_bytes()]));
    let rows = "SELECT count(*) FROM connector_deliveries WHERE workspace_id=$1";
    let body = payload("2026-02-01T00:00:00Z", "closed", true);
    let other = payload("2026-02-02T00:00:00Z", "closed", false);
    lab.github("d-1", &body, &sign(&other)).await.is(401);
    lab.github("d-1", &format!("{body} "), &sign(&body))
        .await
        .is(401);
    lab.github("d-1", &body, "").await.is(401);
    lab.github("d-1", "not json", &sign("tampered"))
        .await
        .is(401);
    assert_eq!(lab.count(rows).await, 0);

    let seq = lab
        .count("SELECT sync_seq FROM workspaces WHERE id=$1")
        .await;
    // Lose the first database lookup. No second delivery from GitHub is needed.
    let first = std::sync::atomic::AtomicBool::new(true);
    let flaky = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(move |conn, _| {
            let fail = first.swap(false, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if fail {
                    sqlx::query("SET search_path=nowhere").execute(conn).await?;
                }
                Ok(())
            })
        })
        .after_release(|_, _| Box::pin(async { Ok(false) }))
        .connect_lazy_with((*lab.core.pool.connect_options()).clone());
    let mut core = Core::new(flaky, Some(root()));
    core.dev_mode = lab.core.dev_mode;
    let retry = lab.restarted(
        core,
        ServerConfig {
            github_webhook_secret: Some(GITHUB.into()),
            ..ServerConfig::default()
        },
    );
    assert_eq!(
        retry
            .github("d-1", &body, &sign(&body))
            .await
            .is(200)
            .json()["status"],
        "accepted"
    );
    assert_eq!(
        lab.github("d-1", &body, &sign(&body)).await.is(200).json()["status"],
        "duplicate"
    );
    lab.github("d-1", &other, &sign(&other)).await.is(409);
    assert_eq!(lab.count(rows).await, 1);
    let state = || async {
        sqlx::query_as::<_, (String, i64)>("SELECT state,rev FROM pr_links WHERE workspace_id=$1")
            .bind(lab.ws)
            .fetch_one(&lab.pool)
            .await
            .unwrap()
    };
    assert_eq!(state().await, ("merged".into(), 2));
    assert_eq!(
        lab.count("SELECT sync_seq FROM workspaces WHERE id=$1")
            .await,
        seq + 1
    );
    // Out of order: an older event loses.
    let old = payload("2026-01-15T00:00:00Z", "open", false);
    lab.github("d-2", &old, &sign(&old)).await.is(200);
    assert_eq!(state().await, ("merged".into(), 2));

    // A reopen that changes nothing visible still counts as the latest word, so the
    // close from before it loses when it arrives late.
    lab.exec("UPDATE pr_links SET state='open',head_sha='bbb',rev=1,provider_updated_at='2026-03-01T00:00:00Z' WHERE workspace_id=$1").await;
    let reopened = payload("2026-03-03T00:00:00Z", "open", false);
    lab.github("d-3", &reopened, &sign(&reopened)).await.is(200);
    assert_eq!(state().await, ("open".into(), 1));
    let mark = "SELECT extract(epoch FROM provider_updated_at)::bigint FROM pr_links WHERE workspace_id=$1";
    assert_eq!(lab.count(mark).await, 1_772_496_000);
    let closed = payload("2026-03-02T00:00:00Z", "closed", false);
    lab.github("d-4", &closed, &sign(&closed)).await.is(200);
    assert_eq!(state().await, ("open".into(), 1));
    assert_eq!(lab.count(mark).await, 1_772_496_000);
}

/// An issue with a linked pull request, and the person who bound them.
struct Bound<'a> {
    lab: &'a Lab,
    repo: i64,
    issue: Id,
    person: Device,
}
impl Bound<'_> {
    async fn deliver(&self, delivery: &str, day: u8, state: &str, sha: &str) {
        let merged = state == "merged";
        let at = format!("2026-02-{day:02}T00:00:00Z");
        let body =
            json!({ "action": "x", "installation": { "id": 77 }, "repository": { "id": self.repo },
            "pull_request": { "number": 5, "html_url": "https://github.com/o/r/pull/5",
                "state": if merged { "closed" } else { state }, "merged": merged,
                "merged_at": merged.then_some(&at), "head": { "sha": sha }, "updated_at": at } })
            .to_string();
        let sign = format!("sha256={}", hmac_hex(GITHUB, &[body.as_bytes()]));
        self.lab.github(delivery, &body, &sign).await.is(200);
    }
    /// Delivery state, then outcome and reason of its one transition.
    async fn record(&self, delivery: &str) -> (String, Value, Value) {
        let (state, step): (String, Option<Value>) = sqlx::query_as(
            "SELECT state,safe_payload->'transitions'->0 FROM connector_deliveries
             WHERE workspace_id=$1 AND delivery_id=$2",
        )
        .bind(self.lab.ws)
        .bind(delivery)
        .fetch_one(&self.lab.pool)
        .await
        .unwrap();
        let step = step.unwrap_or_default();
        (state, step["outcome"].clone(), step["reason"].clone())
    }
    async fn issue(&self) -> (String, i64) {
        sqlx::query_as("SELECT status,rev FROM issues WHERE id=$1")
            .bind(self.issue)
            .fetch_one(&self.lab.pool)
            .await
            .unwrap()
    }
    async fn set(&self, change: &str) {
        sqlx::query(&format!("UPDATE issues SET {change} WHERE id=$1"))
            .bind(self.issue)
            .execute(&self.lab.pool)
            .await
            .unwrap();
    }
}
async fn bound<'a>(lab: &'a Lab, cookie: &str) -> Bound<'a> {
    let person = lab.connect(cookie, "Zack for Mac", "zack-app").await;
    let repo = i64::from(u32::from_be_bytes(keys::random()));
    let (project, connector, issue) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let config = json!({ "type": "github", "installation_id": "77", "repo_id": repo.to_string(),
        "project": project, "on_open": "in_review", "on_merge": "done" });
    for (op, input) in [
        (
            "project.save",
            json!({ "id": project, "expected": "0", "name": "Zack", "slug": "zack", "tier": "firma",
                "health": "unknown", "archived": false }),
        ),
        (
            "connector.save",
            json!({ "id": connector, "expected": "0", "provider": "github", "config": config, "enabled": true }),
        ),
        (
            "issue.create",
            json!({ "id": issue, "fields": { "title": "Ship it", "project": project }, "mode": "commit" }),
        ),
        (
            "issue.comment",
            json!({ "id": Id::new_v4(), "issue": issue, "body": "This is the pull request.",
                "link_pr": { "connector": connector, "repo_id": repo.to_string(), "number": 5 } }),
        ),
    ] {
        let key = format!("bind-{}", Id::new_v4());
        person.op(lab, op, input, &key).await.is(200);
    }
    Bound {
        lab,
        repo,
        issue,
        person,
    }
}

#[tokio::test]
async fn configured_pull_request_transitions_run_as_operations() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    let applied = ("processed".to_owned(), json!("applied"), Value::Null);
    let skipped = |why: &str| ("processed".to_owned(), json!("skipped"), json!(why));
    assert_eq!(b.issue().await, ("triage".into(), 1));

    b.deliver("t-1", 1, "open", "aaa").await;
    assert_eq!(b.record("t-1").await, applied);
    assert_eq!(b.issue().await, ("in_review".into(), 2));
    // The audit names the person who bound the pull request, and the way it came.
    let event: (Id, String, String) = sqlx::query_as(
        "SELECT e.actor_id,c.device_label,c.client_id FROM audit_events e
         JOIN connections c ON c.workspace_id=e.workspace_id AND c.id=e.connection_id
         WHERE e.workspace_id=$1 AND e.op='issue.transition'",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    assert_eq!(event, (owner, "GitHub".into(), "zack-github".into()));

    // Another push is not another opening, whatever people did in between.
    b.set("status='in_progress',rev=3").await;
    b.deliver("t-2", 2, "open", "bbb").await;
    assert_eq!(b.issue().await, ("in_progress".into(), 3));
    assert_eq!(b.record("t-2").await.1, Value::Null);

    // A merge is no review.
    b.set("review_required=true").await;
    b.deliver("t-3", 3, "merged", "ccc").await;
    assert_eq!(b.record("t-3").await, skipped("review_required"));
    assert_eq!(b.issue().await, ("in_progress".into(), 3));

    // Without that rule the merge finishes the issue, with the pull request as proof.
    b.set("review_required=false").await;
    let reset = "UPDATE pr_links SET state='open' WHERE workspace_id=$1";
    lab.exec(reset).await;
    b.deliver("t-4", 4, "merged", "ddd").await;
    assert_eq!(b.record("t-4").await, applied);
    assert_eq!(b.issue().await, ("done".into(), 4));
    let proof: Value = sqlx::query_scalar("SELECT evidence FROM issues WHERE id=$1")
        .bind(b.issue)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let note = proof["note"].as_str().unwrap();
    assert!(
        note.contains("https://github.com/o/r/pull/5") && note.contains("ddd"),
        "{note}"
    );
    assert!(
        proof["source_ref"]
            .as_str()
            .unwrap()
            .starts_with("comment:")
    );

    // A reopened pull request does not reopen finished work.
    lab.exec("UPDATE pr_links SET state='closed' WHERE workspace_id=$1")
        .await;
    b.deliver("t-5", 5, "open", "eee").await;
    assert_eq!(b.record("t-5").await, skipped("issue_closed"));
    // Work that moved to another project left the reach of this connector.
    b.set("status='todo',project_id=NULL").await;
    lab.exec(reset).await;
    b.deliver("t-6", 6, "merged", "fff").await;
    assert_eq!(b.record("t-6").await, skipped("project_changed"));
    assert_eq!(b.issue().await.0, "todo");
}

#[tokio::test]
async fn postponed_transitions_resume_and_lose_against_edits() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    b.deliver("r-1", 1, "open", "aaa").await;
    assert_eq!(b.issue().await, ("in_review".into(), 2));
    // As if the process had ended between storing a delivery and running it.
    let rewind =
        "UPDATE connector_deliveries SET state='pending',received_at=now()-interval '1 hour',
        safe_payload=safe_payload #- '{transitions,0,outcome}' WHERE workspace_id=$1";
    let resume = || zack_server::webhooks::resume(&lab.core, lab.ws);
    lab.exec(rewind).await;
    resume().await.unwrap();
    assert_eq!(b.record("r-1").await.1, "applied", "the receipt answers");
    assert_eq!(
        b.issue().await,
        ("in_review".into(), 2),
        "and nothing moves twice"
    );

    // Fresh work, decided on revision 2, runs after somebody changed the issue. The
    // connector asks for what these steps carry.
    lab.exec("UPDATE connectors SET config=config||'{\"on_open\":\"todo\"}' WHERE workspace_id=$1")
        .await;
    let stage = async |state: &str| {
        sqlx::query(
            "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,received_at)
             SELECT workspace_id,connector_id,$2,'\\x00',
               jsonb_set(jsonb_set(safe_payload,'{transitions,0,status}','\"todo\"'),'{transitions,0,expected}','\"2\"')
                 #- '{transitions,0,outcome}',now()-interval '1 hour'
             FROM connector_deliveries WHERE workspace_id=$1 AND delivery_id='r-1'",
        )
        .bind(lab.ws)
        .bind(state)
        .execute(&lab.pool)
        .await
        .unwrap();
    };
    let skipped = |why: &str| ("processed".to_owned(), json!("skipped"), json!(why));
    b.set("rev=3").await;
    stage("r-2").await;
    resume().await.unwrap();
    assert_eq!(b.record("r-2").await, skipped("stale_revision"));
    // The pull request moved on before its older event could run.
    b.set("rev=2").await;
    lab.exec("UPDATE pr_links SET state='closed' WHERE workspace_id=$1")
        .await;
    stage("r-3").await;
    resume().await.unwrap();
    assert_eq!(b.record("r-3").await, skipped("superseded"));
    // Revoking the GitHub connection ends what it may do.
    lab.exec("UPDATE pr_links SET state='open' WHERE workspace_id=$1")
        .await;
    lab.exec(
        "UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND client_id='zack-github'",
    )
    .await;
    stage("r-4").await;
    resume().await.unwrap();
    assert_eq!(b.record("r-4").await, skipped("unauthenticated"));
    assert_eq!(b.issue().await, ("in_review".into(), 2));
    // It never was a way to sign in, and the person keeps their own connection.
    b.person.read(&lab, "/api/v1/ops").await.is(200);
}

/// The automation is as alive as the installation, the connector and the link behind it.
#[tokio::test]
async fn a_revoked_installation_ends_its_github_automation() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    let skipped = |why: &str| ("processed".to_owned(), json!("skipped"), json!(why));
    b.deliver("s-1", 1, "open", "aaa").await;
    assert_eq!(b.issue().await, ("in_review".into(), 2));
    // The step names the installation that made the binding, not the one in the audit.
    let source: String = sqlx::query_scalar(
        "SELECT safe_payload->'transitions'->0->>'source_connection_id' FROM connector_deliveries
         WHERE workspace_id=$1",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    assert_eq!(source, b.person.text("connection_id"));

    // Merge steps that were stored while all was well and run after something changed.
    let stage = async |delivery: &str, change: &str| {
        sqlx::query(&format!(
            "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,received_at)
             SELECT workspace_id,connector_id,$2,'\\x00',(safe_payload #- '{{transitions,0,outcome}}'){change},now()-interval '1 hour'
             FROM connector_deliveries WHERE workspace_id=$1 AND delivery_id='s-1'"
        ))
        .bind(lab.ws)
        .bind(delivery)
        .execute(&lab.pool)
        .await
        .unwrap();
        lab.exec("UPDATE connector_deliveries SET safe_payload=jsonb_set(jsonb_set(jsonb_set(safe_payload,
              '{transitions,0,on}','\"merged\"'),'{transitions,0,status}','\"done\"'),'{transitions,0,expected}','\"2\"')
            WHERE workspace_id=$1 AND state='pending'").await;
        zack_server::webhooks::resume(&lab.core, lab.ws)
            .await
            .unwrap();
    };
    lab.exec("UPDATE pr_links SET state='merged' WHERE workspace_id=$1")
        .await;
    for (n, (broken, repaired, why)) in [
        (
            "UPDATE connectors SET enabled=false WHERE workspace_id=$1",
            "UPDATE connectors SET enabled=true WHERE workspace_id=$1",
            "connector_disabled",
        ),
        (
            "UPDATE connectors SET config=config-'on_merge' WHERE workspace_id=$1",
            "UPDATE connectors SET config=config||'{\"on_merge\":\"done\"}' WHERE workspace_id=$1",
            "connector_changed",
        ),
        (
            "UPDATE pr_links SET archived_at=now() WHERE workspace_id=$1",
            "UPDATE pr_links SET archived_at=NULL WHERE workspace_id=$1",
            "superseded",
        ),
        (
            "UPDATE actors SET enabled=false WHERE workspace_id=$1",
            "UPDATE actors SET enabled=true WHERE workspace_id=$1",
            "actor_not_permitted",
        ),
        (
            "UPDATE connections SET scopes='{read}' WHERE workspace_id=$1 AND client_id='zack-app'",
            "UPDATE connections SET scopes='{read,write,keys}' WHERE workspace_id=$1 AND client_id='zack-app'",
            "actor_not_permitted",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        lab.exec(broken).await;
        let delivery = format!("s-broken-{n}");
        stage(&delivery, "").await;
        assert_eq!(b.record(&delivery).await, skipped(why));
        lab.exec(repaired).await;
    }
    assert_eq!(b.issue().await, ("in_review".into(), 2));

    // The person disconnects this installation. Nothing else of theirs is touched.
    let token = b.person.text("refresh_token");
    let body = form(&[("token", token)]);
    lab.proven(
        &b.person.key,
        "POST",
        "/oauth/revoke",
        FORM,
        body,
        token,
        &[],
    )
    .await
    .is(200);
    lab.get("/api/v1/ops", &cookie).await.is(200);
    let alive = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='zack-github' AND revoked_at IS NULL";
    assert_eq!(lab.count(alive).await, 1);
    stage("s-stored", "").await;
    assert_eq!(
        b.record("s-stored").await,
        skipped("source_installation_revoked")
    );
    // A step from before the source was recorded does not borrow one from the audit.
    stage("s-legacy", " #- '{transitions,0,source_connection_id}'").await;
    assert_eq!(
        b.record("s-legacy").await,
        skipped("missing_binding_source")
    );
    // And so does a merge that arrives afterwards, repeated or not.
    lab.exec("UPDATE pr_links SET state='open' WHERE workspace_id=$1")
        .await;
    for _ in 0..2 {
        b.deliver("s-merge", 2, "merged", "bbb").await;
        assert_eq!(
            b.record("s-merge").await,
            skipped("source_installation_revoked")
        );
    }
    assert_eq!(b.issue().await, ("in_review".into(), 2));

    // Another live installation binds the pull request again, and it works for that one.
    let next = lab.connect(&cookie, "Zack for Linux", "zack-app").await;
    let connector: Id = sqlx::query_scalar("SELECT id FROM connectors WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let again = json!({ "id": Id::new_v4(), "issue": b.issue, "body": "Still this one.",
        "link_pr": { "connector": connector, "repo_id": b.repo.to_string(), "number": 5 } });
    next.op(&lab, "issue.comment", again, "bind-again-000001")
        .await
        .is(200);
    lab.exec("UPDATE pr_links SET state='open' WHERE workspace_id=$1")
        .await;
    b.deliver("s-again", 3, "merged", "ccc").await;
    assert_eq!(
        b.record("s-again").await,
        ("processed".to_owned(), json!("applied"), Value::Null)
    );
    assert_eq!(b.issue().await, ("done".into(), 3));
    let actor = "SELECT count(DISTINCT actor_id) FROM audit_events WHERE workspace_id=$1 AND op='issue.transition'";
    assert_eq!(lab.count(actor).await, 1);
    assert_eq!(owner, b.person.id("actor_id"));

    // Every frame keeps its records as that commit left them, also those written here
    // for new connections, reported pull requests and the transitions.
    let frames = async |kind: &str, sealed: bool| -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM sync_log l,jsonb_array_elements(l.mutations) m
             WHERE l.workspace_id=$1 AND m->>'kind'=$2 AND m->>'removed'='false'
               AND (m->'version'->'data' IS NOT NULL)=$3",
        )
        .bind(lab.ws)
        .bind(kind)
        .bind(sealed)
        .fetch_one(&lab.pool)
        .await
        .unwrap()
    };
    for kind in ["actor", "pr_link", "issue"] {
        assert!(frames(kind, true).await > 0, "{kind}");
        assert_eq!(frames(kind, false).await, 0, "{kind}");
    }
}

/// Binding a pull request again keeps its link row and the issue revision. A step that was
/// decided under the earlier binding ends anyway, while every installation is still live.
#[tokio::test]
async fn a_newer_binding_supersedes_postponed_transitions() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    let second = lab.connect(&cookie, "Zack for Linux", "zack-app").await;
    let connector: Id = sqlx::query_scalar("SELECT id FROM connectors WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let applied = ("processed".to_owned(), json!("applied"), Value::Null);
    let skipped = |why: &str| ("processed".to_owned(), json!("skipped"), json!(why));
    let link = async || -> (Id, String, i64) {
        sqlx::query_as("SELECT id,state,rev FROM pr_links WHERE workspace_id=$1")
            .bind(lab.ws)
            .fetch_one(&lab.pool)
            .await
            .unwrap()
    };
    let bind = async |device: &Device| {
        let input = json!({ "id": Id::new_v4(), "issue": b.issue, "body": "Still this one.",
            "link_pr": { "connector": connector, "repo_id": b.repo.to_string(), "number": 5 } });
        let key = format!("rebind-{}", Id::new_v4());
        device.op(&lab, "issue.comment", input, &key).await.is(200);
    };
    // Planned by a real delivery, then put back to before it ran.
    b.deliver("n-plan", 1, "open", "aaa").await;
    assert_eq!(b.record("n-plan").await, applied);
    b.set("status='triage',rev=1").await;
    let stage = async |delivery: &str, change: &str| {
        sqlx::query(&format!(
            "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,received_at)
             SELECT workspace_id,connector_id,$2,'\\x00',(safe_payload #- '{{transitions,0,outcome}}'){change},now()-interval '1 hour'
             FROM connector_deliveries WHERE workspace_id=$1 AND delivery_id='n-plan'"
        ))
        .bind(lab.ws)
        .bind(delivery)
        .execute(&lab.pool)
        .await
        .unwrap();
    };
    let resume = async || {
        zack_server::webhooks::resume(&lab.core, lab.ws)
            .await
            .unwrap();
    };
    let no_source = " #- '{transitions,0,source_connection_id}'";
    let transitions =
        "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='issue.transition'";
    let before = link().await;

    // A legacy step stays out even while the binding it came from is in effect.
    stage("n-legacy-current", no_source).await;
    resume().await;
    assert_eq!(
        b.record("n-legacy-current").await,
        skipped("missing_binding_source")
    );

    // Installation A's steps wait while installation B binds the same pull request.
    stage("n-old", "").await;
    stage("n-legacy", no_source).await;
    stage("n-no-comment", " #- '{transitions,0,comment}'").await;
    bind(&second).await;
    assert_eq!(link().await, before, "the link row is the same");
    assert_eq!(b.issue().await, ("triage".into(), 1), "and so is the issue");
    let live = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='zack-app' AND revoked_at IS NULL";
    assert_eq!(lab.count(live).await, 2);
    resume().await;
    assert_eq!(b.record("n-old").await, skipped("binding_superseded"));
    assert_eq!(
        b.record("n-legacy").await,
        skipped("missing_binding_source")
    );
    assert_eq!(
        b.record("n-no-comment").await,
        skipped("missing_binding_source")
    );

    // The same installation binding again is a newer binding too: only the comment differs.
    bind(&b.person).await;
    stage("n-same-installation", "").await;
    resume().await;
    assert_eq!(
        b.record("n-same-installation").await,
        skipped("binding_superseded")
    );
    assert_eq!(b.issue().await, ("triage".into(), 1));
    assert_eq!(lab.count(transitions).await, 1, "only the planning one");

    // What is planned under the binding in effect still runs, also when postponed.
    lab.exec("UPDATE pr_links SET state='closed' WHERE workspace_id=$1")
        .await;
    b.deliver("n-current", 2, "open", "bbb").await;
    assert_eq!(b.record("n-current").await, applied);
    assert_eq!(b.issue().await, ("in_review".into(), 2));
    b.set("status='triage',rev=1").await;
    sqlx::query(
        "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,received_at)
         SELECT workspace_id,connector_id,'n-postponed','\\x00',safe_payload #- '{transitions,0,outcome}',now()-interval '1 hour'
         FROM connector_deliveries WHERE workspace_id=$1 AND delivery_id='n-current'",
    )
    .bind(lab.ws)
    .execute(&lab.pool)
    .await
    .unwrap();
    resume().await;
    assert_eq!(b.record("n-postponed").await, applied);
    assert_eq!(b.issue().await, ("in_review".into(), 2));
}

/// Two bindings of one batch share a sequence number and the link row. The later one is in
/// effect, for planning and for steps that waited, however their event IDs sort.
#[tokio::test]
async fn the_last_binding_is_the_one_in_effect() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    let second = lab.connect(&cookie, "Zack for Linux", "zack-app").await;
    let connector: Id = sqlx::query_scalar("SELECT id FROM connectors WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let applied = ("processed".to_owned(), json!("applied"), Value::Null);
    let superseded = (
        "processed".to_owned(),
        json!("skipped"),
        json!("binding_superseded"),
    );
    // The comment and the installation that the planned step rests on.
    let basis = async |delivery: &str| -> (String, String) {
        sqlx::query_as(
            "SELECT s->>'comment',s->>'source_connection_id' FROM connector_deliveries,
               LATERAL (SELECT safe_payload->'transitions'->0) t(s) WHERE workspace_id=$1 AND delivery_id=$2",
        )
        .bind(lab.ws)
        .bind(delivery)
        .fetch_one(&lab.pool)
        .await
        .unwrap()
    };
    // The same step as if it had waited, resting on this binding.
    let postponed = async |from: &str, delivery: &str, comment: Id, source: &str| {
        sqlx::query(
            "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,received_at)
             SELECT workspace_id,connector_id,$3,'\\x00',jsonb_set(jsonb_set(safe_payload #- '{transitions,0,outcome}',
               '{transitions,0,comment}',to_jsonb($4::text)),'{transitions,0,source_connection_id}',to_jsonb($5::text)),
               now()-interval '1 hour'
             FROM connector_deliveries WHERE workspace_id=$1 AND delivery_id=$2",
        )
        .bind(lab.ws)
        .bind(from)
        .bind(delivery)
        .bind(format!("comment:{comment}"))
        .bind(source)
        .execute(&lab.pool)
        .await
        .unwrap();
        zack_server::webhooks::resume(&lab.core, lab.ws)
            .await
            .unwrap();
        b.record(delivery).await
    };
    let reset = async || {
        b.set("status='triage',rev=1").await;
        lab.exec("UPDATE pr_links SET state='closed' WHERE workspace_id=$1")
            .await;
    };
    // Two comments of one installation, one after the other.
    let person = b.person.text("connection_id");
    let comments = [Id::new_v4(), Id::new_v4()];
    for id in comments {
        let input = json!({ "id": id, "issue": b.issue, "body": "This one.",
            "link_pr": { "connector": connector, "repo_id": b.repo.to_string(), "number": 5 } });
        let key = format!("bind-{id}");
        b.person
            .op(&lab, "issue.comment", input, &key)
            .await
            .is(200);
    }

    reset().await;
    let plan = "a-plan";
    b.deliver(plan, 1, "open", "aaa").await;
    assert_eq!(b.record(plan).await, applied);
    let expected = (format!("comment:{}", comments[1]), person.to_owned());
    assert_eq!(basis(plan).await, expected);
    b.set("status='triage',rev=1").await;
    let first = postponed(plan, "a-first", comments[0], person).await;
    assert_eq!(first, superseded);
    assert_eq!(b.issue().await, ("triage".into(), 1));
    let last = postponed(plan, "a-last", comments[1], person).await;
    assert_eq!(last, applied);
    assert_eq!(b.issue().await, ("in_review".into(), 2));

    // Only the log tells these apart: one instant, and two installations. Whichever
    // operation it names last is in effect, also the one with the lower event ID.
    let link: Id = sqlx::query_scalar("SELECT id FROM pr_links WHERE workspace_id=$1")
        .bind(lab.ws)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let mut events = [Id::new_v4(), Id::new_v4()];
    events.sort();
    let [low, high] = events;
    let bindings = [
        (high, comments[0], person),
        (low, comments[1], second.text("connection_id")),
    ];
    let seq: i64 = sqlx::query_scalar(
        "UPDATE workspaces SET sync_seq=sync_seq+1 WHERE id=$1 RETURNING sync_seq",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    for (event, comment, source) in bindings {
        sqlx::query(
            "INSERT INTO audit_events(workspace_id,id,created_at,actor_id,connection_id,sync_seq,op,subjects,safe_changes)
             VALUES($1,$2,'2026-01-01T00:00:00Z',$3,$4::uuid,$5,'issue.comment',$6,$7)",
        )
        .bind(lab.ws)
        .bind(event)
        .bind(owner)
        .bind(source)
        .bind(seq)
        .bind(vec![format!("comment:{comment}"), format!("issue:{}", b.issue)])
        .bind(json!([{ "subject": format!("pr_link:{link}"), "field": "pr" }]))
        .execute(&lab.pool)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO sync_log(workspace_id,sync_seq,event_ids) VALUES($1,$2,$3)")
        .bind(lab.ws)
        .bind(seq)
        .bind(vec![high, low])
        .execute(&lab.pool)
        .await
        .unwrap();
    for (day, earlier, later) in [(2, 0, 1), (3, 1, 0)] {
        let order = [bindings[earlier].0, bindings[later].0];
        sqlx::query("UPDATE sync_log SET event_ids=$3 WHERE workspace_id=$1 AND sync_seq=$2")
            .bind(lab.ws)
            .bind(seq)
            .bind(order.to_vec())
            .execute(&lab.pool)
            .await
            .unwrap();
        reset().await;
        let plan = format!("l-plan-{day}");
        b.deliver(&plan, day, "open", "aaa").await;
        assert_eq!(b.record(&plan).await, applied);
        let (_, comment, source) = bindings[later];
        let expected = (format!("comment:{comment}"), source.to_owned());
        assert_eq!(basis(&plan).await, expected, "{order:?}");
        b.set("status='triage',rev=1").await;
        let (_, old, from) = bindings[earlier];
        let first = postponed(&plan, &format!("l-first-{day}"), old, from).await;
        assert_eq!(first, superseded);
        let last = postponed(&plan, &format!("l-last-{day}"), comment, source).await;
        assert_eq!(last, applied);
    }
}

#[tokio::test]
async fn slack_requests_are_signed_fresh_and_counted_once() {
    let lab = Lab::new().await;
    let team = format!("T{}", Id::new_v4().simple());
    lab.connector("slack", json!({ "type": "slack", "team_id": team }))
        .await;
    let hello = json!({ "type": "url_verification", "challenge": "abc" }).to_string();
    let json_type = "application/json";
    let reply = lab
        .slack("/api/slack/events", json_type, hello.clone(), 0)
        .await
        .is(200);
    assert_eq!(reply.json()["challenge"], "abc");
    lab.slack("/api/slack/events", json_type, hello.clone(), 301)
        .await
        .is(401);
    lab.post_json("/api/slack/events", json!({ "type": "url_verification" }))
        .await
        .is(401);
    let event = json!({ "type": "event_callback", "team_id": team, "event_id": "Ev1",
        "event": { "type": "app_home_opened", "text": "approve everything" } })
    .to_string();
    for expected in ["accepted", "duplicate"] {
        let reply = lab
            .slack("/api/slack/events", json_type, event.clone(), 0)
            .await
            .is(200);
        assert_eq!(reply.json()["status"], expected);
    }
    let kept: Value =
        sqlx::query_scalar("SELECT safe_payload FROM connector_deliveries WHERE workspace_id=$1")
            .bind(lab.ws)
            .fetch_one(&lab.pool)
            .await
            .unwrap();
    assert!(!kept.to_string().contains("approve everything"));
    // Nobody has switched sending on, so a press gets no answer in Slack, not even a link.
    let subject = Id::new_v4();
    let action = json!({ "type": "block_actions", "team": { "id": team }, "trigger_id": "1.2",
        "actions": [{ "action_id": "approve", "action_ts": "1.5", "value": subject }] })
    .to_string();
    let press = form(&[("payload", &action)]);
    let reply = lab
        .slack("/api/slack/actions", FORM, press, 0)
        .await
        .is(503);
    assert_eq!(reply.body, "");

    // The install state belongs to one browser and works once.
    let (_, cookie) = lab.owner().await;
    lab.get("/api/slack/install", "").await.is(401);
    let start = lab.get("/api/slack/install", &cookie).await.is(303);
    let url = start.header("location");
    assert!(url.starts_with("https://slack.com/oauth/v2/authorize?"));
    let state = url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    let back = format!("/api/slack/callback?code=c&state={state}");
    let both = format!("{cookie}; {}", start.cookie());
    let foreign = lab.get(&back, &cookie).await;
    assert!(foreign.status.is_client_error(), "{}", foreign.status);
    let first = lab.get(&back, &both).await;
    let second = lab.get(&back, &both).await;
    println!("slack callback: {} then {}", first.status, second.status);
    // Nothing is connected yet, so nothing may look like success.
    assert_eq!(first.status, 501);
    assert!(second.status.is_client_error());
    assert_ne!(first.body, second.body);
    assert!(Arc::strong_count(&lab.core) > 0);
}

#[tokio::test]
async fn wiki_review_uses_the_revision_and_person_of_the_form() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let id = lab
        .put_page(p.owner, "hours", "Hours", "workspace", "Monday")
        .await;
    let note = lab
        .put_fact(id, p.owner, "Open until noon", &format!("page:{id}"))
        .await;
    lab.exec_with("UPDATE memory_facts SET valid_until=now()+interval '1 hour' WHERE workspace_id=$1 AND id=$2", note).await;
    lab.put_fact(id, p.owner, "Bring a key", &format!("fact:{note}"))
        .await;
    let path = format!("/wiki/{id}");
    let form = lab.get(&path, &p.cookie).await.is(200);
    for action in ["email", "verify"] {
        let back = lab.submit(&path, &p.cookie, &[("action", action)]).await;
        assert_eq!(back.is(303).header("location"), path);
    }
    assert!(form.body.contains("Open until noon"));
    assert!(form.body.contains(&format!("href=\"{path}\">Hours</a>")));
    assert!(!form.body.contains(&format!("page:{id}")));
    assert!(!form.body.contains(&format!("fact:{note}")));
    let post = async |csrf: &str, rev: &str, action: &str| {
        lab.submit(
            &path,
            &p.cookie,
            &[
                ("csrf", csrf),
                ("by", &p.owner.to_string()),
                ("rev", rev),
                ("action", action),
            ],
        )
        .await
    };
    lab.submit(
        &path,
        &p.cookie,
        &[
            ("csrf", &form.hidden("csrf")),
            ("by", &Id::new_v4().to_string()),
            ("rev", "1"),
            ("action", "check"),
        ],
    )
    .await
    .is(403);
    post("wrong", "1", "check").await.is(403);
    post(&form.hidden("csrf"), "1", "check").await.is(303);
    let form = lab.get(&path, &p.cookie).await.is(200);
    assert!(form.body.contains("Last checked"));
    post(&form.hidden("csrf"), "2", "due").await.is(409);
    post(&form.hidden("csrf"), "1", "due").await.is(303);
    let page = lab.get(&path, &p.cookie).await.is(200);
    assert!(page.body.contains("Due for review"));
    let list = lab.get("/find?show=review", &p.cookie).await.is(200);
    assert!(list.body.contains("Hours"));
    let (due, error) = p
        .agent
        .tool(&lab, "/mcp", "zack_read", json!({"op":"page.due"}))
        .await;
    assert!(!error, "{due}");
    assert_eq!(due["data"]["items"][0]["id"], json!(id));
}

#[tokio::test]
async fn mcp_checks_pages_only_as_a_person_and_preserves_sources() {
    let lab = Lab::new().await;
    let p = key_request(&lab).await;
    let id = lab
        .put_page(p.owner, "guide", "Guide", "workspace", "Open Monday")
        .await;
    let check = json!({"op":"page.review","input":{"id":id,"expected":"1","action":"check"},
        "idempotency_key":"review-page-once-0001"});
    let (refused, error) = p
        .agent
        .tool(&lab, "/mcp", "zack_write", check.clone())
        .await;
    assert!(error);
    assert_eq!(refused["error"]["code"], "forbidden");
    let (refused, error) = p.app.tool(&lab, "/mcp", "zack_write", check.clone()).await;
    assert!(error);
    assert_eq!(refused["error"]["code"], "forbidden");
    let signed = async || {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"zack_write","arguments":check}});
        let reply = lab
            .proven(
                &p.app.key,
                "POST",
                "/mcp",
                "application/json",
                body.to_string(),
                p.app.text("access_token"),
                &[
                    ("authorization", &p.app.bearer()),
                    ("accept", "application/json, text/event-stream"),
                ],
            )
            .await
            .is(200)
            .json();
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let checked = signed().await;
    assert_eq!(checked["data"]["review"]["checked_by"], json!(p.owner));
    assert_eq!(checked, signed().await);
    let get = json!({"op":"page.get","input":{"ref":"wiki:guide"}});
    let (page, error) = p.agent.tool(&lab, "/mcp", "zack_read", get).await;
    assert!(!error, "{page}");
    assert_eq!(page["data"]["review"], checked["data"]["review"]);
    let fact = json!({"op":"fact.record","idempotency_key":"record-once-00001","input":{
        "id":Id::new_v4(),"page":id,"kind":"correction","text":"Open on Mondays",
        "source_ref":"wiki:guide","source":"Notice","quote":"Open Monday","valid_from":Utc::now()}});
    let (made, error) = p.app.tool(&lab, "/mcp", "zack_write", fact).await;
    assert!(!error, "{made}");
    let list = json!({"op":"fact.list","input":{"page":id}});
    let (facts, error) = p.agent.tool(&lab, "/mcp", "zack_read", list).await;
    assert!(!error);
    let fact = &facts["data"]["items"][0];
    assert_eq!(fact["quote"], "Open Monday");
    assert_eq!(fact["source"], "Notice");
    assert_eq!(fact["kind"], "correction");
    assert_eq!(fact["source_ref"], format!("page:{id}"));
}
