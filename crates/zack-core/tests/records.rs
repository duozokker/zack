//! Putting records away and back, the order a person gives them, and projects that go quiet.
//! Everything runs through the dispatcher as the runtime role. Each test owns a fresh workspace.
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeMap, path::Path, str::FromStr, time::Duration};
use tokio::time::Instant;
use zack_core::{Core, Envelope, Output, Principal, auth, sweep, sync};
use zack_proto::{ErrorCode::*, *};
use zack_vault::VaultRoot;

fn url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into())
}
fn migrations() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations")
}
fn id() -> String {
    Id::new_v4().to_string()
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}
fn day(ahead: i64) -> String {
    (chrono::Utc::now().date_naive() + chrono::Duration::days(ahead)).to_string()
}
fn hour(ahead: i64) -> Value {
    json!(chrono::Utc::now() + chrono::Duration::hours(ahead))
}

struct World {
    admin: PgPool,
    core: Core,
    ws: Id,
    ada: Principal,
    agent: Principal,
    bob: Principal,
}
impl World {
    async fn new() -> Self {
        let admin = PgPoolOptions::new()
            .max_connections(3)
            .connect(&url())
            .await
            .expect("local Postgres");
        zack_core::run_migrations(&admin, &migrations())
            .await
            .unwrap();
        let slug = format!("records-{}", Id::new_v4());
        let ada = auth::bootstrap_workspace(&admin, &slug, "Ada", "ada@example.test")
            .await
            .unwrap();
        let options = sqlx::postgres::PgConnectOptions::from_str(&url())
            .unwrap()
            .options([("role", "zack_runtime")]);
        let runtime = PgPoolOptions::new()
            .max_connections(6)
            .connect_with(options)
            .await
            .unwrap();
        let mut world = Self {
            admin,
            core: Core::new(runtime, Some(VaultRoot::new(1, [7; 32]))),
            ws: ada.workspace,
            ada,
            agent: ada,
            bob: ada,
        };
        world.bob = world.actor("bob", None).await;
        world.agent = world.actor("ada-agent", Some(ada.actor)).await;
        // Most of a workspace is alive, or the sweep would ask before it puts anything away.
        world.busy(2).await;
        world
    }
    async fn busy(&self, many: usize) {
        for _ in 0..many {
            let plan = json!({"name":"Busy","target_date":"2099-01-01","lead_id":null});
            self.project(plan).await;
        }
    }
    async fn actor(&self, handle: &str, owner: Option<Id>) -> Principal {
        let actor: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,owner_id)
             VALUES($1,$2,$2,CASE WHEN $3::uuid IS NULL THEN 'human' ELSE 'agent' END,$3) RETURNING id",
        )
        .bind(self.ws)
        .bind(handle)
        .bind(owner)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        let connection = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'test','test','') RETURNING id",
        )
        .bind(self.ws)
        .bind(actor)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        Principal {
            workspace: self.ws,
            actor,
            connection,
            private: true,
        }
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        self.send(who, op, input, id()).await
    }
    /// The same key again asks for the answer of the first time.
    async fn send(
        &self,
        who: Principal,
        op: &str,
        input: Value,
        key: String,
    ) -> Result<Value, ErrorCode> {
        let known = operation(op).unwrap();
        let input = known.parse(input.to_string().as_bytes(), who.private)?;
        let envelope = Envelope {
            input,
            idempotency_key: (known.kind != Kind::Read).then_some(key),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("{op}: unexpected secret"),
        }
    }
    async fn ok(&self, who: Principal, op: &str, input: Value) -> Value {
        let shown = input.to_string();
        self.call(who, op, input)
            .await
            .unwrap_or_else(|e| panic!("{op} failed with {e:?}: {shown}"))
    }
    async fn err(&self, who: Principal, op: &str, input: Value) -> ErrorCode {
        let shown = input.to_string();
        match self.call(who, op, input).await {
            Err(e) => e,
            Ok(v) => panic!("{op} was accepted: {shown} -> {v}"),
        }
    }
    async fn issue(&self, fields: Value) -> Value {
        let input = json!({"id":id(),"fields":fields,"mode":"commit"});
        self.ok(self.ada, "issue.create", input).await["value"].clone()
    }
    async fn patch(&self, issue: &Value, patch: Value) -> Result<Value, ErrorCode> {
        let input = json!({"id":issue["id"],"expected":issue["rev"],"patch":patch});
        let done = self.call(self.ada, "issue.update", input).await?;
        Ok(done["value"].clone())
    }
    async fn get(&self, issue: &Value) -> Value {
        let input = json!({"ref":format!("issue:{}", s(&issue["id"]))});
        self.ok(self.ada, "issue.get", input).await
    }
    async fn project(&self, extra: Value) -> Value {
        let slug = format!("p{}", Id::new_v4().simple());
        let mut input = json!({"id":id(),"expected":"0","name":"Website","slug":slug,"tier":"firma",
            "health":"unknown","archived":false,"lead_id":self.bob.actor});
        merge(&mut input, extra);
        input.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        self.ok(self.ada, "project.save", input).await
    }
    async fn projects(&self, archived: bool) -> Vec<Value> {
        let page = self
            .ok(self.ada, "project.list", json!({"archived":archived}))
            .await;
        let mut items = page["items"].as_array().unwrap().clone();
        items.retain(|p| p["name"] != "Busy");
        items
    }
    /// The newest event about a record.
    async fn event(&self, kind: &str, record: &Value) -> Value {
        let input = json!({"subject":format!("{kind}:{}", s(&record["id"])),"limit":1});
        self.ok(self.ada, "event.list", input).await["items"][0].clone()
    }
    async fn undo(&self, who: Principal, event: &Value) -> Result<Value, ErrorCode> {
        self.call(who, "event.undo", json!({"event_id":event["id"]}))
            .await
    }
    async fn listed(&self, input: Value) -> Vec<String> {
        let page = self.ok(self.ada, "issue.list", input).await;
        let items = page["items"].as_array().unwrap();
        assert_eq!(page["total_count"], items.len());
        items.iter().map(|i| s(&i["title"]).to_owned()).collect()
    }
    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.ws)
            .execute(&self.admin)
            .await
            .unwrap();
    }
    async fn sweep(&self) -> u32 {
        let report = sweep::sweep_workspace(&self.core, self.ws).await.unwrap();
        assert_eq!(report.failed, 0);
        report.projects
    }
    /// Everything that happened so far happened this many hours ago.
    async fn age(&self, hours: i64) {
        for sql in [
            "UPDATE audit_events SET created_at=now()-make_interval(hours=>$2) WHERE workspace_id=$1",
            "UPDATE projects SET quiet_from=now()-make_interval(hours=>$2) WHERE workspace_id=$1",
            "UPDATE requests SET updated_at=now()-make_interval(hours=>$2) WHERE workspace_id=$1",
        ] {
            sqlx::query(sql)
                .bind(self.ws)
                .bind(hours as i32)
                .execute(&self.admin)
                .await
                .unwrap();
        }
    }
    async fn signals(&self, kind: &str) -> Vec<Value> {
        let rows: Vec<Value> = sqlx::query_scalar(
            "SELECT x FROM sync_log,jsonb_array_elements(signals) x WHERE workspace_id=$1 AND x->>'subject' LIKE $2||':%' ORDER BY sync_seq",
        )
        .bind(self.ws)
        .bind(kind)
        .fetch_all(&self.admin)
        .await
        .unwrap();
        rows
    }
}
fn merge(into: &mut Value, extra: Value) {
    for (k, v) in extra.as_object().unwrap() {
        into[k] = v.clone();
    }
}
const TWO_WEEKS: i64 = 14 * 24;

/// What a client holds that loaded once and has followed every commit since.
#[derive(Clone)]
struct Client {
    who: Principal,
    rows: BTreeMap<(String, String), Value>,
    epoch: Seq,
    through: Seq,
}
impl Client {
    async fn load(w: &World, who: Principal) -> Self {
        let page = sync::sync_page(&w.core.pool, who, Seq::ZERO, None, Some(500), None)
            .await
            .unwrap();
        assert!(!page.more);
        let rows = page.objects.unwrap();
        Self {
            who,
            rows: rows
                .into_iter()
                .map(|r| ((r.kind.clone(), r.id.to_string()), json!(r)))
                .collect(),
            epoch: page.epoch,
            through: page.through,
        }
    }
    /// Follow every new commit, and compare with somebody who starts fresh.
    async fn follow(&mut self, w: &World) {
        loop {
            let page = sync::sync_page(
                &w.core.pool,
                self.who,
                self.through,
                Some(self.epoch),
                Some(500),
                None,
            )
            .await;
            // After a change of what may be read, the server sends everything anew.
            if page == Err(CursorExpired) {
                *self = Self::load(w, self.who).await;
                return;
            }
            let page = page.unwrap();
            for change in page.frames.unwrap().into_iter().flat_map(|f| f.changes) {
                match change {
                    Delta::Upsert { row } => {
                        let key = (row.kind.clone(), row.id.to_string());
                        self.rows.insert(key, json!(row));
                    }
                    Delta::Remove { kind, id, .. } => {
                        self.rows.remove(&(kind, id.to_string()));
                    }
                }
            }
            self.through = page.through;
            if !page.more {
                break;
            }
        }
        let fresh = Self::load(w, self.who).await;
        assert_eq!(self.through, fresh.through);
        for key in fresh.rows.keys().chain(self.rows.keys()) {
            assert_eq!(self.rows.get(key), fresh.rows.get(key), "{key:?}");
        }
    }
    /// What the server sends next, without taking it in: each record, and whether it goes.
    async fn news(&self, w: &World) -> Vec<(String, bool)> {
        let known = Some(self.epoch);
        let page = sync::sync_page(&w.core.pool, self.who, self.through, known, Some(500), None)
            .await
            .unwrap();
        let changes = page.frames.unwrap().into_iter().flat_map(|f| f.changes);
        changes
            .map(|c| match c {
                Delta::Upsert { row } => (row.kind, false),
                Delta::Remove { kind, .. } => (kind, true),
            })
            .collect()
    }
    fn data(&self, kind: &str, id: &Value) -> &Value {
        &self.rows[&(kind.to_owned(), s(id).to_owned())]["data"]
    }
    fn has(&self, kind: &str, record: &Value) -> bool {
        self.rows
            .contains_key(&(kind.into(), s(&record["id"]).into()))
    }
    fn number_of(&self, kind: &str) -> usize {
        self.rows.keys().filter(|(k, _)| k == kind).count()
    }
}

#[tokio::test]
async fn small_records_go_away_and_come_back() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let mut bob = Client::load(&w, w.bob).await;
    for (op, kind, fields) in [
        (
            "milestone.save",
            "milestone",
            json!({"project":project["id"],"name":"Beta","due_on":"2030-01-01"}),
        ),
        (
            "cycle.save",
            "cycle",
            json!({"project":project["id"],"name":"May","start":"2030-05-01","end":"2030-06-01"}),
        ),
        ("label.save", "label", json!({"name":"bug","color":"red"})),
        (
            "view.save",
            "saved_view",
            json!({"name":"Mine","filter":{},"layout":"list","visibility":"workspace"}),
        ),
    ] {
        let save = |record: &Value, archived: Option<bool>| {
            let mut input = fields.clone();
            merge(
                &mut input,
                json!({"id":record["id"],"expected":record["rev"]}),
            );
            if let Some(archived) = archived {
                input["archived"] = archived.into();
            }
            input
        };
        let new = json!({"id":id(),"rev":"0"});
        assert_eq!(
            w.err(w.ada, op, save(&new, Some(true))).await,
            NotFound,
            "{op}"
        );
        let made = w.ok(w.ada, op, save(&new, None)).await;
        assert!(made.get("archived").is_none(), "{made}");
        bob.follow(&w).await;
        assert!(bob.has(kind, &made));

        for archived in [true, false] {
            assert_eq!(
                w.err(w.agent, op, save(&made, Some(archived))).await,
                Forbidden,
                "{op}"
            );
        }
        let stale = json!({"id":made["id"],"rev":"9"});
        assert_eq!(
            w.err(w.ada, op, save(&stale, Some(true))).await,
            StaleRevision,
            "{op}"
        );

        let gone = w.ok(w.ada, op, save(&made, Some(true))).await;
        assert_eq!(
            (&gone["archived"], &gone["rev"]),
            (&json!(true), &json!("2")),
            "{op}"
        );
        bob.follow(&w).await;
        assert!(
            !bob.has(kind, &made),
            "{op}: a client that was there lets go of it"
        );
        // Until somebody brings it back it is not there, not even for its last revision.
        assert_eq!(w.err(w.ada, op, save(&gone, None)).await, NotFound, "{op}");
        assert_eq!(
            w.err(w.ada, op, save(&gone, Some(true))).await,
            NotFound,
            "{op}"
        );
        assert_eq!(
            w.err(w.agent, op, save(&gone, Some(false))).await,
            Forbidden,
            "{op}"
        );
        assert_eq!(
            w.err(w.ada, op, save(&made, Some(false))).await,
            StaleRevision,
            "{op}"
        );

        let archiving = w.event(kind, &made).await;
        assert_eq!(archiving["undoable"], true);
        assert_eq!(w.undo(w.agent, &archiving).await, Err(Forbidden), "{op}");
        w.undo(w.bob, &archiving).await.unwrap();
        bob.follow(&w).await;
        assert!(bob.has(kind, &made), "{op}: undo brings it back");
        assert_eq!(
            w.undo(w.bob, &archiving).await,
            Err(InvalidTransition),
            "{op}"
        );

        let live = json!({"id":made["id"],"rev":"3"});
        let gone = w.ok(w.ada, op, save(&live, Some(true))).await;
        let back = w.ok(w.bob, op, save(&gone, Some(false))).await;
        assert!(back.get("archived").is_none());
        bob.follow(&w).await;
        assert!(bob.has(kind, &made), "{op}: so does the switch");
        // Bringing it back can be taken back as well.
        let returning = w.event(kind, &made).await;
        w.undo(w.ada, &returning).await.unwrap();
        bob.follow(&w).await;
        assert!(!bob.has(kind, &made), "{op}");
    }
}

#[tokio::test]
async fn an_archived_label_gives_its_name_back() {
    let w = World::new().await;
    let save =
        |id: &str, expected: &str| json!({"id":id,"expected":expected,"name":"bug","color":"red"});
    let (first, second) = (id(), id());
    w.ok(w.ada, "label.save", save(&first, "0")).await;
    assert_eq!(
        w.err(w.ada, "label.save", save(&second, "0")).await,
        InvalidInput
    );
    let mut away = save(&first, "1");
    away["archived"] = true.into();
    w.ok(w.ada, "label.save", away).await;
    w.ok(w.ada, "label.save", save(&second, "0")).await;
    let mut back = save(&first, "2");
    back["archived"] = false.into();
    assert_eq!(w.err(w.ada, "label.save", back.clone()).await, InvalidInput);
    back["name"] = "defect".into();
    w.ok(w.ada, "label.save", back).await;
}

#[tokio::test]
async fn a_private_record_of_somebody_else_is_not_there() {
    let w = World::new().await;
    let secret = w.issue(json!({"title":"Mine","scope":"private"})).await;
    let archive = |rev: &str, archived: bool| json!({"id":secret["id"],"expected":rev,"patch":{"archived":archived}});
    assert_eq!(
        w.err(w.bob, "issue.update", archive("1", true)).await,
        NotFound
    );
    w.ok(w.ada, "issue.update", archive("1", true)).await;
    assert_eq!(
        w.err(w.bob, "issue.update", archive("2", false)).await,
        NotFound
    );
    let archiving = w.event("issue", &secret).await;
    assert_eq!(w.undo(w.bob, &archiving).await, Err(NotFound));
    let list = json!({"archived":true});
    assert_eq!(
        w.ok(w.bob, "issue.list", list.clone()).await["total_count"],
        0
    );
    assert_eq!(w.listed(list).await, ["Mine"]);

    let view = id();
    let save = |rev: &str, archived: bool| {
        json!({"id":view,"expected":rev,"name":"Mine","filter":{},"layout":"list",
        "visibility":"private","archived":archived})
    };
    w.ok(w.ada, "view.save", save("0", false)).await;
    assert_eq!(w.err(w.bob, "view.save", save("1", true)).await, NotFound);
    w.ok(w.ada, "view.save", save("1", true)).await;
    assert_eq!(w.err(w.bob, "view.save", save("2", false)).await, NotFound);
    w.ok(w.ada, "view.save", save("2", false)).await;
}

#[tokio::test]
async fn an_issue_leaves_with_everything_on_it_and_comes_back_whole() {
    let w = World::new().await;
    let (project, label, connector) = (w.project(json!({})).await, id(), id());
    w.ok(
        w.ada,
        "label.save",
        json!({"id":label,"expected":"0","name":"bug","color":"red"}),
    )
    .await;
    let mut page = json!({"id":id(),"expected":"0","slug":"notes","title":"Notes","markdown":"Nothing yet.",
        "purpose":"knowledge","scope":"workspace"});
    w.ok(w.ada, "page.save", page.clone()).await;
    let other = w.issue(json!({"title":"Other"})).await;
    let i = w
        .issue(json!({"title":"Rare words","body":"[[notes]]","project":project["id"],"labels":[label]}))
        .await;
    assert_eq!(i["number"], 2);
    (page["expected"], page["markdown"]) = (json!("1"), json!("See [[Z-2]]."));
    w.ok(w.ada, "page.save", page).await;
    let child = w.issue(json!({"title":"Child","parent":i["id"]})).await;
    let comment = json!({"id":id(),"issue":i["id"],"body":"Look at [[notes]] too"});
    w.ok(w.bob, "issue.comment", comment).await;
    let related =
        json!({"id":i["id"],"expected":"1","to":other["id"],"relation":"blocks","remove":false});
    w.ok(w.ada, "issue.relate", related).await;
    sqlx::query(
        "WITH c AS (INSERT INTO connectors(workspace_id,id,provider,external_account_id,config,credential_handle)
           VALUES($1,$2::uuid,'github',$2,'{\"type\":\"github\"}','') RETURNING id)
         INSERT INTO pr_links(workspace_id,connector_id,repo_id,pr_number,issue_id,state,url,head_sha,provider_updated_at)
           SELECT $1,id,'1',1,$3::uuid,'open','https://example.test/1','',now() FROM c",
    )
    .bind(w.ws)
    .bind(&connector)
    .bind(s(&i["id"]))
    .execute(&w.admin)
    .await
    .unwrap();
    // Only what a connector wrote through its own setup reads back, and that is not the point here.
    w.sql("UPDATE connectors SET archived_at=now() WHERE workspace_id=$1")
        .await;

    let whole = w.get(&i).await;
    assert_eq!(whole["relations"].as_array().unwrap().len(), 1);
    let mut clients = [
        Client::load(&w, w.bob).await,
        Client::load(&w, w.agent).await,
    ];
    let start = clients[0].clone();
    let count = |c: &Client| {
        ["comment", "issue_relation", "pr_link", "memory_edge"].map(|k| c.number_of(k))
    };
    assert_eq!(count(&start)[..3], [1, 1, 1]);
    assert!(count(&start)[3] >= 3, "{:?}", count(&start));

    for way in ["undo", "switch"] {
        let now = w.get(&i).await;
        assert_eq!(w.get(&other).await["blocked"], true);
        let gone = w.patch(&now, json!({"archived":true})).await.unwrap();
        assert_eq!(gone["archived"], true);
        assert_eq!(gone["labels"], json!([label]));
        for client in &mut clients {
            client.follow(&w).await;
            assert!(!client.has("issue", &i));
            assert_eq!(count(client), [0, 0, 0, 0], "nothing hangs in the air");
            // The child stays where it was. Its parent is just not there to stand under.
            assert!(client.has("issue", &child));
        }
        let lone = w.get(&child).await;
        assert_eq!(lone["parent"], i["id"]);
        assert!(
            w.get(&other).await.get("blocked").is_none(),
            "what is away blocks nothing"
        );
        assert_eq!(
            w.err(w.ada, "issue.get", json!({"ref":"Z-2"})).await,
            NotFound
        );
        assert_eq!(
            w.err(
                w.ada,
                "issue.comment",
                json!({"id":id(),"issue":i["id"],"body":"?"})
            )
            .await,
            NotFound
        );
        assert_eq!(w.listed(json!({})).await, ["Other", "Child"]);
        assert_eq!(w.listed(json!({"archived":true})).await, ["Rare words"]);
        assert_eq!(
            w.listed(json!({"archived":true,"filter":{"labels":[label]}}))
                .await,
            ["Rare words"]
        );
        assert_eq!(
            w.listed(json!({"archived":true,"filter":{"include_drafts":true}}))
                .await,
            ["Rare words"]
        );
        let found = json!({"query":"rare words"});
        assert_eq!(w.ok(w.ada, "search", found.clone()).await["total_count"], 0);

        if way == "undo" {
            let event = w.event("issue", &i).await;
            assert_eq!(w.undo(w.agent, &event).await, Err(Forbidden));
            w.undo(w.bob, &event).await.unwrap();
        } else {
            let back = json!({"id":i["id"],"expected":gone["rev"],"patch":{"archived":false}});
            assert_eq!(
                w.err(w.agent, "issue.update", back.clone()).await,
                Forbidden
            );
            w.ok(w.bob, "issue.update", back).await;
        }
        for client in &mut clients {
            client.follow(&w).await;
        }
        assert_eq!(
            count(&clients[0]),
            count(&start),
            "{way}: everything is back"
        );
        let mut again = w.get(&i).await;
        for field in ["rev", "updated_at"] {
            again[field] = whole[field].clone();
        }
        assert_eq!(again, whole, "{way}");
        assert_eq!(
            w.ok(w.ada, "search", found).await["items"][0]["title"],
            "Rare words"
        );
        assert_eq!(w.get(&other).await["blocked"], true);
    }
}

#[tokio::test]
async fn an_issue_is_archived_by_people_and_only_at_its_current_revision() {
    let w = World::new().await;
    let i = w.issue(json!({"title":"One"})).await;
    let input = |rev: &str, archived: bool| json!({"id":i["id"],"expected":rev,"patch":{"archived":archived}});
    for archived in [true, false] {
        assert_eq!(
            w.err(w.agent, "issue.update", input("1", archived)).await,
            Forbidden
        );
    }
    assert_eq!(
        w.err(w.ada, "issue.update", input("7", true)).await,
        StaleRevision
    );
    let gone = w.patch(&i, json!({"archived":true})).await.unwrap();
    assert_eq!(gone["rev"], "2");
    assert_eq!(
        w.err(w.ada, "issue.update", input("2", true)).await,
        NotFound
    );
    assert_eq!(w.patch(&gone, json!({"title":"Two"})).await, Err(NotFound));
    assert_eq!(
        w.err(w.ada, "issue.update", input("1", false)).await,
        StaleRevision
    );
    // Coming back and changing on the way is one step, and undo takes back all of it.
    let back = w
        .patch(&gone, json!({"archived":false,"title":"Two"}))
        .await
        .unwrap();
    assert_eq!(back["title"], "Two");
    let returning = w.event("issue", &i).await;
    w.undo(w.ada, &returning).await.unwrap();
    assert_eq!(w.listed(json!({"archived":true})).await, ["One"]);
}

#[tokio::test]
async fn an_open_question_keeps_an_issue_here() {
    let w = World::new().await;
    let i = w.issue(json!({"title":"One"})).await;
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":i["id"],"question":"Blue?","fallback":"Blue","deadline":hour(2)});
    let asked = w.ok(w.agent, "request.ask", ask.clone()).await;
    assert_eq!(
        w.patch(&i, json!({"archived":true})).await,
        Err(InvalidTransition)
    );
    let answer =
        json!({"id":asked["id"],"expected":asked["rev"],"reply":{"type":"answer","text":"Red"}});
    w.ok(w.bob, "request.answer", answer).await;
    let i = w.get(&i).await;
    let gone = w.patch(&i, json!({"archived":true})).await.unwrap();

    // The same holds for taking back that it came back.
    let back = w.patch(&gone, json!({"archived":false})).await.unwrap();
    let returning = w.event("issue", &back).await;
    let mut late = ask;
    merge(&mut late, json!({"id":id()}));
    w.ok(w.agent, "request.ask", late).await;
    assert_eq!(w.undo(w.ada, &returning).await, Err(InvalidTransition));
    // Nobody can answer any more once the time is over.
    w.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1 AND state NOT IN ('answered','delivered')")
        .await;
    w.undo(w.ada, &returning).await.unwrap();
    assert_eq!(w.listed(json!({"archived":true})).await, ["One"]);
    sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
}

#[tokio::test]
async fn what_an_issue_already_names_may_be_archived() {
    let w = World::new().await;
    let (project, elsewhere) = (w.project(json!({})).await, w.project(json!({})).await);
    let in_project = |extra: Value| {
        let mut fields = json!({"project":project["id"]});
        merge(&mut fields, extra);
        fields
    };
    let small = [
        ("label.save", "labels", json!({"name":"bug","color":"red"})),
        (
            "milestone.save",
            "milestone",
            in_project(json!({"name":"Beta"})),
        ),
        (
            "cycle.save",
            "cycle",
            in_project(json!({"name":"May","start":"2030-05-01","end":"2030-06-01"})),
        ),
    ];
    let mut names = vec![];
    for (op, field, fields) in small {
        let mut input = fields;
        merge(&mut input, json!({"id":id(),"expected":"0"}));
        let made = w.ok(w.ada, op, input.clone()).await;
        merge(&mut input, json!({"expected":"1","archived":true}));
        let value = if field == "labels" {
            json!([made["id"]])
        } else {
            made["id"].clone()
        };
        names.push((field, value, Some((op, input))));
    }
    let parent = w.issue(in_project(json!({"title":"Parent"}))).await;
    names.push(("parent", parent["id"].clone(), None));
    let fresh = id();
    w.ok(
        w.ada,
        "label.save",
        json!({"id":fresh,"expected":"0","name":"new","color":"red"}),
    )
    .await;

    for (field, value, archive) in names {
        let i = w
            .issue(in_project(json!({"title":"One",field:value})))
            .await;
        match archive {
            Some((op, input)) => drop(w.ok(w.ada, op, input).await),
            None => drop(w.patch(&parent, json!({"archived":true})).await.unwrap()),
        }
        let i = w
            .patch(&i, json!({"title":"Two"}))
            .await
            .unwrap_or_else(|e| panic!("{field}: {e:?}"));
        assert_eq!(i[field], value);
        let input = json!({"id":i["id"],"expected":i["rev"],"status":"todo"});
        let i = w.ok(w.ada, "issue.transition", input).await;
        // The same value again is no change. One more label is, and the old one may stay.
        let i = w.patch(&i, json!({field:value})).await.unwrap();
        let i = if field == "labels" {
            w.patch(&i, json!({"labels":[value[0],fresh]}))
                .await
                .unwrap()
        } else {
            i
        };
        let bare = w.issue(in_project(json!({"title":"Bare"}))).await;
        assert_eq!(
            w.patch(&bare, json!({field:value})).await,
            Err(NotFound),
            "{field}: not anew"
        );
        let create = json!({"id":id(),"fields":in_project(json!({"title":"New",field:value})),"mode":"commit"});
        assert_eq!(
            w.err(w.ada, "issue.create", create).await,
            NotFound,
            "{field}"
        );
        // Another project has to fit to what stays, archived or not.
        if field != "labels" {
            let moved = w.patch(&i, json!({"project":elsewhere["id"]})).await;
            assert_eq!(moved, Err(InvalidInput), "{field}");
        }
        w.patch(
            &i,
            json!({"project":elsewhere["id"],"milestone":null,"cycle":null,"parent":null}),
        )
        .await
        .unwrap();
    }

    // Privacy looks at the parent as well, even at one that is away.
    let secret = w.issue(json!({"title":"Secret","scope":"private"})).await;
    let child = w
        .issue(json!({"title":"Child","scope":"private","parent":secret["id"]}))
        .await;
    w.patch(&secret, json!({"archived":true})).await.unwrap();
    assert_eq!(
        w.patch(&child, json!({"scope":"workspace"})).await,
        Err(Forbidden)
    );
}

#[tokio::test]
async fn a_list_follows_priority_then_place() {
    let w = World::new().await;
    let mut made = vec![];
    for (title, priority) in [
        ("a", "high"),
        ("b", "high"),
        ("c", "high"),
        ("d", "low"),
        ("e", "none"),
    ] {
        made.push(w.issue(json!({"title":title,"priority":priority})).await);
    }
    assert_eq!(
        made.iter()
            .map(|i| i["position"].as_f64().unwrap())
            .collect::<Vec<_>>(),
        [1.0, 2.0, 3.0, 4.0, 5.0]
    );
    assert_eq!(w.listed(json!({})).await, ["a", "b", "c", "d", "e"]);
    let created = w.event("issue", &made[0]).await;
    assert!(
        !created["changes"].to_string().contains("position"),
        "{created}"
    );

    let mut bob = Client::load(&w, w.bob).await;
    let behind = |i: &Value| json!({"after":i["id"]});
    let c = w.patch(&made[2], behind(&made[0])).await.unwrap();
    assert_eq!((&c["position"], &c["rev"]), (&json!(1.5), &json!("2")));
    assert_eq!(w.listed(json!({})).await, ["a", "c", "b", "d", "e"]);
    bob.follow(&w).await;
    // The history names the neighbors and no number.
    let moved = w.event("issue", &c).await;
    assert_eq!(moved["changes"].as_array().unwrap().len(), 1, "{moved}");
    let change = &moved["changes"][0];
    assert_eq!(
        (&change["field"], &change["before"], &change["after"]),
        (&json!("after"), &made[1]["id"], &made[0]["id"])
    );
    let d = json!({"priority":"high","after":c["id"]});
    w.patch(&made[3], d).await.unwrap();
    assert_eq!(w.listed(json!({})).await, ["a", "c", "d", "b", "e"]);
    // Before the first and behind the last.
    let e = w
        .patch(&made[4], json!({"priority":"high","first":true}))
        .await
        .unwrap();
    assert_eq!(w.listed(json!({})).await, ["e", "a", "c", "d", "b"]);
    let e = w.patch(&e, behind(&made[1])).await.unwrap();
    assert_eq!(w.listed(json!({})).await, ["a", "c", "d", "b", "e"]);
    // A new one comes last, also behind one that went past every number.
    w.issue(json!({"title":"f","priority":"high"})).await;
    let g = w.issue(json!({"title":"g","priority":"high"})).await;
    w.patch(&e, behind(&g)).await.unwrap();
    w.issue(json!({"title":"h","priority":"high"})).await;
    let order = ["a", "c", "d", "b", "f", "g", "e", "h"];
    assert_eq!(w.listed(json!({})).await, order);
    w.undo(w.bob, &moved).await.unwrap();
    let order = ["a", "d", "b", "c", "f", "g", "e", "h"];
    assert_eq!(w.listed(json!({})).await, order);
    bob.follow(&w).await;

    let a = w.get(&made[0]).await;
    let both = json!({"after":g["id"],"first":true});
    for wrong in [both, behind(&a), json!({"first":false})] {
        assert_eq!(
            w.patch(&a, wrong.clone()).await,
            Err(InvalidInput),
            "{wrong}"
        );
    }
    // Nobody finds out that way what they cannot see.
    let secret = json!({"id":id(),"fields":{"title":"Hers","scope":"private"},"mode":"commit"});
    w.ok(w.bob, "issue.create", secret.clone()).await;
    for unknown in [&secret, &json!({"id":id()})] {
        assert_eq!(w.patch(&a, behind(unknown)).await, Err(NotFound));
    }
}

/// The names of the issues in the list, in order.
async fn line(w: &World) -> String {
    w.listed(json!({})).await.concat()
}
async fn three(w: &World) -> [Value; 3] {
    let mut made = vec![];
    for title in ["A", "B", "C"] {
        made.push(w.issue(json!({"title":title})).await);
    }
    made.try_into().unwrap()
}
/// As if the server had made room everywhere.
const SPREAD: &str = "UPDATE issues SET position=position*1000-7 WHERE workspace_id=$1";

#[tokio::test]
async fn undo_puts_an_issue_back_between_its_neighbors() {
    let w = World::new().await;
    let [a, b, c] = three(&w).await;
    let behind = |i: &Value| json!({"after":i["id"]});
    let a = w.patch(&a, behind(&b)).await.unwrap();
    assert_eq!(line(&w).await, "BAC");
    let first = w.event("issue", &a).await;
    assert!(first["changes"][0]["before"].is_null(), "it was on top");
    w.sql(SPREAD).await;
    // Two moves come back in the opposite order, and only so.
    let a = w.patch(&a, behind(&c)).await.unwrap();
    let second = w.event("issue", &a).await;
    assert_eq!(line(&w).await, "BCA");
    assert_eq!(w.undo(w.ada, &first).await, Err(StaleRevision));
    w.undo(w.ada, &second).await.unwrap();
    assert_eq!(line(&w).await, "BAC");
    w.undo(w.bob, &first).await.unwrap();
    assert_eq!(line(&w).await, "ABC");

    // The neighbor of then went away, or up. Whatever came before it is next.
    for gone in [json!({"archived":true}), json!({"priority":"urgent"})] {
        let c = w.get(&c).await;
        let c = w.patch(&c, json!({"first":true})).await.unwrap();
        assert_eq!(line(&w).await, "CAB");
        let moved = w.event("issue", &c).await;
        let b = w.patch(&w.get(&b).await, gone.clone()).await.unwrap();
        w.undo(w.ada, &moved).await.unwrap();
        let order = line(&w).await;
        assert_eq!(order.replace('B', ""), "AC", "{gone}: {order}");
        let back = json!({"archived":false,"priority":"none"});
        if gone.get("archived").is_some() {
            w.patch(&b, back).await.unwrap();
        } else {
            w.patch(&b, json!({"priority":"none"})).await.unwrap();
        }
        assert_eq!(line(&w).await, "ABC", "{gone}");
    }
}

#[tokio::test]
async fn a_move_from_offline_and_a_half_read_list_survive_a_spread() {
    let w = World::new().await;
    let [a, b, c] = three(&w).await;
    let d = w.issue(json!({"title":"D"})).await;
    for between in ["spread", "archive", "nothing"] {
        let page = w.ok(w.ada, "issue.list", json!({"limit":1})).await;
        assert_eq!(page["items"][0]["title"], "A");
        match between {
            "spread" => w.sql(SPREAD).await,
            "archive" => {
                w.patch(&a, json!({"archived":true})).await.unwrap();
            }
            _ => {}
        }
        let rest = json!({"limit":50,"cursor":page["cursor"]});
        let rest = w.ok(w.ada, "issue.list", rest).await;
        let titles: Vec<_> = rest["items"].as_array().unwrap().iter().collect();
        let titles: String = titles.iter().map(|i| s(&i["title"])).collect();
        assert_eq!(titles, "BCD", "{between}");
        if between == "archive" {
            let a = json!({"id":a["id"],"rev":"2"});
            w.patch(&a, json!({"archived":false})).await.unwrap();
        } else {
            assert_eq!(rest["total_count"], 4);
        }
    }
    // Decided before the spread, sent after it, against a neighbor that is archived by now.
    w.sql(SPREAD).await;
    w.patch(&b, json!({"archived":true})).await.unwrap();
    w.patch(&d, json!({"after":b["id"]})).await.unwrap();
    assert_eq!(line(&w).await, "ADC");
    assert_eq!(w.get(&c).await["rev"], "1");
}

/// The priority and the place of the last one that was read count as they are now.
#[tokio::test]
async fn a_list_goes_on_where_its_last_issue_is_now() {
    let w = World::new().await;
    let mut made = vec![];
    for (title, priority) in [("A", "high"), ("B", "high"), ("C", "low"), ("D", "low")] {
        made.push(w.issue(json!({"title":title,"priority":priority})).await);
    }
    let page = w.ok(w.ada, "issue.list", json!({"limit":1})).await;
    let down = json!({"priority":"low","after":made[2]["id"]});
    w.patch(&made[0], down).await.unwrap();
    assert_eq!(line(&w).await, "BCAD");
    let rest = json!({"limit":50,"cursor":page["cursor"]});
    let rest = w.ok(w.ada, "issue.list", rest).await;
    let rest = rest["items"].as_array().unwrap().iter();
    assert_eq!(rest.map(|i| s(&i["title"])).collect::<String>(), "D");
}

/// A move shows whose neighbor it is only to people who may see that one.
#[tokio::test]
async fn the_history_of_a_move_names_no_private_neighbor() {
    let w = World::new().await;
    let [_, _, c] = three(&w).await;
    let secret = w.issue(json!({"title":"Mine","scope":"private"})).await;
    let c = w.patch(&c, json!({"after":secret["id"]})).await.unwrap();
    // It moved, and nothing that Bob knows of stands somewhere else now.
    let shared = w.event("issue", &c).await;
    let moved = json!([{"subject":format!("issue:{}", s(&c["id"])),"field":"after"}]);
    assert_eq!(shared["changes"], moved);
    // Her own private issue may stand between her other ones.
    let more = w.issue(json!({"title":"More","scope":"private"})).await;
    let more = w.patch(&more, json!({"after":secret["id"]})).await.unwrap();
    let own = w.event("issue", &more).await;
    assert_eq!(own["changes"][0]["after"], secret["id"], "{own}");
}

/// Only the person who owns it knows that something stands there. The move across it is still a move.
#[tokio::test]
async fn a_move_across_an_issue_of_somebody_else_can_be_undone() {
    let w = World::new().await;
    let hers = json!({"id":id(),"fields":{"title":"X","scope":"private"},"mode":"commit"});
    w.ok(w.bob, "issue.create", hers.clone()).await;
    let a = w.issue(json!({"title":"A"})).await;
    let order = async || {
        let page = w.ok(w.bob, "issue.list", json!({})).await;
        let all = page["items"].as_array().unwrap().iter();
        all.map(|i| s(&i["title"])).collect::<String>()
    };
    assert_eq!(order().await, "XA");
    let a = w.patch(&a, json!({"first":true})).await.unwrap();
    assert_eq!(order().await, "AX");
    let moved = w.event("issue", &a).await;
    assert_eq!(moved["changes"][0]["field"], "after", "{moved}");
    let undone = w.undo(w.ada, &moved).await.unwrap();
    assert_eq!(order().await, "XA");
    for event in [moved, undone] {
        assert!(!event.to_string().contains(s(&hers["id"])), "{event}");
    }
}

/// Everything that is sent to this person about proposals, issues and their history, as one text.
async fn told(w: &World, who: Principal, issue: &Value) -> String {
    let subject = json!({"subject":format!("issue:{}", s(&issue["id"]))});
    let mut all = Client::load(w, who).await.rows;
    // The private issue itself is there for its owner.
    all.retain(|(kind, _), _| kind == "proposal");
    let mut text = format!("{:?}", all.values().collect::<Vec<_>>());
    for (op, input) in [
        ("proposal.list", json!({})),
        ("inbox.list", json!({})),
        ("event.list", subject),
        ("issue.list", json!({"archived":true})),
    ] {
        text += &w.ok(who, op, input).await.to_string();
    }
    let drafts = json!({"filter":{"include_drafts":true}});
    let mut drafts = w.ok(who, "issue.list", drafts).await;
    let items = drafts["items"].as_array_mut().unwrap();
    items.retain(|i| i["number"] == 0);
    text + &drafts.to_string()
}

/// Ada suggests, Bob decides, and their agents work. What Bob may not see is not named to him, neither
/// when the suggestion is made nor when the neighbor turns private while it waits.
#[tokio::test]
async fn a_suggested_move_names_nothing_its_reader_cannot_see() {
    let w = World::new().await;
    let helper = w.actor("bob-agent", Some(w.bob.actor)).await;
    let [a, b, c] = three(&w).await;
    let suggest = async |issue: &Value, after: &Value| {
        let issue = w.get(issue).await;
        let input = json!({"id":issue["id"],"expected":issue["rev"],
            "patch":{"assignee":helper.actor,"after":after["id"]}});
        let done = w.ok(w.ada, "issue.update", input).await;
        assert_eq!(done["type"], "proposal", "{done}");
        done["value"].clone()
    };
    let approve = async |proposal: &Value| {
        let input = json!({"id":proposal["id"],"expected":"1","decision":"approve"});
        w.ok(w.bob, "proposal.resolve", input).await
    };
    // The secret stands behind B, so that is what everybody hears.
    let secret = w.issue(json!({"title":"S","scope":"private"})).await;
    let secret = w.patch(&secret, json!({"after":b["id"]})).await.unwrap();
    let open = suggest(&a, &secret).await;
    assert_eq!(open["input"]["patch"]["after"], b["id"], "{open}");
    for who in [w.bob, helper] {
        assert!(!told(&w, who, &a).await.contains(s(&secret["id"])));
    }
    // It turns private while the card waits. Then the one before it is named.
    let b = w
        .patch(&w.get(&b).await, json!({"scope":"private"}))
        .await
        .unwrap();
    for who in [w.bob, w.ada, helper] {
        assert!(!told(&w, who, &a).await.contains(s(&b["id"])));
    }
    let card = w.ok(w.bob, "proposal.list", json!({})).await["items"][0].clone();
    assert_eq!(card["input"]["patch"]["first"], true, "{card}");
    // By now C comes before the hidden one. The card says so, and the yes does what the card says.
    let c = w
        .patch(&w.get(&c).await, json!({"first":true}))
        .await
        .unwrap();
    assert_eq!(line(&w).await, "CABS");
    let card = w.ok(w.bob, "proposal.list", json!({})).await["items"][0].clone();
    assert_eq!(card["input"]["patch"]["after"], c["id"], "{card}");
    approve(&open).await;
    assert_eq!(line(&w).await, "CABS");
    // The next one is told where it went, and the history says the same.
    let open = suggest(&c, &b).await;
    assert_eq!(open["input"]["patch"]["after"], a["id"], "{open}");
    approve(&open).await;
    assert_eq!(line(&w).await, "ACBS");
    for (issue, hidden) in [(&a, &b), (&a, &secret), (&c, &b), (&c, &secret)] {
        for who in [w.bob, helper] {
            assert!(!told(&w, who, issue).await.contains(s(&hidden["id"])));
        }
    }

    // Both turn private while a card about them waits. It was never decided.
    let one = w.issue(json!({"title":"One"})).await;
    let two = w.issue(json!({"title":"Two"})).await;
    suggest(&one, &two).await;
    assert!(told(&w, w.bob, &one).await.contains(s(&two["id"])));
    for issue in [&two, &one] {
        w.patch(issue, json!({"scope":"private"})).await.unwrap();
    }
    for who in [w.bob, helper] {
        assert!(!told(&w, who, &one).await.contains(s(&two["id"])));
    }

    // Her agent says it twice. That is one suggestion, also where it named something else.
    let his = json!({"id":id(),"fields":{"title":"His"},"mode":"commit"});
    w.ok(w.bob, "issue.create", his.clone()).await;
    let again = json!({"id":his["id"],"expected":"1","patch":{"after":b["id"]},
        "evidence":{"note":"It belongs there","source_ref":format!("issue:{}", s(&his["id"]))}});
    let first = w.ok(w.agent, "issue.update", again.clone()).await;
    assert_eq!(first["type"], "proposal", "{first}");
    assert!(!first.to_string().contains(s(&b["id"])), "{first}");
    assert_eq!(
        w.err(w.agent, "issue.update", again).await,
        InvalidTransition
    );
}

/// The other way one issue carries the id of another: its parent.
#[tokio::test]
async fn a_parent_that_turned_private_is_named_nowhere() {
    let w = World::new().await;
    let helper = w.actor("bob-agent", Some(w.bob.actor)).await;
    let parent = w.issue(json!({"title":"Plan"})).await;
    let fields = |title: &str| json!({"title":title,"parent":parent["id"]});
    // One left it, one was put away with it, one is only suggested, and one should come under it.
    let left = w.issue(fields("Left")).await;
    w.patch(&left, json!({"parent":null})).await.unwrap();
    let away = w.issue(fields("Away")).await;
    w.patch(&away, json!({"archived":true})).await.unwrap();
    let mut draft = json!({"id":id(),"fields":fields("Draft"),"mode":"commit"});
    draft["fields"]["assignee"] = json!(helper.actor);
    let draft = w.ok(w.ada, "issue.create", draft).await;
    assert_eq!(draft["type"], "proposal", "{draft}");
    let free = w.issue(json!({"title":"Free"})).await;
    let under = json!({"id":free["id"],"expected":"1","patch":{"assignee":helper.actor,"parent":parent["id"]}});
    let under = w.ok(w.ada, "issue.update", under).await;
    assert_eq!(under["type"], "proposal", "{under}");

    let issues = [&left, &away, &free];
    for issue in issues {
        assert!(told(&w, w.bob, issue).await.contains(s(&parent["id"])));
    }
    let now = w.get(&parent).await;
    w.patch(&now, json!({"scope":"private"})).await.unwrap();
    for issue in issues {
        for who in [w.bob, helper] {
            assert!(!told(&w, who, issue).await.contains(s(&parent["id"])));
        }
        assert!(told(&w, w.ada, issue).await.contains(s(&parent["id"])));
    }
    // Bob sees that there is something he cannot be shown, and his yes changes nothing.
    let cards = w.ok(w.bob, "proposal.list", json!({})).await;
    for card in cards["items"].as_array().unwrap() {
        assert!(card.to_string().contains(&Id::nil().to_string()), "{card}");
        let yes = json!({"id":card["id"],"expected":"1","decision":"approve"});
        assert_eq!(w.err(w.bob, "proposal.resolve", yes).await, NotFound);
    }
}

/// A shared view may filter by an issue that turns private later. The view stays, and to everybody else
/// it filters by something they cannot see.
#[tokio::test]
async fn a_shared_view_names_no_hidden_parent() {
    let w = World::new().await;
    let helper = w.actor("bob-agent", Some(w.bob.actor)).await;
    let parent = w.issue(json!({"title":"Plan"})).await;
    w.issue(json!({"title":"Step"})).await;
    let secret = s(&parent["id"]);
    let nil = Id::nil().to_string();
    let view = json!({"id":id()});
    let save = |view: &Value, rev: &str, name: &str, parent: &str, visibility: &str| {
        json!({"id":view["id"],"expected":rev,"name":name,"filter":{"parent":parent},
            "layout":"list","visibility":visibility})
    };
    let first = save(&view, "0", "Steps", secret, "workspace");
    w.ok(w.ada, "view.save", first).await;
    let renamed = save(&view, "1", "All steps", secret, "workspace");
    let key = id();
    let answer = w.send(w.bob, "view.save", renamed.clone(), key.clone());
    assert_eq!(answer.await.unwrap()["filter"]["parent"], secret);
    let mut clients = vec![];
    for who in [w.ada, w.bob, helper] {
        clients.push(Client::load(&w, who).await);
    }

    let now = w.get(&parent).await;
    w.patch(&now, json!({"scope":"private"})).await.unwrap();
    // Once from a fresh start, and once from the commit after it.
    for name in ["All steps", "Every step"] {
        if name != "All steps" {
            let again = save(&view, "2", name, secret, "workspace");
            w.ok(w.ada, "view.save", again).await;
        }
        for client in &mut clients {
            client.follow(&w).await;
            let row = client.data("saved_view", &view["id"]);
            let history = json!({"subject":format!("saved_view:{}", s(&view["id"]))});
            let history = w.ok(client.who, "event.list", history).await;
            let hers = client.who.actor == w.ada.actor;
            let told = if hers { secret } else { &nil };
            assert_eq!(row["name"], name);
            assert_eq!(row["filter"]["parent"], *told, "{row}");
            assert!(history.to_string().contains(told), "{history}");
            assert!(hers || !history.to_string().contains(secret), "{history}");
        }
    }
    let answer = w.send(w.bob, "view.save", renamed, key).await.unwrap();
    assert_eq!(answer["filter"]["parent"], *nil, "{answer}");
    // It finds nothing, not everything.
    let found = json!({"view":view["id"]});
    for who in [w.bob, helper] {
        assert_eq!(
            w.ok(who, "issue.list", found.clone()).await["total_count"],
            0
        );
    }

    // What he cannot see stays as it is when he sends back what he got, and when he takes that back.
    let his = save(&view, "3", "Bobs steps", &nil, "workspace");
    let his = w.ok(w.bob, "view.save", his).await;
    assert_eq!(his["filter"]["parent"], *nil, "{his}");
    let edit = w.event("saved_view", &view).await;
    w.undo(w.bob, &edit).await.unwrap();
    clients[0].follow(&w).await;
    let row = clients[0].data("saved_view", &view["id"]);
    assert_eq!(row["filter"]["parent"], secret, "{row}");
    assert_eq!(row["name"], "Every step");

    // Nobody shares a view of something private, and to him it is as if it were not there.
    let own = json!({"id":id()});
    let shared = save(&own, "0", "Mine", secret, "workspace");
    assert_eq!(w.err(w.ada, "view.save", shared).await, InvalidInput);
    let private = save(&own, "0", "Mine", secret, "private");
    w.ok(w.ada, "view.save", private).await;
    let published = save(&own, "1", "Mine", secret, "workspace");
    assert_eq!(w.err(w.ada, "view.save", published).await, InvalidInput);
    for guess in [secret, &id(), &nil] {
        let guess = save(&json!({"id":id()}), "0", "Guess", guess, "private");
        assert_eq!(w.err(w.bob, "view.save", guess).await, NotFound);
    }
}

/// An archived issue and a draft can still name a parent that turned private. Whoever knows its id does
/// not find out with a filter that they belong to it.
#[tokio::test]
async fn a_filter_finds_nothing_under_a_hidden_parent() {
    let w = World::new().await;
    let helper = w.actor("bob-agent", Some(w.bob.actor)).await;
    let parent = w.issue(json!({"title":"Plan"})).await;
    let away = json!({"title":"Away","parent":parent["id"]});
    let away = w.issue(away).await;
    w.patch(&away, json!({"archived":true})).await.unwrap();
    let draft = json!({"title":"Draft","parent":parent["id"],"assignee":helper.actor});
    let draft = json!({"id":id(),"fields":draft,"mode":"commit"});
    let draft = w.ok(w.ada, "issue.create", draft).await;
    assert_eq!(draft["type"], "proposal", "{draft}");
    let lists = [
        json!({"archived":true,"filter":{"parent":parent["id"]}}),
        json!({"filter":{"parent":parent["id"],"include_drafts":true}}),
    ];
    let count = async |who: Principal| {
        let mut found = vec![];
        for list in &lists {
            let page = w.ok(who, "issue.list", list.clone()).await;
            assert_eq!(page["total_count"], page["items"].as_array().unwrap().len());
            found.push(page["total_count"].as_u64().unwrap());
        }
        found
    };
    assert_eq!(count(w.bob).await, [1, 1]);
    let now = w.get(&parent).await;
    w.patch(&now, json!({"scope":"private"})).await.unwrap();
    assert_eq!(count(w.bob).await, [0, 0]);
    assert_eq!(count(helper).await, [0, 0]);
    assert_eq!(count(w.ada).await, [1, 1]);
}

/// All issues stand in one line. What is archived or has another priority today can be a neighbor in the
/// same list tomorrow, so an undo counts those as well.
#[tokio::test]
async fn an_undone_move_is_right_beside_what_the_list_did_not_show() {
    let mut orders = vec![];
    for (q, then) in [
        ("high", json!({"archived":false})),
        ("urgent", json!({"priority":"high"})),
    ] {
        let w = World::new().await;
        w.issue(json!({"title":"P","priority":"high"})).await;
        let q = w.issue(json!({"title":"Q","priority":q})).await;
        let r = w.issue(json!({"title":"R","priority":"high"})).await;
        let q = if then.get("archived").is_some() {
            w.patch(&q, json!({"archived":true})).await.unwrap()
        } else {
            q
        };
        let r = w.patch(&r, json!({"first":true})).await.unwrap();
        let moved = w.event("issue", &r).await;
        w.patch(&q, then).await.unwrap();
        w.undo(w.ada, &moved).await.unwrap();
        orders.push(line(&w).await);
    }
    // One step changes the priority and the place. The undo takes back both.
    let w = World::new().await;
    w.issue(json!({"title":"B"})).await;
    let a = w.issue(json!({"title":"A","priority":"urgent"})).await;
    let both = json!({"priority":"none","first":true});
    let a = w.patch(&a, both).await.unwrap();
    assert_eq!(line(&w).await, "AB");
    w.undo(w.ada, &w.event("issue", &a).await).await.unwrap();
    let a = w.get(&a).await;
    assert_eq!(a["priority"], "urgent");
    w.patch(&a, json!({"priority":"none"})).await.unwrap();
    orders.push(line(&w).await);
    assert_eq!(orders, ["PQR", "PQR", "BA"]);
}

#[tokio::test]
async fn a_thousand_moves_to_the_same_spot() {
    // With others behind that spot, and with nobody.
    for rest in [2, 0] {
        let w = World::new().await;
        let mut made = vec![];
        for n in 0..3 + rest {
            made.push(w.issue(json!({"title":format!("{n}")})).await);
        }
        let away = match made.get(4) {
            Some(last) => Some(w.patch(last, json!({"archived":true})).await.unwrap()),
            None => None,
        };
        let mut bob = Client::load(&w, w.bob).await;
        let tail = if rest > 0 { "3" } else { "" };
        let mut places: Vec<f64> = vec![];
        let mut spreads = 0;
        // Two take turns right behind the first, as somebody would who drags them there.
        for n in 0..500 {
            let mover = 1 + n % 2;
            let before = made[mover].clone();
            let to = json!({"after":made[0]["id"]});
            made[mover] = w.patch(&before, to).await.unwrap();
            let rows: Vec<(String, f64)> = sqlx::query_as(
                "SELECT title,position FROM issues WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY title",
            )
            .bind(w.ws)
            .fetch_all(&w.admin)
            .await
            .unwrap();
            let now: Vec<f64> = rows.iter().map(|r| r.1).collect();
            assert_eq!(made[mover]["position"].as_f64(), Some(now[mover]));
            let mut order: Vec<_> = rows.iter().collect();
            order.sort_by(|a, b| a.1.total_cmp(&b.1));
            let order: String = order.iter().map(|r| r.0.as_str()).collect();
            assert_eq!(order, format!("0{mover}{}{tail}", 3 - mover), "move {n}");
            // Whoever did not move moved up.
            let other = 3 - mover;
            spreads += u32::from(places.get(other).is_some_and(|p| *p != now[other]));
            places = now;
        }
        assert!(
            (5..50).contains(&spreads),
            "the gap ran out {spreads} times"
        );
        bob.follow(&w).await;
        // Nobody wrote the neighbors, so whoever edits one of them is not turned away.
        let revs = [&made[1]["rev"], &made[2]["rev"]];
        assert_eq!(revs, [&json!("251"), &json!("251")]);
        // The archived one kept a place of its own.
        if let Some(away) = away {
            w.patch(&away, json!({"archived":false})).await.unwrap();
        }
        let distinct: i64 =
            sqlx::query_scalar("SELECT count(DISTINCT position) FROM issues WHERE workspace_id=$1")
                .bind(w.ws)
                .fetch_one(&w.admin)
                .await
                .unwrap();
        assert_eq!(distinct, 3 + rest);
    }
}

#[tokio::test]
async fn two_people_reorder_at_once() {
    let w = World::new().await;
    let mut made = vec![];
    for n in 0..8 {
        made.push(w.issue(json!({"title":format!("{n}")})).await);
    }
    let mut client = Client::load(&w, w.agent).await;
    // Everybody drops another issue at one and the same place.
    let moves = made[2..].iter().enumerate().map(|(n, i)| {
        let who = if n % 2 == 0 { w.ada } else { w.bob };
        w.call(
            who,
            "issue.update",
            json!({"id":i["id"],"expected":"1","patch":{"after":made[0]["id"]}}),
        )
    });
    let mut running: Vec<_> = moves.map(Box::pin).collect();
    let (a, b, c, d, e, f) = {
        let mut take = || running.remove(0);
        (take(), take(), take(), take(), take(), take())
    };
    let done = tokio::join!(a, b, c, d, e, f);
    for one in [done.0, done.1, done.2, done.3, done.4, done.5] {
        one.unwrap();
    }
    let order = w.listed(json!({})).await;
    assert_eq!((order[0].as_str(), order[7].as_str()), ("0", "1"));
    let mut all = order.clone();
    all.sort();
    assert_eq!(all, ["0", "1", "2", "3", "4", "5", "6", "7"]);
    assert_eq!(w.listed(json!({})).await, order, "and it stays that way");
    client.follow(&w).await;
    // Of two moves of the same issue one is told that it came late.
    let now = w.get(&made[0]).await;
    let to = |who, patch: Value| {
        w.call(
            who,
            "issue.update",
            json!({"id":now["id"],"expected":now["rev"],"patch":patch}),
        )
    };
    let (up, down) = (json!({"first":true}), json!({"after":made[1]["id"]}));
    let (one, two) = tokio::join!(to(w.ada, up), to(w.bob, down));
    let late = [&one, &two]
        .into_iter()
        .filter(|r| **r == Err(StaleRevision))
        .count();
    assert_eq!(late, 1, "{one:?} {two:?}");
}

#[tokio::test]
async fn pages_of_a_list_miss_nothing_and_repeat_nothing() {
    let w = World::new().await;
    for n in 0..23 {
        let priority = ["urgent", "low", "none"][n % 3];
        let i = w
            .issue(json!({"title":format!("{n}"),"priority":priority}))
            .await;
        // Backwards, so that place and number disagree.
        let i = w.patch(&i, json!({"first":true})).await.unwrap();
        if n % 5 == 0 {
            w.patch(&i, json!({"archived":true})).await.unwrap();
        }
    }
    for n in 0..4 {
        let draft = json!({"id":id(),"fields":{"title":format!("draft {n}")},"mode":"draft"});
        w.ok(w.ada, "issue.create", draft).await;
    }
    for (input, expected) in [
        (json!({}), 18),
        (json!({"archived":true}), 5),
        (json!({"filter":{"include_drafts":true}}), 22),
    ] {
        let mut whole = input.clone();
        whole["limit"] = 100.into();
        let whole = w.ok(w.ada, "issue.list", whole).await["items"].clone();
        let whole = whole.as_array().unwrap();
        assert_eq!(whole.len(), expected);
        for limit in [1, 2, 7] {
            let (mut seen, mut cursor) = (vec![], Value::Null);
            loop {
                let mut page = input.clone();
                merge(&mut page, json!({"limit":limit}));
                if !cursor.is_null() {
                    page["cursor"] = cursor;
                }
                let page = w.ok(w.ada, "issue.list", page).await;
                assert_eq!(page["total_count"], expected);
                seen.extend(page["items"].as_array().unwrap().clone());
                cursor = page["cursor"].clone();
                if cursor.is_null() {
                    break;
                }
            }
            assert_eq!(&seen, whole, "{input} by {limit}");
        }
    }
    let first = w.ok(w.ada, "issue.list", json!({"limit":1})).await;
    let mixed = json!({"limit":1,"archived":true,"cursor":first["cursor"]});
    assert!(
        w.call(w.ada, "issue.list", mixed).await.is_err(),
        "a cursor belongs to its list"
    );
}

#[tokio::test]
async fn a_quiet_project_steps_aside_and_says_so() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let i = w
        .issue(json!({"title":"One","project":project["id"]}))
        .await;
    let todo = json!({"id":i["id"],"expected":"1","status":"todo"});
    w.ok(w.ada, "issue.transition", todo).await;
    let lone = w.project(json!({"name":"Lone","lead_id":null})).await;
    let mut ada = Client::load(&w, w.ada).await;
    w.age(TWO_WEEKS - 1).await;
    assert_eq!(w.sweep().await, 0, "an hour is missing");
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 2);
    assert_eq!(w.projects(false).await.len(), 0);
    // The lead hears about it, and the owner of the workspace where there is none.
    let mut told = w.signals("project").await;
    told.sort_by_key(|t| t["text"].to_string());
    assert_eq!(told.len(), 2, "{told:?}");
    for (n, text, to) in [
        (0, "Lone is quiet, archived", w.ada),
        (1, "Website is quiet, archived", w.bob),
    ] {
        assert_eq!(told[n]["text"], text);
        assert_eq!(told[n]["to"], json!([to.actor]));
        assert_eq!(told[n]["kind"], "outcome");
    }
    ada.follow(&w).await;
    let key = ("issue".to_owned(), s(&i["id"]).to_owned());
    assert!(
        ada.rows[&key]["data"].get("ready").is_none(),
        "nobody starts work in there"
    );

    // The app says since when. What a person archives is not quiet.
    let shown =
        |c: &Client| c.rows[&("project".to_owned(), s(&project["id"]).to_owned())]["data"].clone();
    assert_eq!(shown(&ada)["quiet"], day(0));
    let named = json!({"id":project["id"]});
    let named = w.ok(w.ada, "project.list", named).await;
    assert_eq!(named["items"][0]["quiet"], day(0));

    // Once is enough, today and after two more weeks.
    assert_eq!(w.sweep().await, 0);
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 0);
    assert_eq!(w.signals("project").await.len(), 2);

    // Undo gives it two new weeks.
    let event = w.event("project", &project).await;
    assert_eq!(
        (&event["op"], &event["undoable"]),
        (&json!("sweep.project"), &json!(true))
    );
    w.undo(w.bob, &event).await.unwrap();
    assert_eq!(w.projects(false).await.len(), 1);
    assert_eq!(w.sweep().await, 0);
    ada.follow(&w).await;
    assert_eq!(ada.rows[&key]["data"]["ready"], true);
    assert_eq!(
        (&shown(&ada)["archived"], shown(&ada).get("quiet")),
        (&json!(false), None)
    );
    assert_eq!(w.event("project", &lone).await["op"], "sweep.project");
}

/// The suggestion was made for the project as it is. Waking it would outdate the suggestion.
#[tokio::test]
async fn a_change_suggested_to_a_quiet_project_can_be_approved() {
    let w = World::new().await;
    let source = w.issue(json!({"title":"Source"})).await;
    let project = w.project(json!({})).await;
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 1);
    let quiet = w.projects(true).await[0].clone();
    let input = json!({"id":project["id"],"expected":quiet["rev"],"name":"Shop","slug":project["slug"],"tier":"firma",
        "health":"unknown","archived":false,"lead_id":w.bob.actor,
        "evidence":{"note":"It sells things","source_ref":format!("issue:{}", s(&source["id"]))}});
    let card = w.ok(w.agent, "project.save", input).await["value"].clone();
    assert_eq!(w.projects(true).await, [quiet]);
    let yes = json!({"id":card["id"],"expected":card["rev"],"decision":"approve"});
    w.ok(w.bob, "proposal.resolve", yes).await;
    let live = w.projects(false).await;
    assert_eq!((&live[0]["name"], live.len()), (&json!("Shop"), 1));
    assert!(live[0].get("quiet").is_none());
}

#[tokio::test]
async fn release_day_archives_nothing() {
    let w = World::new().await;
    w.project(json!({})).await;
    w.age(100 * 24).await;
    w.sql("UPDATE projects SET quiet_from=now() WHERE workspace_id=$1")
        .await;
    assert_eq!(w.sweep().await, 0);
    w.sql("UPDATE projects SET quiet_from=now()-interval '15 days' WHERE workspace_id=$1")
        .await;
    assert_eq!(w.sweep().await, 1);
}

/// An import brings projects with the dates they had, and none of what happened in them.
#[tokio::test]
async fn an_imported_project_gets_its_two_weeks() {
    let w = World::new().await;
    w.sql(
        "WITH p AS (INSERT INTO projects(workspace_id,slug,name,tier,created_at,updated_at)
           SELECT $1,'old-'||n,'Old '||n,'firma',now()-interval '2 years',now()-interval '1 year' FROM generate_series(1,100) n RETURNING id)
         INSERT INTO issues(workspace_id,number,title,creator_id,project_id,status,created_at)
           SELECT $1,row_number() OVER (),'Todo',(SELECT id FROM actors WHERE workspace_id=$1 AND role='owner'),id,'todo',now()-interval '2 years' FROM p",
    )
    .await;
    assert_eq!(w.sweep().await, 0);
    assert_eq!(w.signals("request").await.len(), 0, "and nobody is asked");
}

#[tokio::test]
async fn everybody_hears_of_a_sweep_once() {
    let w = World::new().await;
    let carl = w.actor("carl", None).await;
    let left = w.actor("left", None).await;
    for sql in [
        "UPDATE actors SET role='owner' WHERE workspace_id=$1 AND handle='carl'",
        "UPDATE actors SET enabled=false WHERE workspace_id=$1 AND handle='left'",
    ] {
        w.sql(sql).await;
    }
    w.busy(8).await;
    for _ in 0..4 {
        w.project(json!({})).await;
    }
    for name in ["Lone", "Lost"] {
        w.project(json!({"name":name,"lead_id":null})).await;
    }
    let own = w.project(json!({"lead_id":w.agent.actor})).await;
    let orphan = w.project(json!({"name":"Orphan"})).await;
    sqlx::query("UPDATE projects SET lead_id=$2 WHERE workspace_id=$1 AND id=$3::uuid")
        .bind(w.ws)
        .bind(left.actor)
        .bind(s(&orphan["id"]))
        .execute(&w.admin)
        .await
        .unwrap();
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 8);
    let mut told: Vec<(Value, Value, Value)> = vec![];
    for t in w.signals("project").await {
        told.push((t["to"].clone(), t["text"].clone(), t["event_id"].clone()));
    }
    assert_eq!(told.len(), 3, "{told:?}");
    // What an agent leads is news for its person, and what nobody leads for the owners.
    for (who, many) in [(w.bob, 4), (w.ada, 4), (carl, 3)] {
        let (_, text, event) = told
            .iter()
            .find(|t| t.0 == json!([who.actor]))
            .unwrap_or_else(|| panic!("{told:?}"));
        let expected =
            format!("{many} projects went quiet. They are archived, open one to bring it back.");
        assert_eq!(*text, expected);
        // The list is behind it, for them alone.
        let events = w.ok(who, "event.list", json!({"limit":50})).await;
        let events = events["items"].as_array().unwrap();
        let lists: Vec<_> = events
            .iter()
            .filter(|e| e["op"] == "sweep.projects")
            .collect();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0]["id"], *event);
        assert_eq!(lists[0]["subjects"].as_array().unwrap().len(), many);
    }
    // Each of them comes back alone.
    let one = w.event("project", &own).await;
    let one = if one["op"] == "sweep.projects" {
        let all = json!({"subject":format!("project:{}", s(&own["id"])),"limit":5});
        let all = w.ok(w.ada, "event.list", all).await["items"].clone();
        let all = all.as_array().unwrap().iter();
        all.clone()
            .find(|e| e["op"] == "sweep.project")
            .unwrap()
            .clone()
    } else {
        one
    };
    w.undo(w.ada, &one).await.unwrap();
    assert_eq!(w.projects(false).await.len(), 1);
}

#[tokio::test]
async fn more_than_half_of_all_projects_need_a_yes() {
    for answer in ["Archive them", "Keep them", ""] {
        let w = World::new().await;
        for _ in 0..3 {
            w.project(json!({})).await;
        }
        w.age(TWO_WEEKS + 1).await;
        for _ in 0..3 {
            assert_eq!(w.sweep().await, 0);
        }
        // One question to one owner, however often the sweep runs.
        let asked = w.signals("request").await;
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0]["to"], json!([w.ada.actor]));
        assert_eq!(asked[0]["kind"], "approval");
        let waiting = w.ok(w.ada, "inbox.list", json!({})).await;
        assert_eq!(waiting["total_count"], 1);
        let card = waiting["items"][0].to_string();
        assert!(card.contains("in 3 of 5 projects"), "{card}");
        let request = s(&asked[0]["subject"]).strip_prefix("request:").unwrap();
        if answer.is_empty() {
            // No answer is a no.
            w.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1")
                .await;
        } else {
            let reply =
                json!({"id":request,"expected":"1","reply":{"type":"answer","text":answer}});
            w.ok(w.ada, "request.answer", reply).await;
        }
        let yes = answer == "Archive them";
        assert_eq!(w.sweep().await, if yes { 3 } else { 0 }, "{answer}");
        if yes {
            let told = w.signals("project").await;
            assert_eq!(told.len(), 1, "{told:?}");
            continue;
        }
        // Nobody is asked again, and once it is no longer most of them they step aside as usual.
        w.age(TWO_WEEKS + 1).await;
        assert_eq!(w.sweep().await, 0);
        let approvals = w.signals("request").await;
        let approvals = approvals.iter().filter(|s| s["kind"] == "approval");
        assert_eq!(approvals.count(), 1);
        w.busy(1).await;
        assert_eq!(w.sweep().await, 3);
    }
}

/// The open question about quiet projects, with the person who has it.
async fn question(w: &World) -> (String, Id) {
    let found = "SELECT id::text,target_id FROM requests WHERE workspace_id=$1 AND state='pending'";
    let all: Vec<(String, Id)> = sqlx::query_as(found)
        .bind(w.ws)
        .fetch_all(&w.admin)
        .await
        .unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    all[0].clone()
}
fn say(question: &str, text: &str) -> Value {
    json!({"id":question,"expected":"1","reply":{"type":"answer","text":text}})
}

#[tokio::test]
async fn a_yes_counts_once_for_the_projects_it_named() {
    let w = World::new().await;
    for _ in 0..3 {
        w.project(json!({})).await;
    }
    w.age(TWO_WEEKS + 1).await;
    w.sweep().await;
    let (asked, _) = question(&w).await;
    // Nobody else can answer. The words may change, what the option means does not.
    for who in [w.bob, w.agent] {
        let refused = w.err(who, "request.answer", say(&asked, "Archive them"));
        assert!(matches!(refused.await, NotFound | Forbidden));
    }
    w.sql(
        "UPDATE requests SET body=jsonb_set(body,'{options}','[\"Ablegen\",\"Behalten\"]')
           WHERE workspace_id=$1",
    )
    .await;
    // While she thinks about it, the other two go quiet as well.
    w.sql("UPDATE projects SET target_date=NULL WHERE workspace_id=$1")
        .await;
    w.ok(w.ada, "request.answer", say(&asked, "Ablegen")).await;
    assert_eq!(w.sweep().await, 3);
    assert_eq!(w.projects(true).await.len(), 3, "the ones it named");
    // Those two are a question of their own.
    assert_eq!(w.sweep().await, 0);
    let (next, _) = question(&w).await;
    assert_ne!(next, asked);

    // Work begins in all of them before the yes is used. It is used up, and does not wait for later.
    let w = World::new().await;
    let mut made = vec![];
    for _ in 0..3 {
        made.push(w.project(json!({})).await);
    }
    w.age(TWO_WEEKS + 1).await;
    w.sweep().await;
    let (asked, _) = question(&w).await;
    w.ok(w.ada, "request.answer", say(&asked, "Archive them"))
        .await;
    for project in &made {
        let fields = json!({"title":"Go on","project":project["id"]});
        let input = json!({"id":id(),"fields":fields,"mode":"commit"});
        w.ok(w.agent, "issue.create", input).await;
    }
    assert_eq!(w.sweep().await, 0);
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 0);
    assert_ne!(question(&w).await.0, asked);
}

async fn bob_takes_over(w: &World) {
    w.sql(&format!(
        "UPDATE actors SET role=CASE WHEN id='{}' THEN 'owner' ELSE 'member' END WHERE workspace_id=$1",
        w.bob.actor
    ))
    .await;
}

/// Bob takes over from Ada while a question is open, or after her answer.
#[tokio::test]
async fn only_somebody_who_is_an_owner_now_archives_most_projects() {
    for answered in [false, true] {
        let w = World::new().await;
        for _ in 0..3 {
            w.project(json!({})).await;
        }
        w.age(TWO_WEEKS + 1).await;
        w.sweep().await;
        let (hers, to) = question(&w).await;
        assert_eq!(to, w.ada.actor);
        if answered {
            w.ok(w.ada, "request.answer", say(&hers, "Archive them"))
                .await;
        }
        bob_takes_over(&w).await;
        assert_eq!(w.sweep().await, 0);
        let (his, to) = question(&w).await;
        assert_eq!(to, w.bob.actor);
        assert_ne!(his, hers);
        let late = w
            .err(w.ada, "request.answer", say(&hers, "Archive them"))
            .await;
        assert!(
            matches!(late, InvalidTransition | StaleRevision),
            "{late:?}"
        );
        for who in [w.ada, w.agent] {
            let refused = w.err(who, "request.answer", say(&his, "Archive them"));
            assert!(matches!(refused.await, NotFound | Forbidden));
        }
        w.ok(w.bob, "request.answer", say(&his, "Archive them"))
            .await;
        assert_eq!(w.sweep().await, 3);
    }
}

/// Ada says no or nothing, and Bob is the owner by the time it counts. He was never asked.
#[tokio::test]
async fn a_no_counts_only_from_somebody_who_is_an_owner_now() {
    let mut asked = vec![];
    for (answer, before) in [
        ("Keep them", false),
        ("Keep them", true),
        ("Neither", false),
        ("", false),
    ] {
        let w = World::new().await;
        for _ in 0..3 {
            w.project(json!({})).await;
        }
        w.age(TWO_WEEKS + 1).await;
        w.sweep().await;
        let (hers, _) = question(&w).await;
        if before {
            bob_takes_over(&w).await;
        }
        if answer.is_empty() {
            w.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1")
                .await;
        } else {
            w.ok(w.ada, "request.answer", say(&hers, answer)).await;
        }
        if !before {
            bob_takes_over(&w).await;
        }
        assert_eq!(w.sweep().await, 0);
        let approvals = w.signals("request").await;
        let approvals = approvals.iter().filter(|s| s["kind"] == "approval");
        let to: Vec<_> = approvals.map(|s| s["to"][0].clone()).collect();
        asked.push(to == [json!(w.ada.actor), json!(w.bob.actor)]);
        if asked.last() == Some(&true) {
            // His own no holds, and is asked for once.
            let (his, _) = question(&w).await;
            w.ok(w.bob, "request.answer", say(&his, "Keep them")).await;
            assert_eq!(w.sweep().await, 0);
            let all = w.signals("request").await;
            assert_eq!(all.iter().filter(|s| s["kind"] == "approval").count(), 2);
        }
    }
    assert_eq!(asked, [true; 4]);
}

#[tokio::test]
async fn an_agent_that_starts_work_wakes_the_project() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let inside = json!({"title":"One","project":project["id"]});
    let (i, outside) = (w.issue(inside).await, w.issue(json!({"title":"Two"})).await);
    let mut ada = Client::load(&w, w.ada).await;
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 1);
    let session = id();
    for (state, issue, awake) in [
        ("working", &outside, 0),
        ("idle", &i, 0),
        ("working", &i, 1),
    ] {
        let beat = json!({"session_id":session,"state":state,"issue":issue["id"],"listener":false});
        w.ok(w.agent, "session.beat", beat).await;
        assert_eq!(w.projects(false).await.len(), awake, "{state}");
        ada.follow(&w).await;
    }
    let event = w.event("project", &project).await;
    assert_eq!(event["actor"], json!(w.agent.actor));
}

#[tokio::test]
async fn work_and_plans_keep_a_project() {
    let w = World::new().await;
    for what in [
        "question",
        "agent",
        "in_progress",
        "in_review",
        "due",
        "target",
        "milestone",
        "cycle",
        "contact",
    ] {
        let project = w.project(json!({})).await;
        let i = w.issue(json!({"title":what,"project":project["id"]})).await;
        let save = |extra: Value| {
            let mut input = json!({"id":project["id"],"expected":"1","name":"Website","slug":project["slug"],
                "tier":"firma","health":"unknown","archived":false,"lead_id":w.bob.actor});
            merge(&mut input, extra);
            input
        };
        let tie = json!({"id":id(),"expected":"0","project":project["id"],"name":"Soon"});
        let with = |extra: Value| {
            let mut input = tie.clone();
            merge(&mut input, extra);
            input
        };
        // How it is over. Every one of these is the only thing that keeps the project.
        let over = match what {
            "question" => {
                let ask = json!({"id":id(),"to":w.bob.actor,"issue":i["id"],"question":"Blue?","fallback":"Blue","deadline":hour(2)});
                w.ok(w.agent, "request.ask", ask).await;
                "UPDATE requests SET state='withdrawn' WHERE workspace_id=$1"
            }
            "agent" => {
                let beat =
                    json!({"session_id":id(),"state":"working","issue":i["id"],"listener":false});
                w.ok(w.agent, "session.beat", beat).await;
                "UPDATE agent_sessions SET last_seen=now()-interval '5 minutes' WHERE workspace_id=$1"
            }
            "in_progress" => "UPDATE issues SET status='done' WHERE workspace_id=$1",
            "in_review" => "UPDATE issues SET status='done' WHERE workspace_id=$1",
            "due" => {
                w.patch(&i, json!({"due_on":day(0)})).await.unwrap();
                "UPDATE issues SET due_on=current_date-1 WHERE workspace_id=$1"
            }
            "target" => {
                w.ok(w.ada, "project.save", save(json!({"target_date":day(0)})))
                    .await;
                "UPDATE projects SET target_date=current_date-1 WHERE workspace_id=$1 AND name<>'Busy'"
            }
            "milestone" => {
                w.ok(w.ada, "milestone.save", with(json!({"due_on":day(0)})))
                    .await;
                "UPDATE milestones SET due_on=current_date-1 WHERE workspace_id=$1"
            }
            "contact" => {
                let lena = with(json!({"name":"Lena","next":i["id"]}));
                w.ok(w.ada, "contact.save", lena).await;
                "UPDATE issues SET status='done' WHERE workspace_id=$1"
            }
            _ => {
                w.ok(
                    w.ada,
                    "cycle.save",
                    with(json!({"start":day(-3),"end":day(1)})),
                )
                .await;
                "UPDATE cycles SET end_date=current_date WHERE workspace_id=$1"
            }
        };
        if what.starts_with("in_") {
            sqlx::query("UPDATE issues SET status=$2 WHERE workspace_id=$1 AND id=$3::uuid")
                .bind(w.ws)
                .bind(what)
                .bind(s(&i["id"]))
                .execute(&w.admin)
                .await
                .unwrap();
        }
        w.age(TWO_WEEKS + 1).await;
        assert_eq!(w.sweep().await, 0, "{what} keeps it");
        w.sql(over).await;
        assert_eq!(w.sweep().await, 1, "{what} was the only reason");
    }
}

#[tokio::test]
async fn whatever_happens_inside_brings_a_project_back() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let inside = json!({"title":"One","project":project["id"]});
    let i = w.issue(inside.clone()).await;
    let outside = w.issue(json!({"title":"Outside"})).await;
    let milestone = json!({"id":id(),"expected":"0","project":project["id"],"name":"Beta"});
    let page = json!({"id":id(),"expected":"0","slug":"notes","title":"Notes","markdown":"Hello","project":project["id"],
        "purpose":"knowledge","scope":"workspace"});
    let fact = json!({"id":id(),"page":page["id"],"kind":"fact","text":"It is blue","source_ref":format!("issue:{}",s(&i["id"])),"valid_from":hour(-1)});
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":i["id"],"question":"Blue?","fallback":"Blue","deadline":hour(2)});
    let draft = json!({"id":id(),"fields":inside,"mode":"draft"});
    let lena = json!({"id":id(),"expected":"0","project":project["id"],"name":"Lena"});
    let note = json!({"id":id(),"expected":"0","contact":lena["id"],"text":"Wants a call"});
    let mut ada = Client::load(&w, w.ada).await;
    let mut times = 0;
    for (who, op, input) in [
        (
            w.bob,
            "issue.comment",
            json!({"id":id(),"issue":i["id"],"body":"Still here"}),
        ),
        (
            w.bob,
            "issue.update",
            json!({"id":i["id"],"expected":"1","patch":{"title":"Two"}}),
        ),
        (
            w.ada,
            "issue.create",
            json!({"id":id(),"fields":inside,"mode":"commit"}),
        ),
        (
            w.ada,
            "issue.update",
            json!({"id":outside["id"],"expected":"1","patch":{"project":project["id"]}}),
        ),
        // It leaves again, and that happened in here as well.
        (
            w.ada,
            "issue.update",
            json!({"id":outside["id"],"expected":"2","patch":{"project":null}}),
        ),
        (w.ada, "milestone.save", milestone),
        (w.ada, "page.save", page),
        (w.agent, "fact.record", fact),
        (w.ada, "contact.save", lena),
        (w.agent, "note.save", note),
        (w.ada, "issue.create", draft),
        (w.agent, "request.ask", ask),
    ] {
        w.age(TWO_WEEKS + 1).await;
        // Drafts and questions of the rounds before would keep it.
        assert_eq!(w.sweep().await, 1, "before {op}");
        times += 1;
        let shown = w
            .ok(w.ada, "project.list", json!({"id":project["id"]}))
            .await;
        assert_eq!(shown["items"][0]["archived"], true);
        // Something elsewhere is no sign of life in here.
        w.issue(json!({"title":"Elsewhere"})).await;
        assert_eq!(w.projects(false).await.len(), 0);
        w.ok(who, op, input).await;
        assert_eq!(w.projects(false).await.len(), 1, "{op} brings it back");
        ada.follow(&w).await;
        let event = w.event("project", &project).await;
        assert_eq!(event["actor"], json!(who.actor), "{op}");
        assert_eq!(event["changes"][0]["field"], "archived");
        assert_eq!(
            w.signals("project").await.len(),
            times,
            "coming back is no news"
        );
    }
}

#[tokio::test]
async fn an_undo_inside_wakes_it_too_and_what_a_person_archived_stays() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let i = w
        .issue(json!({"title":"One","project":project["id"]}))
        .await;
    let i = w.patch(&i, json!({"title":"Two"})).await.unwrap();
    let edit = w.event("issue", &i).await;
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 1);
    w.undo(w.ada, &edit).await.unwrap();
    let live = w.projects(false).await;
    assert_eq!(live.len(), 1);

    let archive = json!({"id":project["id"],"expected":live[0]["rev"],"name":"Website","slug":project["slug"],"tier":"firma",
        "health":"unknown","archived":true,"lead_id":w.bob.actor});
    w.ok(w.ada, "project.save", archive).await;
    let comment = json!({"id":id(),"issue":i["id"],"body":"Late word"});
    w.ok(w.bob, "issue.comment", comment).await;
    assert_eq!(w.projects(false).await.len(), 0, "a person decided that");
    let create =
        json!({"id":id(),"fields":{"title":"New","project":project["id"]},"mode":"commit"});
    assert_eq!(w.err(w.ada, "issue.create", create).await, InvalidInput);
    let lena = json!({"id":id(),"expected":"0","project":project["id"],"name":"Lena"});
    assert_eq!(w.err(w.ada, "contact.save", lena).await, InvalidInput);
}

/// A quote leaves with what it was taken from and comes back with it, on every replica.
#[tokio::test]
async fn what_rests_on_an_archived_record_goes_and_comes_back_with_it() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let source = w
        .issue(json!({"title":"Source","project":project["id"]}))
        .await;
    let place = w.issue(json!({"title":"Place"})).await;
    let label = json!({"id":id(),"expected":"0","name":"bug","color":"red"});
    w.ok(w.ada, "label.save", label.clone()).await;
    let mut quotes = vec![];
    for rests_on in [
        format!("issue:{}", s(&source["id"])),
        format!("label:{}", s(&label["id"])),
    ] {
        let comment = json!({"id":id(),"issue":place["id"],"body":"As it says there",
            "evidence":{"note":"Read it","source_ref":rests_on}});
        w.ok(w.ada, "issue.comment", comment.clone()).await;
        quotes.push(("comment".to_owned(), s(&comment["id"]).to_owned()));
    }
    let lena =
        json!({"id":id(),"expected":"0","project":project["id"],"name":"Lena","next":source["id"]});
    w.ok(w.ada, "contact.save", lena.clone()).await;
    let mut bob = Client::load(&w, w.bob).await;
    let shown = |c: &Client, n: usize| c.rows[&quotes[n]]["data"].get("evidence").is_some();
    assert!(shown(&bob, 0) && shown(&bob, 1));

    let mut label = label;
    for archived in [true, false] {
        let now = w
            .ok(w.ada, "issue.list", json!({"archived":!archived}))
            .await;
        let now = now["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == source["id"])
            .unwrap()
            .clone();
        w.patch(&now, json!({"archived":archived})).await.unwrap();
        bob.follow(&w).await;
        assert_eq!((shown(&bob, 0), shown(&bob, 1)), (!archived, true));
    }
    for (rev, archived) in [("1", true), ("2", false)] {
        merge(&mut label, json!({"expected":rev,"archived":archived}));
        w.ok(w.ada, "label.save", label.clone()).await;
        bob.follow(&w).await;
        assert_eq!((shown(&bob, 0), shown(&bob, 1)), (true, !archived));
    }
}

#[tokio::test]
async fn a_database_with_data_gets_its_order_and_its_clock() {
    let name = format!("zack_records_{}", Id::new_v4().simple());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url())
        .await
        .unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    let options = sqlx::postgres::PgConnectOptions::from_str(&url())
        .unwrap()
        .database(&name);
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    let before = std::env::temp_dir().join(&name);
    std::fs::create_dir(&before).unwrap();
    for file in std::fs::read_dir(migrations()).unwrap() {
        let file = file.unwrap();
        if file.file_name().to_str().unwrap() < "0055" {
            std::fs::copy(file.path(), before.join(file.file_name())).unwrap();
        }
    }
    zack_core::run_migrations(&pool, &before).await.unwrap();
    for slug in ["one", "two"] {
        sqlx::query(
            "WITH w AS (INSERT INTO workspaces(slug) VALUES($1) RETURNING id),
             p AS (INSERT INTO projects(workspace_id,slug,name,tier,created_at) SELECT id,'site','Site','firma',now()-interval '1 year' FROM w),
             a AS (INSERT INTO actors(workspace_id,name,handle,kind) SELECT id,'Ada','ada','human' FROM w RETURNING workspace_id,id),
             l AS (INSERT INTO labels(workspace_id,name,color) SELECT id,'bug','red' FROM w)
             INSERT INTO issues(workspace_id,number,title,creator_id,priority)
               SELECT workspace_id,n,'Issue '||n,id,CASE WHEN n%2=0 THEN 'high' ELSE 'none' END FROM a,generate_series(1,50) n",
        )
        .bind(slug)
        .execute(&pool)
        .await
        .unwrap();
    }
    for _ in 0..2 {
        zack_core::run_migrations(&pool, &migrations())
            .await
            .unwrap();
    }
    let kept: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM issues WHERE position=number AND rev=1),
           (SELECT count(*) FROM projects WHERE quiet_from>now()-interval '1 hour'),(SELECT count(*) FROM labels)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kept, (100, 2, 2));
    let next: f64 = sqlx::query_scalar(
        "INSERT INTO issues(workspace_id,number,title,creator_id) SELECT workspace_id,51,'New',creator_id FROM issues LIMIT 1 RETURNING position",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(next, 51.0);
    pool.close().await;
    std::fs::remove_dir_all(&before).unwrap();
    sqlx::query(&format!("DROP DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
}

/// Two archivings look the same from the outside. Taking back the older one would undo the newer.
#[tokio::test]
async fn an_archive_is_taken_back_only_while_nothing_happened_since() {
    let w = World::new().await;
    let project = w.project(json!({})).await;
    let label = json!({"id":id(),"name":"bug","color":"red"});
    let mut milestone = json!({"id":id(),"name":"Beta"});
    milestone["project"] = project["id"].clone();
    let mut cycle = json!({"id":id(),"name":"May","start":"2030-05-01","end":"2030-06-01"});
    cycle["project"] = project["id"].clone();
    let view =
        json!({"id":id(),"name":"Mine","filter":{},"layout":"list","visibility":"workspace"});
    let shop = json!({"id":id(),"name":"Shop","slug":"shop","tier":"firma","health":"unknown","archived":false});
    let issue = w.issue(json!({"title":"One"})).await;
    for (kind, op, record) in [
        ("issue", "issue.update", issue),
        ("label", "label.save", label),
        ("milestone", "milestone.save", milestone),
        ("cycle", "cycle.save", cycle),
        ("saved_view", "view.save", view),
        ("project", "project.save", shop),
    ] {
        if kind != "issue" {
            let mut new = record.clone();
            new["expected"] = "0".into();
            w.ok(w.ada, op, new).await;
        }
        let mut rev = 1;
        let about = json!({"id":record["id"]});
        let mut events = vec![];
        for (archived, name) in [(true, "One"), (false, "Two"), (true, "Two"), (false, "Two")] {
            let mut input = json!({"id":record["id"],"expected":rev.to_string()});
            if kind == "issue" {
                input["patch"] = json!({"archived":archived});
                if name == "Two" && events.len() == 1 {
                    input["patch"]["title"] = name.into();
                }
            } else {
                merge(&mut input, record.clone());
                merge(
                    &mut input,
                    json!({"archived":archived,"name":format!("{name} {kind}")}),
                );
            }
            w.ok(w.ada, op, input).await;
            rev += 1;
            events.push(w.event(kind, &about).await);
        }
        for old in &events[..3] {
            assert_eq!(w.undo(w.ada, old).await, Err(StaleRevision), "{kind}");
        }
        // Somebody changes it, and takes that back. Until then their work would vanish with it.
        let mut edit = json!({"id":record["id"],"expected":rev.to_string()});
        if kind == "issue" {
            edit["patch"] = json!({"title":"Three"});
        } else {
            merge(&mut edit, record.clone());
            edit["name"] = "Three".into();
        }
        w.ok(w.bob, op, edit).await;
        let edited = w.event(kind, &about).await;
        assert_eq!(
            w.undo(w.ada, &events[3]).await,
            Err(StaleRevision),
            "{kind}"
        );
        w.undo(w.bob, &edited).await.unwrap();
        w.undo(w.ada, &events[3]).await.unwrap();
        let last = w.event(kind, &about).await;
        assert_eq!(last["changes"][0]["field"], "archived", "{kind}: {last}");
    }

    let i = w.issue(json!({"title":"Talk"})).await;
    let gone = w.patch(&i, json!({"archived":true})).await.unwrap();
    w.patch(&gone, json!({"archived":false})).await.unwrap();
    let back = w.event("issue", &i).await;
    let word = json!({"id":id(),"issue":i["id"],"body":"Good that it is back"});
    w.ok(w.bob, "issue.comment", word).await;
    assert_eq!(w.undo(w.ada, &back).await, Err(StaleRevision));

    // A sub-issue says only in its own history that it came. Its parent has to stay all the same.
    let i = w.issue(json!({"title":"Plan"})).await;
    let gone = w.patch(&i, json!({"archived":true})).await.unwrap();
    w.patch(&gone, json!({"archived":false})).await.unwrap();
    let back = w.event("issue", &i).await;
    let child = w.issue(json!({"title":"Step","parent":i["id"]})).await;
    assert_eq!(w.undo(w.ada, &back).await, Err(StaleRevision));
    w.patch(&child, json!({"parent":null})).await.unwrap();
    w.undo(w.ada, &back).await.unwrap();
}

/// A sub-issue can also come by coming back, by hand or by an undo.
#[tokio::test]
async fn a_restored_sub_issue_holds_its_restored_parent() {
    let w = World::new().await;
    let mut held = vec![];
    for by_undo in [false, true] {
        let parent = w.issue(json!({"title":"Plan"})).await;
        let child = w.issue(json!({"title":"Step","parent":parent["id"]})).await;
        let child = w.patch(&child, json!({"archived":true})).await.unwrap();
        let gone = w.event("issue", &child).await;
        let parent = w.patch(&parent, json!({"archived":true})).await.unwrap();
        let parent = w.patch(&parent, json!({"archived":false})).await.unwrap();
        let back = w.event("issue", &parent).await;
        if by_undo {
            w.undo(w.ada, &gone).await.unwrap();
        } else {
            w.patch(&child, json!({"archived":false})).await.unwrap();
        }
        let refused = w.undo(w.ada, &back).await == Err(StaleRevision);
        held.push(refused);
        if refused {
            // Without it nothing is in the way any more.
            let child = w.get(&child).await;
            w.patch(&child, json!({"archived":true})).await.unwrap();
            w.undo(w.ada, &back).await.unwrap();
        }
    }
    assert_eq!(held, [true, true]);
}

/// A relation between a shared and a private issue is known to one person, whichever end goes.
#[tokio::test]
async fn nobody_hears_of_a_relation_to_an_issue_they_cannot_see() {
    let w = World::new().await;
    let shared = w.issue(json!({"title":"Shared"})).await;
    let secret = w.issue(json!({"title":"Mine","scope":"private"})).await;
    let relate = json!({"id":shared["id"],"expected":"1","to":secret["id"],"relation":"relates","remove":false});
    w.ok(w.ada, "issue.relate", relate).await;
    let (mut ada, mut bob) = (Client::load(&w, w.ada).await, Client::load(&w, w.bob).await);
    assert_eq!(
        (
            ada.number_of("issue_relation"),
            bob.number_of("issue_relation")
        ),
        (1, 0)
    );
    for issue in [&shared, &secret] {
        for archived in [true, false] {
            let rev: i64 =
                sqlx::query_scalar("SELECT rev FROM issues WHERE workspace_id=$1 AND id=$2::uuid")
                    .bind(w.ws)
                    .bind(s(&issue["id"]))
                    .fetch_one(&w.admin)
                    .await
                    .unwrap();
            let now = json!({"id":issue["id"],"rev":rev.to_string()});
            w.patch(&now, json!({"archived":archived})).await.unwrap();
            let heard = bob.news(&w).await;
            let mut expected = vec![];
            if issue["id"] == shared["id"] {
                expected.push(("issue".to_owned(), archived));
            }
            assert_eq!(heard, expected);
            for client in [&mut ada, &mut bob] {
                client.follow(&w).await;
            }
            assert_eq!(ada.number_of("issue_relation"), usize::from(!archived));
        }
    }
}

#[tokio::test]
async fn sessions_and_answers_follow_their_issue_out_and_back() {
    let w = World::new().await;
    let i = w.issue(json!({"title":"One"})).await;
    let beat = json!({"session_id":id(),"state":"working","issue":i["id"],"listener":false});
    let session = w.ok(w.agent, "session.beat", beat).await;
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":i["id"],"question":"Blue?","fallback":"Blue","deadline":hour(2)});
    let asked = w.ok(w.agent, "request.ask", ask).await;
    let answer =
        json!({"id":asked["id"],"expected":asked["rev"],"reply":{"type":"answer","text":"Red"}});
    w.ok(w.bob, "request.answer", answer).await;
    let mut bob = Client::load(&w, w.bob).await;
    let mut now = w.get(&i).await;
    for archived in [true, false] {
        now = w.patch(&now, json!({"archived":archived})).await.unwrap();
        bob.follow(&w).await;
        for (kind, id) in [("agent_session", &session["id"]), ("request", &asked["id"])] {
            let named = bob
                .data(kind, id)
                .get("issue")
                .is_some_and(|i| !i.is_null());
            assert_eq!(named, !archived, "{kind}");
        }
    }
}

#[tokio::test]
async fn sub_issues_come_in_the_order_of_the_list() {
    let w = World::new().await;
    let parent = w.issue(json!({"title":"Parent"})).await;
    let mut made = vec![];
    for (title, priority) in [("a", "low"), ("b", "low"), ("c", "low"), ("d", "high")] {
        let child = json!({"title":title,"priority":priority,"parent":parent["id"]});
        made.push(w.issue(child).await);
    }
    let b = w.patch(&made[1], json!({"first":true})).await.unwrap();
    let whole = w.get(&parent).await;
    let order = [3, 1, 0, 2].map(|n| &made[n]["id"]);
    assert_eq!(whole["children"], json!(order));
    let list = json!({"filter":{"parent":parent["id"]}});
    assert_eq!(w.listed(list).await, ["d", "b", "a", "c"]);
    assert_eq!(w.get(&b).await["position"], b["position"]);
}
