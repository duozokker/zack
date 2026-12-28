//! Live flows through the dispatcher against Postgres. Requests run as the runtime role, so row
//! security and column grants are part of every assertion. Each test owns a fresh workspace.
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeMap, path::Path, str::FromStr, sync::Arc, time::Duration};
use tokio::time::Instant;
use zack_core::{Core, Envelope, Output, Principal, access::PRIVATE_SCOPE, sweep, sync};
use zack_proto::{ErrorCode::*, *};
use zack_vault::VaultRoot;

mod common;

const ROOT: [u8; 32] = [7; 32];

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
fn soon(minutes: i64) -> String {
    json!(chrono::Utc::now() + chrono::Duration::minutes(minutes))
        .as_str()
        .unwrap()
        .into()
}
async fn runtime(url: &str) -> PgPool {
    let options = sqlx::postgres::PgConnectOptions::from_str(url)
        .unwrap()
        .options([("role", "zack_runtime")]);
    PgPoolOptions::new()
        .max_connections(6)
        .connect_with(options)
        .await
        .unwrap()
}

struct World {
    admin: PgPool,
    core: Arc<Core>,
    ws: Id,
    /// Workspace owner with an agent.
    ada: Principal,
    ada_agent: Principal,
    /// Another person with an agent that can review.
    bob: Principal,
    bob_agent: Principal,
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
        Self::on(admin, &url()).await
    }
    async fn on(admin: PgPool, url: &str) -> Self {
        let ada = common::workspace(&admin).await;
        let core = Core::new(runtime(url).await, Some(VaultRoot::new(1, ROOT)));
        let mut world = Self {
            admin,
            core: Arc::new(core),
            ws: ada.workspace,
            ada,
            ada_agent: ada,
            bob: ada,
            bob_agent: ada,
        };
        world.bob = world.actor("bob", None, &[]).await;
        world.ada_agent = world.actor("ada-agent", Some(ada.actor), &["build"]).await;
        world.bob_agent = world
            .actor("bob-agent", Some(world.bob.actor), &["review"])
            .await;
        world
    }
    async fn actor(&self, handle: &str, owner: Option<Id>, tags: &[&str]) -> Principal {
        let actor: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,owner_id,capabilities)
             VALUES($1,$2,$2,CASE WHEN $3::uuid IS NULL THEN 'human' ELSE 'agent' END,$3,$4) RETURNING id",
        )
        .bind(self.ws)
        .bind(handle)
        .bind(owner)
        .bind(tags)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        self.connect(actor).await
    }
    async fn connect(&self, actor: Id) -> Principal {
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
    /// Fixture access with the workspace as $1.
    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.ws)
            .execute(&self.admin)
            .await
            .unwrap();
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.ws)
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }
    async fn keyed(
        &self,
        who: Principal,
        op: &str,
        key: Option<&str>,
        input: Value,
    ) -> Result<Output, ErrorCode> {
        let input = operation(op)
            .unwrap()
            .parse(input.to_string().as_bytes(), who.private)?;
        let envelope = Envelope {
            input,
            idempotency_key: key.map(str::to_owned),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        self.core.dispatch(who, envelope, deadline).await
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        let key = id();
        let write = operation(op).unwrap().kind != Kind::Read;
        match self
            .keyed(who, op, write.then_some(key.as_str()), input)
            .await?
        {
            Output::Public(v) => Ok(v),
            Output::Secret(s) => Ok(s.expose().into()),
            Output::SecretMap(m) => Ok(m
                .iter()
                .map(|(k, v)| (k.clone(), Value::from(v.expose())))
                .collect::<serde_json::Map<_, _>>()
                .into()),
        }
    }
    async fn ok(&self, who: Principal, op: &str, input: Value) -> Value {
        let shown = input.to_string();
        self.call(who, op, input)
            .await
            .unwrap_or_else(|e| panic!("{op} failed with {e:?}: {shown}"))
    }
    async fn err(&self, who: Principal, op: &str, input: Value) -> ErrorCode {
        match self.call(who, op, input).await {
            Err(e) => e,
            Ok(v) => panic!("{op} was accepted: {v}"),
        }
    }
    async fn issue(&self, who: Principal, title: &str) -> Value {
        self.issue_with(who, json!({ "title": title })).await
    }
    async fn issue_with(&self, who: Principal, fields: Value) -> Value {
        let input = json!({"id":id(),"fields":fields,"mode":"commit"});
        self.ok(who, "issue.create", input).await["value"].clone()
    }
    async fn get(&self, who: Principal, reference: &str) -> Value {
        self.ok(who, "issue.get", json!({ "ref": reference })).await
    }
    async fn request(&self, who: Principal, request: &Value) -> Value {
        let page = self
            .ok(who, "request.list", json!({"id":request["id"]}))
            .await;
        page["items"].get(0).cloned().unwrap_or(Value::Null)
    }
    async fn inbox(&self, who: Principal) -> Vec<Value> {
        let page = self.ok(who, "inbox.list", json!({})).await;
        assert_eq!(page["total_count"], page["items"].as_array().unwrap().len());
        page["items"].as_array().unwrap().clone()
    }
    async fn wait(&self, who: Principal, input: Value) -> Value {
        self.ok(who, "request.wait", input).await
    }
    async fn head(&self) -> Seq {
        let head = self
            .count("SELECT sync_seq FROM workspaces WHERE id=$1")
            .await;
        Seq::new(head).unwrap()
    }
    async fn last_event(&self, who: Principal, op: &str) -> Value {
        let page = self.ok(who, "event.list", json!({"limit":100})).await;
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == op)
            .unwrap_or_else(|| panic!("no {op} event"))
            .clone()
    }
    async fn undo(&self, who: Principal, event: &Value) -> Result<Value, ErrorCode> {
        self.call(who, "event.undo", json!({"event_id":event["id"]}))
            .await
    }
    async fn handoff(&self, who: Principal, extra: Value) -> Value {
        let mut input = json!({"id":id(),"domain":"code","need":"Review the parser","reason":"It guards imports",
            "success":"A verdict","form":"text","deadline":soon(60)});
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        self.ok(who, "request.handoff", input).await
    }
    /// What the owner of an agent lets it do alone.
    async fn policy(&self, who: Principal, policy: Value) {
        sqlx::query("UPDATE actors SET policy=$3 WHERE workspace_id=$1 AND id=$2")
            .bind(self.ws)
            .bind(who.actor)
            .bind(policy)
            .execute(&self.admin)
            .await
            .unwrap();
    }
    /// Open the owner's private records to one installation, or close them again.
    async fn trust(&self, who: Principal, on: bool) {
        sqlx::query("UPDATE connections SET scopes=$3 WHERE workspace_id=$1 AND id=$2")
            .bind(self.ws)
            .bind(who.connection)
            .bind(if on { vec![PRIVATE_SCOPE] } else { vec![] })
            .execute(&self.admin)
            .await
            .unwrap();
    }
    async fn again(
        &self,
        who: Principal,
        op: &str,
        key: &str,
        input: &Value,
    ) -> Result<Value, ErrorCode> {
        match self.keyed(who, op, Some(key), input.clone()).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("{op}: unexpected secret"),
        }
    }
    async fn batch(
        &self,
        who: Principal,
        outer: &str,
        items: &[(&str, &str, Value)],
    ) -> Result<Vec<Value>, (usize, ErrorCode)> {
        let items = items
            .iter()
            .map(|(op, key, input)| {
                let bytes = input.to_string();
                let input = operation(op).unwrap().parse(bytes.as_bytes(), who.private);
                (input.unwrap(), key.to_string())
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(60);
        // Servers run this on any thread.
        fn sendable<T: Send>(work: T) -> T {
            work
        }
        let done = sendable(self.core.dispatch_batch(who, outer, items, deadline)).await?;
        Ok(done
            .into_iter()
            .map(|o| match o {
                Output::Public(v) => v,
                _ => panic!("unexpected secret"),
            })
            .collect())
    }
    async fn page(
        &self,
        who: Principal,
        page: &str,
        expected: &str,
        title: &str,
        scope: &str,
    ) -> Value {
        let input = json!({"id":page,"expected":expected,"slug":title.to_lowercase().replace(' ', "-"),"title":title,
            "markdown":format!("{title} says so"),"purpose":"knowledge","scope":scope});
        self.ok(who, "page.save", input).await["value"].clone()
    }
    async fn narrow(&self, issue: &Value, scope: &str) {
        let rev = self
            .get(self.ada, &format!("issue:{}", s(&issue["id"])))
            .await["rev"]
            .clone();
        let input = json!({"id":issue["id"],"expected":rev,"patch":{"scope":scope}});
        self.ok(self.ada, "issue.update", input).await;
    }
    async fn collection(&self, visible: &[Principal]) -> String {
        let slug = format!("c{}", Id::new_v4().simple());
        let visible: Vec<_> = visible.iter().map(|p| p.actor).collect();
        let input = json!({"id":id(),"expected":"0","slug":slug,"purpose":"Deploys","visible_to":visible,
            "writers":[],"approvers":[self.ada.actor]});
        self.ok(self.ada, "key.collection", input).await;
        self.set_key(&slug, "0", "first-value").await;
        slug
    }
    async fn set_key(&self, slug: &str, expected: &str, value: &str) {
        let input = json!({"ref":format!("{slug}/TOKEN"),"expected":expected,"value":value});
        self.ok(self.ada, "key.set", input).await;
    }
}
fn proof(reference: impl std::fmt::Display) -> Value {
    json!({"note":"Checked","source_ref":format!("issue:{reference}")})
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

#[tokio::test]
async fn activity_counts_only_the_page_and_one_visible_successor() {
    let w = World::new().await;
    for name in ["first", "second", "third"] {
        w.issue(w.ada, name).await;
    }
    w.issue_with(w.ada, json!({"title":"hidden","scope":"private"}))
        .await;
    let mut input = json!({"limit":1});
    let mut ids = std::collections::HashSet::new();
    for count in [2, 2, 1] {
        let page = w.ok(w.bob, "event.list", input.clone()).await;
        assert_eq!(page["total_count"], count);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert!(ids.insert(page["items"][0]["id"].clone()));
        input["cursor"] = page["cursor"].clone();
    }
    assert!(input["cursor"].is_null());
}

// ---- Issues ----

#[tokio::test]
async fn issues_are_created_changed_and_moved() {
    let w = World::new().await;
    let project = id();
    w.ok(w.ada, "project.save", json!({"id":project,"expected":"0","name":"App","slug":"app","tier":"produkt","side":"sales","health":"on_track","archived":false})).await;
    let label = id();
    w.ok(
        w.ada,
        "label.save",
        json!({"id":label,"expected":"0","name":"bug","color":"#f00"}),
    )
    .await;
    let first = w
        .issue_with(w.ada, json!({"title":"First","body":"Text","project":project,"side":"produkt","labels":[label],"priority":"low"}))
        .await;
    assert_eq!(
        (&first["number"], &first["status"]),
        (&json!(1), &json!("triage"))
    );
    let second = w
        .issue_with(w.bob, json!({"title":"Second","priority":"urgent"}))
        .await;
    assert_eq!(second["number"], 2);

    let patch = json!({"id":first["id"],"expected":"1","patch":{"body":null,"due_on":"2027-01-31",
        "stand":{"goal":"g","done":"d","next":"n","where":"w","open":"o"}}});
    let changed = w.ok(w.bob, "issue.update", patch.clone()).await["value"].clone();
    assert!(changed.get("body").is_none());
    assert_eq!(changed["stand"]["next"], "n");
    assert_eq!(changed["title"], "First");
    assert_eq!(w.err(w.bob, "issue.update", patch).await, StaleRevision);
    assert_eq!(
        w.err(
            w.ada,
            "issue.update",
            json!({"id":second["id"],"expected":"1","patch":{"side":"sales"}})
        )
        .await,
        InvalidInput,
        "a side needs a product"
    );

    for alias in ["Z-1", "ZCK-1", &format!("issue:{}", s(&first["id"]))] {
        assert_eq!(w.get(w.bob, alias).await["id"], first["id"]);
    }
    let listed = w.ok(w.ada, "issue.list", json!({})).await;
    let numbers: Vec<_> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["number"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, [2, 1], "urgent comes before low");
    let filtered = w
        .ok(
            w.ada,
            "issue.list",
            json!({"filter":{"labels":[label],"project":project}}),
        )
        .await;
    assert_eq!(filtered["total_count"], 1);

    // Backlog carries a week, leaving it clears the deadline.
    let backlog = w
        .ok(
            w.ada,
            "issue.transition",
            json!({"id":second["id"],"expected":"1","status":"backlog"}),
        )
        .await;
    let left = s(&backlog["expires_at"]).parse::<Time>().unwrap() - chrono::Utc::now();
    assert!((167..=168).contains(&left.num_hours()));
    w.sql(
        "UPDATE issues SET expires_at=now()+interval '2 hours' WHERE workspace_id=$1 AND number=2",
    )
    .await;
    assert_eq!(w.inbox(w.bob).await[0]["kind"], "decay");
    let renewed = w
        .ok(
            w.bob,
            "issue.update",
            json!({"id":second["id"],"expected":"2","patch":{"renew_backlog":true}}),
        )
        .await;
    let left = s(&renewed["value"]["expires_at"]).parse::<Time>().unwrap() - chrono::Utc::now();
    assert!(left.num_hours() >= 167);
    assert!(w.inbox(w.bob).await.is_empty());

    // An agent closes only what is assigned to it, unless its owner took that away, and only with a
    // proof that holds.
    let assign = json!({"id":second["id"],"expected":"3","patch":{"assignee":w.bob_agent.actor}});
    let proven = json!({"note":"See","source_ref":"Z-1","quote":"First"});
    let close =
        |rev: &str| json!({"id":second["id"],"expected":rev,"status":"done","evidence":proven});
    w.policy(w.bob_agent, json!({"commit":true})).await;
    assert_eq!(
        w.err(w.bob_agent, "issue.transition", close("3")).await,
        Forbidden,
        "not assigned"
    );
    w.ok(w.bob, "issue.update", assign).await;
    for no in [
        json!({"commit":false}),
        json!({"complete":false}),
        json!({"complete":false,"commit":true}),
    ] {
        // Then finishing means handing in, and a person has the last word.
        w.policy(w.bob_agent, no.clone()).await;
        let other = w.issue(w.bob, "Handed in").await;
        let assign =
            json!({"id":other["id"],"expected":"1","patch":{"assignee":w.bob_agent.actor}});
        w.ok(w.bob, "issue.update", assign).await;
        let mut done = close("2");
        done["id"] = other["id"].clone();
        let done = w.ok(w.bob_agent, "issue.transition", done).await;
        assert_eq!(done["status"], "in_review", "{no}");
        let again = json!({"id":other["id"],"expected":"3","status":"done","evidence":proven});
        assert_eq!(
            w.err(w.bob_agent, "issue.transition", again).await,
            Forbidden,
            "{no}"
        );
    }
    w.policy(w.bob_agent, json!({})).await;
    let finish = json!({"id":second["id"],"expected":"4","status":"done"});
    let mut bad = finish.clone();
    bad["evidence"] = json!({"note":"See","source_ref":"Z-1","quote":"not in there"});
    let mut good = finish.clone();
    good["evidence"] = json!({"note":"See","source_ref":"Z-1","quote":"First"});
    assert_eq!(
        w.err(w.bob_agent, "issue.transition", finish).await,
        InvalidInput
    );
    assert_eq!(
        w.err(w.bob_agent, "issue.transition", bad).await,
        InvalidInput
    );
    assert_eq!(
        w.ok(w.bob_agent, "issue.transition", good).await["status"],
        "done"
    );
}

#[tokio::test]
async fn relations_reject_cycles_and_block_work() {
    let w = World::new().await;
    let mut ids = vec![];
    for title in ["A", "B", "C"] {
        ids.push(s(&w.issue(w.ada, title).await["id"]).to_owned());
    }
    let relate = |from: usize, to: usize, rev: &str, relation: &str| json!({"id":ids[from],"expected":rev,"to":ids[to],"relation":relation,"remove":false});
    for relation in ["blocks", "duplicate"] {
        let (a, b, c) = if relation == "blocks" {
            ("1", "1", "1")
        } else {
            ("2", "2", "1")
        };
        w.ok(w.ada, "issue.relate", relate(0, 1, a, relation)).await;
        w.ok(w.ada, "issue.relate", relate(1, 2, b, relation)).await;
        assert_eq!(
            w.err(w.ada, "issue.relate", relate(2, 0, c, relation))
                .await,
            InvalidTransition
        );
    }
    // Both directions of a plain relation are one record.
    w.ok(w.ada, "issue.relate", relate(2, 0, "1", "relates"))
        .await;
    assert_eq!(
        w.err(w.ada, "issue.relate", relate(0, 2, "3", "relates"))
            .await,
        InvalidTransition
    );
    let parent = |child: usize, rev: &str, parent: usize| json!({"id":ids[child],"expected":rev,"patch":{"parent":ids[parent]}});
    w.ok(w.ada, "issue.update", parent(1, "3", 0)).await;
    w.ok(w.ada, "issue.update", parent(2, "2", 1)).await;
    assert_eq!(
        w.err(w.ada, "issue.update", parent(0, "3", 2)).await,
        InvalidTransition
    );
    assert_eq!(
        w.err(w.ada, "issue.update", parent(0, "3", 0)).await,
        InvalidTransition
    );

    let start = json!({"id":ids[1],"expected":"4","status":"in_progress"});
    assert_eq!(
        w.err(w.ada, "issue.transition", start.clone()).await,
        InvalidTransition,
        "its blocker is open"
    );
    w.ok(
        w.ada,
        "issue.transition",
        json!({"id":ids[0],"expected":"3","status":"done"}),
    )
    .await;
    w.ok(w.ada, "issue.transition", start).await;
    let detail = w.get(w.ada, "Z-2").await;
    assert_eq!(detail["children"].as_array().unwrap().len(), 1);
    assert_eq!(detail["relations"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn drafts_wait_for_a_person() {
    let w = World::new().await;
    w.policy(w.ada_agent, json!({"commit":false})).await;
    let source = w.issue(w.ada, "Source text").await;
    let draft = |fields: Value| json!({"id":id(),"fields":fields,"mode":"commit","evidence":proof(s(&source["id"]))});
    let input = draft(json!({"title":"From an agent"}));
    let made = w.ok(w.ada_agent, "issue.create", input.clone()).await;
    let proposal = made["value"].clone();
    assert_eq!(made["type"], "proposal");
    let life = s(&proposal["expires_at"]).parse::<Time>().unwrap() - chrono::Utc::now();
    assert!((167..=168).contains(&life.num_hours()));
    assert_eq!(
        w.count("SELECT next_issue_number FROM workspaces WHERE id=$1")
            .await,
        2
    );
    assert_eq!(w.ok(w.ada, "issue.list", json!({})).await["total_count"], 1);
    let with = w
        .ok(
            w.ada,
            "issue.list",
            json!({"filter":{"include_drafts":true}}),
        )
        .await;
    assert_eq!(with["total_count"], 2);

    let card = w.inbox(w.ada).await.remove(0);
    assert_eq!(
        (&card["kind"], &card["id"]),
        (&json!("proposal"), &proposal["id"])
    );
    assert!(w.inbox(w.bob).await.is_empty());
    let approve = json!({"id":proposal["id"],"expected":"1","decision":"approve"});
    assert_eq!(
        w.err(w.bob, "proposal.resolve", approve.clone()).await,
        NotFound
    );
    assert_eq!(
        w.err(w.ada_agent, "proposal.resolve", approve.clone())
            .await,
        Forbidden
    );
    let done = w.ok(w.ada, "proposal.resolve", approve.clone()).await;
    assert_eq!(done["proposal"]["state"], "accepted");
    let issue = w.get(w.ada, "Z-2").await;
    assert_eq!(issue["id"], input["id"]);
    assert_eq!(issue["creator"], json!(w.ada_agent.actor));
    assert_eq!(
        w.err(w.ada, "proposal.resolve", approve).await,
        StaleRevision
    );

    // Without a source an agent cannot even suggest.
    let mut bare = draft(json!({"title":"No proof"}));
    bare.as_object_mut().unwrap().remove("evidence");
    assert_eq!(w.err(w.ada_agent, "issue.create", bare).await, InvalidInput);

    // A suggestion only applies to the text it was written for.
    let suggest = |rev: &Value, title: &str| json!({"id":issue["id"],"expected":rev,"patch":{"title":title},"evidence":proof(s(&source["id"]))});
    let one = w
        .ok(
            w.ada_agent,
            "issue.update",
            suggest(&issue["rev"], "Better"),
        )
        .await["value"]
        .clone();
    let two = w
        .ok(w.ada_agent, "issue.update", suggest(&issue["rev"], "Best"))
        .await["value"]
        .clone();
    assert_eq!(w.get(w.ada, "Z-2").await["title"], "From an agent");
    let resolve =
        |p: &Value, decision: &str| json!({"id":p["id"],"expected":p["rev"],"decision":decision});
    w.ok(w.ada, "proposal.resolve", resolve(&one, "approve"))
        .await;
    assert_eq!(w.get(w.ada, "Z-2").await["title"], "Better");
    assert_eq!(
        w.err(w.ada, "proposal.resolve", resolve(&two, "approve"))
            .await,
        StaleRevision
    );
    let no = w
        .ok(w.ada, "proposal.resolve", resolve(&two, "reject"))
        .await;
    assert_eq!(no["proposal"]["state"], "rejected");

    // Work for somebody else's agent needs that person.
    let cross = w
        .ok(
            w.ada,
            "issue.create",
            draft(json!({"title":"For Bob","assignee":w.bob_agent.actor})),
        )
        .await;
    assert_eq!(cross["value"]["reviewer"], json!(w.bob.actor));

    // An explicit grant from the owner lets an agent commit.
    w.sql(
        "UPDATE actors SET policy='{\"commit\":true}' WHERE workspace_id=$1 AND handle='ada-agent'",
    )
    .await;
    let direct = w
        .ok(
            w.ada_agent,
            "issue.create",
            draft(json!({"title":"Granted"})),
        )
        .await;
    assert_eq!(direct["type"], "issue");
}

#[tokio::test]
async fn private_records_do_not_leak() {
    let w = World::new().await;
    let secret = w
        .issue_with(w.ada, json!({"title":"Quiet plan","scope":"private"}))
        .await;
    let reference = format!("issue:{}", s(&secret["id"]));
    w.ok(
        w.ada,
        "issue.comment",
        json!({"id":id(),"issue":secret["id"],"body":"quiet note"}),
    )
    .await;
    for who in [w.bob, w.bob_agent, w.ada_agent] {
        for (op, input) in [
            ("issue.get", json!({"ref":"Z-1"})),
            ("issue.get", json!({ "ref": reference })),
            (
                "issue.comment",
                json!({"id":id(),"issue":secret["id"],"body":"hi"}),
            ),
            (
                "issue.update",
                json!({"id":secret["id"],"expected":"1","patch":{"title":"x"}}),
            ),
            (
                "issue.transition",
                json!({"id":secret["id"],"expected":"1","status":"todo"}),
            ),
        ] {
            assert_eq!(w.err(who, op, input).await, NotFound, "{op}");
        }
        assert_eq!(w.ok(who, "issue.list", json!({})).await["total_count"], 0);
        let events = w.ok(who, "event.list", json!({"subject":reference})).await;
        assert_eq!(events["total_count"], 0);
        let found = w.ok(who, "search", json!({"query":"quiet"})).await;
        assert!(!found.to_string().contains("Quiet"), "{found}");
        assert!(!format!("{:?}", snapshot(&w, who, 100).await.rows).contains("uiet"));
    }
    assert_eq!(
        w.err(w.bob, "issue.get", json!({"ref":"Z-99"})).await,
        NotFound,
        "missing and hidden look the same"
    );
    // A person cannot be asked about something they may not see.
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":secret["id"],"question":"Ok?","deadline":soon(5)});
    assert_eq!(w.err(w.ada, "request.ask", ask).await, Forbidden);

    // The owner can open private records to one installation.
    let trusted = w.connect(w.ada_agent.actor).await;
    sqlx::query("UPDATE connections SET scopes=ARRAY[$2] WHERE workspace_id=$1 AND id=$3")
        .bind(w.ws)
        .bind(PRIVATE_SCOPE)
        .bind(trusted.connection)
        .execute(&w.admin)
        .await
        .unwrap();
    assert_eq!(w.get(trusted, "Z-1").await["title"], "Quiet plan");

    // Publishing makes replicas reload instead of guessing what they missed.
    let bob = snapshot(&w, w.bob, 100).await;
    w.ok(
        w.ada,
        "issue.update",
        json!({"id":secret["id"],"expected":"1","patch":{"scope":"workspace"}}),
    )
    .await;
    assert_eq!(delta(&w, w.bob, &bob).await.unwrap_err(), CursorExpired);
    assert_eq!(w.get(w.bob, "Z-1").await["title"], "Quiet plan");
}

#[tokio::test]
async fn a_restored_page_brings_its_facts_back_to_everybody() {
    let w = World::new().await;
    let (page, bare, other) = (id(), id(), id());
    let save = |page: &str, rev: &str, slug: &str, archived: bool| {
        json!({"id":page,"expected":rev,"slug":slug,"title":slug,"markdown":slug,
            "purpose":"knowledge","scope":"workspace","archived":archived})
    };
    for (id, slug) in [(&page, "terms"), (&bare, "bare"), (&other, "other")] {
        w.ok(w.ada, "page.save", save(id, "0", slug, false)).await;
    }
    let fact = async |on: &str, text: &str, source: String| {
        let v = json!({"id":id(),"page":on,"kind":"decision","text":text,"source_ref":source,"valid_from":soon(0)});
        let made = w.ok(w.ada, "fact.record", v).await;
        ("fact".to_string(), s(&made["id"]).parse::<Id>().unwrap())
    };
    // One stands on the page, the other one elsewhere and only rests on it.
    let on = fact(&page, "Thirty days", "wiki:other".into()).await;
    let from = fact(&other, "Terms apply", format!("page:{page}")).await;

    let before = snapshot(&w, w.bob, 100).await;
    assert!(before.rows.contains_key(&on) && before.rows.contains_key(&from));
    w.ok(w.ada, "page.save", save(&page, "1", "terms", true))
        .await;
    assert_eq!(delta(&w, w.bob, &before).await.unwrap_err(), CursorExpired);
    // This one starts while the page is away.
    let away = snapshot(&w, w.bob, 100).await;
    assert!(!away.rows.contains_key(&on));
    w.ok(w.ada, "page.save", save(&page, "2", "terms", false))
        .await;
    assert_eq!(delta(&w, w.bob, &away).await.unwrap_err(), CursorExpired);
    let back = snapshot(&w, w.bob, 100).await;
    assert!(back.rows.contains_key(&on) && back.rows.contains_key(&from));

    // Nothing rests on this one, so nobody loads everything again.
    w.ok(w.ada, "page.save", save(&bare, "1", "bare", true))
        .await;
    let gone = delta(&w, w.bob, &back).await.unwrap();
    w.ok(w.ada, "page.save", save(&bare, "2", "bare", false))
        .await;
    let again = delta(&w, w.bob, &gone).await.unwrap();
    assert_eq!(again.rows, snapshot(&w, w.bob, 100).await.rows);
}

#[tokio::test]
async fn withdrawn_pages_take_everything_along() {
    let w = World::new().await;
    let (source, topic) = (id(), id());
    let save = |page: &str, rev: &str, slug: &str, scope: &str| {
        json!({"id":page,"expected":rev,"slug":slug,"title":slug,"markdown":format!("{slug} salary text"),
            "purpose":"knowledge","scope":scope})
    };
    let key = id();
    let first = w
        .keyed(
            w.bob,
            "page.save",
            Some(&key),
            save(&topic, "0", "topic", "workspace"),
        )
        .await;
    assert!(first.is_ok());
    w.ok(
        w.ada,
        "page.save",
        save(&source, "0", "source", "workspace"),
    )
    .await;
    let fact = async |text: &str, reference: String, old: Option<&Value>| {
        let mut v = json!({"id":id(),"page":topic,"kind":"decision","text":text,"source_ref":reference,"valid_from":soon(0)});
        if let Some(old) = old {
            v["supersedes"] = json!({"ref":format!("fact:{}", s(&old["id"])),"rev":old["rev"]});
        }
        w.ok(w.ada, "fact.record", v).await
    };
    let plain = fact("open fact", format!("page:{topic}"), None).await;
    let direct = fact("salary fact", "wiki:source".into(), Some(&plain)).await;
    let chained = fact("salary echo", format!("fact:{}", s(&direct["id"])), None).await;
    let bob = snapshot(&w, w.bob, 100).await;
    let holds = |r: &Replica, f: &Value| {
        r.rows
            .contains_key(&("fact".into(), s(&f["id"]).parse().unwrap()))
    };
    assert!([&plain, &direct, &chained].iter().all(|f| holds(&bob, f)));

    // The source goes private: replicas reload, and nothing derived from it is left for others.
    w.ok(w.ada, "page.save", save(&source, "1", "source", "private"))
        .await;
    assert_eq!(delta(&w, w.bob, &bob).await.unwrap_err(), CursorExpired);
    let bob = snapshot(&w, w.bob, 100).await;
    assert!(holds(&bob, &plain) && !holds(&bob, &direct) && !holds(&bob, &chained));
    let shown = format!("{:?}", bob.rows);
    assert!(
        !shown.contains("salary fact")
            && !shown.contains("salary echo")
            && !shown.contains(s(&direct["id"]))
    );
    let events = w
        .ok(w.bob, "event.list", json!({"limit":100}))
        .await
        .to_string();
    assert!(events.contains("open fact"));
    assert!(
        !events.contains("salary fact") && !events.contains("salary echo"),
        "{events}"
    );
    let ada = snapshot(&w, w.ada, 100).await;
    assert!(holds(&ada, &direct) && holds(&ada, &chained));

    // Bob's own page, taken over and withdrawn, does not come back through a retry.
    sqlx::query("UPDATE pages SET owner_id=$2 WHERE workspace_id=$1")
        .bind(w.ws)
        .bind(w.ada.actor)
        .execute(&w.admin)
        .await
        .unwrap();
    w.ok(w.ada, "page.save", save(&topic, "1", "topic", "private"))
        .await;
    let again = w
        .keyed(
            w.bob,
            "page.save",
            Some(&key),
            save(&topic, "0", "topic", "workspace"),
        )
        .await;
    assert_eq!(again.err(), Some(NotFound));
    assert!(!holds(&snapshot(&w, w.bob, 100).await, &plain));

    // A key request cannot probe for private issues.
    let hidden = w
        .issue_with(w.ada, json!({"title":"Quiet","scope":"private"}))
        .await;
    let slug = w.collection(&[w.bob]).await;
    for issue in [hidden["id"].clone(), json!(id())] {
        let input = json!({"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"minutes":15,"reason":"Look","issue":issue,
            "target":{"actor":w.bob.actor,"connection":w.bob.connection}});
        assert_eq!(w.err(w.bob, "key.request", input).await, NotFound);
    }
}

// ---- Audit ----

#[tokio::test]
async fn undo_restores_and_refuses() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Before").await;
    let update = |rev: &str, patch: Value| json!({"id":issue["id"],"expected":rev,"patch":patch});
    w.ok(w.ada, "issue.update", update("1", json!({"title":"After"})))
        .await;
    let renamed = w.last_event(w.ada, "issue.update").await;
    assert!(renamed["undoable"].as_bool().unwrap());
    // An unrelated later edit survives.
    w.ok(w.bob, "issue.update", update("2", json!({"body":"Kept"})))
        .await;
    let inverse = w.undo(w.ada, &renamed).await.unwrap();
    assert_eq!(inverse["inverse_of"], renamed["id"]);
    assert_eq!(inverse["op"], "event.undo");
    let now = w.get(w.ada, "Z-1").await;
    assert_eq!(
        (&now["title"], &now["body"]),
        (&json!("Before"), &json!("Kept"))
    );
    assert_eq!(
        w.undo(w.ada, &renamed).await.unwrap_err(),
        InvalidTransition
    );

    // A later edit of the same field wins.
    w.ok(w.ada, "issue.update", update("4", json!({"title":"Third"})))
        .await;
    let third = w.last_event(w.ada, "issue.update").await;
    w.ok(
        w.bob,
        "issue.update",
        update("5", json!({"title":"Fourth"})),
    )
    .await;
    assert_eq!(w.undo(w.ada, &third).await.unwrap_err(), StaleRevision);

    // Agents take back their own changes only.
    assert_eq!(w.undo(w.bob_agent, &third).await.unwrap_err(), Forbidden);

    // Creation is a tombstone while nobody built on it.
    let used = w.last_event(w.ada, "issue.create").await;
    assert_eq!(w.undo(w.ada, &used).await.unwrap_err(), StaleRevision);
    let other = w.issue(w.ada, "Oops").await;
    let created = w.last_event(w.ada, "issue.create").await;
    w.undo(w.ada, &created).await.unwrap();
    assert_eq!(
        w.err(w.ada, "issue.get", json!({"ref":"Z-2"})).await,
        NotFound
    );
    assert_eq!(
        w.issue(w.ada, "Next").await["number"],
        3,
        "numbers are never reused"
    );

    let comment = json!({"id":id(),"issue":issue["id"],"body":"typo"});
    w.ok(w.ada, "issue.comment", comment).await;
    w.undo(w.ada, &w.last_event(w.ada, "issue.comment").await)
        .await
        .unwrap();
    let left = w.get(w.ada, "Z-1").await;
    assert_eq!(left["comments"]["total_count"], 0);

    let relate = json!({"id":issue["id"],"expected":left["rev"],"to":w.get(w.ada,"Z-3").await["id"],"relation":"blocks","remove":false});
    w.ok(w.ada, "issue.relate", relate).await;
    w.undo(w.ada, &w.last_event(w.ada, "issue.relate").await)
        .await
        .unwrap();
    assert_eq!(w.get(w.ada, "Z-1").await["relations"], json!([]));

    let label = id();
    w.ok(
        w.ada,
        "label.save",
        json!({"id":label,"expected":"0","name":"x","color":"red"}),
    )
    .await;
    let made = w.last_event(w.ada, "label.save").await;
    w.ok(
        w.ada,
        "label.save",
        json!({"id":label,"expected":"1","name":"y","color":"red"}),
    )
    .await;
    w.undo(w.ada, &w.last_event(w.ada, "label.save").await)
        .await
        .unwrap();
    let name: String = sqlx::query_scalar("SELECT name FROM labels WHERE workspace_id=$1")
        .bind(w.ws)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    assert_eq!(name, "x");
    assert_eq!(w.undo(w.ada, &made).await.unwrap_err(), StaleRevision);

    let page = id();
    let save = |rev: &str, text: &str| json!({"id":page,"expected":rev,"slug":"notes","title":"Notes","markdown":text,"purpose":"knowledge","scope":"workspace"});
    w.ok(w.ada, "page.save", save("0", "one")).await;
    w.ok(w.ada, "page.save", save("1", "two")).await;
    w.undo(w.ada, &w.last_event(w.ada, "page.save").await)
        .await
        .unwrap();
    let restored = w.ok(w.ada, "page.get", json!({"ref":"wiki:notes"})).await;
    assert_eq!(
        (&restored["markdown"], &restored["rev"]),
        (&json!("one"), &json!("3"))
    );

    // Archiving is a save too. The page is gone for everybody until a person brings it back.
    let with = |rev: &str, archived: bool| {
        let mut v = save(rev, "one");
        v["archived"] = json!(archived);
        v
    };
    let agent = w.err(w.ada_agent, "page.save", with("3", true)).await;
    assert_eq!(agent, Forbidden);
    w.ok(w.ada, "page.save", with("3", true)).await;
    for (op, input) in [
        ("page.get", json!({"ref":"wiki:notes"})),
        ("page.get", json!({"ref":format!("page:{page}")})),
        ("page.save", save("4", "late")),
    ] {
        assert_eq!(w.err(w.ada, op, input).await, NotFound, "{op}");
    }
    let archived = w.last_event(w.ada, "page.save").await;
    assert_eq!(archived["undoable"], false);
    // Bringing it back changes nothing else, also when somebody still has an older version of it.
    let mut old = with("4", false);
    (old["title"], old["markdown"]) = (json!("Old"), json!("old"));
    (old["slug"], old["scope"]) = (json!("old"), json!("private"));
    let answer = w.ok(w.ada, "page.save", old).await;
    let back = w.ok(w.ada, "page.get", json!({"ref":"wiki:notes"})).await;
    for page in [&answer["value"], &back] {
        assert_eq!(
            (&page["title"], &page["markdown"], &page["slug"]),
            (&json!("Notes"), &json!("one"), &json!("notes"))
        );
        assert_eq!(
            (&page["scope"], &page["rev"]),
            (&json!("workspace"), &json!("5"))
        );
    }
    assert_eq!(
        w.err(w.ada, "page.get", json!({"ref":"wiki:old"})).await,
        NotFound
    );

    // Access changes are never undone.
    w.collection(&[w.ada_agent]).await;
    for op in ["key.collection", "key.set"] {
        let event = w.last_event(w.ada, op).await;
        assert_eq!(event["undoable"], false);
        assert_eq!(w.undo(w.ada, &event).await.unwrap_err(), InvalidTransition);
    }
    let all = w.ok(w.ada, "event.list", json!({"limit":100})).await;
    assert!(!all.to_string().contains("first-value"));
    assert_eq!(
        w.undo(w.ada, &json!({"id":id()})).await.unwrap_err(),
        NotFound
    );
    assert!(other["id"].is_string());
}

// ---- Idempotency ----

#[tokio::test]
async fn retries_replay_and_conflicts_are_refused() {
    let w = World::new().await;
    let key = id();
    let input = json!({"id":id(),"fields":{"title":"Once"},"mode":"commit"});
    let public = |o: Output| match o {
        Output::Public(v) => v,
        _ => panic!("private output"),
    };
    // Concurrent sends of one key commit once.
    let sends = (0..4).map(|_| w.keyed(w.ada, "issue.create", Some(&key), input.clone()));
    let mut results = vec![];
    for send in futures(sends).await {
        results.push(public(send.unwrap()));
    }
    assert!(results.windows(2).all(|r| r[0] == r[1]));
    let head = w.head().await;
    for table in ["issues", "operation_receipts", "audit_events"] {
        let rows = w
            .count(&format!(
                "SELECT count(*) FROM {table} WHERE workspace_id=$1"
            ))
            .await;
        assert_eq!(rows, 1, "{table}");
    }
    let mut other = input.clone();
    other["fields"]["title"] = "Twice".into();
    let conflict = w.keyed(w.ada, "issue.create", Some(&key), other).await;
    assert_eq!(conflict.err(), Some(IdempotencyConflict));
    let conflict = w
        .keyed(
            w.ada,
            "label.save",
            Some(&key),
            json!({"id":id(),"expected":"0","name":"l","color":"red"}),
        )
        .await;
    assert_eq!(conflict.err(), Some(IdempotencyConflict));
    assert_eq!(w.head().await, head);
    // The key belongs to one connection.
    let mine = json!({"id":id(),"fields":{"title":"Bob's"},"mode":"commit"});
    assert!(
        w.keyed(w.bob, "issue.create", Some(&key), mine)
            .await
            .is_ok()
    );

    for bad in [None, Some("short")] {
        let result = w.keyed(w.ada, "issue.create", bad, input.clone()).await;
        assert_eq!(result.err(), Some(InvalidInput));
    }

    // A failed write leaves its key free.
    let retry = id();
    let stale = json!({"id":input["id"],"expected":"9","patch":{"title":"No"}});
    let failed = w.keyed(w.ada, "issue.update", Some(&retry), stale).await;
    assert_eq!(failed.err(), Some(StaleRevision));
    let fresh = json!({"id":input["id"],"expected":"1","patch":{"title":"Yes"}});
    assert!(
        w.keyed(w.ada, "issue.update", Some(&retry), fresh)
            .await
            .is_ok()
    );

    // Private values leave a marker, so a replay cannot repeat them.
    w.collection(&[]).await;
    let receipts: Vec<String> = sqlx::query_scalar(
        "SELECT safe_result_ref::text FROM operation_receipts WHERE workspace_id=$1",
    )
    .bind(w.ws)
    .fetch_all(&w.admin)
    .await
    .unwrap();
    assert!(receipts.iter().all(|r| !r.contains("first-value")));

    // The same presence twice is one change.
    let beat = json!({"session_id":id(),"state":"working","listener":true});
    w.ok(w.ada_agent, "session.beat", beat.clone()).await;
    let head = w.head().await;
    w.ok(w.ada_agent, "session.beat", beat).await;
    assert_eq!(w.head().await, head);
}
async fn futures<T>(all: impl Iterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut all: Vec<_> = all.map(Box::pin).collect();
    let mut done: Vec<Option<T>> = all.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        for (slot, f) in done.iter_mut().zip(&mut all) {
            if slot.is_none()
                && let std::task::Poll::Ready(v) = f.as_mut().poll(cx)
            {
                *slot = Some(v);
            }
        }
        if done.iter().all(Option::is_some) {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

// ---- Requests ----

#[tokio::test]
async fn questions_reach_a_person_and_come_back() {
    let w = World::new().await;
    let ask = |extra: Value| {
        let mut v = json!({"id":id(),"to":w.ada.actor,"question":"Ship it?","options":["yes","no"],
            "recommended":"yes","fallback":"no","deadline":soon(30)});
        for (k, e) in extra.as_object().unwrap() {
            v[k] = e.clone();
        }
        v
    };
    assert_eq!(
        w.err(
            w.ada_agent,
            "request.ask",
            ask(json!({"deadline":soon(-1)}))
        )
        .await,
        InvalidInput
    );
    assert_eq!(
        w.err(
            w.ada_agent,
            "request.ask",
            ask(json!({"to":w.bob_agent.actor}))
        )
        .await,
        Forbidden
    );
    let asked = w.ok(w.ada_agent, "request.ask", ask(json!({}))).await;
    let since = w.head().await;
    let card = w.inbox(w.ada).await.remove(0);
    assert_eq!(
        (&card["kind"], &card["summary"]),
        (&json!("question"), &json!("Ship it?"))
    );
    assert_eq!(w.request(w.bob, &asked).await, Value::Null);

    let reply = |rev: &Value, reply: Value| json!({"id":asked["id"],"expected":rev,"reply":reply});
    let snoozed = w
        .ok(
            w.ada,
            "request.answer",
            reply(&asked["rev"], json!({"type":"snooze","until":soon(10)})),
        )
        .await;
    assert!(w.inbox(w.ada).await.is_empty());
    assert_eq!(
        w.ok(w.ada, "inbox.list", json!({"resolved":true})).await["total_count"],
        1
    );
    assert_eq!(
        w.err(
            w.ada_agent,
            "request.answer",
            reply(&snoozed["rev"], json!({"type":"answer","text":"me"}))
        )
        .await,
        Forbidden
    );
    assert_eq!(
        w.err(
            w.ada,
            "request.answer",
            reply(&asked["rev"], json!({"type":"answer","text":"yes"}))
        )
        .await,
        StaleRevision
    );
    let done = w
        .ok(
            w.ada,
            "request.answer",
            reply(&snoozed["rev"], json!({"type":"answer","text":"yes"})),
        )
        .await;
    assert_eq!(
        (&done["state"], &done["outcome"]["text"]),
        (&json!("answered"), &json!("yes"))
    );
    let page = w
        .wait(w.ada_agent, json!({"since":since,"seconds":0}))
        .await;
    assert_eq!(page["items"][0]["kind"], "answer");
    assert_eq!(page["items"][0]["outcome"]["text"], "yes");

    // A passed deadline counts before the sweep ran, and a late answer still replaces the fallback.
    let late = w.ok(w.ada_agent, "request.ask", ask(json!({}))).await;
    w.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1 AND state='pending'")
        .await;
    let seen = w.request(w.ada_agent, &late).await;
    assert_eq!(
        (&seen["state"], &seen["outcome"]["text"]),
        (&json!("fallback"), &json!("no"))
    );
    let answer =
        json!({"id":late["id"],"expected":late["rev"],"reply":{"type":"answer","text":"yes"}});
    assert_eq!(
        w.ok(w.ada, "request.answer", answer).await["state"],
        "answered"
    );
}

#[tokio::test]
async fn handoffs_are_claimed_released_and_delivered() {
    let w = World::new().await;
    let source = w.issue(w.ada, "Parser").await;
    let made = w
        .handoff(
            w.ada_agent,
            json!({"capability":"review","issue":source["id"]}),
        )
        .await;
    assert_eq!(made["state"], "open");
    // The tag is all a stranger learns before release.
    let seen = w.request(w.bob_agent, &made).await;
    assert_eq!(
        seen["body"],
        json!({"type":"restricted","capability":"review"})
    );
    assert!(seen.get("issue").is_none() && seen.get("card").is_none());
    let third = w
        .actor("other-reviewer", Some(w.bob.actor), &["review"])
        .await;
    assert_eq!(
        w.ok(third, "request.list", json!({"available":true})).await["total_count"],
        1
    );
    assert_eq!(w.request(w.bob, &made).await["body"]["type"].as_str(), None);

    let claim = json!({"id":made["id"],"expected":"1"});
    assert_eq!(
        w.err(w.ada_agent, "request.claim", claim.clone()).await,
        Forbidden
    );
    // Two eligible agents race, exactly one wins.
    let race = [w.bob_agent, third].map(|p| w.call(p, "request.claim", claim.clone()));
    let race = futures(race.into_iter()).await;
    assert_eq!(race.iter().filter(|r| r.is_ok()).count(), 1);
    let (winner, loser) = if race[0].is_ok() {
        (w.bob_agent, third)
    } else {
        (third, w.bob_agent)
    };
    let claimed = race.into_iter().find_map(Result::ok).unwrap();
    assert_eq!(claimed["state"], "pending_release");
    assert_eq!(claimed["body"]["type"], "restricted");
    assert_eq!(w.request(loser, &made).await, Value::Null);

    let card = w.inbox(w.bob).await.remove(0);
    assert_eq!(
        (&card["kind"], &card["summary"]),
        (&json!("handoff"), &json!("Review the parser"))
    );
    let release = json!({"id":made["id"],"expected":"2","reply":{"type":"approve"}});
    assert_eq!(
        w.err(w.ada, "request.answer", release.clone()).await,
        Forbidden
    );
    w.ok(w.bob, "request.answer", release).await;
    assert_eq!(
        w.request(winner, &made).await["body"]["need"],
        "Review the parser"
    );

    // A person takes over one step. Delivery waits for them.
    let progress =
        json!({"id":made["id"],"expected":"3","reply":{"type":"progress","text":"Half way"}});
    w.ok(winner, "request.answer", progress).await;
    let child = w
        .ok(
            winner,
            "request.takeover",
            json!({"id":id(),"parent":made["id"],"instruction":"Sign in","where":"Console"}),
        )
        .await;
    let deliver = |text: &str| json!({"id":made["id"],"expected":"4","result":{"type":"text","text":text},"evidence":proof(s(&source["id"]))});
    assert_eq!(
        w.err(winner, "request.deliver", deliver("Good")).await,
        InvalidTransition
    );
    assert_eq!(w.inbox(w.bob).await[0]["kind"], "takeover");
    let done = json!({"id":child["id"],"expected":"1","reply":{"type":"approve"}});
    assert_eq!(
        w.ok(w.bob, "request.answer", done).await["state"],
        "answered"
    );

    let mut unproven = deliver("Good");
    unproven["evidence"]["quote"] = "made up".into();
    assert_eq!(
        w.err(winner, "request.deliver", unproven).await,
        InvalidInput
    );

    // The requester waits without polling and wakes on the commit.
    let session = id();
    w.ok(
        w.ada_agent,
        "session.beat",
        json!({"session_id":session,"state":"waiting_for_human","listener":true}),
    )
    .await;
    let first = w.wait(w.ada_agent, json!({"since":"0","seconds":0})).await;
    assert_eq!(first["items"][0]["text"], "Half way");
    let since = first["cursor"].clone();
    let started = Instant::now();
    let (woken, delivered) = tokio::join!(
        w.wait(w.ada_agent, json!({"since":since,"seconds":10})),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            w.ok(winner, "request.deliver", deliver("Good")).await
        }
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "woke by hint, not by timeout"
    );
    assert_eq!(delivered["state"], "delivered");
    let item = &woken["items"][0];
    assert_eq!(
        (&item["kind"], &item["outcome"]["text"]),
        (&json!("outcome"), &json!("Good"))
    );
    let brief = w
        .ok(w.ada_agent, "prime", json!({"session_id":session}))
        .await;
    assert_eq!(brief["unread"], json!([made["id"]]));

    // A filtered wait on something finished answers at once.
    let started = Instant::now();
    let page = w
        .wait(
            w.ada_agent,
            json!({"id":made["id"],"since":w.head().await,"seconds":10}),
        )
        .await;
    assert_eq!(page["current"]["state"], "delivered");
    assert!(page.get("receipt").is_none());
    assert!(started.elapsed() < Duration::from_secs(5));
    let started = Instant::now();
    let empty = w
        .wait(w.bob, json!({"since":w.head().await,"seconds":1}))
        .await;
    assert_eq!(empty["items"], json!([]));
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(
        w.err(w.bob, "request.wait", json!({"since":"999999"}))
            .await,
        CursorExpired
    );
}

#[tokio::test]
async fn keys_travel_with_a_handoff_in_one_commit() {
    let w = World::new().await;
    let slug = w.collection(&[w.ada_agent, w.bob]).await;
    let name = format!("{slug}/TOKEN");
    let keyed = |version: &str| json!({"target":w.ada_agent.actor,"key_batch":{"refs":[{"ref":name,"version":version}],"minutes":30}});
    let claim = async |made: &Value| {
        let claimed = w
            .ok(
                w.ada_agent,
                "request.claim",
                json!({"id":made["id"],"expected":"1"}),
            )
            .await;
        assert_eq!(claimed["state"], "pending_release");
    };
    let answer = |made: &Value, reply: Value| json!({"id":made["id"],"expected":"2","reply":reply});
    let active = "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND state='active' AND revoked_at IS NULL";
    let redeem = |lease: &Value, version: &str| json!({"refs":[{"ref":name,"version":version}],"leases":[lease]});

    // One card decides about the work and its keys.
    let made = w.handoff(w.bob, keyed("1")).await;
    claim(&made).await;
    let cards = w.inbox(w.ada).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(
        (&cards[0]["kind"], &cards[0]["id"]),
        (&json!("handoff"), &made["id"])
    );
    let release = answer(&made, json!({"type":"release_with_key","minutes":15}));
    assert_eq!(
        w.err(w.bob, "request.answer", release.clone()).await,
        Forbidden
    );
    assert_eq!(w.count(active).await, 0);
    let released = w.ok(w.ada, "request.answer", release).await;
    assert_eq!(released["state"], "released");
    assert_eq!(w.count(active).await, 1);
    let (lease, minutes): (Id, f64) = sqlx::query_as(
        "SELECT id,(extract(epoch FROM expires_at-now())/60)::float8 FROM key_leases WHERE workspace_id=$1",
    )
    .bind(w.ws)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    assert!((14.0..=15.0).contains(&minutes), "{minutes}");
    let lease = json!(lease);
    let values = w.ok(w.ada_agent, "key.redeem", redeem(&lease, "1")).await;
    assert!(values.to_string().contains("first-value"));
    assert_eq!(
        w.err(w.bob_agent, "key.redeem", redeem(&lease, "1")).await,
        TargetMismatch
    );

    // Stopping the work ends its access.
    let stop = json!({"id":made["id"],"expected":"3","reason":"Not needed"});
    assert_eq!(
        w.ok(w.bob, "request.stop", stop).await["state"],
        "withdrawn"
    );
    assert_eq!(w.count(active).await, 0);
    assert_eq!(
        w.err(w.ada_agent, "key.redeem", redeem(&lease, "1")).await,
        Forbidden
    );

    // A key that changed in between aborts everything.
    let made = w.handoff(w.bob, keyed("1")).await;
    claim(&made).await;
    w.set_key(&slug, "1", "second-value").await;
    let head = w.head().await;
    let release = answer(&made, json!({"type":"release_with_key"}));
    assert_eq!(w.err(w.ada, "request.answer", release).await, KeyChanged);
    assert_eq!((w.head().await, w.count(active).await), (head, 0));
    assert_eq!(w.request(w.ada, &made).await["state"], "pending_release");
    let without = answer(&made, json!({"type":"release_without_key"}));
    assert_eq!(
        w.ok(w.ada, "request.answer", without).await["state"],
        "released"
    );
    let open = "SELECT count(*) FROM key_batches WHERE workspace_id=$1 AND state='pending'";
    assert_eq!((w.count(open).await, w.count(active).await), (0, 0));

    // A result may point at a key, and only at the version it was made with.
    let deliver = |version: &str| {
        json!({"id":made["id"],"expected":"3","evidence":{"note":"Did it","source_ref":format!("actor:{}",w.bob.actor)},
            "result":{"type":"text","text":"Stored","key_ref":{"ref":name,"version":version}}})
    };
    assert_eq!(
        w.err(w.ada_agent, "request.deliver", deliver("1")).await,
        KeyChanged
    );
    let done = w.ok(w.ada_agent, "request.deliver", deliver("2")).await;
    assert_eq!(done["key_ref"]["version"], "2");

    // Nothing that is kept or shared holds a value.
    for table in [
        "operation_receipts",
        "audit_events",
        "sync_log",
        "request_messages",
        "requests",
        "search_documents",
    ] {
        let leaked = w
            .count(&format!(
                "SELECT count(*) FROM {table} t WHERE workspace_id=$1 AND to_jsonb(t)::text ~ '(first|second)-value'"
            ))
            .await;
        assert_eq!(leaked, 0, "{table}");
    }
}

/// Work is proven by the request it was done for, on an issue or not. Whoever has no part in the
/// request does not see that proof.
#[tokio::test]
async fn whoever_works_on_a_request_may_cite_it() {
    let w = World::new().await;
    let cara = w.actor("cara", None, &[]).await;
    let task = w
        .issue_with(w.ada, json!({"title":"Mail","assignee":w.bob.actor}))
        .await;
    // Between two others, so the requester could never check it.
    let other = w.handoff(w.bob_agent, json!({"target":w.bob.actor})).await;
    // By the requester, but on an issue that became private to Bob.
    let shut = w.issue(w.bob, "Payroll").await;
    let on = json!({"target":w.bob.actor,"issue":shut["id"]});
    let hidden = w.handoff(w.ada_agent, on).await;
    let hide = json!({"id":shut["id"],"expected":"1","patch":{"scope":"private"}});
    w.ok(w.bob, "issue.update", hide).await;
    for on in [json!({}), json!({"issue":task["id"]})] {
        let mut extra = on.clone();
        extra["target"] = json!(w.bob.actor);
        let made = w.handoff(w.ada_agent, extra).await;
        let cites = |cited: &Value| json!({"note":"The mailer confirmed it","source_ref":format!("request:{}", s(&cited["id"]))});
        let claim = json!({"id":made["id"],"expected":"1"});
        w.ok(w.bob, "request.claim", claim).await;
        let comment = json!({"id":id(),"issue":task["id"],"body":"Sent","evidence":cites(&made)});
        w.ok(w.bob, "issue.comment", comment).await;
        let deliver = |cited: &Value| json!({"id":made["id"],"expected":"2","result":{"type":"text","text":"It is out"},"evidence":cites(cited)});
        for cited in [&other, &hidden] {
            assert_eq!(
                w.err(w.bob, "request.deliver", deliver(cited)).await,
                InvalidInput
            );
        }
        let done = w.ok(w.bob, "request.deliver", deliver(&made)).await;
        assert_eq!(done["state"], "delivered");
        let seen = w.request(w.ada_agent, &made).await;
        assert_eq!(
            (
                &seen["outcome"]["text"],
                &seen["outcome"]["evidence"]["note"]
            ),
            (&json!("It is out"), &json!("The mailer confirmed it"))
        );
        assert_eq!(w.request(cara, &made).await, Value::Null, "{on}");

        let ended = w
            .issue_with(w.ada, json!({"title":"Send it","assignee":w.bob.actor}))
            .await;
        let done = json!({"id":ended["id"],"expected":"1","status":"done","evidence":cites(&made)});
        w.ok(w.bob, "issue.transition", done).await;
        for issue in [&task, &ended] {
            let reference = format!("issue:{}", s(&issue["id"]));
            for (who, told) in [(w.bob, true), (w.ada, true), (cara, false)] {
                let text = w.get(who, &reference).await.to_string();
                for word in [
                    "The mailer confirmed it",
                    s(&made["id"]),
                    "Review the parser",
                ] {
                    assert!(told || !text.contains(word), "{on}: {word} in {text}");
                }
                assert_eq!(
                    text.contains("The mailer confirmed it"),
                    told,
                    "{on}: {text}"
                );
            }
        }
    }
}

/// Replicas start again when something is taken away that a text rests on. The proof of a finished
/// issue is such a text.
#[tokio::test]
async fn what_an_issue_was_finished_on_does_not_go_unnoticed() {
    let w = World::new().await;
    let (_, anna) = customer(&w, w.ada).await;
    for (cites, starts_again) in [(false, false), (true, true)] {
        let note = noted(&anna, "She signed", json!({}));
        w.ok(w.ada, "note.save", note.clone()).await;
        if cites {
            let task = w.issue(w.ada, "Contract").await;
            let source = format!("contact_note:{}", s(&note["id"]));
            let done = json!({"id":task["id"],"expected":"1","status":"done",
                "evidence":{"note":"Signed","source_ref":source}});
            w.ok(w.ada, "issue.transition", done).await;
        }
        let before = snapshot(&w, w.bob, 100).await.epoch;
        let gone = json!({"id":note["id"],"expected":"1","archived":true});
        w.ok(w.ada, "note.save", gone).await;
        let after = snapshot(&w, w.bob, 100).await.epoch;
        assert_eq!(after != before, starts_again);
    }
}

/// Who else may read something is up to the person it belongs to: not to their agent, whatever that
/// reads, and not to a colleague or theirs.
#[tokio::test]
async fn only_whose_it_is_changes_who_may_see_it() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let area = id();
    let project = json!({"id":area,"expected":"0","slug":"area","name":"Area","tier":"firma","health":"unknown","archived":false});
    w.ok(w.ada, "project.save", project).await;
    let kinds = [
        ("contact.save", "contacts", "scope"),
        ("issue.update", "issues", "scope"),
        ("page.save", "pages", "scope"),
        ("view.save", "saved_views", "visibility"),
    ];
    // What was said about a contact, on an issue or on a page is as open as that, and no write names
    // the scope of a fact or an edge. The versions of a page keep what they had.
    let known: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text,column_name::text FROM information_schema.columns
         WHERE table_schema='public' AND column_name IN ('scope','visibility') AND table_name<>ALL('{page_aliases,page_versions,memory_facts,memory_edges}') ORDER BY 1",
    )
    .fetch_all(&w.admin)
    .await
    .unwrap();
    let listed: Vec<_> = kinds.map(|k| (k.1.to_owned(), k.2.to_owned())).to_vec();
    assert_eq!(known, listed, "say here who may publish the new kind");
    for (op, table, column) in kinds {
        for (from, to) in [("private", "workspace"), ("workspace", "private")] {
            for maker in [w.ada, w.ada_agent] {
                // An agent only suggests a page.
                if op == "page.save" && maker.actor == w.ada_agent.actor {
                    continue;
                }
                let thing = id();
                let input = |rev: &str, scope: &str| match op {
                    "contact.save" => {
                        json!({"id":thing,"expected":rev,"project":area,"name":"Anna","stage":"lead","scope":scope,"archived":false})
                    }
                    "view.save" => {
                        json!({"id":thing,"expected":rev,"name":"Mine","filter":{},"layout":"list","visibility":scope})
                    }
                    "page.save" => {
                        json!({"id":thing,"expected":rev,"slug":format!("p-{thing}"),"title":"Plan","markdown":"Text",
                            "purpose":"knowledge","scope":scope,"evidence":{"note":"Seen","source_ref":format!("project:{area}")}})
                    }
                    _ if rev == "0" => {
                        json!({"id":thing,"fields":{"title":"Mine","scope":scope},"mode":"commit"})
                    }
                    _ => {
                        json!({"id":thing,"expected":rev,"patch":{"scope":scope},"evidence":{"note":"Seen","source_ref":format!("project:{area}")}})
                    }
                };
                let make = if op == "issue.update" {
                    "issue.create"
                } else {
                    op
                };
                w.ok(maker, make, input("0", from)).await;
                let sql = format!("SELECT {column} FROM {table} WHERE id=$1::uuid");
                let now = async || -> String {
                    sqlx::query_scalar(&sql)
                        .bind(&thing)
                        .fetch_one(&w.admin)
                        .await
                        .unwrap()
                };
                let what = format!("{op} {from} by {}", maker.actor == w.ada.actor);
                for who in [w.ada_agent, w.bob, w.bob_agent] {
                    let sent = w.call(who, op, input("1", to)).await;
                    // At most a question to a person comes of it.
                    assert_eq!(now().await, from, "{what}: {sent:?}");
                }
                // A view that an agent keeps for itself is not even shown to its person.
                if op == "view.save" && from == "private" && maker.actor == w.ada_agent.actor {
                    assert_eq!(w.err(w.ada, op, input("1", to)).await, NotFound);
                    continue;
                }
                w.ok(w.ada, op, input("1", to)).await;
                assert_eq!(now().await, to, "{what}");
                let changed = w.last_event(w.ada, op).await;
                for who in [w.ada_agent, w.bob, w.bob_agent] {
                    assert!(w.undo(who, &changed).await.is_err(), "{what}");
                    assert_eq!(now().await, to, "{what}");
                }
            }
        }
    }
}

#[tokio::test]
async fn a_credential_is_fetched_once() {
    let w = World::new().await;
    let source = w.issue(w.ada, "Access").await;
    let make = async || {
        let made = w
            .handoff(
                w.ada_agent,
                json!({"target":w.bob.actor,"form":"credential"}),
            )
            .await;
        // People take work without asking themselves for release.
        let claimed = w
            .ok(
                w.bob,
                "request.claim",
                json!({"id":made["id"],"expected":"1"}),
            )
            .await;
        assert_eq!(claimed["state"], "released");
        made
    };
    let deliver = |made: &Value| json!({"id":made["id"],"expected":"2","result":{"type":"credential","value":"hunter-two"},"evidence":proof(s(&source["id"]))});
    let made = make().await;
    let shared = Principal {
        private: false,
        ..w.bob
    };
    let input = operation("request.deliver")
        .unwrap()
        .parse(deliver(&made).to_string().as_bytes(), true)
        .unwrap();
    let envelope = Envelope {
        input,
        idempotency_key: Some(id()),
    };
    let refused = w
        .core
        .dispatch(shared, envelope, Instant::now() + Duration::from_secs(9))
        .await;
    assert_eq!(
        refused.err(),
        Some(Forbidden),
        "values need the private channel"
    );
    let done = w.ok(w.bob, "request.deliver", deliver(&made)).await;
    assert!(!done.to_string().contains("hunter"));
    let seen = w.request(w.ada_agent, &made).await["outcome"]["one_use"].clone();
    let (_, one_use) = s(&seen["ref"]).split_once(':').unwrap();
    let receive = json!({"id":one_use,"expected":seen["rev"]});
    for other in [w.bob, w.ada, w.connect(w.ada_agent.actor).await] {
        assert_eq!(
            w.err(other, "key.receive", receive.clone()).await,
            TargetMismatch
        );
    }
    assert_eq!(
        w.ok(w.ada_agent, "key.receive", receive.clone()).await,
        "hunter-two"
    );
    assert_eq!(w.err(w.ada_agent, "key.receive", receive).await, Consumed);

    // Withdrawn before anybody read it.
    let made = make().await;
    w.ok(w.bob, "request.deliver", deliver(&made)).await;
    let seen = w.request(w.ada_agent, &made).await;
    let stop = json!({"id":made["id"],"expected":seen["rev"],"reason":"Wrong one"});
    assert_eq!(
        w.ok(w.ada_agent, "request.stop", stop).await["state"],
        "revoked"
    );
    let left =
        "SELECT count(*) FROM one_use_secrets WHERE workspace_id=$1 AND ciphertext IS NOT NULL";
    assert_eq!(w.count(left).await, 0);
    for table in [
        "operation_receipts",
        "audit_events",
        "sync_log",
        "request_messages",
        "requests",
    ] {
        let leaked = w
            .count(&format!("SELECT count(*) FROM {table} t WHERE workspace_id=$1 AND to_jsonb(t)::text LIKE '%hunter%'"))
            .await;
        assert_eq!(leaked, 0, "{table}");
    }
}

// ---- Sync ----

#[derive(Debug, Clone, PartialEq)]
struct Replica {
    rows: BTreeMap<(String, Id), Value>,
    epoch: Seq,
    through: Seq,
}
async fn snapshot(w: &World, who: Principal, limit: u32) -> Replica {
    let mut rows = BTreeMap::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = sync::sync_page(
            &w.core.pool,
            who,
            Seq::ZERO,
            None,
            Some(limit),
            cursor.as_deref(),
        )
        .await
        .unwrap();
        assert_eq!(page.mode, SyncMode::Snapshot);
        for row in page.objects.unwrap() {
            rows.insert((row.kind.clone(), row.id), json!(row));
        }
        if !page.more {
            return Replica {
                rows,
                epoch: page.epoch,
                through: page.through,
            };
        }
        assert_eq!(page.through, Seq::ZERO, "a partial snapshot is no position");
        cursor = page.cursor;
    }
}
async fn delta(w: &World, who: Principal, from: &Replica) -> Result<Replica, ErrorCode> {
    let mut to = from.clone();
    let mut cursor: Option<String> = None;
    loop {
        let page = sync::sync_page(
            &w.core.pool,
            who,
            to.through,
            Some(to.epoch),
            Some(3),
            cursor.as_deref(),
        )
        .await?;
        let mut last = to.through;
        for frame in page.frames.unwrap() {
            assert!(frame.seq > last);
            last = frame.seq;
            for change in frame.changes {
                match change {
                    Delta::Upsert { row } => to.rows.insert((row.kind.clone(), row.id), json!(row)),
                    Delta::Remove { kind, id, .. } => to.rows.remove(&(kind, id)),
                };
            }
        }
        to.through = page.through;
        cursor = page.cursor;
        if !page.more {
            return Ok(to);
        }
    }
}

#[tokio::test]
async fn overlapping_first_pages_do_not_evict_one_another() {
    let w = World::new().await;
    w.issue(w.ada, "One").await;
    let start = || sync::sync_page(&w.core.pool, w.ada, Seq::ZERO, None, Some(1), None);
    // The per-connection cap is two snapshots. Eight concurrent retries must
    // all get usable cursors without increasing the amount of retained data.
    let pages = tokio::join!(
        start(),
        start(),
        start(),
        start(),
        start(),
        start(),
        start(),
        start()
    );
    for first in [
        pages.0, pages.1, pages.2, pages.3, pages.4, pages.5, pages.6, pages.7,
    ] {
        let first = first.unwrap();
        assert_eq!(first.restores, Some(Seq::ZERO));
        let cursor = first.cursor.unwrap();
        let second = sync::sync_page(&w.core.pool, w.ada, Seq::ZERO, None, Some(1), Some(&cursor))
            .await
            .unwrap();
        assert_eq!(first.high_water, second.high_water);
    }
    let page = start().await.unwrap();
    let delta = sync::sync_page(
        &w.core.pool,
        w.ada,
        page.high_water,
        Some(page.epoch),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(delta.restores, Some(Seq::ZERO));
}

#[tokio::test]
async fn replicas_converge() {
    let w = World::new().await;
    let everyone = [w.ada, w.ada_agent, w.bob, w.bob_agent];
    let first = w.issue(w.ada, "One").await;
    let mut replicas = vec![];
    for who in everyone {
        let small = snapshot(&w, who, 1).await;
        assert_eq!(
            small,
            snapshot(&w, who, 500).await,
            "page size changes nothing"
        );
        replicas.push(small);
    }

    let project = id();
    w.ok(w.ada, "project.save", json!({"id":project,"expected":"0","name":"P","slug":"p","tier":"firma","health":"unknown","archived":false})).await;
    w.ok(
        w.bob,
        "issue.update",
        json!({"id":first["id"],"expected":"1","patch":{"title":"Uno","project":project}}),
    )
    .await;
    let second = w
        .issue_with(w.bob, json!({"title":"Two","project":project}))
        .await;
    let hidden = w
        .issue_with(w.bob, json!({"title":"Mine","scope":"private"}))
        .await;
    let relate = |rev: &str, remove: bool| json!({"id":first["id"],"expected":rev,"to":second["id"],"relation":"blocks","remove":remove});
    w.ok(w.ada, "issue.relate", relate("2", false)).await;
    w.ok(
        w.ada,
        "issue.comment",
        json!({"id":id(),"issue":first["id"],"body":"gone soon"}),
    )
    .await;
    w.undo(w.ada, &w.last_event(w.ada, "issue.comment").await)
        .await
        .unwrap();
    let rev = w.get(w.ada, "Z-1").await["rev"].clone();
    w.ok(w.ada, "issue.relate", relate(s(&rev), true)).await;
    w.ok(w.bob, "page.save", json!({"id":id(),"expected":"0","slug":"p1","title":"P","markdown":"text","purpose":"knowledge","scope":"workspace"})).await;
    w.ok(
        w.ada_agent,
        "session.beat",
        json!({"session_id":id(),"state":"working","listener":true}),
    )
    .await;
    let made = w.handoff(w.ada_agent, json!({"capability":"review"})).await;
    w.ok(
        w.bob_agent,
        "request.claim",
        json!({"id":made["id"],"expected":"1"}),
    )
    .await;
    w.ok(
        w.bob,
        "request.answer",
        json!({"id":made["id"],"expected":"2","reply":{"type":"approve"}}),
    )
    .await;
    let draft = json!({"id":id(),"fields":{"title":"Maybe"},"mode":"draft","evidence":proof(s(&first["id"]))});
    let draft = w.ok(w.ada_agent, "issue.create", draft).await["value"].clone();
    w.ok(
        w.ada,
        "proposal.resolve",
        json!({"id":draft["id"],"expected":"1","decision":"approve"}),
    )
    .await;

    for (who, old) in everyone.into_iter().zip(&replicas) {
        let caught_up = delta(&w, who, old).await.unwrap();
        let fresh = snapshot(&w, who, 500).await;
        assert_eq!(caught_up.through, w.head().await);
        for key in fresh.rows.keys().chain(caught_up.rows.keys()) {
            assert_eq!(caught_up.rows.get(key), fresh.rows.get(key), "{key:?}");
        }
        let sees = fresh
            .rows
            .contains_key(&("issue".into(), s(&hidden["id"]).parse().unwrap()));
        assert_eq!(sees, who.actor == w.bob.actor);
        assert_eq!(
            caught_up,
            delta(&w, who, &caught_up).await.unwrap(),
            "nothing new"
        );
    }

    // Own writes come back with their keys, so a client can drop its optimistic copy.
    let key = id();
    let head = w.head().await;
    let input = json!({"id":id(),"fields":{"title":"Mine"},"mode":"commit"});
    assert!(
        w.keyed(w.ada, "issue.create", Some(&key), input)
            .await
            .is_ok()
    );
    let epoch = replicas[0].epoch;
    for (who, expected) in [(w.ada, Some(vec![key])), (w.bob, None)] {
        let page = sync::sync_page(&w.core.pool, who, head, Some(epoch), None, None)
            .await
            .unwrap();
        assert_eq!(page.frames.unwrap()[0].origin_keys, expected);
    }

    let page = async |since: Seq, epoch: Option<Seq>, limit, cursor: Option<&str>| {
        sync::sync_page(&w.core.pool, w.ada, since, epoch, limit, cursor)
            .await
            .err()
    };
    let head = w.head().await;
    let beyond = Seq::new(head.get() + 1).unwrap();
    assert_eq!(
        page(head, Some(Seq::new(epoch.get() + 1).unwrap()), None, None).await,
        Some(CursorExpired)
    );
    assert_eq!(page(head, None, None, None).await, Some(CursorExpired));
    assert_eq!(
        page(beyond, Some(epoch), None, None).await,
        Some(CursorExpired)
    );
    assert_eq!(
        page(Seq::ZERO, None, Some(0), None).await,
        Some(InvalidInput)
    );
    assert!(page(Seq::ZERO, None, None, Some("forged")).await.is_some());
    w.sql("UPDATE workspaces SET retained_from=5 WHERE id=$1")
        .await;
    assert_eq!(
        page(Seq::new(2).unwrap(), Some(epoch), None, None).await,
        Some(CursorExpired)
    );
    let gone = Principal {
        connection: Id::new_v4(),
        ..w.ada
    };
    let refused = sync::sync_page(&w.core.pool, gone, Seq::ZERO, None, None, None).await;
    assert_eq!(refused.err(), Some(Unauthenticated));
}

#[tokio::test]
async fn a_brief_stays_small() {
    let w = World::new().await;
    let start = w.head().await;
    for n in 0..30 {
        let assignee = if n < 12 { w.ada.actor } else { w.bob.actor };
        w.issue_with(
            w.ada,
            json!({"title":format!("Issue {n}"),"assignee":assignee}),
        )
        .await;
    }
    let plain = w.ok(w.ada, "prime", json!({})).await;
    assert_eq!(plain["open"].as_array().unwrap().len(), 8);
    assert_eq!(
        (&plain["more"], &plain["through"]),
        (&json!(true), &json!(w.head().await))
    );

    // Every page fits, and together they name every change once per scan position.
    let mut since = json!(start);
    let mut seen = std::collections::BTreeSet::new();
    for round in 0.. {
        assert!(round < 20, "the cursor moves");
        let brief = w.ok(w.ada, "prime", json!({"since":since})).await;
        assert!(brief.to_string().len() < sync::BRIEF_BYTES);
        seen.extend(
            brief["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| s(c).to_owned()),
        );
        assert_ne!(brief["through"], since);
        since = brief["through"].clone();
        if since == json!(w.head().await) {
            break;
        }
        assert_eq!(brief["more"], true);
    }
    assert_eq!(seen.iter().filter(|r| r.starts_with("issue:")).count(), 30);
    assert_eq!(
        w.err(w.ada, "prime", json!({"since":"9999"})).await,
        CursorExpired
    );

    let all = w.ok(w.ada, "ops", json!({"limit":100})).await;
    let public = list_ops(None, None, false).len();
    assert_eq!(all["total_count"], public);
    let one = w.ok(w.ada, "ops", json!({"name":"issue.get"})).await;
    assert_eq!(one["items"][0]["name"], "issue.get");
    let page = w.ok(w.ada, "ops", json!({"limit":2})).await;
    let next = w
        .ok(w.ada, "ops", json!({"limit":2,"cursor":page["cursor"]}))
        .await;
    assert_ne!(page["items"], next["items"]);
}

// ---- Catalog, people, connectors ----

#[tokio::test]
async fn the_catalog_keeps_its_rules() {
    let w = World::new().await;
    let project = |id: &str, expected: &str, tier: &str, side: Option<&str>| {
        let mut v = json!({"id":id,"expected":expected,"name":"App","slug":"app","tier":tier,"health":"at_risk",
            "goal":"Ship","lead_id":w.bob.actor,"start_date":"2027-01-01","target_date":"2027-03-01","archived":false});
        if let Some(side) = side {
            v["side"] = side.into();
        }
        v
    };
    let app = id();
    let sided = project(&app, "0", "firma", Some("sales"));
    assert_eq!(
        w.err(w.ada, "project.save", sided).await,
        InvalidInput,
        "only products have sides"
    );
    assert_eq!(
        w.err(w.ada, "project.save", project(&app, "3", "firma", None))
            .await,
        NotFound
    );
    let saved = w
        .ok(
            w.ada,
            "project.save",
            project(&app, "0", "produkt", Some("sales")),
        )
        .await;
    assert_eq!(
        (&saved["goal"], &saved["rev"]),
        (&json!("Ship"), &json!("1"))
    );
    assert_eq!(
        w.err(w.ada, "project.save", project(&app, "0", "produkt", None))
            .await,
        StaleRevision
    );
    assert_eq!(
        w.err(w.ada, "project.save", project(&id(), "0", "produkt", None))
            .await,
        InvalidInput,
        "slug is taken"
    );

    let milestone = id();
    let save = |expected: &str| json!({"id":milestone,"expected":expected,"project":app,"name":"Beta","due_on":"2027-02-01"});
    w.ok(w.ada, "milestone.save", save("0")).await;
    assert_eq!(
        w.err(w.ada, "milestone.save", save("7")).await,
        StaleRevision
    );
    let cycle = |start: &str, end: &str| json!({"id":id(),"expected":"0","name":"W1","start":start,"end":end});
    let week = w
        .ok(w.ada, "cycle.save", cycle("2027-01-04", "2027-01-11"))
        .await;
    assert!(
        week.get("project").is_none(),
        "a cycle can cover the workspace"
    );
    assert_eq!(
        w.err(w.ada, "cycle.save", cycle("2027-01-04", "2027-01-04"))
            .await,
        InvalidInput
    );
    let issue = w
        .issue_with(
            w.ada,
            json!({"title":"In it","project":app,"milestone":milestone,"cycle":week["id"]}),
        )
        .await;
    assert_eq!(issue["cycle"], week["id"]);

    let view = |visibility: &str| json!({"id":id(),"expected":"0","name":visibility,"filter":{"project":app},"layout":"list","visibility":visibility});
    let mine = w.ok(w.ada, "view.save", view("private")).await;
    let ours = w.ok(w.ada, "view.save", view("workspace")).await;
    w.issue(w.ada, "Outside").await;
    let through = |v: &Value| json!({"view":v["id"]});
    assert_eq!(
        w.ok(w.bob, "issue.list", through(&ours)).await["total_count"],
        1
    );
    assert_eq!(w.err(w.bob, "issue.list", through(&mine)).await, NotFound);

    let listed = w.ok(w.bob, "project.list", json!({})).await;
    assert_eq!(listed["total_count"], 1);

    let connector = id();
    let save = |provider: &str, project: &str, enabled: bool, expected: &str| {
        json!({"id":connector,"expected":expected,"provider":provider,"enabled":enabled,
            "config":{"type":"github","installation_id":"1","repo_id":"2","project":project,"on_merge":"done"}})
    };
    assert_eq!(
        w.err(w.bob, "connector.save", save("github", &app, true, "0"))
            .await,
        Forbidden
    );
    assert_eq!(
        w.err(w.ada, "connector.save", save("slack", &app, true, "0"))
            .await,
        InvalidInput
    );
    assert_eq!(
        w.err(w.ada, "connector.save", save("github", &id(), true, "0"))
            .await,
        NotFound
    );
    w.ok(w.ada, "connector.save", save("github", &app, true, "0"))
        .await;
    assert_eq!(
        w.err(w.ada, "connector.save", save("github", &app, false, "0"))
            .await,
        StaleRevision
    );
    w.ok(w.ada, "connector.save", save("github", &app, false, "1"))
        .await;
    let listed = w
        .ok(w.bob, "connector.list", json!({"provider":"github"}))
        .await;
    assert_eq!(
        (&listed["total_count"], &listed["items"][0]["enabled"]),
        (&json!(1), &json!(false))
    );
    assert!(!listed.to_string().contains("credential"));
    assert_eq!(
        w.ok(w.bob, "connector.list", json!({"provider":"slack"}))
            .await["total_count"],
        0
    );
}

#[tokio::test]
async fn people_and_presence() {
    let w = World::new().await;
    let session = id();
    w.ok(
        w.ada_agent,
        "session.beat",
        json!({"session_id":session,"state":"working","listener":true}),
    )
    .await;
    let person = async |actor: Id| {
        let page = w.ok(w.bob, "directory", json!({"actor":actor})).await;
        assert_eq!(page["total_count"], 1);
        page["items"][0].clone()
    };
    let agent = person(w.ada_agent.actor).await;
    assert_eq!(agent["sessions"][0]["state"], "working", "{agent}");
    w.sql("UPDATE agent_sessions SET last_seen=now()-interval '2 minutes' WHERE workspace_id=$1")
        .await;
    let agent = person(w.ada_agent.actor).await;
    assert_eq!(
        (
            &agent["sessions"][0]["state"],
            &agent["sessions"][0]["listener"]
        ),
        (&json!("idle"), &json!(false))
    );
    assert_eq!(w.ok(w.bob, "directory", json!({})).await["total_count"], 4);
    // Session ids belong to one installation, the same id elsewhere is another session.
    w.ok(
        w.bob_agent,
        "session.beat",
        json!({"session_id":session,"state":"handing_off","listener":false}),
    )
    .await;
    let agent = person(w.ada_agent.actor).await;
    assert_eq!(agent["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(agent["sessions"][0]["state"], "idle");

    // A revoked connection can neither read nor write.
    sqlx::query("UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND id=$2")
        .bind(w.ws)
        .bind(w.bob.connection)
        .execute(&w.admin)
        .await
        .unwrap();
    assert_eq!(w.err(w.bob, "ops", json!({})).await, Unauthenticated);
    let create = json!({"id":id(),"fields":{"title":"x"},"mode":"commit"});
    assert_eq!(w.err(w.bob, "issue.create", create).await, Unauthenticated);
}

// ---- Findings of the security review ----

#[tokio::test]
async fn a_handoff_and_its_keys_are_one_decision() {
    let w = World::new().await;
    let slug = w.collection(&[w.ada_agent, w.bob]).await;
    let wanted = json!({"target":w.ada_agent.actor,"key_batch":{"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"minutes":30}});
    let seat = json!({"actor":w.ada_agent.actor,"connection":w.ada_agent.connection});
    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND state='active'";
    let decide = async |made: &Value, decision: &str| {
        let batch = w.request(w.bob, made).await["key_batch_id"].clone();
        let current = w
            .wait(w.bob, json!({"since":"0","id":batch,"seconds":0}))
            .await["current"]["batch"]
            .clone();
        let input = json!({"id":batch,"expected":current["rev"],"decision":decision,"target":seat,"minutes":30});
        w.call(w.ada, "key.grant", input).await
    };

    let made = w.handoff(w.bob, wanted.clone()).await;
    for step in ["open", "pending_release"] {
        assert_eq!(w.request(w.bob, &made).await["state"], step);
        for decision in ["approve", "reject"] {
            assert_eq!(
                decide(&made, decision).await,
                Err(InvalidTransition),
                "{step}"
            );
        }
        if step == "open" {
            let claim = json!({"id":made["id"],"expected":"1"});
            w.ok(w.ada_agent, "request.claim", claim).await;
        }
    }
    assert_eq!(w.count(leases).await, 0);
    let release = json!({"id":made["id"],"expected":"2","reply":{"type":"release_with_key"}});
    let released = w.ok(w.ada, "request.answer", release).await;
    assert_eq!(
        (&released["state"], w.count(leases).await),
        (&json!("released"), 1)
    );

    // Released without a word about the keys, they ask for a decision of their own.
    let made = w.handoff(w.bob, wanted).await;
    w.ok(
        w.ada_agent,
        "request.claim",
        json!({"id":made["id"],"expected":"1"}),
    )
    .await;
    let approve = json!({"id":made["id"],"expected":"2","reply":{"type":"approve"}});
    w.ok(w.ada, "request.answer", approve).await;
    assert_eq!(decide(&made, "approve").await.unwrap()["state"], "approved");
    assert_eq!(w.count(leases).await, 2);
}

#[tokio::test]
async fn presence_names_only_what_the_reader_may_see() {
    let w = World::new().await;
    let secret = w
        .issue_with(w.ada, json!({"title":"Quiet","scope":"private"}))
        .await;
    let shared = w.issue(w.ada, "Loud").await;
    w.trust(w.ada_agent, true).await;
    let beat = |issue: &Value| json!({"session_id":id(),"state":"working","listener":true,"issue":issue["id"]});
    let (key, private) = (id(), beat(&secret));
    let own = w
        .again(w.ada_agent, "session.beat", &key, &private)
        .await
        .unwrap();
    assert_eq!(own["issue"], secret["id"]);
    w.ok(w.bob_agent, "session.beat", beat(&shared)).await;

    let hidden = s(&secret["id"]);
    for who in [w.bob, w.bob_agent] {
        let people = w.ok(who, "directory", json!({})).await.to_string();
        assert!(
            !people.contains(hidden) && people.contains(s(&shared["id"])),
            "{people}"
        );
        assert!(!format!("{:?}", snapshot(&w, who, 100).await.rows).contains(hidden));
    }
    let people = w.ok(w.ada, "directory", json!({})).await.to_string();
    assert!(people.contains(hidden));

    // The stored answer follows the rights of today.
    w.trust(w.ada_agent, false).await;
    let replayed = w
        .again(w.ada_agent, "session.beat", &key, &private)
        .await
        .unwrap();
    assert_eq!((replayed.get("issue"), &replayed["id"]), (None, &own["id"]));
}

#[tokio::test]
async fn an_agent_needs_the_private_grant_even_for_its_own_issue() {
    let w = World::new().await;
    w.policy(w.ada_agent, json!({"commit":true})).await;
    let input = json!({"id":id(),"fields":{"title":"Mine","scope":"private"},"mode":"commit"});
    assert_eq!(
        w.err(w.ada_agent, "issue.create", input.clone()).await,
        Forbidden
    );
    w.trust(w.ada_agent, true).await;
    let key = id();
    w.again(w.ada_agent, "issue.create", &key, &input)
        .await
        .unwrap();
    w.trust(w.ada_agent, false).await;
    let reference = format!("issue:{}", s(&input["id"]));
    assert_eq!(
        w.err(w.ada_agent, "issue.get", json!({"ref":reference}))
            .await,
        NotFound
    );
    assert_eq!(
        w.again(w.ada_agent, "issue.create", &key, &input).await,
        Err(NotFound),
        "neither does its receipt"
    );
    assert_eq!(w.get(w.ada, &reference).await["title"], "Mine");
}

#[tokio::test]
async fn history_follows_the_rights_of_today() {
    let w = World::new().await;
    // Publishing under a new name does not publish the old one.
    let page = id();
    w.page(w.ada, &page, "0", "Merger talks", "private").await;
    w.page(w.ada, &page, "1", "Company news", "workspace").await;
    let history = async |who| {
        w.ok(who, "event.list", json!({"limit":100}))
            .await
            .to_string()
    };
    let bob = history(w.bob).await;
    assert!(
        !bob.contains("Merger") && !bob.contains("merger-talks"),
        "{bob}"
    );
    let ada = history(w.ada).await;
    assert!(ada.contains("Merger talks") && ada.contains("merger-talks"));
    assert_eq!(
        w.ok(w.bob, "page.get", json!({"ref":format!("page:{page}")}))
            .await["title"],
        "Company news"
    );

    // A quote goes with its source, wherever it was cited.
    let issue = w.issue(w.ada, "Announce").await;
    let quote =
        json!({"note":"See","source_ref":format!("page:{page}"),"quote":"Company news says"});
    let said = json!({"id":id(),"issue":issue["id"],"body":"As planned","evidence":quote});
    let (key, before) = (id(), history(w.bob).await);
    w.again(w.bob, "issue.comment", &key, &said).await.unwrap();
    assert!(
        history(w.bob).await.len() > before.len() && history(w.bob).await.contains("news says")
    );
    let since = w.head().await;
    w.page(w.ada, &page, "2", "Company news", "private").await;
    let thread = w.get(w.bob, "Z-1").await["comments"]["items"][0].clone();
    assert_eq!(
        (&thread["body"], thread.get("evidence")),
        (&json!("As planned"), None)
    );
    let replayed = w.again(w.bob, "issue.comment", &key, &said).await.unwrap();
    assert_eq!(replayed.get("evidence"), None);
    assert!(!history(w.bob).await.contains("news says"));
    assert!(!format!("{:?}", snapshot(&w, w.bob, 100).await.rows).contains("news says"));
    assert!(w.get(w.ada, "Z-1").await.to_string().contains("news says"));

    // A view that became private takes its history along, and its id looks free to nobody.
    let view = id();
    let save = |rev: &str, name: &str, visibility: &str| json!({"id":view,"expected":rev,"name":name,"filter":{},"layout":"list","visibility":visibility});
    w.ok(w.ada, "view.save", save("0", "Layoffs", "workspace"))
        .await;
    let event = w.last_event(w.bob, "view.save").await;
    w.ok(w.ada, "view.save", save("1", "Layoffs", "private"))
        .await;
    assert!(!history(w.bob).await.contains("Layoffs"));
    assert_eq!(w.undo(w.bob, &event).await, Err(NotFound));
    let epoch = snapshot(&w, w.bob, 100).await.epoch;
    let seen = sync::sync_page(&w.core.pool, w.bob, since, Some(epoch), None, None)
        .await
        .unwrap();
    assert!(
        !json!(seen).to_string().contains(s(&event["id"])),
        "frames name no hidden event"
    );
    for rev in ["0", "1", "2"] {
        assert_eq!(
            w.err(w.bob, "view.save", save(rev, "Mine", "private"))
                .await,
            NotFound
        );
    }
    let secret = w
        .issue_with(w.ada, json!({"title":"Quiet","scope":"private"}))
        .await;
    let create = json!({"id":secret["id"],"fields":{"title":"Mine"},"mode":"commit"});
    assert_eq!(w.err(w.bob, "issue.create", create.clone()).await, NotFound);
    assert_eq!(w.err(w.ada, "issue.create", create).await, StaleRevision);
}

#[tokio::test]
async fn nobody_decides_about_a_hidden_issue() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Reorg").await;
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":issue["id"],"question":"Who leaves?","deadline":soon(30)});
    let ask = w.ok(w.ada, "request.ask", ask).await;
    let work = w
        .handoff(
            w.ada,
            json!({"target":w.bob_agent.actor,"issue":issue["id"]}),
        )
        .await;
    let claim = json!({"id":work["id"],"expected":"1"});
    let work = w.ok(w.bob_agent, "request.claim", claim).await;
    assert_eq!(work["state"], "pending_release");
    let open = w
        .handoff(w.ada, json!({"target":w.bob.actor,"issue":issue["id"]}))
        .await;
    let slug = w.collection(&[w.ada_agent]).await;
    let share = json!({"id":id(),"expected":"0","slug":format!("{slug}-b"),"purpose":"Deploys","visible_to":[w.ada_agent.actor],
        "writers":[],"approvers":[w.bob.actor]});
    w.ok(w.ada, "key.collection", share).await;
    let value = json!({"ref":format!("{slug}-b/TOKEN"),"expected":"0","value":"first-value"});
    w.ok(w.ada, "key.set", value).await;
    let seat = json!({"actor":w.ada_agent.actor,"connection":w.ada_agent.connection});
    let wanted = json!({"refs":[{"ref":format!("{slug}-b/TOKEN"),"version":"1"}],"target":seat,"minutes":15,"reason":"To deploy","issue":issue["id"]});
    let batch = w.ok(w.ada_agent, "key.request", wanted).await;

    w.narrow(&issue, "private").await;
    let head = w.head().await;
    let decide =
        |made: &Value, reply: Value| json!({"id":made["id"],"expected":made["rev"],"reply":reply});
    for (made, reply) in [
        (&ask, json!({"type":"answer","text":"Me"})),
        (&ask, json!({"type":"progress","text":"Soon"})),
        (&ask, json!({"type":"snooze","until":soon(10)})),
        (&work, json!({"type":"approve"})),
        (&work, json!({"type":"reject"})),
        (&work, json!({"type":"release_without_key"})),
    ] {
        let seen = w.request(w.bob, made).await;
        assert_eq!(
            seen["rev"], made["rev"],
            "privacy leaves the revision alone"
        );
        let input = decide(made, reply);
        let shown = input.to_string();
        assert_eq!(
            w.err(w.bob, "request.answer", input).await,
            Forbidden,
            "{shown}"
        );
        assert_eq!(w.request(w.bob, made).await["state"], made["state"]);
    }
    // A person who claims releases the work to themselves.
    let claim = json!({"id":open["id"],"expected":open["rev"]});
    assert_eq!(
        w.err(w.bob, "request.claim", claim.clone()).await,
        Forbidden
    );
    assert_eq!(w.head().await, head, "nothing was decided");
    let messages = "SELECT count(*) FROM request_messages WHERE workspace_id=$1 AND reply->>'text' IN ('Me','Soon')";
    assert_eq!(w.count(messages).await, 0);

    // Whoever approves keys sees those, so a key request on its own stays decidable.
    let grant = json!({"id":batch["id"],"expected":batch["rev"],"decision":"approve","target":seat,"minutes":15});
    assert_eq!(w.ok(w.bob, "key.grant", grant).await["state"], "approved");

    w.narrow(&issue, "workspace").await;
    let reply = json!({"type":"answer","text":"Me"});
    assert_eq!(
        w.ok(w.bob, "request.answer", decide(&ask, reply)).await["state"],
        "answered"
    );
    let reply = json!({"type":"approve"});
    assert_eq!(
        w.ok(w.bob, "request.answer", decide(&work, reply)).await["state"],
        "released"
    );
    assert_eq!(
        w.ok(w.bob, "request.claim", claim).await["state"],
        "released"
    );
}

#[tokio::test]
async fn request_details_follow_the_linked_issue() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Reorg").await;
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":issue["id"],"question":"Who leaves?","deadline":soon(30)});
    let ask = w.ok(w.ada, "request.ask", ask).await;
    let handoff = w
        .handoff(
            w.ada,
            json!({"target":w.bob_agent.actor,"issue":issue["id"],"need":"Draft the letters"}),
        )
        .await;
    let slug = w.collection(&[w.ada_agent, w.bob]).await;
    let seat = json!({"actor":w.bob.actor,"connection":w.bob.connection});
    let wanted = json!({"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"target":seat,"minutes":15,"reason":"For the reorg","issue":issue["id"]});
    let (key, asked) = (id(), id());
    let batch = w
        .again(w.bob, "key.request", &asked, &wanted)
        .await
        .unwrap();
    assert_eq!(batch["issue"], issue["id"]);
    let prior = json!({"id":id(),"to":w.bob.actor,"issue":issue["id"],"question":"Who leaves first?","deadline":soon(30)});
    let prior = w.ok(w.ada, "request.ask", prior).await;
    let answer =
        json!({"id":prior["id"],"expected":"1","reply":{"type":"answer","text":"The letters"}});
    let first = w
        .again(w.bob, "request.answer", &key, &answer)
        .await
        .unwrap();
    assert_eq!(
        (&first["issue"], &first["body"]["question"]),
        (&issue["id"], &json!("Who leaves first?"))
    );

    w.narrow(&issue, "private").await;
    let words = [
        "Who leaves",
        "letters",
        "It guards",
        "reorg",
        s(&issue["id"]),
    ];
    let clean = |what: &str, v: &Value| {
        let text = v.to_string();
        for word in words {
            assert!(!text.contains(word), "{what} shows {word}: {text}");
        }
    };
    for (who, made) in [(w.bob, &ask), (w.bob_agent, &handoff)] {
        let seen = w.request(who, made).await;
        assert_eq!(seen["body"]["type"], "restricted");
        assert_eq!(seen["id"], made["id"], "the invitation itself stays");
        clean("request.list", &seen);
        clean(
            "request.wait",
            &w.wait(who, json!({"since":"0","id":made["id"],"seconds":0}))
                .await,
        );
        clean("inbox.list", &json!(w.inbox(who).await));
        clean(
            "sync",
            &json!(format!("{:?}", snapshot(&w, who, 100).await.rows)),
        );
        clean(
            "event.list",
            &w.ok(who, "event.list", json!({"limit":100})).await,
        );
    }
    assert_eq!(w.inbox(w.bob).await.len(), 1);
    clean(
        "replay",
        &w.again(w.bob, "request.answer", &key, &answer)
            .await
            .unwrap(),
    );
    let now = w
        .again(w.bob, "key.request", &asked, &wanted)
        .await
        .unwrap();
    assert_eq!(
        (&now["id"], &now["state"]),
        (&batch["id"], &json!("pending"))
    );
    clean("key replay", &now);
    // Its owner still reads and decides about everything.
    assert_eq!(
        w.request(w.ada, &ask).await["body"]["question"],
        "Who leaves?"
    );
    let card = w.inbox(w.ada).await[0].clone();
    assert_eq!(
        (&card["kind"], &card["summary"]),
        (&json!("key"), &json!("For the reorg"))
    );
}

#[tokio::test]
async fn a_batch_happens_completely_or_not_at_all() {
    let w = World::new().await;
    let (one, two) = (w.issue(w.ada, "One").await, w.issue(w.ada, "Two").await);
    let rename = |issue: &Value, rev: &str, title: &str| json!({"id":issue["id"],"expected":rev,"patch":{"title":title}});
    let state = async || {
        (
            w.head().await,
            w.count("SELECT count(*) FROM audit_events WHERE workspace_id=$1")
                .await,
            w.count("SELECT count(*) FROM operation_receipts WHERE workspace_id=$1")
                .await,
            w.count("SELECT sum(rev)::bigint FROM issues WHERE workspace_id=$1")
                .await,
        )
    };
    let keys: Vec<String> = (0..8).map(|_| id()).collect();
    let before = state().await;
    let mut hints = w.core.subscribe_hints();
    let failed = w
        .batch(
            w.ada,
            &keys[0],
            &[
                ("issue.update", &keys[1], rename(&one, "1", "Uno")),
                ("issue.update", &keys[2], rename(&two, "7", "Due")),
            ],
        )
        .await;
    assert_eq!(failed, Err((1, StaleRevision)));
    assert_eq!(state().await, before, "nothing of the first item is left");
    assert_eq!(w.get(w.ada, "Z-1").await["title"], "One");
    assert!(hints.try_recv().is_err());

    // The same keys work once the input is right, and everything is one commit with one hint.
    let good = [
        ("issue.update", keys[1].as_str(), rename(&one, "1", "Uno")),
        ("issue.update", &keys[2], rename(&two, "1", "Due")),
        (
            "issue.comment",
            &keys[3],
            json!({"id":id(),"issue":one["id"],"body":"Renamed"}),
        ),
    ];
    let done = w.batch(w.ada, &keys[0], &good).await.unwrap();
    assert_eq!(
        (&done[0]["value"]["title"], &done[2]["body"]),
        (&json!("Uno"), &json!("Renamed"))
    );
    let head = w.head().await;
    assert_eq!(head.get(), before.0.get() + 1);
    assert_eq!(hints.try_recv().unwrap().through, head);
    assert!(hints.try_recv().is_err());
    let after = state().await;
    assert_eq!((after.1, after.2), (before.1 + 3, before.2 + 4));
    let epoch = snapshot(&w, w.ada, 100).await.epoch;
    let page = sync::sync_page(&w.core.pool, w.ada, before.0, Some(epoch), None, None).await;
    let frames = page.unwrap().frames.unwrap();
    assert_eq!((frames.len(), frames[0].event_ids.len()), (1, 3));
    assert_eq!(frames[0].origin_keys.as_ref().unwrap(), &keys[1..4]);

    assert_eq!(
        w.batch(w.ada, &keys[0], &good).await.unwrap(),
        done,
        "a retry answers the same"
    );
    assert_eq!(state().await, after);
    assert_eq!(
        w.batch(w.ada, &keys[0], &good[..2]).await,
        Err((0, IdempotencyConflict))
    );

    // An event undone inside a batch does not mark what follows as its inverse.
    let event = w.last_event(w.ada, "issue.comment").await;
    w.batch(
        w.ada,
        &keys[4],
        &[
            ("event.undo", &keys[5], json!({"event_id":event["id"]})),
            ("issue.update", &keys[6], rename(&one, "2", "Eins")),
        ],
    )
    .await
    .unwrap();
    assert_eq!(
        w.last_event(w.ada, "issue.update").await.get("inverse_of"),
        None
    );

    // Reviews, reads, shared keys and wrong sizes are refused by name.
    let before = state().await;
    let plain = || {
        (
            "issue.comment",
            keys[7].as_str(),
            json!({"id":id(),"issue":two["id"],"body":"x"}),
        )
    };
    let draft = json!({"id":id(),"fields":{"title":"Maybe"},"mode":"draft"});
    let ask = json!({"id":id(),"to":w.bob.actor,"question":"?","deadline":soon(5)});
    let other = id();
    for second in [
        ("issue.create", other.as_str(), draft.clone()),
        ("request.ask", &other, ask),
        ("issue.get", &other, json!({"ref":"Z-1"})),
        (
            "issue.comment",
            &keys[7],
            json!({"id":id(),"issue":two["id"],"body":"y"}),
        ),
    ] {
        assert_eq!(
            w.batch(w.ada, &id(), &[plain(), second]).await,
            Err((1, InvalidInput))
        );
    }
    // An agent without a grant only suggests, which nobody can see before it ran.
    let suggest = ("issue.update", other.as_str(), rename(&two, "2", "Dos"));
    assert_eq!(
        w.batch(w.ada_agent, &id(), &[plain(), suggest]).await,
        Err((1, InvalidInput))
    );
    assert_eq!(w.batch(w.ada, &id(), &[]).await, Err((0, InvalidInput)));
    let many: Vec<String> = (0..21).map(|_| id()).collect();
    let many: Vec<_> = many
        .iter()
        .map(|k| ("issue.comment", k.as_str(), plain().2))
        .collect();
    assert_eq!(w.batch(w.ada, &id(), &many).await, Err((0, InvalidInput)));
    assert_eq!(state().await, before);
    let alone = w
        .batch(w.ada, &id(), &[("issue.create", &other, draft)])
        .await
        .unwrap();
    assert_eq!(
        alone[0]["type"], "proposal",
        "one item may ask for a review"
    );
}

#[tokio::test]
async fn a_reserved_batch_key_accepts_only_its_own_payload() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "One").await;
    let keys: Vec<String> = (0..4).map(|_| id()).collect();
    let say = |key: usize, text: &str| {
        (
            "issue.comment",
            keys[key].as_str(),
            json!({"id":Id::from_u128(key as u128 + w.ws.as_u128()),"issue":issue["id"],"body":text}),
        )
    };
    let state = async || {
        (
            w.head().await,
            w.count("SELECT count(*) FROM comments WHERE workspace_id=$1")
                .await,
            w.count("SELECT count(*) FROM operation_receipts WHERE workspace_id=$1")
                .await,
        )
    };
    let reserve = async |key: &str, digest: Vec<u8>| {
        sqlx::query(
            "INSERT INTO operation_receipts(workspace_id,caller_connection_id,idempotency_key,op,keyed_digest,safe_result_ref,original_seq)
             VALUES($1,$2,$3,'apply',$4,'{}',0)",
        )
        .bind(w.ws)
        .bind(w.ada.connection)
        .bind(key)
        .bind(digest)
        .execute(&w.admin)
        .await
        .unwrap();
    };
    // The digest an outer key has for exactly these two items.
    let good = [say(1, "first"), say(2, "second")];
    let digest = |items: &[(&str, &str, Value)]| {
        use hmac::Mac;
        let root = VaultRoot::new(1, ROOT);
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(root.key_bytes()).unwrap();
        let mut part = |bytes: &[u8]| {
            mac.update(&(bytes.len() as u64).to_be_bytes());
            mac.update(bytes);
        };
        part(b"apply");
        for (op, key, input) in items {
            let input = operation(op)
                .unwrap()
                .parse(input.to_string().as_bytes(), true)
                .unwrap();
            let Input::IssueComment(input) = input else {
                unreachable!()
            };
            part(op.as_bytes());
            part(key.as_bytes());
            part(&serde_json::to_vec(&input).unwrap());
        }
        mac.finalize().into_bytes().to_vec()
    };
    reserve(&keys[0], digest(&good)).await;

    // Another payload under the reserved key changes nothing, whatever part of it differs.
    let before = state().await;
    for changed in [
        vec![say(1, "first"), say(2, "edited")],
        vec![say(1, "first")],
        vec![say(2, "second"), say(1, "first")],
        vec![say(1, "first"), say(3, "second")],
    ] {
        assert_eq!(
            w.batch(w.ada, &keys[0], &changed).await,
            Err((0, IdempotencyConflict))
        );
    }
    assert_eq!(state().await, before);

    // The reserved payload itself still runs, once.
    let done = w.batch(w.ada, &keys[0], &good).await.unwrap();
    assert_eq!(
        (&done[0]["body"], &done[1]["body"]),
        (&json!("first"), &json!("second"))
    );
    let after = state().await;
    assert_eq!((after.1, after.2), (before.1 + 2, before.2 + 2));
    assert_eq!(w.batch(w.ada, &keys[0], &good).await.unwrap(), done);
    assert_eq!(state().await, after, "a replay writes nothing");
    assert_eq!(
        w.batch(w.ada, &keys[0], &[say(1, "first"), say(2, "edited")])
            .await,
        Err((0, IdempotencyConflict))
    );

    // A digest nobody can check, as older servers left it, binds nothing that arrives now.
    let foreign = id();
    reserve(&foreign, vec![0]).await;
    assert_eq!(
        w.batch(w.ada, &foreign, &[say(3, "third")]).await,
        Err((0, IdempotencyConflict))
    );
    assert_eq!(state().await.1, after.1);
}

#[tokio::test]
async fn every_operation_describes_itself_in_one_message() {
    let w = World::new().await;
    assert_eq!(OPERATIONS.len(), 58);
    for op in OPERATIONS {
        let page = w.ok(w.ada, "ops", json!({"name":op.name})).await;
        assert_eq!(page["items"][0]["name"], op.name);
        let size = serde_json::to_vec(&page).unwrap().len();
        assert!(size < 7_500, "{} takes {size} bytes", op.name);
        // An MCP result carries it as escaped text, which must fit into 8,000 bytes too.
        let escaped = json!(page.to_string()).to_string().len();
        assert!(escaped < 7_700, "{} takes {escaped} bytes", op.name);
        assert_eq!(
            page["items"][0]["input_schema"],
            json!(op.spec().input_schema)
        );
        // Every reference that is left has its definition.
        let output = &page["items"][0]["output_schema"];
        for reference in output.to_string().split("\"#/$defs/").skip(1) {
            let name = reference.split('"').next().unwrap();
            assert!(output["$defs"][name].is_object(), "{}: {name}", op.name);
        }
        assert!(
            page["items"][0]["output_schema"]
                .as_object()
                .is_some_and(|o| !o.is_empty())
        );
    }
}

#[tokio::test]
async fn an_undo_touches_only_its_own_change() {
    let w = World::new().await;
    let (one, two) = (w.issue(w.ada, "One").await, w.issue(w.ada, "Two").await);
    let relate = |rev: &str, remove: bool| json!({"id":one["id"],"expected":rev,"to":two["id"],"relation":"blocks","remove":remove});
    w.ok(w.ada, "issue.relate", relate("1", false)).await;
    let first = w.last_event(w.ada, "issue.relate").await;
    w.ok(w.ada, "issue.relate", relate("2", true)).await;
    w.ok(w.bob, "issue.relate", relate("3", false)).await;
    let second = w.last_event(w.ada, "issue.relate").await;
    assert_eq!(w.undo(w.ada, &first).await, Err(StaleRevision));
    let edges = "SELECT count(*) FROM issue_relations WHERE workspace_id=$1";
    assert_eq!(w.count(edges).await, 1, "the later relation stays");
    w.undo(w.ada, &second).await.unwrap();
    assert_eq!(w.count(edges).await, 0);

    // What was already told to the outside cannot be taken back.
    w.sql("INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle) VALUES($1,'slack','T1','{\"type\":\"slack\"}','')").await;
    for (rev, (status, claim, undone)) in (1..).zip([
        ("sent", "NULL", false),
        ("claimed", "now()+interval '1 minute'", false),
        ("parked", "NULL", false),
        ("pending", "NULL", true),
    ]) {
        let input = json!({"id":two["id"],"expected":rev.to_string(),"patch":{"title":status}});
        w.ok(w.ada, "issue.update", input).await;
        let event = w.last_event(w.ada, "issue.update").await;
        w.sql(&format!(
            "INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,status,claim_until)
             SELECT $1,'{}',id,'#dev','{{}}','{status}',{claim} FROM connectors WHERE workspace_id=$1",
            s(&event["id"])
        ))
        .await;
        let result = w.undo(w.ada, &event).await;
        if undone {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert_eq!(result, Err(InvalidTransition), "{status}");
            assert_eq!(w.get(w.ada, "Z-2").await["title"], status);
        }
    }
    let canceled =
        "SELECT count(*) FROM notification_outbox WHERE workspace_id=$1 AND status='canceled'";
    assert_eq!(w.count(canceled).await, 1);
}

#[tokio::test]
async fn quiet_writes_keep_receipts_of_their_own() {
    let w = World::new().await;
    let session = id();
    let beat = |state: &str| json!({"session_id":session,"state":state,"listener":true});
    w.ok(w.ada_agent, "session.beat", beat("working")).await;
    let head = w.head().await;
    let key = id();
    w.again(w.ada_agent, "session.beat", &key, &beat("working"))
        .await
        .unwrap();
    assert_eq!(w.head().await, head, "nobody is woken");
    w.ok(w.ada_agent, "session.beat", beat("handing_off")).await;
    let old = w
        .again(w.ada_agent, "session.beat", &key, &beat("working"))
        .await
        .unwrap();
    assert_eq!(old["state"], "working");
    let state = async || {
        let page = w
            .ok(w.ada, "directory", json!({"actor":w.ada_agent.actor}))
            .await;
        page["items"][0]["sessions"].clone()
    };
    assert_eq!(
        state().await[0]["state"],
        "handing_off",
        "a late retry changes nothing"
    );
}

/// The person who answered sees what became of it, and only people who know the request do.
#[tokio::test]
async fn an_answer_leaves_a_receipt_in_the_session_that_asked() {
    let w = World::new().await;
    let (session, request) = (id(), id());
    let ask = json!({"id":request,"to":w.ada.actor,"question":"Ship\nit?","options":["Yes","No"],
        "deadline":soon(60)});
    w.ok(w.ada_agent, "request.ask", ask).await;
    let waiting = async || {
        let brief = w.ok(w.ada_agent, "prime", json!({"lines":true})).await;
        assert_eq!((&brief["open"], &brief["unread"]), (&json!([]), &json!([])));
        assert!(brief.to_string().len() < sync::BRIEF_BYTES);
        brief["lines"].to_string()
    };
    assert!(!waiting().await.contains("ANSWERED"));
    let answer = json!({"id":request,"expected":"1","reply":{"type":"answer","text":"Yes"}});
    w.ok(w.ada, "request.answer", answer).await;
    let lines = waiting().await;
    assert!(
        lines.contains(&format!("ANSWERED request {request} answered")) && !lines.contains("\\n"),
        "{lines}"
    );

    let beat = |receipts: Value| json!({"session_id":session,"state":"working","listener":true,"receipts":receipts});
    let receipt = |request: &str, state: &str| json!({"request":request,"state":state,"at":soon(-1),"client":"claude"});
    let row = async |who| {
        let rows = snapshot(&w, who, 100).await.rows;
        let found = rows
            .into_iter()
            .find(|((kind, _), _)| kind == "agent_session");
        json!(found.unwrap().1)["data"]["receipts"].clone()
    };
    w.ok(w.ada_agent, "session.beat", beat(json!([]))).await;
    let old = snapshot(&w, w.ada, 100).await;
    // A request that nobody knows is no reason to lose the others.
    let news = json!([receipt(&id(), "delivered"), receipt(&request, "resumed")]);
    let reply = w.ok(w.ada_agent, "session.beat", beat(news.clone())).await;
    assert!(
        reply.get("receipts").is_none(),
        "released listeners refuse fields they do not know"
    );
    let head = w.head().await;
    w.ok(w.ada_agent, "session.beat", beat(news)).await;
    assert_eq!(w.head().await, head, "said twice is said once");
    let shown = row(w.ada).await;
    assert_eq!(shown.as_array().unwrap().len(), 1);
    assert_eq!(shown[0]["state"], "resumed");
    assert!(shown[0].get("working_at").is_none());
    assert_eq!(
        row(w.bob).await,
        Value::Null,
        "Bob does not know the request"
    );
    assert_eq!(
        delta(&w, w.ada, &old).await.unwrap(),
        snapshot(&w, w.ada, 100).await
    );
    assert!(waiting().await.contains("ANSWERED"), "told is not read");

    let news = json!([receipt(&request, "working")]);
    w.ok(w.ada_agent, "session.beat", beat(news)).await;
    let shown = row(w.ada).await;
    assert_eq!(shown[0]["state"], "resumed");
    assert!(shown[0]["working_at"].is_string());
    assert!(!waiting().await.contains("ANSWERED"));
}

/// Whoever answered sees the request too, and so do neighbours. None of them can say that the agent
/// goes on, and nobody can before there is an answer. What was read stays read, however much follows.
#[tokio::test]
async fn only_who_asked_says_what_became_of_an_answer() {
    let w = World::new().await;
    let session = id();
    let ask = async || {
        let request = id();
        let ask = json!({"id":request,"to":w.ada.actor,"question":"Ship?","deadline":soon(60)});
        w.ok(w.ada_agent, "request.ask", ask).await;
        request
    };
    let beat = async |who, requests: &[&String]| {
        let news: Vec<Value> = (requests.iter())
            .map(|r| json!({"request":r,"state":"working","at":soon(-1),"client":"codex"}))
            .collect();
        let beat = json!({"session_id":session,"state":"working","listener":true,"receipts":news});
        w.ok(who, "session.beat", beat).await;
    };
    let told = async || {
        w.count("SELECT count(*) FROM agent_sessions WHERE workspace_id=$1 AND receipts<>'[]'")
            .await
    };
    let answer = async |request: &String| {
        let answer = json!({"id":request,"expected":"1","reply":{"type":"answer","text":"Yes"}});
        w.ok(w.ada, "request.answer", answer).await;
    };
    let first = ask().await;
    beat(w.ada_agent, &[&first]).await;
    assert_eq!(told().await, 0, "nobody answered yet");
    let taken = ask().await;
    let stop = json!({"id":taken,"expected":"1","reason":"Not needed"});
    w.ok(w.ada_agent, "request.stop", stop).await;
    beat(w.ada_agent, &[&taken]).await;
    assert_eq!(told().await, 0, "there is no answer");
    answer(&first).await;
    beat(w.ada, &[&first]).await;
    beat(w.bob_agent, &[&first]).await;
    assert_eq!(told().await, 0, "they did not ask");
    beat(w.ada_agent, &[&first]).await;
    assert_eq!(told().await, 1);
    for _ in 0..21 {
        let next = ask().await;
        answer(&next).await;
        beat(w.ada_agent, &[&next]).await;
    }
    let brief = w.ok(w.ada_agent, "prime", json!({"lines":true})).await;
    assert!(!brief["lines"].to_string().contains("ANSWERED"), "{brief}");
}

/// The deadline decided, and the hourly sweep did not come yet. What `request.list` shows already
/// counts for every word about it.
#[tokio::test]
async fn an_answer_by_the_deadline_counts_before_the_sweep() {
    let w = World::new().await;
    let session = id();
    let ask = async |fallback: Option<&str>| {
        let request = id();
        let mut ask = json!({"id":request,"to":w.ada.actor,"question":"Ship?","options":["Yes","No"],
            "deadline":soon(60)});
        if let Some(fallback) = fallback {
            ask["fallback"] = json!(fallback);
        }
        w.ok(w.ada_agent, "request.ask", ask).await;
        request
    };
    let lapse = async |request: &String| {
        w.sql(&format!(
            "UPDATE requests SET deadline=now()-interval '1 second',updated_at=now()-interval '9 days' WHERE workspace_id=$1 AND id='{request}'"
        ))
        .await;
    };
    let beat = async |request: &String, state: &str| {
        let news = json!([{"request":request,"state":state,"at":soon(-1),"client":"codex",
            "session":"7e309c4a","why":"settings"}]);
        let beat = json!({"session_id":session,"state":"idle","listener":false,"receipts":news});
        w.ok(w.ada_agent, "session.beat", beat).await
    };
    let waiting = async || {
        let brief = w.ok(w.ada_agent, "prime", json!({"lines":true})).await;
        brief["lines"].to_string()
    };
    let decided = ask(Some("No")).await;
    let told = beat(&decided, "open_session").await;
    assert_eq!(told["undecided"], json!([decided]), "say it again later");
    lapse(&decided).await;
    assert!(
        waiting()
            .await
            .contains(&format!("ANSWERED request {decided} fallback"))
    );
    let told = beat(&decided, "open_session").await;
    assert!(told.get("undecided").is_none(), "{told}");
    let rows = snapshot(&w, w.ada, 100).await.rows;
    let row = rows
        .into_iter()
        .find(|((kind, _), _)| kind == "agent_session");
    let receipt = json!(row.unwrap().1)["data"]["receipts"][0].clone();
    assert_eq!(
        (&receipt["session"], &receipt["why"]),
        (&json!("7e309c4a"), &json!("settings"))
    );
    let read = json!({"session_id":session,"state":"working","listener":true,"receipts":[
        {"request":decided,"state":"working","at":soon(-1),"client":"codex","fallback":true}]});
    w.ok(w.ada_agent, "session.beat", read).await;
    assert!(!waiting().await.contains("ANSWERED"));
    // A person answers after that. Whatever is said later, the session has read the fallback.
    let rev = w.request(w.ada, &json!({"id":decided})).await["rev"].clone();
    let answer = json!({"id":decided,"expected":rev,"reply":{"type":"answer","text":"Yes"}});
    let answered = w.ok(w.ada, "request.answer", answer).await;
    assert!(answered["late_at"].is_string(), "{answered}");
    assert!(
        answered["outcome"].get("late_at").is_none(),
        "older listeners refuse it"
    );
    for state in ["working", "delivered"] {
        beat(&decided, state).await;
        let rows = snapshot(&w, w.ada, 100).await.rows;
        let mut rows = rows.into_iter();
        let row = rows.find(|((kind, _), _)| kind == "agent_session");
        let receipt = json!(row.unwrap().1)["data"]["receipts"][0].clone();
        assert_eq!(receipt["fallback"], true, "{receipt}");
        assert!(receipt["working_at"].is_string(), "{receipt}");
    }

    // This one was answered in time, so nobody can have read its fallback.
    let in_time = ask(Some("No")).await;
    let answer = json!({"id":in_time,"expected":"1","reply":{"type":"answer","text":"Yes"}});
    w.ok(w.ada, "request.answer", answer).await;
    lapse(&in_time).await;
    let read = json!({"session_id":session,"state":"working","listener":true,"receipts":[
        {"request":in_time,"state":"working","at":soon(-1),"client":"codex","fallback":true}]});
    w.ok(w.ada_agent, "session.beat", read).await;
    let rows = snapshot(&w, w.ada, 100).await.rows;
    let mut rows = rows.into_iter();
    let row = rows.find(|((kind, _), _)| kind == "agent_session");
    let row = json!(row.unwrap().1);
    let mut receipts = row["data"]["receipts"].as_array().unwrap().iter();
    let receipt = receipts.find(|r| r["request"] == in_time).unwrap();
    assert!(
        receipt["working_at"].is_string() && receipt.get("fallback").is_none(),
        "{receipt}"
    );

    // Nobody decided. There is nothing to go on with, and nobody waits for a word about it.
    let nothing = ask(None).await;
    lapse(&nothing).await;
    assert!(!waiting().await.contains("ANSWERED"));
    assert!(
        beat(&nothing, "open_session")
            .await
            .get("undecided")
            .is_none()
    );
}

/// It says what stands in a window somewhere else. An answer here would look like a permission.
#[tokio::test]
async fn a_notice_takes_no_answer() {
    let w = World::new().await;
    let notice = |more: Value| {
        let mut input = json!({"id":id(),"to":w.ada.actor,"question":"Look at the terminal.",
            "notice":true,"deadline":soon(60)});
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        input
    };
    let ask = w
        .err(
            w.ada_agent,
            "request.ask",
            notice(json!({"options":["Yes"]})),
        )
        .await;
    assert_eq!(ask, InvalidInput);
    let card = w.ok(w.ada_agent, "request.ask", notice(json!({}))).await;
    assert_eq!(card["body"]["notice"], true);
    let answer = json!({"id":card["id"],"expected":"1","reply":{"type":"answer","text":"Yes"}});
    assert_eq!(
        w.err(w.ada, "request.answer", answer).await,
        InvalidTransition
    );
    // Whoever has seen it puts it away.
    let stop = json!({"id":card["id"],"expected":"1","reason":"Seen"});
    w.ok(w.ada, "request.stop", stop).await;
    let brief = w.ok(w.ada_agent, "prime", json!({"lines":true})).await;
    assert!(!brief["lines"].to_string().contains("ANSWERED"), "{brief}");
}

#[tokio::test]
async fn a_started_listing_stays_at_its_commit() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
    let w = World::new().await;
    for title in ["One", "Two", "Three"] {
        w.issue(w.ada, title).await;
    }
    let whole = snapshot(&w, w.ada, 500).await;
    let page = async |who: Principal, since: Seq, limit: u32, cursor: Option<&str>| {
        sync::sync_page(
            &w.core.pool,
            who,
            since,
            Some(whole.epoch),
            Some(limit),
            cursor,
        )
        .await
    };
    let first = page(w.ada, Seq::ZERO, 2, None).await.unwrap();
    let mut rows: Vec<Value> = first.objects.unwrap().iter().map(|r| json!(r)).collect();
    w.issue(w.ada, "Later").await;
    let third = w.get(w.ada, "Z-3").await["id"].clone();
    let rename =
        |rev: &str, title: &str| json!({"id":third,"expected":rev,"patch":{"title":title}});
    w.ok(w.ada, "issue.update", rename("1", "Drei")).await;
    let mut cursor = first.cursor.clone();
    while let Some(at) = cursor {
        let next = page(w.ada, Seq::ZERO, 2, Some(&at)).await.unwrap();
        assert_eq!(next.high_water, whole.through);
        rows.extend(next.objects.unwrap().iter().map(|r| json!(r)));
        cursor = next.cursor;
    }
    assert_eq!(rows.len(), whole.rows.len());
    assert!(
        rows.iter().all(|r| whole.rows.values().any(|o| o == r)),
        "exactly the first commit"
    );

    // Deltas put a record where its last write is, never earlier.
    w.ok(w.ada, "issue.update", rename("2", "Trois")).await;
    let start = page(w.ada, whole.through, 1, None).await.unwrap();
    w.ok(w.ada, "issue.update", rename("3", "Tre")).await;
    assert!(start.more);
    let next = page(w.ada, start.through, 1, start.cursor.as_deref())
        .await
        .unwrap();
    assert_eq!(next.high_water, start.high_water);
    assert!(
        !json!(next).to_string().contains("Tre"),
        "newer than its place"
    );
    let caught_up = delta(&w, w.ada, &whole).await.unwrap();
    assert_eq!(caught_up.rows, snapshot(&w, w.ada, 500).await.rows);

    // A continuation is bound to everything it was issued for.
    for (since, issued) in [
        (Seq::ZERO, first.cursor.unwrap()),
        (start.through, start.cursor.unwrap()),
    ] {
        assert!(page(w.ada, since, 1, Some(&issued)).await.is_ok());
        let (payload, tag) = issued.split_once('.').unwrap();
        let mut position: Value = serde_json::from_slice(&B64.decode(payload).unwrap()).unwrap();
        position["high_water"] = json!(w.head().await);
        let forged = format!("{}.{tag}", B64.encode(position.to_string()));
        assert_eq!(
            page(w.ada, since, 1, Some(&forged)).await.err(),
            Some(CursorExpired)
        );
        assert_eq!(
            page(w.ada, since, 1, Some(payload)).await.err(),
            Some(CursorExpired)
        );
        assert_eq!(
            page(w.bob, since, 1, Some(&issued)).await.err(),
            Some(CursorExpired)
        );
        let elsewhere = if since == Seq::ZERO {
            whole.through
        } else {
            Seq::ZERO
        };
        assert_eq!(
            page(w.ada, elsewhere, 1, Some(&issued)).await.err(),
            Some(CursorExpired)
        );
    }
}

/// What a delta says about each record: its kind, id, revision and content, or its removal.
fn upserts(frame: &Frame) -> Vec<(Id, u64, Value)> {
    let found = frame.changes.iter().filter_map(|c| match c {
        Delta::Upsert { row } => Some((row.id, row.rev.get() as u64, json!(row.data))),
        Delta::Remove { .. } => None,
    });
    found.collect()
}

#[tokio::test]
async fn a_frame_keeps_its_whole_commit() {
    let w = World::new().await;
    // Since zero would ask for a snapshot.
    w.issue(w.ada, "Before").await;
    let before = w.head().await;
    let epoch = snapshot(&w, w.bob, 100).await.epoch;
    let (a, b) = (id(), id());
    let create = |id: &str, title: &str| json!({"id":id,"fields":{"title":title},"mode":"commit"});
    let keys = [id(), id(), id()];
    w.batch(
        w.ada,
        &keys[0],
        &[
            ("issue.create", &keys[1], create(&a, "A one")),
            ("issue.create", &keys[2], create(&b, "B one")),
        ],
    )
    .await
    .unwrap();
    let batch = w.head().await;
    assert_eq!(batch.get(), before.get() + 1, "one commit");
    let rename =
        |id: &str, rev: &str, title: &str| json!({"id":id,"expected":rev,"patch":{"title":title}});
    w.ok(w.ada, "issue.update", rename(&a, "1", "A two")).await;

    let page = async |since: Seq, limit: u32, cursor: Option<&str>| {
        let page = sync::sync_page(&w.core.pool, w.bob, since, Some(epoch), Some(limit), cursor);
        page.await.unwrap()
    };
    let titles = |frame: &Frame| -> Vec<(String, u64, String)> {
        let rows = upserts(frame).into_iter();
        rows.map(|(id, rev, data)| (id.to_string(), rev, s(&data["title"]).to_owned()))
            .collect()
    };
    let whole = vec![
        (a.clone(), 1, "A one".to_owned()),
        (b.clone(), 1, "B one".to_owned()),
    ];
    let first = page(before, 1, None).await;
    let frames = first.frames.unwrap();
    assert_eq!((frames.len(), frames[0].seq), (1, batch));
    assert_eq!(titles(&frames[0]), whole);
    assert!(first.more);

    // An edit between two pages stays out of the pinned listing, and out of every earlier frame.
    w.ok(w.ada, "issue.update", rename(&a, "2", "A three"))
        .await;
    let next = page(first.through, 1, first.cursor.as_deref()).await;
    let frames = next.frames.unwrap();
    assert_eq!(frames[0].seq.get(), batch.get() + 1);
    assert_eq!(titles(&frames[0]), [(a.clone(), 2, "A two".to_owned())]);
    assert!(!next.more);

    // Taking B back removes it in its own commit. The batch still says that it was there.
    let page_of = w.ok(w.ada, "event.list", json!({"limit":100})).await;
    let made = page_of["items"].as_array().unwrap().iter();
    let made = made
        .filter(|e| e["op"] == "issue.create")
        .find(|e| e["subjects"].to_string().contains(&b))
        .unwrap();
    w.undo(w.ada, made).await.unwrap();
    let all = page(before, 100, None).await.frames.unwrap();
    assert_eq!(titles(&all[0]), whole);
    assert_eq!(titles(&all[2]), [(a.clone(), 3, "A three".to_owned())]);
    assert!(matches!(&all[3].changes[..], [Delta::Remove { id, .. }] if id.to_string() == b));

    // Frames from before commits were kept whole can only be replayed in part, so nobody gets them.
    let head = w.head().await;
    w.sql(
        "UPDATE sync_log SET mutations=(SELECT jsonb_agg(m-'version') FROM jsonb_array_elements(mutations) m)
         WHERE workspace_id=$1 AND jsonb_array_length(mutations)>0",
    )
    .await;
    let read = async |since: Seq, limit: u32| {
        sync::sync_page(&w.core.pool, w.bob, since, Some(epoch), Some(limit), None).await
    };
    for limit in [1, 100] {
        assert_eq!(read(before, limit).await.err(), Some(CursorExpired));
    }
    // A fresh snapshot leads past them, and what follows is whole again.
    let fresh = snapshot(&w, w.bob, 100).await;
    assert_eq!(fresh.through, head);
    w.ok(w.ada, "issue.update", rename(&a, "3", "A four")).await;
    let after = read(fresh.through, 100).await.unwrap().frames.unwrap();
    assert_eq!(titles(&after[0]), [(a, 4, "A four".to_owned())]);
}

#[tokio::test]
async fn a_frame_keeps_the_references_around_a_page() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let everyone = [w.ada, w.ada_agent, w.bob, w.bob_agent];
    let (target, diary, guide) = (id(), id(), id());
    let save = |page: &str, rev: &str, slug: &str, text: &str, scope: &str| json!({"id":page,"expected":rev,"slug":slug,"title":slug,"markdown":text,"purpose":"knowledge","scope":scope});
    w.ok(
        w.ada,
        "page.save",
        save(&target, "0", "target", "Aim", "workspace"),
    )
    .await;
    w.ok(
        w.ada,
        "page.save",
        save(&diary, "0", "diary", "See [[target]]", "private"),
    )
    .await;
    let source = w
        .issue_with(w.ada, json!({"title":"Source","body":"See [[guide]]"}))
        .await;
    let since = w.head().await;
    let epoch = snapshot(&w, w.bob, 100).await.epoch;

    // Commit S writes a page that others already name and that names shared and private pages.
    let text = "See [[target]], [[diary]] and [[Z-1]]";
    w.ok(
        w.ada,
        "page.save",
        save(&guide, "0", "guide", text, "workspace"),
    )
    .await;
    let place = ("page".to_owned(), guide.parse::<Id>().unwrap());
    let kept = async |who: Principal| -> Value {
        let page = sync::sync_page(&w.core.pool, who, since, Some(epoch), None, None).await;
        let frame = page.unwrap().frames.unwrap().remove(0);
        assert_eq!(frame.seq.get(), since.get() + 1);
        let row = upserts(&frame).into_iter().find(|(id, ..)| *id == place.1);
        row.unwrap().2
    };
    let mut then = vec![];
    for who in everyone {
        let live = json!(snapshot(&w, who, 100).await.rows[&place])["data"].clone();
        assert_eq!(kept(who).await, live, "as it was at its commit");
        then.push(live);
    }
    let (diary_ref, source_ref) = (
        format!("page:{diary}"),
        format!("issue:{}", s(&source["id"])),
    );
    let target_ref = format!("page:{target}");
    assert_eq!(then[0]["links"], json!([target_ref, diary_ref, source_ref]));
    assert_eq!(then[1], then[0], "a trusted agent reads as its owner");
    assert_eq!(then[2]["links"], json!([target_ref, source_ref]));
    assert_eq!(then[2]["backlinks"], json!([source_ref]));

    // S+1 and later lead to the page from elsewhere. They change nothing about commit S.
    let later = w
        .issue_with(w.ada, json!({"title":"Later","body":"See [[guide]]"}))
        .await;
    let said = json!({"id":id(),"issue":source["id"],"body":"See [[guide]]"});
    w.ok(w.ada, "issue.comment", said).await;
    w.ok(
        w.ada,
        "page.save",
        save(&diary, "1", "diary", "See [[guide]]", "private"),
    )
    .await;
    let now = w
        .ok(w.bob, "page.get", json!({"ref":format!("page:{guide}")}))
        .await;
    assert!(now["backlinks"].to_string().contains(s(&later["id"])));
    for (who, then) in everyone.into_iter().zip(&then) {
        assert_eq!(kept(who).await, *then);
    }

    // What closes today is closed in the earlier frame too.
    w.narrow(&source, "private").await;
    let epoch = snapshot(&w, w.bob, 100).await.epoch;
    let page = async |who: Principal| {
        let page = sync::sync_page(&w.core.pool, who, since, Some(epoch), None, None).await;
        page.unwrap().frames.unwrap().remove(0)
    };
    let bob = upserts(&page(w.bob).await).remove(0).2;
    assert_eq!(
        (&bob["links"], &bob["backlinks"]),
        (&json!([target_ref]), &json!([]))
    );
    assert_eq!(upserts(&page(w.ada).await).remove(0).2, then[0]);

    // A frame that kept the page without its references is not whole either.
    w.sql(
        "UPDATE sync_log SET mutations=(SELECT jsonb_agg(m #- '{version,graph}') FROM jsonb_array_elements(mutations) m)
         WHERE workspace_id=$1 AND jsonb_array_length(mutations)>0",
    )
    .await;
    let old = sync::sync_page(&w.core.pool, w.bob, since, Some(epoch), None, None).await;
    assert_eq!(old.err(), Some(CursorExpired));
}

#[tokio::test]
async fn a_record_that_its_own_commit_removed_expires_nobody() {
    let w = World::new().await;
    let (one, two) = (w.issue(w.ada, "One").await, w.issue(w.ada, "Two").await);
    let place = |v: &Value| format!("issue:{}", s(&v["id"]));
    let link = |rev: &str, remove: bool| json!({"from":place(&one),"to":place(&two),"predicate":"explains","source_ref":place(&one),"expected":rev,"remove":remove});
    let before = snapshot(&w, w.bob, 100).await;
    let keys = [id(), id(), id()];
    w.batch(
        w.ada,
        &keys[0],
        &[
            ("graph.link", &keys[1], link("0", false)),
            ("graph.link", &keys[2], link("1", true)),
        ],
    )
    .await
    .unwrap();
    let caught_up = delta(&w, w.bob, &before).await.unwrap();
    assert_eq!(caught_up.rows, before.rows);
}

/// What the only frame after `since` says about one record: the revision that came or went.
async fn said(w: &World, who: Principal, since: Seq, record: &str) -> Vec<(&'static str, i64)> {
    let epoch = snapshot(w, who, 500).await.epoch;
    let page = sync::sync_page(&w.core.pool, who, since, Some(epoch), Some(500), None).await;
    let mut found = vec![];
    for frame in page.unwrap().frames.unwrap() {
        assert_eq!(frame.seq.get(), since.get() + 1);
        for change in frame.changes {
            match change {
                Delta::Upsert { row } if row.id.to_string() == record => {
                    found.push(("upsert", row.rev.get()));
                }
                Delta::Remove { id, rev, .. } if id.to_string() == record => {
                    found.push(("remove", rev.get()));
                }
                _ => {}
            }
        }
    }
    found
}

#[tokio::test]
async fn a_frame_says_only_how_its_commit_left_an_edge() {
    let w = World::new().await;
    let (a, b) = (id(), id());
    let (at_a, at_b) = (format!("page:{a}"), format!("page:{b}"));
    for (page, slug) in [(&a, "page-a"), (&b, "page-b")] {
        let page = text(page, "0", slug, "Text", "workspace");
        w.ok(w.ada, "page.save", page).await;
    }
    let everyone = [w.ada, w.ada_agent, w.bob, w.bob_agent];
    let mut all = Followers::new(&w, &everyone).await;
    // Each step is one commit. Removals name the revision they take away, additions none.
    type Step<'a> = (&'a [(&'a str, bool)], (&'a str, i64));
    let steps: [Step<'_>; 6] = [
        (&[("0", false), ("1", true), ("0", false)], ("upsert", 3)),
        (&[("3", true), ("0", false), ("5", true)], ("remove", 6)),
        (&[("0", false), ("7", true)], ("remove", 8)),
        (&[("0", false)], ("upsert", 9)),
        (&[("9", true), ("0", false)], ("upsert", 11)),
        (
            &[("11", true), ("0", false), ("13", true), ("0", false)],
            ("upsert", 15),
        ),
    ];
    let mut drawn = String::new();
    for (step, (left, rev)) in steps {
        let since = w.head().await;
        let keys: Vec<String> = step.iter().map(|_| id()).collect();
        let calls: Vec<(&str, &str, Value)> = step
            .iter()
            .zip(&keys)
            .map(|((rev, remove), key)| {
                let input = edge(&at_a, &at_b, &at_a, rev, *remove);
                ("graph.link", key.as_str(), input)
            })
            .collect();
        let done = w.batch(w.ada, &id(), &calls).await.unwrap();
        assert_eq!(w.head().await.get(), since.get() + 1, "one commit");
        for edge in &done {
            drawn = s(&edge["id"]).to_owned();
            assert_eq!(edge["id"], done[0]["id"], "one edge");
        }
        for who in everyone {
            assert_eq!(
                said(&w, who, since, &drawn).await,
                [(left, rev)],
                "{step:?}"
            );
        }
        // Edges and both pages are those of a fresh snapshot.
        all.follow(&format!("{step:?}")).await;
        let place = ("memory_edge".to_owned(), drawn.parse().unwrap());
        for reader in 0..4 {
            let (kept, backlinks) = if left == "upsert" {
                (true, json!([at_a]))
            } else {
                (false, json!([]))
            };
            assert_eq!(all.all[reader].1.rows.contains_key(&place), kept);
            assert_eq!(all.around(reader, &b).1, backlinks);
        }
    }
}

/// Who saw a record go and cannot see it come back drops it. Everybody else gets it.
#[tokio::test]
async fn a_frame_settles_each_record_for_each_reader() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let hidden = json!({"title":"Hidden","scope":"private"});
    let hidden = w.issue_with(w.ada, hidden).await;
    let open = w.issue(w.ada, "Open").await;
    let everybody = sync::Audience::workspace;
    let ada = || sync::Audience::private(w.ada.actor, w.ada.actor);
    // The touches of one commit: a removal at a revision for its audience, or the record itself.
    let commit = async |issue: &Value, touches: Vec<Option<(i64, sync::Audience)>>| -> Seq {
        let issue = s(&issue["id"]).parse().unwrap();
        let since = w.head().await;
        let mut tx = w.admin.begin().await.unwrap();
        for touch in touches {
            // Each operation of a batch stages a frame of its own.
            let mut frame = sync::Frame::default();
            match touch {
                Some((rev, audience)) => {
                    frame.remove("issue", issue, Rev::from(rev as u32), audience)
                }
                None => frame.upsert("issue", issue, Rev::from(1)),
            }
            frame.stage(&mut tx, w.ada).await.unwrap();
        }
        sync::next_seq(&mut tx, w.ws).await.unwrap();
        tx.commit().await.unwrap();
        since
    };
    let (came, gone) = (("upsert", 1), |rev| ("remove", rev));
    type Said = Vec<(&'static str, i64)>;
    let cases: Vec<(&Value, Vec<_>, Said, Said)> = vec![
        // Bob saw it, and what came back is Ada's alone.
        (
            &hidden,
            vec![Some((2, everybody())), None],
            vec![came],
            vec![gone(2)],
        ),
        (
            &hidden,
            vec![None, Some((2, everybody())), None, Some((4, ada())), None],
            vec![came],
            vec![gone(4)],
        ),
        // He never saw it, so he learns nothing.
        (&hidden, vec![Some((2, ada())), None], vec![came], vec![]),
        (&hidden, vec![None, Some((2, ada()))], vec![gone(2)], vec![]),
        // Gone for good, for everybody who saw it go at any point.
        (
            &hidden,
            vec![Some((2, everybody())), None, Some((4, ada()))],
            vec![gone(4)],
            vec![gone(4)],
        ),
        // Whoever may see it now needs no removal, whomever the removal was for.
        (&open, vec![Some((2, ada())), None], vec![came], vec![came]),
        (
            &open,
            vec![Some((2, everybody())), None],
            vec![came],
            vec![came],
        ),
    ];
    for (n, (issue, touches, of_ada, of_bob)) in cases.into_iter().enumerate() {
        let since = commit(issue, touches).await;
        for (who, expected) in [
            (w.ada, &of_ada),
            (w.ada_agent, &of_ada),
            (w.bob, &of_bob),
            (w.bob_agent, &of_bob),
        ] {
            let said = said(&w, who, since, s(&issue["id"])).await;
            assert_eq!(said, *expected, "case {n}");
        }
    }
}

/// Before the format was marked, frames could lack effects without showing it.
#[tokio::test]
async fn unmarked_history_ends_in_a_fresh_snapshot() {
    let w = World::new().await;
    let (one, two) = (w.issue(w.ada, "One").await, w.issue(w.ada, "Two").await);
    let place = |v: &Value| format!("issue:{}", s(&v["id"]));
    let link =
        |rev: &str, remove: bool| edge(&place(&one), &place(&two), &place(&one), rev, remove);
    let unmarked =
        "SELECT count(*) FROM sync_log WHERE workspace_id=$1 AND NOT audiences ? 'format'";
    assert_eq!(w.count(unmarked).await, 0);
    let before = snapshot(&w, w.bob, 100).await;
    w.ok(w.ada, "graph.link", link("0", false)).await;
    let legacy = w.head().await;
    // A replica that had already replayed the frame, before the upgrade.
    let applied = delta(&w, w.bob, &before).await.unwrap();
    assert_eq!(applied.through, legacy);
    w.sql(
        "UPDATE sync_log SET audiences=audiences-'format' WHERE workspace_id=$1
           AND sync_seq=(SELECT sync_seq FROM workspaces WHERE id=$1)",
    )
    .await;
    assert_eq!(w.count(unmarked).await, 1);
    let expired = async |replica: &Replica| {
        for limit in [1, 100] {
            let read = sync::sync_page(
                &w.core.pool,
                w.bob,
                replica.through,
                Some(replica.epoch),
                Some(limit),
                None,
            );
            assert_eq!(
                read.await.err(),
                Some(CursorExpired),
                "{:?}",
                replica.through
            );
        }
    };
    expired(&before).await;
    expired(&applied).await;
    // A number without a frame says nothing about the frame before it.
    w.sql("UPDATE workspaces SET sync_seq=sync_seq+1 WHERE id=$1")
        .await;
    let mut later = applied.clone();
    later.through = w.head().await;
    expired(&later).await;

    // A fresh snapshot has a number that no such replica has. Only the first one draws it.
    let head = w.head().await;
    let fresh = tokio::join!(
        snapshot(&w, w.bob, 100),
        snapshot(&w, w.ada, 1),
        snapshot(&w, w.bob_agent, 100)
    );
    let fresh = [(w.bob, fresh.0), (w.ada, fresh.1), (w.bob_agent, fresh.2)];
    assert_eq!(w.head().await.get(), head.get() + 1);
    assert_eq!(snapshot(&w, w.bob, 100).await, fresh[0].1);
    for (who, replica) in &fresh {
        assert_eq!(replica.through.get(), head.get() + 1);
        // Without a write in between it is not sent back for another one.
        assert_eq!(delta(&w, *who, replica).await.unwrap(), *replica);
    }
    w.ok(w.ada, "graph.link", link("1", true)).await;
    for replica in [&before, &applied, &later] {
        expired(replica).await;
    }
    for (who, replica) in &fresh {
        let caught_up = delta(&w, *who, replica).await.unwrap();
        assert_eq!(caught_up, snapshot(&w, *who, 100).await);
    }
}

#[tokio::test]
async fn kept_versions_follow_the_rights_of_then_and_now() {
    let w = World::new().await;
    // Since zero would ask for a snapshot.
    w.issue(w.ada, "Before").await;
    let since = w.head().await;
    let seen = async |who: Principal| {
        let epoch = snapshot(&w, who, 100).await.epoch;
        let page = sync::sync_page(&w.core.pool, who, since, Some(epoch), None, None).await;
        page.unwrap().frames.unwrap()
    };
    let text = async |who: Principal| json!(seen(who).await).to_string();

    // Publishing a cleaned-up issue publishes that revision, not the private one before it.
    let issue = json!({"title":"Draft","body":"Unfiltered","scope":"private"});
    let issue = w.issue_with(w.ada, issue).await;
    let publish =
        json!({"id":issue["id"],"expected":"1","patch":{"body":"Polished","scope":"workspace"}});
    w.ok(w.ada, "issue.update", publish).await;
    let (ada, bob) = (text(w.ada).await, text(w.bob).await);
    assert!(ada.contains("Unfiltered") && ada.contains("Polished"));
    assert!(
        !bob.contains("Unfiltered") && bob.contains("Polished"),
        "{bob}"
    );
    assert!(!text(w.ada_agent).await.contains("Unfiltered"));
    w.trust(w.ada_agent, true).await;
    assert!(text(w.ada_agent).await.contains("Unfiltered"));

    // The same for a page, whose earlier names and text stay with its owner.
    let page = id();
    w.page(w.ada, &page, "0", "Rough notes", "private").await;
    w.page(w.ada, &page, "1", "Clean notes", "workspace").await;
    let (ada, bob) = (text(w.ada).await, text(w.bob).await);
    assert!(ada.contains("Rough notes says so"));
    assert!(!bob.contains("Rough notes") && bob.contains("Clean notes says so"));

    // Who claims a handoff reads it from its release on, not in the frames before.
    let made = w.handoff(w.ada_agent, json!({"capability":"review"})).await;
    let claim = json!({"id":made["id"],"expected":"1"});
    w.ok(w.bob_agent, "request.claim", claim).await;
    let approve = json!({"id":made["id"],"expected":"2","reply":{"type":"approve"}});
    w.ok(w.bob, "request.answer", approve).await;
    let bodies = |frames: Vec<Frame>| -> Vec<(u64, String)> {
        let rows = frames.iter().flat_map(upserts);
        rows.filter(|(id, ..)| json!(id) == made["id"])
            .map(|(_, rev, data)| (rev, s(&data["body"]["type"]).to_owned()))
            .collect()
    };
    let kinds = |list: &[(u64, &str)]| -> Vec<(u64, String)> {
        list.iter().map(|(r, k)| (*r, (*k).to_owned())).collect()
    };
    assert_eq!(
        bodies(seen(w.bob_agent).await),
        kinds(&[(1, "restricted"), (2, "restricted"), (3, "handoff")])
    );
    assert_eq!(
        bodies(seen(w.ada_agent).await),
        kinds(&[(1, "handoff"), (2, "handoff"), (3, "handoff")])
    );

    // What closes now is closed in every earlier frame, with all that rests on it.
    let ask = json!({"id":id(),"to":w.bob.actor,"issue":issue["id"],"question":"Who leaves?","deadline":soon(30)});
    w.ok(w.ada, "request.ask", ask).await;
    let said = json!({"id":id(),"issue":issue["id"],"body":"Noted aloud"});
    w.ok(w.ada, "issue.comment", said).await;
    let bob = text(w.bob).await;
    assert!(bob.contains("Who leaves?") && bob.contains("Noted aloud"));
    w.narrow(&issue, "private").await;
    let bob = text(w.bob).await;
    for gone in ["Who leaves?", "Noted aloud", "Polished"] {
        assert!(!bob.contains(gone), "{gone}: {bob}");
    }
    assert!(text(w.ada).await.contains("Noted aloud"));
}

/// The kept version, reduced to one reader, is the record that reader gets from a fresh snapshot.
#[tokio::test]
async fn kept_versions_equal_the_live_records() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let everyone = [w.ada, w.ada_agent, w.bob, w.bob_agent];
    let (shared, private) = (
        w.issue(w.ada, "Shared").await,
        w.issue_with(w.ada, json!({"title":"Private","scope":"private"}))
            .await,
    );
    let slug = w.collection(&[w.ada_agent, w.bob]).await;
    let (page, diary, project) = (id(), id(), id());
    let (customer, quiet) = (id(), id());
    w.page(w.ada, &page, "0", "Guide", "workspace").await;
    w.page(w.ada, &diary, "0", "Diary", "private").await;
    let seat = json!({"actor":w.ada_agent.actor,"connection":w.ada_agent.connection});
    let quote =
        |kind: &str, id: &Value| json!({"note":"See","source_ref":format!("{kind}:{}", s(id))});
    let fact = |page: &str, source: Value| json!({"id":id(),"valid_from":"2026-01-01T00:00:00Z","page":page,"kind":"note","text":"It holds","source_ref":format!("page:{}", s(&source))});
    let view = |visibility: &str| json!({"id":id(),"expected":"0","name":"Mine","filter":{},"layout":"list","visibility":visibility});
    let wanted = |issue: Option<&Value>| {
        let mut v = json!({"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"target":seat,"minutes":15,"reason":"To deploy"});
        if let Some(issue) = issue {
            v["issue"] = issue["id"].clone();
        }
        v
    };
    let steps = vec![
        (
            w.ada,
            "project.save",
            json!({"id":project,"expected":"0","name":"P","slug":"p","tier":"firma","health":"unknown","archived":false}),
        ),
        (
            w.ada,
            "milestone.save",
            json!({"id":id(),"expected":"0","project":project,"name":"M"}),
        ),
        (
            w.ada,
            "label.save",
            json!({"id":id(),"expected":"0","name":"bug","color":"#f00"}),
        ),
        (w.ada, "view.save", view("private")),
        (w.bob, "view.save", view("workspace")),
        (
            w.ada,
            "issue.comment",
            json!({"id":id(),"issue":shared["id"],"body":"x","evidence":quote("issue", &shared["id"])}),
        ),
        (
            w.ada,
            "issue.comment",
            json!({"id":id(),"issue":private["id"],"body":"y","evidence":quote("issue", &private["id"])}),
        ),
        (
            w.ada,
            "issue.relate",
            json!({"id":shared["id"],"expected":"1","to":private["id"],"relation":"relates","remove":false}),
        ),
        (w.ada, "fact.record", fact(&page, json!(page))),
        (w.ada, "fact.record", fact(&diary, json!(diary))),
        (
            w.ada,
            "graph.link",
            json!({"from":format!("issue:{}", s(&shared["id"])),"to":"wiki:guide","predicate":"explains","source_ref":format!("page:{page}"),"expected":"0","remove":false}),
        ),
        (
            w.ada,
            "graph.link",
            json!({"from":format!("page:{diary}"),"to":format!("page:{page}"),"predicate":"explains","source_ref":format!("page:{diary}"),"expected":"0","remove":false}),
        ),
        (
            w.ada,
            "issue.comment",
            json!({"id":id(),"issue":private["id"],"body":"See [[guide]] and [[diary]]"}),
        ),
        (
            w.ada,
            "graph.link",
            json!({"from":format!("issue:{}", s(&shared["id"])),"to":format!("project:{project}"),"predicate":"explains","source_ref":format!("page:{page}"),"expected":"0","remove":false}),
        ),
        (
            w.ada_agent,
            "session.beat",
            json!({"session_id":id(),"state":"working","listener":true,"issue":private["id"]}),
        ),
        (
            w.ada_agent,
            "issue.create",
            json!({"id":id(),"fields":{"title":"Maybe"},"mode":"draft","evidence":quote("issue", &shared["id"])}),
        ),
        (w.ada_agent, "key.request", wanted(None)),
        (w.ada_agent, "key.request", wanted(Some(&private))),
        (
            w.ada,
            "request.ask",
            json!({"id":id(),"to":w.bob.actor,"issue":shared["id"],"question":"?","options":["a","b"],"recommended":"a","fallback":"b","deadline":soon(30)}),
        ),
        (
            w.ada,
            "contact.save",
            json!({"id":customer,"expected":"0","project":project,"name":"Anna","stage":"lead","scope":"workspace","archived":false}),
        ),
        (
            w.ada,
            "contact.save",
            json!({"id":quiet,"expected":"0","project":project,"name":"Bert","stage":"lead","scope":"private","archived":false}),
        ),
        (
            w.bob,
            "note.save",
            json!({"id":id(),"expected":"0","contact":customer,"kind":"meeting","text":"See [[guide]]","archived":false}),
        ),
        (
            w.ada,
            "note.save",
            json!({"id":id(),"expected":"0","contact":quiet,"kind":"note","text":"See [[guide]] and [[diary]]","archived":false}),
        ),
        (
            w.bob,
            "request.handoff",
            json!({"id":id(),"domain":"code","need":"n","reason":"r","success":"s","form":"text","deadline":soon(60),"capability":"build"}),
        ),
    ];
    let mut replicas = vec![];
    for who in everyone {
        replicas.push(snapshot(&w, who, 500).await);
    }
    for (who, op, input) in steps {
        w.ok(who, op, input).await;
        for (reader, replica) in everyone.into_iter().zip(&mut replicas) {
            let fresh = snapshot(&w, reader, 500).await;
            let caught_up = delta(&w, reader, replica).await.unwrap();
            for key in fresh.rows.keys().chain(caught_up.rows.keys()) {
                assert_eq!(caught_up.rows.get(key), fresh.rows.get(key), "{op} {key:?}");
            }
            *replica = caught_up;
        }
    }
    let kept = w
        .count(
            "SELECT count(*) FROM sync_log,jsonb_array_elements(mutations) m
             WHERE workspace_id=$1 AND NOT (m->>'removed')::boolean AND m->'version' IS NULL",
        )
        .await;
    assert_eq!(kept, 0, "every record was kept with its commit");
}

/// Replicas of several readers that follow every commit and are compared with a fresh snapshot.
struct Followers<'a> {
    w: &'a World,
    all: Vec<(Principal, Replica)>,
}
impl<'a> Followers<'a> {
    async fn new(w: &'a World, readers: &[Principal]) -> Self {
        let mut all = vec![];
        for who in readers {
            all.push((*who, snapshot(w, *who, 500).await));
        }
        Self { w, all }
    }
    /// Catch up on deltas alone. Every record, pages with both their lists, is the live one.
    async fn follow(&mut self, step: &str) {
        for (who, replica) in &mut self.all {
            let fresh = snapshot(self.w, *who, 500).await;
            // A new epoch sends every replica back to a snapshot.
            if fresh.epoch != replica.epoch {
                assert_eq!(
                    delta(self.w, *who, replica).await.err(),
                    Some(CursorExpired)
                );
                *replica = fresh;
                continue;
            }
            let caught_up = delta(self.w, *who, replica).await.unwrap();
            for key in fresh.rows.keys().chain(caught_up.rows.keys()) {
                assert_eq!(
                    caught_up.rows.get(key),
                    fresh.rows.get(key),
                    "{step} {key:?}"
                );
            }
            *replica = caught_up;
        }
    }
    /// Links and backlinks of a page in one replica.
    fn around(&self, reader: usize, page: &str) -> (Value, Value) {
        let place = ("page".to_owned(), page.parse().unwrap());
        let data = &self.all[reader].1.rows[&place]["data"];
        (data["links"].clone(), data["backlinks"].clone())
    }
}
fn text(page: &str, rev: &str, slug: &str, markdown: &str, scope: &str) -> Value {
    json!({"id":page,"expected":rev,"slug":slug,"title":slug,"markdown":markdown,"purpose":"knowledge","scope":scope})
}
fn edge(from: &str, to: &str, source: &str, rev: &str, remove: bool) -> Value {
    json!({"from":from,"to":to,"predicate":"explains","source_ref":source,"expected":rev,"remove":remove})
}
/// What the frames after `since` say about one page, by commit.
async fn told(w: &World, who: Principal, since: Seq, page: &str) -> Vec<(Seq, Value)> {
    let epoch = snapshot(w, who, 500).await.epoch;
    let read = sync::sync_page(&w.core.pool, who, since, Some(epoch), Some(500), None).await;
    let mut found = vec![];
    for frame in read.unwrap().frames.unwrap() {
        let rows = upserts(&frame).into_iter();
        let rows: Vec<_> = rows.filter(|(id, ..)| id.to_string() == page).collect();
        assert!(rows.len() < 2, "a page appears once per frame");
        found.extend(rows.into_iter().map(|(_, _, data)| (frame.seq, data)));
    }
    found
}

#[tokio::test]
async fn a_drawn_edge_reaches_the_pages_at_its_ends() {
    let w = World::new().await;
    let (a, b) = (id(), id());
    let (at_a, at_b) = (format!("page:{a}"), format!("page:{b}"));
    // Since zero would ask for a snapshot.
    w.issue(w.ada, "Before").await;
    let since = w.head().await;
    for (page, slug) in [(&a, "page-a"), (&b, "page-b")] {
        w.ok(
            w.ada,
            "page.save",
            text(page, "0", slug, "Text", "workspace"),
        )
        .await;
    }
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;

    // One end by its name, the other by its id.
    let drawn = w
        .ok(
            w.ada,
            "graph.link",
            edge("wiki:page-a", &at_b, &at_a, "0", false),
        )
        .await;
    let linked = w.head().await;
    all.follow("link").await;
    for reader in 0..4 {
        // Links come from the text alone, so a drawn edge only shows at its target.
        assert_eq!(all.around(reader, &a), (json!([]), json!([])));
        assert_eq!(all.around(reader, &b), (json!([]), json!([at_a])));
    }
    w.ok(
        w.ada,
        "graph.link",
        edge(&at_a, "wiki:page-b", &at_a, s(&drawn["rev"]), true),
    )
    .await;
    all.follow("unlink").await;
    for reader in 0..4 {
        assert_eq!(all.around(reader, &b), (json!([]), json!([])));
    }

    // Each commit keeps saying what it left behind, whatever came later.
    let lists: Vec<_> = told(&w, w.bob, since, &b)
        .await
        .into_iter()
        .map(|(seq, data)| (seq.get(), data["backlinks"].clone()))
        .collect();
    let at = linked.get();
    assert_eq!(
        lists,
        [
            (at - 1, json!([])),
            (at, json!([at_a])),
            (at + 1, json!([]))
        ]
    );
    let ends = told(&w, w.bob, linked, &a).await;
    assert_eq!(ends.len(), 1, "both ends are named");
}

#[tokio::test]
async fn a_written_text_reaches_the_pages_it_names() {
    let w = World::new().await;
    let (a, b, c) = (id(), id(), id());
    let (at_a, at_b, at_c) = (
        format!("page:{a}"),
        format!("page:{b}"),
        format!("page:{c}"),
    );
    let open = |page: &str, rev: &str, slug: &str, markdown: &str| {
        text(page, rev, slug, markdown, "workspace")
    };
    w.ok(w.ada, "page.save", open(&a, "0", "page-a", "Alone"))
        .await;
    w.ok(w.ada, "page.save", open(&b, "0", "page-b", "Alone"))
        .await;
    let mut all = Followers::new(&w, &[w.ada, w.bob]).await;

    w.ok(
        w.ada,
        "page.save",
        open(&a, "1", "page-a", "See [[page-b]]"),
    )
    .await;
    all.follow("add").await;
    assert_eq!(all.around(1, &a).0, json!([at_b]));
    assert_eq!(all.around(1, &b).1, json!([at_a]));
    // A second page leads there. The one that was written last comes first.
    w.ok(
        w.ada,
        "page.save",
        open(&c, "0", "page-c", "See [[page-b]]"),
    )
    .await;
    all.follow("second").await;
    assert_eq!(all.around(1, &b).1, json!([at_c, at_a]));
    w.ok(
        w.ada,
        "page.save",
        open(&a, "2", "page-a", "Still [[page-b]]"),
    )
    .await;
    all.follow("again").await;
    assert_eq!(all.around(1, &b).1, json!([at_a, at_c]));
    w.ok(w.ada, "page.save", open(&a, "3", "page-a", "Alone"))
        .await;
    all.follow("remove").await;
    assert_eq!(all.around(1, &a).0, json!([]));
    assert_eq!(all.around(1, &b).1, json!([at_c]));

    // Taking the removal back is a save like any other.
    let removal = w.last_event(w.ada, "page.save").await;
    w.undo(w.ada, &removal).await.unwrap();
    all.follow("undo the removal").await;
    assert_eq!(all.around(1, &b).1, json!([at_a, at_c]));

    // Without a change to its own lists a page is not sent again.
    let head = w.head().await;
    w.ok(
        w.ada,
        "page.save",
        open(
            &c,
            "1",
            "page-c",
            "See [[page-b]], [[later]] and [[p:page-c]]",
        ),
    )
    .await;
    all.follow("a name that leads nowhere").await;
    assert_eq!(told(&w, w.bob, head, &a).await, []);

    // A new page answers to a name that was already in use, and leaves again.
    let later = id();
    w.ok(
        w.ada,
        "page.save",
        open(&later, "0", "later-draft", "See [[page-a]]"),
    )
    .await;
    all.follow("draft").await;
    let made = w.last_event(w.ada, "page.save").await;
    assert_eq!(all.around(1, &a).1, json!([format!("page:{later}")]));
    let cites = format!("page:{later}");
    w.ok(w.ada, "graph.link", edge(&at_c, &at_a, &cites, "0", false))
        .await;
    all.follow("cite the draft").await;
    assert_eq!(all.around(1, &a).1.as_array().unwrap().len(), 2);
    w.undo(w.ada, &made).await.unwrap();
    all.follow("undo the page").await;
    assert_eq!(all.around(1, &a).1, json!([]));
    w.ok(
        w.ada,
        "page.save",
        open(&id(), "0", "later", "Here at last"),
    )
    .await;
    all.follow("a name comes alive").await;
    assert_eq!(all.around(1, &c).0.as_array().unwrap().len(), 2);

    // Qualified names follow the project, for other pages and for the page itself.
    let project = id();
    let named = |rev: &str, slug: &str| json!({"id":project,"expected":rev,"name":"P","slug":slug,"tier":"firma","health":"unknown","archived":false});
    w.ok(w.ada, "project.save", named("0", "p")).await;
    all.follow("project").await;
    let mut moved = open(&c, "2", "page-c", "See [[p:page-c]] and [[page-b]]");
    moved["project"] = json!(project);
    w.ok(w.ada, "page.save", moved).await;
    w.ok(
        w.ada,
        "page.save",
        open(&a, "5", "page-a", "See [[p:page-c]] and [[project:p]]"),
    )
    .await;
    all.follow("qualified").await;
    assert_eq!(all.around(1, &c), (json!([at_c, at_b]), json!([at_a])));
    w.ok(w.ada, "project.save", named("1", "q")).await;
    all.follow("rename the project").await;
    assert_eq!(all.around(1, &c), (json!([at_b]), json!([])));
    assert_eq!(all.around(1, &a).0, json!([]));
    w.ok(w.ada, "project.save", named("2", "p")).await;
    all.follow("name it back").await;
    assert_eq!(all.around(1, &c), (json!([at_c, at_b]), json!([at_a])));

    // A project that is taken back leaves the texts that name it.
    let short = id();
    let fields = json!({"id":short,"expected":"0","name":"S","slug":"short","tier":"firma","health":"unknown","archived":false});
    w.ok(
        w.ada,
        "page.save",
        open(&b, "1", "page-b", "[[project:short]]"),
    )
    .await;
    w.ok(w.ada, "project.save", fields).await;
    all.follow("a named project").await;
    assert_eq!(all.around(1, &b).0, json!([format!("project:{short}")]));
    let made = w.last_event(w.ada, "project.save").await;
    w.undo(w.ada, &made).await.unwrap();
    all.follow("undo the project").await;
    assert_eq!(all.around(1, &b).0, json!([]));
}

/// Two names can lead to one page, so its place among the links can change while every edge stays.
#[tokio::test]
async fn links_that_only_change_places_reach_their_page() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let (a, b, c, d) = (id(), id(), id(), id());
    let at = |page: &str| format!("page:{page}");
    let (at_b, at_c) = (at(&b), at(&c));
    let project = id();
    let named = |rev: &str, slug: &str| json!({"id":project,"expected":rev,"name":"P","slug":slug,"tier":"firma","health":"unknown","archived":false});
    let save = |page: &str, rev: &str, slug: &str, markdown: &str, inside: bool| {
        let mut page = text(page, rev, slug, markdown, "workspace");
        if inside {
            page["project"] = json!(project);
        }
        page
    };
    w.ok(w.ada, "project.save", named("0", "p")).await;
    for page in [
        save(&b, "0", "b", "Text", true),
        save(&c, "0", "c", "Text", false),
        save(&a, "0", "a", "[[p:b]] [[c]] [[b]]", false),
        // Its links stay the same whatever the project is called.
        save(&d, "0", "d", "[[p:b]] [[b]] [[c]]", false),
    ] {
        w.ok(w.ada, "page.save", page).await;
    }
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    let expect = |all: &Followers<'_>, page: &str, links: [&str; 2], step: &str| {
        for reader in 0..4 {
            assert_eq!(all.around(reader, page).0, json!(links), "{step}");
        }
    };
    expect(&all, &a, [&at_b, &at_c], "before");

    let since = w.head().await;
    w.ok(w.ada, "project.save", named("1", "q")).await;
    all.follow("rename the project").await;
    expect(&all, &a, [&at_c, &at_b], "rename the project");
    let sent = told(&w, w.bob, since, &a).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1["links"], json!([at_c, at_b]));
    assert_eq!(told(&w, w.bob, since, &d).await, []);
    w.undo(w.ada, &w.last_event(w.ada, "project.save").await)
        .await
        .unwrap();
    all.follow("undo the rename").await;
    expect(&all, &a, [&at_b, &at_c], "undo the rename");

    // The page leaves the project and comes back.
    w.ok(w.ada, "page.save", save(&b, "1", "b", "Text", false))
        .await;
    all.follow("leave the project").await;
    expect(&all, &a, [&at_c, &at_b], "leave the project");
    w.ok(w.ada, "page.save", save(&b, "2", "b", "Text", true))
        .await;
    all.follow("join the project").await;
    expect(&all, &a, [&at_b, &at_c], "join the project");

    // It takes another name, and a text uses that one first.
    w.ok(
        w.ada,
        "page.save",
        save(&a, "1", "a", "[[ new_b|B]] [[c]] [[b]]", false),
    )
    .await;
    all.follow("a second name").await;
    expect(&all, &a, [&at_c, &at_b], "a second name");
    w.ok(w.ada, "page.save", save(&b, "3", "new_b", "Text", true))
        .await;
    all.follow("rename the page").await;
    expect(&all, &a, [&at_b, &at_c], "rename the page");

    // The project itself, by both of its names.
    let at_p = format!("project:{project}");
    w.ok(
        w.ada,
        "page.save",
        save(&a, "2", "a", "[[project:q]] [[c]] [[project:p]]", false),
    )
    .await;
    let rev = w.ok(w.ada, "project.list", json!({})).await["items"][0]["rev"].clone();
    all.follow("name the project").await;
    expect(&all, &a, [&at_c, &at_p], "name the project");
    w.ok(w.ada, "project.save", named(s(&rev), "q")).await;
    all.follow("rename the named project").await;
    expect(&all, &a, [&at_p, &at_c], "rename the named project");

    // Bob uses a name in private. Shared, it leads elsewhere for him, and moves for the others.
    let diary = id();
    let own = text(&diary, "0", "x", "Text", "private");
    w.ok(w.bob, "page.save", own).await;
    w.ok(
        w.ada,
        "page.save",
        save(&a, "3", "a", "[[x]] [[c]] [[b]]", false),
    )
    .await;
    all.follow("a private name").await;
    for reader in [0, 1, 3] {
        assert_eq!(all.around(reader, &a).0, json!([at_c, at_b]));
    }
    assert_eq!(all.around(2, &a).0, json!([at(&diary), at_c, at_b]));
    let since = w.head().await;
    w.ok(w.ada, "page.save", save(&b, "4", "x", "Text", true))
        .await;
    all.follow("share the name").await;
    expect(&all, &a, [&at_b, &at_c], "share the name");
    let ada = json!(told(&w, w.ada, since, &a).await).to_string();
    assert!(!ada.contains(&diary));
}

#[tokio::test]
async fn issues_and_comments_reach_the_pages_they_name() {
    let w = World::new().await;
    let (a, b) = (id(), id());
    w.ok(
        w.ada,
        "page.save",
        text(&a, "0", "page-a", "See [[Z-1]]", "workspace"),
    )
    .await;
    w.ok(
        w.ada,
        "page.save",
        text(&b, "0", "page-b", "Text", "workspace"),
    )
    .await;
    let mut all = Followers::new(&w, &[w.ada, w.bob]).await;
    // The first issue takes a number that a page already names.
    let issue = w
        .issue_with(w.ada, json!({"title":"One","body":"See [[page-b]]"}))
        .await;
    let at = format!("issue:{}", s(&issue["id"]));
    all.follow("issue").await;
    assert_eq!(all.around(1, &a).0, json!([at]));
    assert_eq!(all.around(1, &b).1, json!([at]));
    let patch = json!({"id":issue["id"],"expected":"1","patch":{"body":"See [[page-a]]"}});
    w.ok(w.ada, "issue.update", patch).await;
    all.follow("update").await;
    assert_eq!(all.around(1, &a).1, json!([at]));
    assert_eq!(all.around(1, &b).1, json!([]));
    w.undo(w.ada, &w.last_event(w.ada, "issue.update").await)
        .await
        .unwrap();
    all.follow("undo").await;
    assert_eq!(all.around(1, &b).1, json!([at]));
    let said = json!({"id":id(),"issue":issue["id"],"body":"Also [[page-b]]"});
    let said = w.ok(w.ada, "issue.comment", said).await;
    all.follow("comment").await;
    let comment = format!("comment:{}", s(&said["id"]));
    assert_eq!(all.around(1, &b).1, json!([comment, at]));
    // The issue is newer now, so the order turns although no edge came or went.
    let step = json!({"id":issue["id"],"expected":"3","status":"todo"});
    w.ok(w.ada, "issue.transition", step).await;
    all.follow("transition").await;
    assert_eq!(all.around(1, &b).1, json!([at, comment]));

    // What is withdrawn takes its edges along, also the one that only cites it.
    let two = w
        .issue_with(
            w.ada,
            json!({"title":"Two","body":"See [[Z-1]] and [[page-a]]"}),
        )
        .await;
    all.follow("a text between issues").await;
    let cites = format!("issue:{}", s(&two["id"]));
    let made = w.last_event(w.ada, "issue.create").await;
    w.ok(
        w.ada,
        "graph.link",
        edge(&at, &format!("page:{a}"), &cites, "0", false),
    )
    .await;
    all.follow("a citation").await;
    w.undo(w.ada, &made).await.unwrap();
    all.follow("undo the issue").await;
    let said = w.last_event(w.ada, "issue.comment").await;
    w.undo(w.ada, &said).await.unwrap();
    all.follow("undo the comment").await;
}

#[tokio::test]
async fn an_approved_page_reaches_the_pages_it_names() {
    let w = World::new().await;
    let (a, b) = (id(), id());
    w.ok(
        w.ada,
        "page.save",
        text(&b, "0", "page-b", "Text", "workspace"),
    )
    .await;
    let mut all = Followers::new(&w, &[w.ada, w.bob]).await;
    let mut draft = text(&a, "0", "page-a", "See [[page-b]]", "workspace");
    draft["evidence"] = json!({"note":"Read","source_ref":format!("page:{b}")});
    let draft = w.ok(w.ada_agent, "page.save", draft).await["value"].clone();
    all.follow("proposal").await;
    assert_eq!(all.around(1, &b).1, json!([]));
    let approve = json!({"id":draft["id"],"expected":"1","decision":"approve"});
    w.ok(w.ada, "proposal.resolve", approve).await;
    all.follow("approval").await;
    assert_eq!(all.around(1, &b).1, json!([format!("page:{a}")]));
}

#[tokio::test]
async fn private_edges_tell_nobody_else() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let (diary, a, b) = (id(), id(), id());
    let (at_diary, at_a, at_b) = (
        format!("page:{diary}"),
        format!("page:{a}"),
        format!("page:{b}"),
    );
    for (page, slug, scope) in [
        (&diary, "diary", "private"),
        (&a, "page-a", "workspace"),
        (&b, "page-b", "workspace"),
    ] {
        w.ok(w.ada, "page.save", text(page, "0", slug, "Text", scope))
            .await;
    }
    let issue = w.issue_with(w.ada, json!({"title":"Hidden","scope":"private"}));
    let issue = issue.await;
    // Ada and her trusted agent read the private page. Bob and his agent do not.
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    let since = w.head().await;
    let list = |all: &Followers<'_>, reader: usize| all.around(reader, &b).1;

    let drawn = w
        .ok(
            w.ada,
            "graph.link",
            edge(&at_diary, &at_b, &at_diary, "0", false),
        )
        .await;
    all.follow("private link").await;
    w.ok(
        w.ada,
        "page.save",
        text(&diary, "1", "diary", "See [[page-b]]", "private"),
    )
    .await;
    all.follow("private text").await;
    let said = json!({"id":id(),"issue":issue["id"],"body":"See [[page-b]]"});
    let said = w.ok(w.ada, "issue.comment", said).await;
    all.follow("private comment").await;
    let comment = format!("comment:{}", s(&said["id"]));
    for reader in [0, 1] {
        assert_eq!(list(&all, reader), json!([comment, at_diary]));
    }
    for reader in [2, 3] {
        assert_eq!(list(&all, reader), json!([]));
    }
    w.ok(
        w.ada,
        "graph.link",
        edge(&at_diary, &at_b, &at_diary, s(&drawn["rev"]), true),
    )
    .await;
    all.follow("private unlink").await;
    w.ok(
        w.ada,
        "page.save",
        text(&diary, "2", "diary", "Text", "private"),
    )
    .await;
    all.follow("private text without").await;
    assert_eq!(list(&all, 0), json!([comment]));

    // Not even that something happened around the shared page.
    let frames = async |who: Principal| {
        let epoch = snapshot(&w, who, 500).await.epoch;
        let page = sync::sync_page(&w.core.pool, who, since, Some(epoch), None, None).await;
        page.unwrap().frames.unwrap()
    };
    assert_eq!(frames(w.ada).await.len(), 5);
    for who in [w.bob, w.bob_agent] {
        assert_eq!(json!(frames(who).await), json!([]));
        let brief = w.ok(who, "prime", json!({"since":since})).await;
        assert_eq!(brief["changes"], json!([]));
    }

    // In one commit with a shared edge the page is there for everybody, with what each may read.
    let keys = [id(), id(), id()];
    w.batch(
        w.ada,
        &keys[0],
        &[
            (
                "graph.link",
                &keys[1],
                edge(&at_diary, &at_b, &at_diary, "0", false),
            ),
            (
                "graph.link",
                &keys[2],
                edge(&at_a, &at_b, &at_a, "0", false),
            ),
        ],
    )
    .await
    .unwrap();
    all.follow("both at once").await;
    assert_eq!(list(&all, 0).as_array().unwrap().len(), 3);
    assert_eq!(list(&all, 2), json!([at_a]));
    let bob = json!(frames(w.bob).await).to_string();
    assert!(bob.contains(&b) && !bob.contains(&diary), "{bob}");

    // Published, the page leads there for everybody. Withdrawn, for its owner alone again.
    for (rev, scope, seen) in [("3", "workspace", true), ("4", "private", false)] {
        w.ok(
            w.ada,
            "page.save",
            text(&diary, rev, "diary", "See [[page-b]]", scope),
        )
        .await;
        all.follow(scope).await;
        assert_eq!(list(&all, 2).to_string().contains(&diary), seen);
        let told = told(&w, w.bob, since, &b).await;
        assert_eq!(json!(told).to_string().contains(&diary), seen);
        w.issue(w.ada, scope).await;
        all.follow("after the reload").await;
    }
}

#[tokio::test]
async fn a_private_edge_leaves_as_quietly_as_it_came() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Shared").await;
    let page = id();
    w.page(w.ada, &page, "0", "Diary", "private").await;
    let link = |rev: &str, remove: bool| {
        json!({"from":format!("page:{page}"),"to":format!("issue:{}", s(&issue["id"])),"predicate":"explains",
        "source_ref":format!("page:{page}"),"expected":rev,"remove":remove})
    };
    let key = id();
    let edge = w
        .again(w.ada, "graph.link", &key, &link("0", false))
        .await
        .unwrap();
    let place = (
        "memory_edge".to_owned(),
        s(&edge["id"]).parse::<Id>().unwrap(),
    );
    // Published ends do not publish the relation that was drawn between them in private.
    w.page(w.ada, &page, "1", "Diary", "workspace").await;
    let (ada, bob) = (
        snapshot(&w, w.ada, 100).await,
        snapshot(&w, w.bob, 100).await,
    );
    assert!(ada.rows.contains_key(&place) && !bob.rows.contains_key(&place));
    let since = w.head().await;
    w.ok(w.ada, "graph.link", link(s(&edge["rev"]), true)).await;
    for (who, told) in [(w.ada, true), (w.bob, false)] {
        let page = sync::sync_page(&w.core.pool, who, since, Some(ada.epoch), None, None)
            .await
            .unwrap();
        assert_eq!(json!(page).to_string().contains(s(&edge["id"])), told);
    }
    let events = w.ok(w.bob, "event.list", json!({"limit":100})).await;
    assert!(!events.to_string().contains(s(&edge["id"])));
}

#[tokio::test]
async fn one_workspace_is_swept_with_the_ordinary_role() {
    let w = World::new().await;
    let made = w
        .handoff(
            w.ada_agent,
            json!({"target":w.bob.actor,"form":"credential"}),
        )
        .await;
    w.ok(
        w.bob,
        "request.claim",
        json!({"id":made["id"],"expected":"1"}),
    )
    .await;
    let evidence = json!({"note":"Made","source_ref":format!("actor:{}", w.bob.actor)});
    let state = w.request(w.bob, &made).await;
    let deliver = json!({"id":made["id"],"expected":state["rev"],"evidence":evidence,"result":{"type":"credential","value":"hunter2"}});
    w.ok(w.bob, "request.deliver", deliver).await;
    let kept =
        "SELECT count(*) FROM one_use_secrets WHERE workspace_id=$1 AND wrapped_dek IS NOT NULL";
    assert_eq!(w.count(kept).await, 1);
    let idle = sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
    assert_eq!((idle.workspaces, idle.credentials), (1, 0));
    w.sql("UPDATE one_use_secrets SET expires_at=now()-interval '1 second' WHERE workspace_id=$1")
        .await;
    let report = sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
    assert_eq!((report.credentials, w.count(kept).await), (1, 0));
    assert_eq!(
        sweep::sweep_workspace(&w.core, Id::new_v4()).await,
        Err(NotFound)
    );
}

// ---- Sweep ----

/// A database of its own, because the sweep covers every workspace it finds.
#[tokio::test]
async fn deadlines_are_swept() {
    let name = format!("zack_test_{}", Id::new_v4().simple());
    let server = PgPool::connect(&url()).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&server)
        .await
        .unwrap();
    let (base, _) = url()
        .rsplit_once('/')
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .unwrap();
    let result = tokio::spawn(sweeps(format!("{base}/{name}"))).await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&server)
        .await
        .unwrap();
    result.unwrap();
}
async fn sweeps(url: String) {
    let admin = PgPool::connect(&url).await.unwrap();
    zack_core::run_migrations(&admin, &migrations())
        .await
        .unwrap();
    let w = World::on(admin.clone(), &url).await;
    // Finding due workspaces needs a login that sees all of them.
    let core = Core::new(admin, Some(VaultRoot::new(1, ROOT)));
    assert_eq!(
        sweep::run_sweep_once(&core).await.unwrap(),
        sweep::SweepReport::default()
    );

    assert_eq!(
        sweep::run_sweep_once(&w.core).await,
        Err(Unavailable),
        "a filtered login sees no workspaces"
    );

    let source = w.issue(w.ada, "Source").await;
    let backlog = w.issue(w.ada, "Later").await;
    w.ok(
        w.ada,
        "issue.transition",
        json!({"id":backlog["id"],"expected":"1","status":"backlog"}),
    )
    .await;
    let draft = json!({"id":id(),"fields":{"title":"Draft"},"mode":"draft","evidence":proof(s(&source["id"]))});
    let draft = w.ok(w.ada_agent, "issue.create", draft).await["value"].clone();
    let ask = |fallback: Option<&str>| {
        let mut v = json!({"id":id(),"to":w.ada.actor,"question":"?","options":["a","b"],"recommended":"a","deadline":soon(30)});
        if let Some(f) = fallback {
            v["fallback"] = f.into();
        }
        v
    };
    let with = w.ok(w.ada_agent, "request.ask", ask(Some("b"))).await;
    let without = w.ok(w.ada_agent, "request.ask", ask(None)).await;
    let slug = w.collection(&[w.ada_agent, w.bob]).await;
    let keyed = json!({"target":w.ada_agent.actor,"key_batch":{"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"minutes":30}});
    let handoff = w.handoff(w.bob, keyed).await;
    w.ok(
        w.ada_agent,
        "request.claim",
        json!({"id":handoff["id"],"expected":"1"}),
    )
    .await;
    w.ok(
        w.ada,
        "request.answer",
        json!({"id":handoff["id"],"expected":"2","reply":{"type":"release_with_key"}}),
    )
    .await;
    assert_eq!(
        sweep::run_sweep_once(&core).await.unwrap(),
        sweep::SweepReport::default(),
        "nothing is due"
    );

    let since = w.head().await;
    for sql in [
        "UPDATE proposals SET expires_at=now()-interval '1 second' WHERE workspace_id=$1",
        "UPDATE issues SET expires_at=now()-interval '1 second' WHERE workspace_id=$1 AND status='backlog'",
        "UPDATE requests SET deadline=now()-interval '1 second' WHERE workspace_id=$1 AND kind<>'key'",
        "UPDATE key_leases SET expires_at=now()-interval '1 second' WHERE workspace_id=$1",
    ] {
        w.sql(sql).await;
    }
    let mut hints = core.subscribe_hints();
    let report = sweep::run_sweep_once(&core).await.unwrap();
    assert_eq!((report.workspaces, report.failed), (1, 0));
    assert_eq!(
        (
            report.proposals,
            report.backlog,
            report.requests,
            report.leases
        ),
        (1, 1, 3, 1),
        "{report:?}"
    );
    assert_eq!(hints.recv().await.unwrap().through, w.head().await);
    assert_eq!(
        sweep::run_sweep_once(&core).await.unwrap(),
        sweep::SweepReport::default()
    );

    assert_eq!(w.request(w.ada_agent, &with).await["outcome"]["text"], "b");
    assert_eq!(w.request(w.ada_agent, &with).await["state"], "fallback");
    assert_eq!(w.request(w.ada_agent, &without).await["state"], "expired");
    assert_eq!(w.request(w.bob, &handoff).await["state"], "expired");
    let approve = json!({"id":draft["id"],"expected":"2","decision":"approve"});
    assert_eq!(
        w.err(w.ada, "proposal.resolve", approve).await,
        InvalidTransition
    );
    let told = w
        .wait(w.ada_agent, json!({"since":since,"seconds":0,"limit":100}))
        .await;
    assert!(told["items"].as_array().unwrap().len() >= 4, "{told}");

    assert_eq!(w.get(w.ada, "Z-2").await["status"], "canceled");
    let event = w.last_event(w.ada, "sweep.backlog").await;
    w.undo(w.ada, &event).await.unwrap();
    let back = w.get(w.ada, "Z-2").await;
    assert_eq!(back["status"], "backlog");
}

// ---- Contacts ----

/// A project and one shared contact in it.
async fn customer(w: &World, who: Principal) -> (String, Value) {
    let project = id();
    w.ok(who, "project.save", json!({"id":project,"expected":"0","name":"P","slug":format!("p-{project}"),"tier":"firma","health":"unknown","archived":false})).await;
    let anna = contact(
        &project,
        "Anna Berg",
        json!({"company":"Example GmbH","email":"anna@example.com"}),
    );
    let anna = w.ok(who, "contact.save", anna).await;
    (project, anna)
}
fn contact(project: &str, name: &str, extra: Value) -> Value {
    let mut input = json!({"id":id(),"expected":"0","project":project,"name":name,"stage":"lead","scope":"workspace","archived":false});
    for (k, v) in extra.as_object().unwrap() {
        input[k] = v.clone();
    }
    input
}
/// The save that turns one state of a contact into another.
fn changed(contact: &Value, extra: Value) -> Value {
    let mut input = contact.clone();
    let fields = input.as_object_mut().unwrap();
    fields.remove("creator");
    let rev = fields.remove("rev").unwrap();
    fields.insert("expected".into(), rev);
    for (k, v) in extra.as_object().unwrap() {
        input[k] = v.clone();
    }
    input
}
fn noted(contact: &Value, text: &str, extra: Value) -> Value {
    let mut input = json!({"id":id(),"expected":"0","contact":contact["id"],"kind":"note","text":text,"archived":false});
    for (k, v) in extra.as_object().unwrap() {
        input[k] = v.clone();
    }
    input
}

#[tokio::test]
async fn contacts_keep_who_what_and_next() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.ada).await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    assert_eq!(
        (&anna["rev"], &anna["stage"]),
        (&json!("1"), &json!("lead"))
    );

    // The next step is an ordinary issue with a date.
    let offer = w
        .issue_with(
            w.bob,
            json!({"title":"Send the offer","project":project,"due_on":"2027-01-08"}),
        )
        .await;
    let step = changed(
        &anna,
        json!({"stage":"offer","next":offer["id"],"owner":w.bob.actor,"phone":"  "}),
    );
    let anna = w.ok(w.bob, "contact.save", step.clone()).await;
    all.follow("a next step").await;
    assert_eq!(anna["next"], offer["id"]);
    assert_eq!(anna["phone"], Value::Null, "an empty field is no field");
    assert_eq!(w.err(w.ada, "contact.save", step).await, StaleRevision);

    // An agent files the meeting, an older note follows, the timeline is newest first.
    let call = noted(
        &anna,
        "They want invoices, see [[Z-1]]",
        json!({"kind":"meeting","at":"2026-12-20T10:00:00Z","attendees":["Anna Berg"," Ada "]}),
    );
    let call = w.ok(w.ada_agent, "note.save", call).await;
    assert_eq!(call["attendees"], json!(["Anna Berg", "Ada"]));
    let old = noted(&anna, "Met at a fair", json!({"at":"2026-11-02T10:00:00Z"}));
    let old = w.ok(w.bob, "note.save", old).await;
    all.follow("notes").await;
    let listed = w
        .ok(w.ada, "contact.list", json!({"project":project}))
        .await;
    assert_eq!(listed["total_count"], 1);
    let detail = &listed["items"][0];
    assert_eq!(
        (
            &detail["notes"]["items"][0],
            &detail["notes"]["total_count"]
        ),
        (&call, &json!(2))
    );
    assert_eq!(
        detail["notes"]["items"].as_array().unwrap().len(),
        1,
        "a list shows the last word"
    );
    let page = w
        .ok(w.ada, "contact.list", json!({"id":anna["id"],"limit":1}))
        .await;
    assert_eq!(page["items"][0]["notes"]["items"], json!([call]));
    let rest = w
        .ok(
            w.ada,
            "contact.list",
            json!({"id":anna["id"],"limit":1,"cursor":page["cursor"]}),
        )
        .await;
    assert_eq!(rest["items"][0]["notes"]["items"], json!([old]));
    assert_eq!(rest["cursor"], Value::Null);

    // Search finds a contact by what was said, and the graph knows what it mentions.
    let found = w.ok(w.ada, "search", json!({"query":"invoices"})).await;
    assert!(found.to_string().contains(s(&anna["id"])), "{found}");
    let around = json!({"ref":format!("contact:{}", s(&anna["id"])),"direction":"out"});
    let shown = w.ok(w.ada, "graph.get", around).await.to_string();
    assert!(shown.contains(s(&offer["id"])), "{shown}");

    // Corrections: whoever wrote it, and people for their agents.
    let mut fix = changed(&call, json!({"text":"They want e-invoices"}));
    fix.as_object_mut().unwrap().remove("author");
    fix.as_object_mut().unwrap().remove("at");
    for other in [w.bob, w.bob_agent] {
        assert_eq!(w.err(other, "note.save", fix.clone()).await, Forbidden);
    }
    let fixed = w.ok(w.ada, "note.save", fix).await;
    assert_eq!(
        (&fixed["at"], &fixed["author"]),
        (&call["at"], &call["author"])
    );
    all.follow("a correction").await;

    // Undo brings back the words, and takes a new note away again.
    w.undo(w.ada, &w.last_event(w.ada, "note.save").await)
        .await
        .unwrap();
    all.follow("an undone correction").await;
    let page = w.ok(w.ada, "contact.list", json!({"id":anna["id"]})).await;
    assert_eq!(page["items"][0]["notes"]["items"][0]["text"], call["text"]);
    let slip = w
        .ok(w.ada, "note.save", noted(&anna, "Wrong window", json!({})))
        .await;
    w.undo(w.ada, &w.last_event(w.ada, "note.save").await)
        .await
        .unwrap();
    all.follow("an undone note").await;
    let page = w.ok(w.ada, "contact.list", json!({"id":anna["id"]})).await;
    assert!(!page.to_string().contains(s(&slip["id"])));
    let found = w.ok(w.ada, "search", json!({"query":"Wrong window"})).await;
    assert!(!found.to_string().contains(s(&anna["id"])), "{found}");

    // Archived contacts leave the list but not the project.
    let gone = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"archived":true})),
        )
        .await;
    all.follow("archived").await;
    let none = w
        .ok(w.ada, "contact.list", json!({"project":project}))
        .await;
    assert_eq!(none["total_count"], 0);
    let kept = w
        .ok(
            w.ada,
            "contact.list",
            json!({"project":project,"archived":true}),
        )
        .await;
    assert_eq!(kept["items"][0]["contact"], gone);
    w.undo(w.ada, &w.last_event(w.ada, "contact.save").await)
        .await
        .unwrap();
    all.follow("back again").await;
    let back = w
        .ok(
            w.ada,
            "contact.list",
            json!({"project":project,"stage":"offer"}),
        )
        .await;
    assert_eq!(back["items"][0]["contact"]["owner"], json!(w.bob.actor));
}

#[tokio::test]
async fn contact_lists_page_and_refuse_what_does_not_fit() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.ada).await;
    for name in ["bert", "Carla", "Dora", "anna berg"] {
        w.ok(w.ada, "contact.save", contact(&project, name, json!({})))
            .await;
    }
    let (mut names, mut cursor) = (vec![], Value::Null);
    loop {
        let mut input = json!({"project":project,"limit":2});
        if !cursor.is_null() {
            input["cursor"] = cursor;
        }
        let page = w.ok(w.bob, "contact.list", input).await;
        assert_eq!(page["total_count"], 5);
        names.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| s(&i["contact"]["name"]).to_lowercase()),
        );
        cursor = page["cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(names, ["anna berg", "anna berg", "bert", "carla", "dora"]);

    let refused = async |input: Value| w.err(w.ada, "contact.save", input).await;
    assert_eq!(
        refused(contact(&id(), "Nowhere", json!({}))).await,
        NotFound
    );
    assert_eq!(
        refused(contact(&project, "X", json!({"owner":id()}))).await,
        InvalidInput
    );
    assert_eq!(
        refused(contact(&project, "X", json!({"next":id()}))).await,
        InvalidInput
    );
    assert_eq!(
        refused(contact(&project, "  ", json!({}))).await,
        InvalidInput
    );
    assert_eq!(
        w.err(w.ada, "note.save", noted(&anna, " ", json!({})))
            .await,
        InvalidInput
    );
    let ghost = json!({"id":id()});
    assert_eq!(
        w.err(w.ada, "note.save", noted(&ghost, "x", json!({})))
            .await,
        NotFound
    );
}

#[tokio::test]
async fn a_private_contact_stays_with_its_owner() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let (project, _) = customer(&w, w.ada).await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    let secret = w
        .issue_with(
            w.ada,
            json!({"title":"Quiet step","scope":"private","project":project}),
        )
        .await;
    let shared = contact(&project, "Loud", json!({"next":secret["id"]}));
    assert_eq!(
        w.err(w.ada, "contact.save", shared).await,
        InvalidInput,
        "nobody else may learn of the issue"
    );
    let quiet = contact(
        &project,
        "Zebediah",
        json!({"scope":"private","next":secret["id"]}),
    );
    let quiet = w.ok(w.ada, "contact.save", quiet).await;
    all.follow("a private contact").await;
    let word = w
        .ok(
            w.ada_agent,
            "note.save",
            noted(&quiet, "Zanzibar deal", json!({})),
        )
        .await;
    all.follow("a private note").await;

    for who in [w.bob, w.bob_agent] {
        let page = w.ok(who, "contact.list", json!({"project":project})).await;
        assert_eq!(page["total_count"], 1);
        assert_eq!(
            w.ok(who, "contact.list", json!({"id":quiet["id"]})).await["total_count"],
            0
        );
        for (op, input) in [
            ("search", json!({"query":"Zanzibar"})),
            ("event.list", json!({"limit":100})),
        ] {
            let shown = w.ok(who, op, input).await.to_string();
            assert!(
                !shown.contains(s(&quiet["id"])) && !shown.contains(s(&word["id"])),
                "{op}: {shown}"
            );
        }
        assert_eq!(
            w.err(who, "contact.save", changed(&quiet, json!({"name":"Mine"})))
                .await,
            NotFound
        );
        assert_eq!(
            w.err(who, "note.save", noted(&quiet, "x", json!({}))).await,
            NotFound
        );
    }
    assert!(
        w.ok(w.ada, "search", json!({"query":"Zanzibar"}))
            .await
            .to_string()
            .contains(s(&quiet["id"]))
    );

    // Published it reaches everybody, but not with a private next step.
    let open = changed(&quiet, json!({"scope":"workspace"}));
    assert_eq!(
        w.err(w.ada, "contact.save", open.clone()).await,
        InvalidInput
    );
    let mut open = open;
    open["next"] = Value::Null;
    let open = w.ok(w.ada, "contact.save", open).await;
    all.follow("published").await;
    assert_eq!(
        w.ok(w.bob, "contact.list", json!({"id":quiet["id"]})).await["total_count"],
        1
    );
    // Others may edit it now, but not take it away.
    assert_eq!(
        w.err(
            w.bob,
            "contact.save",
            changed(&open, json!({"scope":"private"}))
        )
        .await,
        Forbidden
    );
    w.ok(
        w.bob,
        "contact.save",
        changed(&open, json!({"stage":"won"})),
    )
    .await;
    all.follow("edited by a colleague").await;
}

#[tokio::test]
async fn a_save_changes_only_what_it_names() {
    let w = World::new().await;
    let (project, _) = customer(&w, w.ada).await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    // A new contact needs a place and a name. The rest has a plain start.
    for lacks in [
        json!({"id":id(),"expected":"0","name":"Anna"}),
        json!({"id":id(),"expected":"0","project":project}),
    ] {
        assert_eq!(w.err(w.ada, "contact.save", lacks).await, InvalidInput);
    }
    let anna = json!({"id":id(),"expected":"0","project":project,"name":"Anna",
        "company":null,"email":"anna@example.com","phone":"+49 30 123456","owner":w.ada.actor});
    let anna = w.ok(w.ada, "contact.save", anna).await;
    assert_eq!(
        (&anna["stage"], &anna["scope"], &anna["archived"]),
        (&json!("lead"), &json!("workspace"), &json!(false))
    );
    assert!(anna.get("company").is_none());

    // The agent knows a stage and nothing else.
    let stage = json!({"id":anna["id"],"expected":"1","stage":"offer"});
    let after = w.ok(w.ada_agent, "contact.save", stage).await;
    let mut want = anna.clone();
    (want["stage"], want["rev"]) = (json!("offer"), json!("2"));
    assert_eq!(after, want);
    all.follow("only a stage").await;

    let cleared = json!({"id":anna["id"],"expected":"2","phone":null,"owner":null});
    let after = w.ok(w.ada, "contact.save", cleared).await;
    assert!(after.get("phone").is_none() && after.get("owner").is_none());
    assert_eq!(after["email"], "anna@example.com");
    // What every contact has cannot be cleared.
    for field in ["name", "project", "stage", "scope", "archived"] {
        let input = json!({"id":anna["id"],"expected":"3",(field):null});
        assert_eq!(w.err(w.ada, "contact.save", input).await, InvalidInput);
    }

    // Undo brings back what was cleared, and clears what was filled in.
    let undo = async |n: i64| {
        let event = w.last_event(w.ada, "contact.save").await;
        w.undo(w.ada, &event).await.unwrap();
        let now = w.ok(w.ada, "contact.list", json!({"id":anna["id"]})).await;
        let now = now["items"][0]["contact"].clone();
        assert_eq!(now["rev"], json!(n.to_string()));
        now
    };
    let back = undo(4).await;
    assert_eq!(
        (&back["phone"], &back["owner"]),
        (&anna["phone"], &anna["owner"])
    );
    let filled = json!({"id":anna["id"],"expected":"4","company":"Example GmbH"});
    w.ok(w.ada, "contact.save", filled).await;
    let back = undo(6).await;
    assert!(back.get("company").is_none());
    assert_eq!(back["phone"], anna["phone"]);

    // Notes follow the same rule.
    for lacks in [
        json!({"id":id(),"expected":"0","text":"Hello"}),
        json!({"id":id(),"expected":"0","contact":anna["id"]}),
    ] {
        assert_eq!(w.err(w.ada, "note.save", lacks).await, InvalidInput);
    }
    let note = json!({"id":id(),"expected":"0","contact":anna["id"],"text":"Two shops",
        "kind":"meeting","attendees":["Anna"]});
    let note = w.ok(w.ada, "note.save", note).await;
    let words = json!({"id":note["id"],"expected":"1","text":"Three shops"});
    let after = w.ok(w.ada_agent, "note.save", words).await;
    let mut want = note.clone();
    (want["text"], want["rev"]) = (json!("Three shops"), json!("2"));
    assert_eq!(after, want);
    let nobody = json!({"id":note["id"],"expected":"2","attendees":null});
    let after = w.ok(w.ada, "note.save", nobody).await;
    assert_eq!(
        (&after["attendees"], &after["text"]),
        (&json!([]), &json!("Three shops"))
    );
    all.follow("notes").await;
}

/// The save that turns one state of a note into another.
fn rewritten(note: &Value, extra: Value) -> Value {
    let mut input = changed(note, extra);
    input.as_object_mut().unwrap().remove("author");
    input
}
/// Everything a reader gets that could repeat what somebody else keeps private.
async fn reads(w: &World, who: Principal, page: &str, words: &[&str]) -> String {
    let mut all = json!(
        snapshot(w, who, 500)
            .await
            .rows
            .values()
            .collect::<Vec<_>>()
    )
    .to_string();
    let mut asked = vec![
        ("contact.list", json!({"limit":100})),
        ("contact.list", json!({"limit":100,"archived":true})),
        ("event.list", json!({"limit":100})),
        ("fact.list", json!({"page":page,"history":true})),
        ("page.get", json!({"ref":format!("page:{page}")})),
        ("page.history", json!({"page":page})),
        (
            "graph.get",
            json!({"ref":format!("page:{page}"),"direction":"both"}),
        ),
        ("prime", json!({"since":"1"})),
    ];
    asked.extend(words.iter().map(|word| ("search", json!({"query":word}))));
    for (op, input) in asked {
        all.push_str(&w.ok(who, op, input).await.to_string());
    }
    all
}

#[tokio::test]
async fn what_rests_on_a_contact_hides_with_it() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let (_, anna) = customer(&w, w.ada).await;
    let said = w
        .ok(
            w.ada,
            "note.save",
            noted(&anna, "Quagmire budget", json!({})),
        )
        .await;
    let at_anna = format!("contact:{}", s(&anna["id"]));
    let page = id();
    let mut prices = text(&page, "0", "prices", "Text", "workspace");
    prices["evidence"] = json!({"source_ref":at_anna,"note":"Zirconium","quote":"Quagmire budget"});
    w.ok(w.ada, "page.save", prices).await;
    let fact = async |source: &str, words: &str| {
        let fact = json!({"id":id(),"page":page,"kind":"fact","text":words,"source_ref":source,"valid_from":"2026-12-01T00:00:00Z"});
        s(&w.ok(w.ada, "fact.record", fact).await["id"]).to_owned()
    };
    // One fact cites the contact, the next one only cites that fact.
    let first = fact(&at_anna, "Obsidian pays yearly").await;
    let second = fact(&format!("fact:{first}"), "Vermilion therefore too").await;
    w.ok(
        w.ada,
        "graph.link",
        edge(&at_anna, &format!("page:{page}"), &at_anna, "0", false),
    )
    .await;
    // Notes cannot be cited by a fact today. An import or a later version may still bring one.
    let third = fact(&at_anna, "Celadon was imported").await;
    let on_note = format!("contact_note:{}", s(&said["id"]));
    sqlx::query("UPDATE memory_facts SET source_ref=$2 WHERE id=$1")
        .bind(third.parse::<Id>().unwrap())
        .bind(&on_note)
        .execute(&w.admin)
        .await
        .unwrap();
    let words = ["Obsidian", "Vermilion", "Celadon", "Zirconium", "Quagmire"];
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    for who in [w.ada, w.bob, w.bob_agent] {
        let shown = reads(&w, who, &page, &words).await;
        for word in words {
            assert!(shown.contains(word), "{word} is shared for now");
        }
    }

    let quiet = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"scope":"private"})),
        )
        .await;
    all.follow("private").await;
    for who in [w.bob, w.bob_agent] {
        let shown = reads(&w, who, &page, &words).await;
        let named = [s(&anna["id"]), s(&said["id"]), &first, &second, &third];
        for word in words.into_iter().chain(named) {
            // The search repeats nothing of the question, so any hit is one too many.
            assert!(!shown.contains(word), "{word} in {shown}");
        }
    }
    for who in [w.ada, w.ada_agent] {
        let shown = reads(&w, who, &page, &words).await;
        for word in words {
            assert!(shown.contains(word), "{word}");
        }
    }

    // Shared again, everything is back.
    w.ok(
        w.ada,
        "contact.save",
        changed(&quiet, json!({"scope":"workspace"})),
    )
    .await;
    all.follow("shared again").await;
    let shown = reads(&w, w.bob, &page, &words).await;
    for word in words {
        assert!(shown.contains(word), "{word}");
    }
}

#[tokio::test]
async fn a_note_removed_before_sharing_reaches_nobody() {
    let w = World::new().await;
    let page = id();
    w.ok(
        w.ada,
        "page.save",
        text(&page, "0", "any", "Text", "workspace"),
    )
    .await;
    let (project, _) = customer(&w, w.ada).await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    let quiet = contact(&project, "Zebediah", json!({"scope":"private"}));
    let quiet = w.ok(w.ada, "contact.save", quiet).await;
    let kept = noted(&quiet, "Kept words", json!({}));
    w.ok(w.ada, "note.save", kept).await;
    let gone = w
        .ok(
            w.ada,
            "note.save",
            noted(&quiet, "Quagmire about the salary", json!({})),
        )
        .await;
    all.follow("a private note").await;
    let gone = w
        .ok(
            w.ada,
            "note.save",
            rewritten(&gone, json!({"archived":true})),
        )
        .await;
    all.follow("removed").await;
    w.ok(
        w.ada,
        "contact.save",
        changed(&quiet, json!({"scope":"workspace"})),
    )
    .await;
    all.follow("shared").await;
    for who in [w.bob, w.bob_agent] {
        let shown = reads(&w, who, &page, &["Quagmire"]).await;
        assert!(shown.contains("Kept words"));
        assert!(!shown.contains("Quagmire") && !shown.contains(s(&gone["id"])));
        // Nobody can find out what it said by quoting it either.
        let proof = json!({"source_ref":format!("contact_note:{}", s(&gone["id"])),"note":"n","quote":"salary"});
        let guess = json!({"id":id(),"mode":"commit","fields":{"title":"T"},"evidence":proof});
        if let Ok(taken) = w.call(who, "issue.create", guess).await {
            assert!(!taken.to_string().contains("salary"), "{taken}");
        }
    }
    // Its words cannot change while it is gone, or the history would tell others the old ones.
    let edited = rewritten(&gone, json!({"text":"Something else"}));
    assert_eq!(w.err(w.ada, "note.save", edited).await, InvalidTransition);
    all.follow("still gone").await;
    // The author can bring it back as it was.
    w.ok(
        w.ada,
        "note.save",
        rewritten(&gone, json!({"archived":false})),
    )
    .await;
    all.follow("back").await;
    let shown = reads(&w, w.bob, &page, &[]).await;
    assert!(shown.contains("Quagmire about the salary"));
}

#[tokio::test]
async fn a_next_step_that_became_private_stays_unnamed() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let page = id();
    w.ok(
        w.ada,
        "page.save",
        text(&page, "0", "any", "Text", "workspace"),
    )
    .await;
    let (project, anna) = customer(&w, w.ada).await;
    let step = json!({"title":"Send the offer","project":project});
    let step = w.issue_with(w.ada, step).await;
    let anna = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"next":step["id"]})),
        )
        .await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    assert!(reads(&w, w.bob, &page, &[]).await.contains(s(&step["id"])));
    let hide = json!({"id":step["id"],"expected":step["rev"],"patch":{"scope":"private"}});
    w.ok(w.ada, "issue.update", hide).await;
    all.follow("a hidden step").await;
    let next = async |who| {
        let page = w.ok(who, "contact.list", json!({"id":anna["id"]})).await;
        page["items"][0]["contact"]["next"].clone()
    };
    for who in [w.bob, w.bob_agent] {
        let shown = reads(&w, who, &page, &["offer"]).await;
        assert!(!shown.contains(s(&step["id"])), "{shown}");
        assert_eq!(next(who).await, Value::Null);
    }
    for who in [w.ada, w.ada_agent] {
        assert_eq!(next(who).await, step["id"]);
    }

    // Others keep working on the contact. They read no step, and even null does not clear it.
    let edit = changed(&anna, json!({"stage":"talking","next":null}));
    let edited = w.ok(w.bob, "contact.save", edit).await;
    assert_eq!(edited["next"], Value::Null);
    all.follow("edited by somebody who cannot see the step")
        .await;
    assert_eq!(next(w.ada).await, step["id"]);
    let shown = reads(&w, w.bob, &page, &[]).await;
    assert!(!shown.contains(s(&step["id"])), "{shown}");
    // They can agree on a new one, and whoever sees both can clear it.
    let call = json!({"title":"Call","project":project});
    let call = w.issue_with(w.bob, call).await;
    let edited = w
        .ok(
            w.bob,
            "contact.save",
            changed(&edited, json!({"next":call["id"]})),
        )
        .await;
    all.follow("another step").await;
    assert_eq!(next(w.ada).await, call["id"]);
    let none = changed(&edited, json!({ "next": null }));
    w.ok(w.ada, "contact.save", none).await;
    assert_eq!(next(w.ada).await, Value::Null);
}

#[tokio::test]
async fn a_note_belongs_to_its_author() {
    let w = World::new().await;
    let carol = w.actor("carol", None, &[]).await;
    let (_, anna) = customer(&w, w.ada).await;
    let mut all = Followers::new(&w, &[w.ada, w.ada_agent, w.bob, w.bob_agent]).await;
    let note = w
        .ok(w.bob_agent, "note.save", noted(&anna, "Said", json!({})))
        .await;
    let event = w.last_event(w.bob_agent, "note.save").await;
    let edit = |note: &Value| rewritten(note, json!({"text":"Never said"}));
    let remove = |note: &Value, on: bool| rewritten(note, json!({ "archived": on }));

    // Nobody but the author's side changes the words, not even whoever keeps the contact.
    for who in [w.ada, w.ada_agent, carol] {
        assert_eq!(w.err(who, "note.save", edit(&note)).await, Forbidden);
    }
    let both = rewritten(&note, json!({"text":"Never said","archived":true}));
    assert_eq!(w.err(w.ada, "note.save", both).await, Forbidden);
    // Taking it away is for the keeper as well. Without an owner that is whoever added the contact.
    for who in [w.ada_agent, carol] {
        assert_eq!(
            w.err(who, "note.save", remove(&note, true)).await,
            Forbidden
        );
        assert_eq!(w.undo(who, &event).await.err(), Some(Forbidden));
    }
    let gone = w.ok(w.ada, "note.save", remove(&note, true)).await;
    all.follow("removed by the keeper").await;
    assert_eq!(gone["author"], json!(w.bob_agent.actor));
    w.undo(w.ada, &w.last_event(w.ada, "note.save").await)
        .await
        .unwrap();
    all.follow("and brought back").await;

    // An owner takes that right over.
    w.ok(
        w.ada,
        "contact.save",
        changed(&anna, json!({"owner":carol.actor})),
    )
    .await;
    let page = w.ok(w.ada, "contact.list", json!({"id":anna["id"]})).await;
    let note = page["items"][0]["notes"]["items"][0].clone();
    assert_eq!(note["text"], "Said");
    assert_eq!(
        w.err(w.ada, "note.save", remove(&note, true)).await,
        Forbidden
    );
    let gone = w.ok(carol, "note.save", remove(&note, true)).await;
    let back = w.ok(w.bob, "note.save", remove(&gone, false)).await;
    // What its author took away stays away, whoever keeps the contact.
    let gone = w.ok(w.bob, "note.save", remove(&back, true)).await;
    let removal = w.last_event(w.bob, "note.save").await;
    assert_eq!(
        w.err(carol, "note.save", remove(&gone, false)).await,
        Forbidden
    );
    assert_eq!(w.undo(carol, &removal).await.err(), Some(Forbidden));
    let back = w.ok(w.bob_agent, "note.save", remove(&gone, false)).await;
    let fixed = w.ok(w.bob, "note.save", edit(&back)).await;
    all.follow("corrected by the author").await;
    assert_eq!(fixed["author"], json!(w.bob_agent.actor));
    let history = w
        .ok(
            carol,
            "event.list",
            json!({"subject":format!("contact_note:{}", s(&note["id"]))}),
        )
        .await;
    assert_eq!(history["total_count"], 8, "every step is in the history");
}

#[tokio::test]
async fn an_agent_changes_only_contacts_of_its_own_human() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.ada).await;
    let won = |c: &Value| changed(c, json!({"stage":"won"}));
    // Nobody looks after this one, so anybody's agent may.
    let anna = w.ok(w.bob_agent, "contact.save", won(&anna)).await;
    let anna = w
        .ok(
            w.bob_agent,
            "contact.save",
            changed(&anna, json!({"owner":w.ada.actor})),
        )
        .await;
    for change in [
        json!({"stage":"lost"}),
        json!({"owner":w.bob.actor}),
        json!({"archived":true}),
        json!({"name":"Mine"}),
    ] {
        assert_eq!(
            w.err(w.bob_agent, "contact.save", changed(&anna, change))
                .await,
            Forbidden
        );
    }
    // It can still say something, and people and the owner's own agent go on as before.
    w.ok(
        w.bob_agent,
        "note.save",
        noted(&anna, "They called", json!({})),
    )
    .await;
    let anna = w.ok(w.bob, "contact.save", won(&anna)).await;
    w.ok(w.ada_agent, "contact.save", won(&anna)).await;
    // It may add contacts for others too. From then on they are not its own, not even to undo.
    let new = contact(&project, "Ben", json!({"owner":w.ada.actor}));
    let ben = w.ok(w.bob_agent, "contact.save", new).await;
    let made = w.last_event(w.bob_agent, "contact.save").await;
    assert_eq!(w.undo(w.bob_agent, &made).await.err(), Some(Forbidden));
    let mut all = Followers::new(&w, &[w.ada, w.bob]).await;
    w.undo(w.ada, &made).await.unwrap();
    all.follow("undone by its owner").await;
    // It is out of the way, and it can come back.
    let input = json!({"project":project,"archived":true});
    let kept = w.ok(w.ada, "contact.list", input).await;
    assert_eq!(kept["items"][0]["contact"]["id"], ben["id"]);
    let there = w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1");
    assert_eq!(there.await, 2);
}

/// Without the private grant an agent would write what it can never read or correct.
#[tokio::test]
async fn an_agent_locks_itself_out_of_no_contact() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.bob_agent).await;
    let quiet = contact(&project, "Quiet", json!({"scope":"private"}));
    let hide = changed(&anna, json!({"scope":"private"}));
    for input in [&quiet, &hide] {
        let refused = w.err(w.bob_agent, "contact.save", input.clone()).await;
        assert_eq!(refused, Forbidden);
    }
    w.trust(w.bob_agent, true).await;
    // Even with it, only Bob takes away what everybody could read.
    let refused = w.err(w.bob_agent, "contact.save", hide.clone()).await;
    assert_eq!(refused, Forbidden);
    for (who, input) in [(w.bob_agent, quiet), (w.bob, hide)] {
        let saved = w.ok(who, "contact.save", input).await;
        let seen = w.ok(w.bob, "contact.list", json!({"id":saved["id"]})).await;
        assert_eq!(seen["items"][0]["contact"], saved);
    }
}

#[tokio::test]
async fn a_private_contact_belongs_to_somebody_who_sees_it() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.ada).await;
    let theirs = json!({"scope":"private","owner":w.bob.actor});
    let new = contact(&project, "Quiet", theirs.clone());
    assert_eq!(w.err(w.ada, "contact.save", new).await, InvalidTransition);
    assert_eq!(
        w.err(w.ada, "contact.save", changed(&anna, theirs)).await,
        InvalidTransition
    );
    // Shared with an owner, it has to change hands before it can become private.
    let anna = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"owner":w.bob.actor})),
        )
        .await;
    let hide = json!({"scope":"private"});
    assert_eq!(
        w.err(w.ada, "contact.save", changed(&anna, hide)).await,
        InvalidTransition
    );
    let mine = json!({"scope":"private","owner":w.ada.actor});
    let anna = w.ok(w.ada, "contact.save", changed(&anna, mine)).await;
    assert_eq!(anna["scope"], "private");
}

#[tokio::test]
async fn a_next_step_belongs_to_the_project_and_may_be_gone() {
    let w = World::new().await;
    let (project, anna) = customer(&w, w.ada).await;
    let (other, _) = customer(&w, w.ada).await;
    let far = w
        .issue_with(w.ada, json!({"title":"Far","project":other}))
        .await;
    let loose = w.issue(w.ada, "Loose").await;
    for step in [&far, &loose] {
        assert_eq!(
            w.err(
                w.ada,
                "contact.save",
                changed(&anna, json!({"next":step["id"]}))
            )
            .await,
            InvalidInput
        );
    }
    let near = w
        .issue_with(w.ada, json!({"title":"Near","project":project}))
        .await;
    let anna = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"next":near["id"]})),
        )
        .await;
    assert_eq!(
        w.err(
            w.ada,
            "contact.save",
            changed(&anna, json!({"project":other}))
        )
        .await,
        InvalidInput,
        "the step would stay behind"
    );
    // A deleted step stands in nobody's way.
    let created = w.last_event(w.ada, "issue.create").await;
    w.undo(w.ada, &created).await.unwrap();
    let quiet = w
        .ok(
            w.ada,
            "contact.save",
            changed(&anna, json!({"scope":"private"})),
        )
        .await;
    let anna = w
        .ok(
            w.ada,
            "contact.save",
            changed(&quiet, json!({"scope":"workspace"})),
        )
        .await;

    // An archived project takes no new contacts. Those in it stay editable.
    for (place, archived) in [(&project, false), (&other, true)] {
        let rev: i64 = sqlx::query_scalar("SELECT rev FROM projects WHERE id=$1::uuid")
            .bind(place)
            .fetch_one(&w.admin)
            .await
            .unwrap();
        w.ok(w.ada, "project.save", json!({"id":place,"expected":rev.to_string(),"name":"P","slug":format!("p-{place}"),"tier":"firma","health":"unknown","archived":archived})).await;
    }
    let late = contact(&other, "Late", json!({}));
    assert_eq!(w.err(w.ada, "contact.save", late).await, InvalidInput);
    let mut there = changed(&anna, json!({"project":other}));
    there.as_object_mut().unwrap().remove("next");
    assert_eq!(w.err(w.ada, "contact.save", there).await, InvalidInput);
    let held = w.ok(w.ada, "contact.list", json!({"project":other})).await;
    let held = &held["items"][0]["contact"];
    w.ok(
        w.ada,
        "contact.save",
        changed(held, json!({"stage":"lost"})),
    )
    .await;
}
