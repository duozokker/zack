//! Only the Slack Web API is fake. Both workers use the runtime role.
use super::*;
use crate::{ServerConfig, webhooks};
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{Path, Query, State},
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use chrono::Utc;
use sqlx::{PgPool, postgres::PgConnectOptions};
use std::sync::Mutex;
use tokio::time::Instant;
use tower::ServiceExt;
use zack_core::{Core, Output};
const CANARY: &str = "synthetic-slack-canary";
#[derive(Default)]
struct Fake {
    posts: Vec<(Instant, Value)>,
    views: Vec<Value>,
    edits: Vec<Value>,
    error: u16,
    revoked: bool,
    deleted: bool,
    paged: bool,
    truncated: bool,
    fail_lookup: bool,
    duplicate: bool,
    slow: bool,
    fail_member: bool,
    fail_start: bool,
    changed_email: bool,
    replacement: bool,
    calls: usize,
    clock_skew: i64,
    lost_response: bool,
}
fn user(uid: &str, deleted: bool) -> Value {
    json!({"id":uid,"team_id":"T1","is_bot":false,"deleted":deleted,"profile":{"email":if uid=="UA"{"a@example.test"}else{"b@example.test"}}})
}
async fn fake(
    State(fake): State<Arc<Mutex<Fake>>>,
    Path(method): Path<String>,
    Query(q): Query<Value>,
    body: Bytes,
) -> Response {
    if method == "users.info" && fake.lock().unwrap().slow {
        tokio::time::sleep(Duration::from_millis(3200)).await;
    }
    let mut f = fake.lock().unwrap();
    f.calls += 1;
    let mut args: Value = serde_json::from_slice(&body).unwrap_or_default();
    let data = match method.as_str() {
        "oauth.v2.access" => {
            json!({"ok":true,"access_token":CANARY,"scope":SCOPES,"team":{"id":"T1"}})
        }
        "auth.test" if std::mem::take(&mut f.fail_start) => {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        "auth.test" => json!({"ok":true,"team_id":"T1","bot_id":"B1"}),
        "auth.revoke" => {
            f.revoked = true;
            json!({"ok":true,"revoked":true})
        }
        "users.list" if f.duplicate => {
            json!({"ok":true,"members":[user("UB",false),user("UC",false)]})
        }
        "users.list" if f.changed_email => {
            let mut members = vec![user("UB", false)];
            if f.replacement {
                let mut new = user("UA", false);
                new["id"] = json!("UC");
                members.push(new);
            }
            json!({"ok":true,"members":members})
        }
        "users.list" => json!({"ok":true,"members":[user("UA",false),user("UB",false)]}),
        "users.info" if std::mem::take(&mut f.fail_member) => {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        "users.info" if f.revoked => json!({"ok":false,"error":"token_revoked"}),
        "users.info" if f.changed_email && (q["user"] == "UA" || q["user"] == "UC") => {
            let mut member = user("UA", false);
            member["id"] = q["user"].clone();
            if q["user"] == "UA" {
                member["profile"]["email"] = json!("changed@example.test");
            }
            json!({"ok":true,"user":member})
        }
        "users.info" => json!({"ok":true,"user":user(q["user"].as_str().unwrap(),f.deleted)}),
        "conversations.open" => {
            json!({"ok":true,"channel":{"id":if args["users"]=="UA"{"DA"}else if args["users"]=="UC"{"DC"}else{"DB"}}})
        }
        "conversations.history" if std::mem::take(&mut f.fail_lookup) => {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        "conversations.history" if f.paged && (q["oldest"].is_null() || q["cursor"] != "next") => {
            json!({"ok":true,"has_more":true,"messages":vec![json!({"bot_id":"other"});100],"response_metadata":{"next_cursor":"next"}})
        }
        "conversations.history" => {
            let oldest = q["oldest"].as_str().unwrap_or("0").parse::<f64>().unwrap();
            json!({"ok":true,"has_more":f.truncated,"messages":f.posts.iter().filter(|(_,m)|m["channel"]==q["channel"] && m["ts"].as_str().unwrap().parse::<f64>().unwrap()>=oldest).map(|(_,m)|m).collect::<Vec<_>>()})
        }
        "views.open" => {
            f.views.push(args);
            json!({"ok":true,"view":{"id":"V1"}})
        }
        "chat.postMessage" => {
            match std::mem::take(&mut f.error) {
                429 => {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "73")], "")
                        .into_response();
                }
                503 => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                _ => {}
            }
            let ts = format!(
                "{}.{:06}",
                Utc::now().timestamp() + f.clock_skew,
                f.posts.len() + 1
            );
            args["ts"] = json!(ts);
            args["bot_id"] = json!("B1");
            f.posts.push((Instant::now(), args));
            if std::mem::take(&mut f.lost_response) {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            json!({"ok":true,"ts":ts})
        }
        "chat.update" => {
            let ts = args["ts"].clone();
            f.edits.push(args);
            json!({"ok":true,"ts":ts})
        }
        _ => panic!("unexpected method {method}"),
    };
    Json(data).into_response()
}
struct Lab {
    app: Arc<App>,
    db: PgPool,
    ws: Id,
    a: Principal,
    b: Principal,
    agent: Principal,
    fake: Arc<Mutex<Fake>>,
    cookie: String,
}
impl Lab {
    async fn new(url: &str) -> Self {
        let db = PgPool::connect(url).await.unwrap();
        zack_core::run_migrations(
            &db,
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations"),
        )
        .await
        .unwrap();
        let ws: Id = sqlx::query_scalar(
            "INSERT INTO workspaces(slug) VALUES('test-'||gen_random_uuid()) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let mut people: Vec<Principal> = vec![];
        for (name, kind, role, email) in [
            ("A", "human", "owner", Some("a@example.test")),
            ("B", "human", "member", Some("b@example.test")),
            ("worker", "agent", "member", None),
        ] {
            let owner = (kind == "agent").then(|| people[0].actor);
            let actor=sqlx::query_scalar("INSERT INTO actors(workspace_id,name,handle,kind,role,owner_id,verified_email) VALUES($1,$2,lower($2),$3,$4,$5,$6) RETURNING id")
                .bind(ws).bind(name).bind(kind).bind(role).bind(owner).bind(email).fetch_one(&db).await.unwrap();
            let connection=sqlx::query_scalar("INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'test','test','') RETURNING id")
                .bind(ws).bind(actor).fetch_one(&db).await.unwrap();
            people.push(Principal {
                workspace: ws,
                actor,
                connection,
                private: true,
            });
        }
        let [a, b, agent] = people[..].try_into().unwrap();
        let state = Arc::new(Mutex::new(Fake::default()));
        let api = Router::new()
            .route("/{method}", any(fake))
            .with_state(state.clone());
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(socket, api).await.unwrap();
        });
        let pool = PgPool::connect_with(
            url.parse::<PgConnectOptions>()
                .unwrap()
                .options([("role", "zack_runtime")]),
        )
        .await
        .unwrap();
        let core = Arc::new(Core::new(pool, Some(VaultRoot::new(1, [2; 32]))));
        let app = Arc::new(App {
            keys: crate::keys::KeyRing::new(core.root.as_ref()),
            home: Default::default(),
            limiter: Default::default(),
            mcp: Default::default(),
            taps: Default::default(),
            core,
            slack: Api { base, ..Api::new() },
            config: ServerConfig {
                workspace: Some(ws),
                slack_signing_secret: Some("local".into()),
                slack_client_id: Some("123".into()),
                slack_client_secret: Some("fake".into()),
                ..Default::default()
            },
        });
        let family = Id::new_v4();
        let session = app.keys.sign_token(
            "zack_ws_",
            &[
                ws.as_bytes().as_slice(),
                family.as_bytes(),
                a.connection.as_bytes(),
                Id::new_v4().as_bytes(),
            ]
            .concat(),
        );
        sqlx::query("INSERT INTO token_families(workspace_id,id,connection_id,current_digest,expires_at) VALUES($1,$2,$3,$4,now()+interval '1 hour')")
            .bind(ws).bind(family).bind(a.connection).bind(sha256(session.as_bytes()).as_slice()).execute(&db).await.unwrap();
        Self {
            app,
            ws,
            db,
            a,
            b,
            agent,
            fake: state,
            cookie: format!("zack_session={session}"),
        }
    }
    fn router(&self) -> Router {
        webhooks::routes()
            .merge(crate::health::routes())
            .with_state(self.app.clone())
    }
    async fn get(&self, url: &str, cookie: &str) -> Response {
        self.router()
            .oneshot(
                Request::get(url)
                    .header("cookie", cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    async fn install(&self) {
        let response = self.get("/api/slack/install", &self.cookie).await;
        assert_eq!(response.status(), 303);
        let state = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let callback = format!(
            "/api/slack/callback?code=local&state={}",
            state.split('=').nth(1).unwrap()
        );
        let cookie = format!("{}; {state}", self.cookie);
        let result = self.get(&callback, &cookie).await;
        assert_eq!(result.status(), 200);
        assert!(
            self.get(&callback, &cookie)
                .await
                .status()
                .is_client_error()
        );
        let stored: String = sqlx::query_scalar(
            "SELECT row_to_json(c)::text FROM connectors c WHERE workspace_id=$1",
        )
        .bind(self.ws)
        .fetch_one(&self.db)
        .await
        .unwrap();
        assert!(!stored.contains(CANARY));
    }
    async fn op(&self, p: Principal, name: &str, v: Value) -> Value {
        let input = zack_proto::operation(name)
            .unwrap()
            .parse(v.to_string().as_bytes(), true)
            .unwrap();
        let env = zack_core::Envelope {
            input,
            idempotency_key: Some(Id::new_v4().to_string()),
        };
        let Output::Public(value) = self
            .app
            .core
            .dispatch(p, env, Instant::now() + Duration::from_secs(12))
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
        else {
            panic!()
        };
        value
    }
    async fn issue(&self, person: Id) -> Id {
        let id = Id::new_v4();
        self.op(
            self.a,
            "issue.create",
            json!({"id":id,"mode":"commit","fields":{"title":"Deploy","assignee":person}}),
        )
        .await;
        id
    }
    async fn ask(&self) -> Id {
        let id = Id::new_v4();
        self.op(self.agent,"request.ask",json!({"id":id,"to":self.a.actor,"question":"Proceed?","options":["Yes","No"],"deadline":Utc::now()+chrono::Duration::hours(1)})).await;
        id
    }
    async fn press(&self, msg: &Value, uid: &str, nonce: &str) -> (StatusCode, Value) {
        let button = msg["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| &b["elements"][0])
            .find(|b| b["action_id"] == "zack.answer.0")
            .unwrap();
        let data = json!({"type":"block_actions","team":{"id":"T1"},"user":{"id":uid},"channel":{"id":msg["channel"]},
            "container":{"message_ts":msg["ts"]},"actions":[{"action_ts":nonce,"action_id":button["action_id"],
            "value":button["value"]}]});
        self.signed("/api/slack/actions", json!({"payload":data.to_string()}))
            .await
    }
    async fn signed(&self, path: &str, data: Value) -> (StatusCode, Value) {
        let body = data.to_string();
        let now = Utc::now().timestamp();
        use ring::hmac;
        let tag = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, b"local"),
            format!("v0:{now}:{body}").as_bytes(),
        );
        let result = self
            .router()
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .header("x-slack-request-timestamp", now)
                    .header(
                        "x-slack-signature",
                        format!("v0={}", hex::encode(tag.as_ref())),
                    )
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        (
            result.status(),
            serde_json::from_slice(&to_bytes(result.into_body(), 8192).await.unwrap()).unwrap(),
        )
    }
    async fn drain(&self) {
        for _ in 0..15 {
            if !tick(&self.app, self.ws).await.unwrap() {
                return;
            }
        }
        panic!("queue did not settle");
    }
    async fn sql(&self, q: &str) {
        sqlx::query(q)
            .bind(self.ws)
            .execute(&self.db)
            .await
            .unwrap();
    }
    async fn count(&self, clause: &str) -> i64 {
        sqlx::query_scalar(&format!(
            "SELECT count(*) FROM notification_outbox WHERE workspace_id=$1 AND {clause}"
        ))
        .bind(self.ws)
        .fetch_one(&self.db)
        .await
        .unwrap()
    }
    async fn enable(&mut self) {
        Arc::get_mut(&mut self.app).unwrap().config.slack_delivery =
            Some(format!("{},{}", self.a.actor, self.b.actor));
        start(&self.app).await.unwrap();
    }
}

#[tokio::test]
async fn oauth_cutover_blocker_and_one_tap_answer() {
    let url = std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    l.install().await;
    assert_eq!(start(&l.app).await.unwrap(), None);
    l.issue(l.b.actor).await;
    assert_eq!(l.count("status='skipped'").await, 1);
    // Simulate the pending legacy backlog as well as today's disabled rows.
    l.sql("UPDATE notification_outbox SET status='pending' WHERE workspace_id=$1")
        .await;
    l.ask().await;
    l.enable().await;
    assert_eq!(l.count("status='skipped'").await, 2);
    l.drain().await;
    assert!(l.fake.lock().unwrap().posts.is_empty());

    let work = l.issue(l.b.actor).await;
    let blocked = l.issue(l.a.actor).await;
    l.op(
        l.a,
        "issue.relate",
        json!({"id":work,"to":blocked,"relation":"blocks","expected":"1","remove":false}),
    )
    .await;
    l.op(l.agent,"session.beat",json!({"session_id":Id::new_v4(),"state":"waiting_for_human","listener":true,"issue":blocked})).await;
    let (one, two) = tokio::join!(tick(&l.app, l.ws), tick(&l.app, l.ws));
    assert_ne!(one.unwrap(), two.unwrap());
    assert_eq!(l.fake.lock().unwrap().posts[0].1["channel"], "DB");
    let since: i64 = sqlx::query_scalar("SELECT sync_seq FROM workspaces WHERE id=$1")
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap();
    let wait = l.op(
        l.agent,
        "request.wait",
        json!({"since":since.to_string(),"seconds":5}),
    );
    let solve = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        l.op(
            l.b,
            "issue.transition",
            json!({"id":work,"status":"done","expected":"2"}),
        )
        .await;
        let commit = Instant::now();
        l.drain().await;
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 2);
        assert_eq!(f.posts[1].1["channel"], "DA");
        assert_eq!(f.edits.len(), 1);
        assert_eq!(f.edits[0]["ts"], f.posts[0].1["ts"]);
        println!(
            "commit return to local Slack {:?}, one DM to A, one edit to B",
            f.posts[1].0 - commit
        );
    };
    let (page, ()) = tokio::join!(wait, solve);
    assert_eq!(page["items"][0]["subject"], format!("issue:{work}"));
    let request = l.ask().await;
    l.drain().await;
    let msg = l.fake.lock().unwrap().posts.last().unwrap().1.clone();
    assert_eq!(msg["blocks"][0]["text"]["text"], "Proceed?");
    assert_eq!(l.press(&msg, "UB", "1").await.0, 403);
    let (first, second) = tokio::join!(l.press(&msg, "UA", "2"), l.press(&msg, "UA", "2"));
    let results = [first.1["status"].clone(), second.1["status"].clone()];
    assert!(
        results.contains(&json!("answered")) && results.contains(&json!("duplicate")),
        "{results:?}"
    );
    assert_eq!(l.press(&msg, "UA", "3").await.1["status"], "stale");
    let answer = l
        .op(
            l.agent,
            "request.wait",
            json!({"since":since.to_string(),"id":request,"seconds":0}),
        )
        .await;
    assert_eq!(answer["current"]["text"], "Yes");
    assert_eq!(answer["items"].as_array().unwrap().len(), 1);
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 3);
    assert_eq!(l.fake.lock().unwrap().edits.len(), 2);
    assert_eq!(l.count("status='parked'").await, 0);

    let page = l.get("/slack", &l.cookie).await;
    let html =
        String::from_utf8(to_bytes(page.into_body(), 50000).await.unwrap().to_vec()).unwrap();
    let field = |name: &str| {
        html.split(&format!("name=\"{name}\" value=\""))
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
    };
    let body = format!(
        "action=disconnect&csrf={}&id={}&rev={}",
        field("csrf"),
        field("id"),
        field("rev")
    );
    let result = l
        .router()
        .oneshot(
            Request::post("/slack")
                .header("cookie", &l.cookie)
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(result.status(), 303);
    assert!(l.fake.lock().unwrap().revoked);
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT enabled AND slack_envelope IS NULL FROM connectors WHERE workspace_id=$1"
        )
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn environment_restart_retry_and_revocation() {
    let url = std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_bot_token = Some(CANARY.into());
    l.enable().await;
    l.ask().await;
    let job = claim(&l.app, l.ws).await.unwrap().unwrap();
    let ts = deliver(&l.app, &job).await.unwrap();
    // Drop the reply before the success commit. Restart and expire the lease.
    start(&l.app).await.unwrap();
    assert!(!tick(&l.app, l.ws).await.unwrap());
    l.sql("UPDATE notification_outbox SET claim_until=now() WHERE workspace_id=$1 AND status='claimed'").await;
    l.drain().await;
    assert_eq!(
        l.count(&format!("status='sent' AND provider_receipt='{ts}'"))
            .await,
        1
    );
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
    for failure in [429, 503] {
        l.ask().await;
        l.fake.lock().unwrap().error = failure;
        l.drain().await;
        assert_eq!(l.count("status='pending' AND available_at>now()").await, 1);
        if failure == 429 {
            assert_eq!(l.count("available_at>now()+interval '60 seconds'").await, 1);
            l.sql("UPDATE connectors SET slack_retry_at=now() WHERE workspace_id=$1")
                .await;
        }
        l.sql("UPDATE notification_outbox SET available_at=now() WHERE workspace_id=$1")
            .await;
        l.drain().await;
    }
    assert_eq!(l.fake.lock().unwrap().posts.len(), 3);
    l.ask().await;
    l.fake.lock().unwrap().deleted = true;
    l.drain().await;
    assert_eq!(
        l.count("status='parked' AND reason='user_unavailable'")
            .await,
        1
    );
    l.ask().await;
    l.fake.lock().unwrap().revoked = true;
    l.drain().await;
    assert_eq!(l.count("status='parked' AND reason='reconnect'").await, 1);
    assert_eq!(l.fake.lock().unwrap().posts.len(), 3);
    start(&l.app).await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT enabled AND slack_envelope IS NULL FROM connectors WHERE workspace_id=$1"
        )
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn restricted_rollout_quiet_hours_and_private_cards() {
    let url = std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    l.install().await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = Some(l.a.actor.to_string());
    start(&l.app).await.unwrap();
    l.issue(l.b.actor).await;
    l.drain().await;
    assert_eq!(l.count("reason='not_enabled'").await, 1);

    let form = |muted: bool| {
        let csrf = crate::html::csrf(&l.app, &l.a.connection.to_string(), "/slack");
        let body = format!(
            "action=save&csrf={csrf}&zone=UTC&start=00%3A00&end=00%3A00{}",
            if muted { "&muted=on" } else { "" }
        );
        l.router().oneshot(
            Request::post("/slack")
                .header("cookie", &l.cookie)
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    assert_eq!(form(true).await.unwrap().status(), 303);
    l.ask().await;
    l.drain().await;
    assert_eq!(l.count("reason='muted'").await, 1);
    assert_eq!(form(false).await.unwrap().status(), 303);
    l.sql(
        "UPDATE actors SET slack_start=(now() AT TIME ZONE 'UTC'-interval '1 hour')::time,
        slack_end=(now() AT TIME ZONE 'UTC'+interval '1 hour')::time WHERE workspace_id=$1",
    )
    .await;
    let q = l.ask().await;
    l.drain().await;
    assert_eq!(
        l.count("reason='quiet_hours' AND available_at>now() AND attempts=0")
            .await,
        1
    );
    l.op(
        l.agent,
        "request.stop",
        json!({"id":q,"expected":"1","reason":"resolved"}),
    )
    .await;
    assert!(
        !tick(&l.app, l.ws).await.unwrap(),
        "edit cannot overtake the original"
    );
    l.sql("UPDATE actors SET slack_start=slack_end WHERE workspace_id=$1")
        .await;
    l.sql("UPDATE notification_outbox SET available_at=now() WHERE workspace_id=$1")
        .await;
    l.drain().await;
    assert!(l.fake.lock().unwrap().posts.is_empty());

    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    let issue = Id::new_v4();
    l.op(
        l.a,
        "issue.create",
        json!({"id":issue,"mode":"commit","fields":{"scope":"private","title":"Hidden title"}}),
    )
    .await;
    l.op(l.agent,"request.ask",json!({"id":Id::new_v4(),"issue":issue,"to":l.a.actor,"question":"Hidden title?","options":["Hidden option"],"deadline":Utc::now()+chrono::Duration::hours(1)})).await;
    let (stop, rx) = watch::channel(false);
    let worker = tokio::spawn(run(l.app.clone(), rx));
    tokio::time::timeout(Duration::from_secs(8), async {
        while l.count("status='sent'").await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    worker.await.unwrap();
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    assert!(!f.posts[0].1.to_string().contains("Hidden"));
    assert!(!f.posts[0].1.to_string().contains("zack.answer"));
}

#[tokio::test]
async fn incomplete_history_root_rotation_and_signed_uninstall() {
    let url = std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    l.install().await;
    l.enable().await;
    l.ask().await;
    let job = claim(&l.app, l.ws).await.unwrap().unwrap();
    deliver(&l.app, &job).await.unwrap();
    // The provider truncated history without a continuation cursor.
    l.fake.lock().unwrap().truncated = true;
    l.fake.lock().unwrap().posts.clear();
    l.sql("UPDATE notification_outbox SET claim_until=now() WHERE workspace_id=$1")
        .await;
    l.drain().await;
    assert!(l.fake.lock().unwrap().posts.is_empty());
    assert_eq!(
        l.count("status='pending' AND reason='unknown_delivery'")
            .await,
        1
    );

    let mut rotation = VaultRoot::new(2, [3; 32]);
    rotation.previous_keys.push((1, [2; 32]));
    assert_eq!(
        crate::vault::rewrap(&l.app.core.pool, &rotation, Some(l.ws))
            .await
            .unwrap(),
        1
    );
    let new = VaultRoot::new(2, [3; 32]);
    crate::vault::check_root(&l.app.core.pool, &new, Some(l.ws))
        .await
        .unwrap();
    let row = sqlx::query("SELECT * FROM connectors WHERE workspace_id=$1")
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap();
    assert!(token(&new, &row).unwrap().expose() == CANARY);

    let uninstall = |id: &str, at: i64| json!({"team_id":"T1","event_id":id,"event_time":at,"event":{"type":"app_uninstalled"}});
    let now = Utc::now().timestamp();
    let old = uninstall("old", now - 60);
    assert_eq!(
        l.signed("/api/slack/events", old.clone()).await.1["status"],
        "accepted"
    );
    assert_eq!(
        l.signed("/api/slack/events", old).await.1["status"],
        "duplicate"
    );
    assert_eq!(
        l.signed("/api/slack/events", uninstall("current", now + 1))
            .await
            .1["status"],
        "accepted"
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT enabled AND slack_envelope IS NULL FROM connectors WHERE workspace_id=$1"
        )
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap()
    );
    for table in [
        "audit_events",
        "notification_outbox",
        "connector_deliveries",
        "sync_log",
    ] {
        let leaked:bool=sqlx::query_scalar(&format!("SELECT EXISTS(SELECT FROM {table} t WHERE workspace_id=$1 AND strpos(row_to_json(t)::text,$2)>0)"))
            .bind(l.ws).bind(CANARY).fetch_one(&l.db).await.unwrap();
        assert!(!leaked, "credential in {table}");
    }
}

#[path = "review.rs"]
mod review;

/// The agent can have gone on without the person. Slack does not repeat with what.
#[tokio::test]
async fn a_question_past_its_deadline_says_so() {
    let url = std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    l.install().await;
    l.enable().await;
    l.ask().await;
    l.sql(
        "UPDATE requests SET state='fallback',body=body||'{\"fallback\":\"I wait\"}' WHERE workspace_id=$1",
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    let post = f.posts[0].1.to_string();
    assert!(post.contains("Proceed? The deadline has passed. If the agent already went on"));
    assert!(!post.contains("I wait"), "{post}");
}
