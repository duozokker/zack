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
        world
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
        let known = operation(op).unwrap();
        let input = known.parse(input.to_string().as_bytes(), who.private)?;
        let envelope = Envelope {
            input,
            idempotency_key: (known.kind != Kind::Read).then(id),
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
        page["items"].as_array().unwrap().clone()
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
            "UPDATE projects SET created_at=now()-make_interval(hours=>$2) WHERE workspace_id=$1",
            "UPDATE workspaces SET quiet_from=now()-make_interval(hours=>$2) WHERE id=$1",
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
    let c = w.patch(&made[2], json!({"position":1.5})).await.unwrap();
    assert_eq!((&c["position"], &c["rev"]), (&json!(1.5), &json!("2")));
    assert_eq!(w.listed(json!({})).await, ["a", "c", "b", "d", "e"]);
    bob.follow(&w).await;
    // Somebody else took that place. Right behind it is next.
    let d = w
        .patch(&made[3], json!({"priority":"high","position":1.5}))
        .await
        .unwrap();
    assert_eq!(d["position"], 1.75);
    assert_eq!(w.listed(json!({})).await, ["a", "c", "d", "b", "e"]);
    // Before the first and behind the last.
    let e = w
        .patch(&made[4], json!({"priority":"high","position":-3}))
        .await
        .unwrap();
    assert_eq!(w.listed(json!({})).await, ["e", "a", "c", "d", "b"]);
    let e = w.patch(&e, json!({"position":2})).await.unwrap();
    assert_eq!(e["position"], 3.0);
    assert_eq!(w.listed(json!({})).await, ["a", "c", "d", "b", "e"]);
    // A new one comes last, also where somebody already sits on its number.
    w.patch(&e, json!({"position":7})).await.unwrap();
    w.issue(json!({"title":"f","priority":"high"})).await;
    w.issue(json!({"title":"g","priority":"high"})).await;
    let order = ["a", "c", "d", "b", "f", "e", "g"];
    assert_eq!(w.listed(json!({})).await, order);
    let moved = w.event("issue", &c).await;
    w.undo(w.bob, &moved).await.unwrap();
    assert_eq!(
        w.listed(json!({})).await,
        ["a", "d", "b", "c", "f", "e", "g"]
    );
    bob.follow(&w).await;
    for wrong in [json!(1e13), json!(-1e13)] {
        let last = w.get(&made[0]).await;
        assert_eq!(
            w.patch(&last, json!({"position":wrong})).await,
            Err(InvalidInput)
        );
    }
}

#[tokio::test]
async fn a_thousand_moves_to_the_same_spot() {
    let w = World::new().await;
    let mut made = vec![];
    for n in 0..5 {
        made.push(w.issue(json!({"title":format!("{n}")})).await);
    }
    let away = w.patch(&made[4], json!({"archived":true})).await.unwrap();
    let mut bob = Client::load(&w, w.bob).await;
    let mut places: Vec<f64> = (1..=4).map(f64::from).collect();
    let mut spreads = 0;
    // The last two take turns right behind the first, as somebody would who drags them there.
    for n in 0..1000 {
        let mover = 2 + n % 2;
        let next = (1..4)
            .filter(|k| *k != mover)
            .map(|k| places[k])
            .fold(f64::MAX, f64::min);
        let middle = places[0] + (next - places[0]) / 2.0;
        assert!(
            places[0] < middle && middle < next,
            "there is always a middle"
        );
        let before = made[mover].clone();
        made[mover] = w.patch(&before, json!({"position":middle})).await.unwrap();
        let rows: Vec<(String, f64)> = sqlx::query_as(
            "SELECT title,position FROM issues WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY position",
        )
        .bind(w.ws)
        .fetch_all(&w.admin)
        .await
        .unwrap();
        let order: Vec<&str> = rows.iter().map(|(title, _)| title.as_str()).collect();
        let other = 5 - mover;
        let expected = match n {
            0 => ["0", "2", "1", "3"],
            _ => [
                "0",
                if mover == 2 { "2" } else { "3" },
                if other == 2 { "2" } else { "3" },
                "1",
            ],
        };
        assert_eq!(order, expected, "move {n}");
        for (title, position) in &rows {
            places[title.parse::<usize>().unwrap()] = *position;
        }
        spreads += u32::from(places[mover] != middle);
        assert_eq!(
            made[mover]["position"].as_f64(),
            Some(places[mover]),
            "the answer is the truth"
        );
    }
    assert!(
        (10..100).contains(&spreads),
        "the gap ran out {spreads} times"
    );
    bob.follow(&w).await;
    // Nobody wrote the neighbors, so whoever edits one of them is not turned away.
    assert_eq!(w.get(&made[1]).await["rev"], "1");
    // The archived one kept a place of its own.
    w.patch(&away, json!({"archived":false})).await.unwrap();
    let distinct: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT position) FROM issues WHERE workspace_id=$1")
            .bind(w.ws)
            .fetch_one(&w.admin)
            .await
            .unwrap();
    assert_eq!(distinct, 5);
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
            json!({"id":i["id"],"expected":"1","patch":{"position":1.5}}),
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
    let to = |who, position: f64| {
        w.call(
            who,
            "issue.update",
            json!({"id":now["id"],"expected":now["rev"],"patch":{"position":position}}),
        )
    };
    let (one, two) = tokio::join!(to(w.ada, 20.0), to(w.bob, 30.0));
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
        let i = w
            .patch(&i, json!({"position":-(n as f64) / 3.0}))
            .await
            .unwrap();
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
    // Only the lead hears about it.
    let told = w.signals("project").await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["text"], "Website is quiet, archived");
    assert_eq!(told[0]["to"], json!([w.bob.actor]));
    assert_eq!(told[0]["kind"], "outcome");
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

    // Once is enough, today and after two more weeks.
    assert_eq!(w.sweep().await, 0);
    w.age(TWO_WEEKS + 1).await;
    assert_eq!(w.sweep().await, 0);
    assert_eq!(w.signals("project").await.len(), 1);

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
    w.sql("UPDATE workspaces SET quiet_from=now() WHERE id=$1")
        .await;
    assert_eq!(w.sweep().await, 0);
    w.sql("UPDATE workspaces SET quiet_from=now()-interval '15 days' WHERE id=$1")
        .await;
    assert_eq!(w.sweep().await, 1);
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
                "UPDATE projects SET target_date=current_date-1 WHERE workspace_id=$1"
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
async fn a_database_with_data_gets_its_order() {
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
    // The clock of the quiet projects starts now, not when the workspace was made.
    sqlx::query("UPDATE workspaces SET created_at=now()-interval '1 year'")
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        zack_core::run_migrations(&pool, &migrations())
            .await
            .unwrap();
    }
    let kept: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM issues WHERE position=number AND rev=1),
           (SELECT count(*) FROM workspaces WHERE quiet_from>now()-interval '1 hour'),(SELECT count(*) FROM labels)",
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
