//! What steps aside, by hand or by itself, and how it comes back.
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{path::Path, time::Duration};
use tokio::time::Instant;
use zack_core::{Core, Envelope, Output, Principal, parts, sweep, sync};
use zack_proto::{ErrorCode::*, parts::Part, *};

mod common;

fn id() -> String {
    Id::new_v4().to_string()
}

struct World {
    pool: PgPool,
    core: Core,
    ada: Principal,
    agent: Principal,
}
impl World {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect(&url)
            .await
            .expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&pool, &migrations).await.unwrap();
        let ada = common::workspace(&pool).await;
        let agent: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,owner_id) VALUES($1,'Bot','bot','agent',$2) RETURNING id",
        )
        .bind(ada.workspace)
        .bind(ada.actor)
        .fetch_one(&pool)
        .await
        .unwrap();
        let connection = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'test','test','') RETURNING id",
        )
        .bind(ada.workspace)
        .bind(agent)
        .fetch_one(&pool)
        .await
        .unwrap();
        let agent = Principal {
            actor: agent,
            connection,
            ..ada
        };
        let core = Core::new(pool.clone(), None);
        Self {
            pool,
            core,
            ada,
            agent,
        }
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        let op = operation(op).unwrap();
        let envelope = Envelope {
            input: op.parse(input.to_string().as_bytes(), true)?,
            idempotency_key: (op.kind != Kind::Read).then(id),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("unexpected secret"),
        }
    }
    async fn ok(&self, op: &str, input: Value) -> Value {
        let shown = input.to_string();
        let done = self.call(self.ada, op, input).await;
        done.unwrap_or_else(|e| panic!("{op} failed with {e:?}: {shown}"))
    }
    async fn sql(&self, sql: &str) {
        let query = sqlx::query(sql).bind(self.ada.workspace);
        query.execute(&self.pool).await.unwrap();
    }
    async fn project(&self, name: &str) -> String {
        let project = id();
        let input = json!({"id":project,"expected":"0","name":name,"slug":name.to_lowercase(),
            "tier":"firma","health":"unknown","archived":false});
        self.ok("project.save", input).await;
        project
    }
    async fn issue(&self, fields: Value) -> String {
        let issue = id();
        let input = json!({"id":issue,"fields":fields,"mode":"commit"});
        self.ok("issue.create", input).await;
        issue
    }
    /// Change one issue as it is now.
    async fn patch(&self, who: Principal, issue: &str, patch: Value) -> Result<Value, ErrorCode> {
        let rev = self.row(issue).await["rev"].clone();
        let input = json!({"id":issue,"expected":rev,"patch":patch});
        self.call(who, "issue.update", input).await
    }
    async fn rows(&self) -> Vec<Value> {
        let page = sync::sync_page(&self.pool, self.ada, Seq::ZERO, None, Some(500), None);
        let page = json!(page.await.unwrap());
        page["objects"].as_array().unwrap().clone()
    }
    /// A record as a new replica gets it.
    async fn row(&self, id: &str) -> Value {
        let rows = self.rows().await;
        let row = rows.into_iter().find(|r| r["id"] == id);
        row.map_or(Value::Null, |r| r["data"].clone())
    }
    async fn listed(&self) -> usize {
        let page = self.ok("issue.list", json!({})).await;
        page["items"].as_array().unwrap().len()
    }
    /// Save a project as it is now, with these fields changed.
    async fn save(&self, project: &str, fields: Value) {
        let mut input = self.row(project).await;
        input["expected"] = input["rev"].take();
        input.as_object_mut().unwrap().remove("rev");
        for (k, v) in fields.as_object().unwrap() {
            input[k] = v.clone();
        }
        self.ok("project.save", input).await;
    }
    async fn last(&self) -> Value {
        self.ok("event.list", json!({"limit":1})).await["items"][0].clone()
    }
    async fn sweep(&self) -> u32 {
        let swept = sweep::sweep_workspace(&self.core, self.ada.workspace);
        swept.await.unwrap().quiet
    }
    async fn age(&self) {
        self.sql("UPDATE projects SET quiet_from=now()-interval '15 days',updated_at=now()-interval '15 days' WHERE workspace_id=$1").await;
        for table in ["issues", "comments", "pages", "memory_facts"] {
            self.sql(&format!(
                "UPDATE {table} SET updated_at=now()-interval '15 days' WHERE workspace_id=$1"
            ))
            .await;
        }
    }
}

#[tokio::test]
async fn an_archived_issue_leaves_the_lists_and_comes_back_whole() {
    let w = World::new().await;
    let parent = w.issue(json!({"title":"Parent"})).await;
    let child = w.issue(json!({"title":"Child","parent":parent})).await;
    let comment = id();
    let input = json!({"id":comment,"issue":parent,"body":"Keep this"});
    w.ok("issue.comment", input).await;

    let away = json!({"archived":true});
    assert_eq!(
        w.patch(w.agent, &parent, away.clone()).await,
        Err(Forbidden)
    );
    w.patch(w.ada, &parent, away).await.unwrap();
    assert_eq!(w.listed().await, 1);
    assert_eq!(w.row(&parent).await["archived"], true);
    let gone = json!({"ref":format!("issue:{parent}")});
    assert_eq!(
        w.call(w.ada, "issue.get", gone.clone()).await,
        Err(NotFound)
    );
    let title = json!({"title":"No"});
    assert_eq!(w.patch(w.ada, &parent, title).await, Err(NotFound));
    let title = json!({"title":"Child of an archived issue"});
    w.patch(w.ada, &child, title).await.unwrap();

    w.patch(w.ada, &parent, json!({"archived":false}))
        .await
        .unwrap();
    assert_eq!(w.listed().await, 2);
    assert_eq!(w.row(&comment).await["body"], "Keep this");
    assert_eq!(w.row(&parent).await["archived"], Value::Null);
    let back = w.last().await;
    assert_eq!(back["op"], "issue.update");
    w.ok("event.undo", json!({"event_id":back["id"]})).await;
    assert_eq!(w.row(&parent).await["archived"], true);
}

#[tokio::test]
async fn an_issue_comes_back_where_it_still_fits() {
    let w = World::new().await;
    let (a, b) = (w.project("A").await, w.project("B").await);
    let parent = w.issue(json!({"title":"Parent","project":a})).await;
    let child = json!({"title":"Child","project":a,"parent":parent});
    let child = w.issue(child).await;
    w.sql("UPDATE issues SET status='backlog',expires_at=now()-interval '1 day' WHERE workspace_id=$1").await;
    w.patch(w.ada, &child, json!({"archived":true}))
        .await
        .unwrap();
    w.patch(w.ada, &parent, json!({"project":b})).await.unwrap();
    w.patch(w.ada, &child, json!({"archived":false}))
        .await
        .unwrap();
    let back = w.row(&child).await;
    assert_eq!(
        (&back["parent"], &back["project"]),
        (&Value::Null, &json!(a))
    );
    let until: Time = serde_json::from_value(back["expires_at"].clone()).unwrap();
    assert!(until > chrono::Utc::now() + chrono::Duration::days(6));
}

/// A cycle that is over is still the one an issue was in.
#[tokio::test]
async fn issues_come_back_into_their_closed_cycle() {
    let w = World::new().await;
    let cycle = id();
    let mut save =
        json!({"id":cycle,"expected":"0","name":"W1","start":"2027-01-04","end":"2027-01-11"});
    w.ok("cycle.save", save.clone()).await;
    let mut issues = vec![];
    for title in ["One", "Two"] {
        issues.push(w.issue(json!({"title":title,"cycle":cycle})).await);
    }
    save["expected"] = "1".into();
    save["archived"] = true.into();
    w.ok("cycle.save", save).await;
    let mut gone = vec![];
    for issue in &issues {
        let away = json!({"archived":true});
        w.patch(w.ada, issue, away).await.unwrap();
        gone.push(w.last().await);
    }
    for event in &gone {
        w.ok("event.undo", json!({"event_id":event["id"]})).await;
    }
    for issue in &issues {
        let back = w.row(issue).await;
        assert_eq!(back["archived"], Value::Null);
        assert_eq!(back["cycle"], cycle);
    }
}

#[tokio::test]
async fn an_issue_whose_creation_was_undone_is_in_no_archive() {
    let w = World::new().await;
    let issue = w.issue(json!({"title":"Oops"})).await;
    let made = w.last().await;
    w.ok("event.undo", json!({"event_id":made["id"]})).await;
    assert_eq!(w.row(&issue).await, Value::Null);
    let back = json!({"id":issue,"expected":"2","patch":{"archived":false}});
    assert_eq!(w.call(w.ada, "issue.update", back).await, Err(NotFound));
}

#[tokio::test]
async fn a_quiet_project_steps_aside_and_any_change_in_it_brings_it_back() {
    let w = World::new().await;
    let (still, busy, shut) = (
        w.project("Still").await,
        w.project("Busy").await,
        w.project("Shut").await,
    );
    let issue = w.issue(json!({"title":"Later","project":still})).await;
    let due = json!({"title":"Due","project":busy,"due_on":"2027-06-01"});
    w.issue(due).await;
    let inside = w.issue(json!({"title":"Inside","project":shut})).await;
    w.save(&shut, json!({"archived":true})).await;
    assert_eq!(w.sweep().await, 0, "two weeks have to pass");

    let page = id();
    let input = json!({"id":page,"expected":"0","slug":"notes","title":"Notes","markdown":"Text",
        "project":still,"purpose":"knowledge","scope":"workspace"});
    w.ok("page.save", input).await;
    let changes = [
        (
            "fact.record",
            json!({"page":page,"text":"We sell in Austria","kind":"decision",
                "source_ref":format!("issue:{issue}"),"valid_from":"2026-12-01T09:00:00Z"}),
        ),
        (
            "issue.comment",
            json!({"issue":issue,"body":"Still wanted"}),
        ),
        (
            "issue.create",
            json!({"mode":"commit","fields":{"title":"New","project":still}}),
        ),
        (
            "contact.save",
            json!({"expected":"0","project":still,"name":"Grace"}),
        ),
    ];
    for (op, mut input) in changes {
        w.age().await;
        w.sql("UPDATE contacts SET updated_at=now()-interval '15 days' WHERE workspace_id=$1")
            .await;
        assert_eq!(w.sweep().await, 1, "before {op}");
        assert_eq!(w.last().await["op"], "sweep.quiet");
        assert_eq!(w.row(&still).await["archived"], true);
        assert_eq!(w.row(&busy).await["archived"], false);
        assert_eq!(w.sweep().await, 0);
        input["id"] = json!(id());
        w.ok(op, input).await;
        assert_eq!(w.row(&still).await["archived"], false, "after {op}");
    }
    let input = json!({"id":id(),"issue":inside,"body":"Still talking"});
    w.ok("issue.comment", input).await;
    assert_eq!(w.row(&shut).await["archived"], true, "a person did that");
}

#[tokio::test]
async fn a_recent_decision_or_an_open_question_keeps_a_project() {
    let w = World::new().await;
    let project = w.project("Asked").await;
    let issue = w.issue(json!({"title":"Later","project":project})).await;
    let page = id();
    let input = json!({"id":page,"expected":"0","slug":"notes","title":"Notes","markdown":"Text",
        "project":project,"purpose":"knowledge","scope":"workspace"});
    w.ok("page.save", input).await;
    w.age().await;
    let input = json!({"id":id(),"page":page,"text":"We sell in Austria","kind":"decision",
        "source_ref":format!("issue:{issue}"),"valid_from":"2026-12-01T09:00:00Z"});
    w.ok("fact.record", input).await;
    assert_eq!(w.sweep().await, 0, "a decision");
    let ask = json!({"id":id(),"to":w.ada.actor,"issue":issue,"question":"Which region?",
        "deadline":chrono::Utc::now()+chrono::Duration::days(3)});
    w.call(w.agent, "request.ask", ask).await.unwrap();
    w.age().await;
    w.sql("UPDATE requests SET updated_at=now()-interval '15 days' WHERE workspace_id=$1")
        .await;
    assert_eq!(w.sweep().await, 0, "a question");
}

#[tokio::test]
async fn work_in_an_archived_project_is_in_no_list_and_blocks_nothing() {
    let w = World::new().await;
    let project = w.project("Shut").await;
    let blocker = w.issue(json!({"title":"Blocker","project":project,"assignee":w.agent.actor}));
    let blocker = blocker.await;
    let next = w.issue(json!({"title":"Next"})).await;
    let input = json!({"id":blocker,"expected":"1","to":next,"relation":"blocks","remove":false});
    w.ok("issue.relate", input).await;
    w.save(&project, json!({"archived":true})).await;
    let drafts = json!({"filter":{"include_drafts":true}});
    for input in [json!({}), drafts] {
        assert_eq!(w.ok("issue.list", input).await["total_count"], 1);
    }
    let brief = w.call(w.agent, "prime", json!({})).await.unwrap();
    assert_eq!(brief["open"], json!([]));
    let rev = w.row(&next).await["rev"].clone();
    let start = json!({"id":next,"expected":rev,"status":"in_progress"});
    w.ok("issue.transition", start).await;
    let seen = async |issue: &str| {
        let found = w.ok("issue.get", json!({"ref":format!("issue:{issue}")}));
        found.await["relations"].as_array().unwrap().len()
    };
    assert_eq!((seen(&next).await, seen(&blocker).await), (0, 1));
}

#[tokio::test]
async fn contacts_of_an_archived_project_are_listed_with_the_archived_ones() {
    let w = World::new().await;
    let project = w.project("Shut").await;
    let input = json!({"id":id(),"expected":"0","project":project,"name":"Grace"});
    w.ok("contact.save", input).await;
    let listed = async |input: Value| w.ok("contact.list", input).await["total_count"].clone();
    assert_eq!(listed(json!({})).await, 1);
    w.save(&project, json!({"archived":true})).await;
    assert_eq!(listed(json!({})).await, 0);
    assert_eq!(listed(json!({"archived":true})).await, 1);
    assert_eq!(
        listed(json!({"project":project})).await,
        1,
        "opened directly"
    );

    let late = json!({"id":id(),"expected":"0","project":project,"name":"Late import"});
    w.ok("contact.save", late).await;
    assert_eq!(listed(json!({})).await, 0, "project stays archived");
    assert_eq!(listed(json!({"archived":true})).await, 2);
    assert_eq!(listed(json!({"project":project})).await, 2);
}

#[tokio::test]
async fn the_sweep_leaves_archived_projects_alone() {
    let w = World::new().await;
    let (still, shut) = (w.project("Still").await, w.project("Shut").await);
    let mut later = vec![];
    for project in [&still, &shut] {
        let issue = json!({"title":"Later","project":project});
        later.push(w.issue(issue).await);
    }
    w.sql("UPDATE issues SET status='backlog',expires_at=now()+interval '1 day' WHERE workspace_id=$1").await;
    w.save(&shut, json!({"archived":true})).await;
    w.age().await;
    assert_eq!(w.sweep().await, 1);
    w.sql("UPDATE issues SET expires_at=now()-interval '1 day' WHERE workspace_id=$1")
        .await;
    // Something else ends in the quiet project.
    w.sql(&format!(
        "INSERT INTO requests(workspace_id,kind,requester_id,target_id,state,issue_id,body,deadline)
         SELECT $1,'ask',creator_id,creator_id,'pending',id,
           '{{\"type\":\"ask\",\"question\":\"Which?\",\"options\":[]}}',now()-interval '1 hour'
         FROM issues WHERE workspace_id=$1 AND id='{}'",
        later[0]
    ))
    .await;
    let swept = sweep::sweep_workspace(&w.core, w.ada.workspace);
    let swept = swept.await.unwrap();
    assert_eq!((swept.requests, swept.backlog), (1, 0));
    assert_eq!(w.row(&still).await["archived"], true, "nobody touched it");

    // Back again, their backlog has a week.
    let input = json!({"id":id(),"issue":later[0],"body":"Still wanted"});
    w.ok("issue.comment", input).await;
    w.save(&shut, json!({"archived":false})).await;
    w.sweep().await;
    for issue in &later {
        assert_eq!(w.row(issue).await["status"], "backlog");
    }
    w.sql("UPDATE projects SET quiet_from=now()-interval '8 days' WHERE workspace_id=$1")
        .await;
    w.sweep().await;
    for issue in &later {
        assert_eq!(w.row(issue).await["status"], "canceled");
    }
}

#[tokio::test]
async fn an_issue_comes_back_only_after_its_project() {
    let w = World::new().await;
    let project = w.project("Shut").await;
    let issue = w.issue(json!({"title":"Inside","project":project})).await;
    w.patch(w.ada, &issue, json!({"archived":true}))
        .await
        .unwrap();
    let away = json!({"event_id":w.last().await["id"]});
    w.save(&project, json!({"archived":true})).await;
    let back = json!({"archived":false});
    let refused = zack_core::access::explained(async {
        let refused = w.patch(w.ada, &issue, back.clone()).await;
        (refused, zack_core::access::wrong_field())
    });
    assert_eq!(refused.await, (Err(InvalidInput), Some("archived")));
    assert!(w.call(w.ada, "event.undo", away).await.is_err());
    w.save(&project, json!({"archived":false})).await;
    w.patch(w.ada, &issue, back).await.unwrap();
}

#[tokio::test]
async fn whoever_works_on_an_issue_hears_that_it_was_archived() {
    let w = World::new().await;
    let issue = json!({"title":"Mine","assignee":w.agent.actor});
    let issue = w.issue(issue).await;
    let since = w.last().await["seq"].clone();
    let away = json!({"archived":true});
    w.patch(w.ada, &issue, away).await.unwrap();
    let page = w.call(w.agent, "request.wait", json!({"since":since}));
    let page = page.await.unwrap();
    assert_eq!(page["items"][0]["text"], "archived", "{page}");
}

#[tokio::test]
async fn an_issue_leaves_a_side_behind_that_its_project_no_longer_has() {
    let w = World::new().await;
    let project = w.project("Shop").await;
    w.save(&project, json!({"tier":"produkt"})).await;
    for undo in [false, true] {
        let issue = json!({"title":"Sell","project":project,"side":"sales"});
        let issue = w.issue(issue).await;
        w.patch(w.ada, &issue, json!({"archived":true}))
            .await
            .unwrap();
        let away = w.last().await["id"].clone();
        w.save(&project, json!({"tier":"firma"})).await;
        if undo {
            w.ok("event.undo", json!({"event_id":away})).await;
        } else {
            let back = json!({"archived":false});
            w.patch(w.ada, &issue, back).await.unwrap();
        }
        let back = w.row(&issue).await;
        assert_eq!(
            (&back["archived"], &back["side"]),
            (&json!(null), &json!(null))
        );
        w.save(&project, json!({"tier":"produkt"})).await;
    }
}

#[tokio::test]
async fn bringing_back_what_is_there_renews_nothing() {
    let w = World::new().await;
    let issue = w.issue(json!({"title":"Later"})).await;
    w.sql("UPDATE issues SET status='backlog',expires_at=now()+interval '1 hour' WHERE workspace_id=$1").await;
    let before = w.row(&issue).await["expires_at"].clone();
    w.patch(w.ada, &issue, json!({"archived":false}))
        .await
        .unwrap();
    assert_eq!(w.row(&issue).await["expires_at"], before);
}

impl World {
    async fn expiry(&self, on: bool) -> bool {
        let mut tx = self.pool.begin().await.unwrap();
        let changed = parts::switch(&mut tx, self.ada.workspace, Part::Expiry, on).await;
        tx.commit().await.unwrap();
        changed.unwrap().is_some()
    }
    /// A year goes by for everything that ends by itself.
    async fn a_year(&self) {
        for table in ["issues", "proposals"] {
            self.sql(&format!(
                "UPDATE {table} SET created_at=created_at-interval '1 year',updated_at=updated_at-interval '1 year',
                 expires_at=CASE WHEN expires_at<'9999-01-01' THEN expires_at-interval '1 year' ELSE expires_at END
                 WHERE workspace_id=$1"
            ))
            .await;
        }
    }
    async fn ended(&self) -> (u32, u32) {
        let swept = sweep::sweep_workspace(&self.core, self.ada.workspace);
        let swept = swept.await.unwrap();
        (swept.backlog, swept.proposals)
    }
    async fn backlog(&self, title: &str) -> String {
        let issue = self.issue(json!({"title":title})).await;
        let away = json!({"id":issue,"expected":"1","status":"backlog"});
        self.ok("issue.transition", away).await;
        issue
    }
    /// One draft of an issue and one suggestion for a page, both from an agent.
    async fn drafts(&self, page: &str) -> [String; 2] {
        let source = self.issue(json!({"title":"Source"})).await;
        let proof = json!({"note":"See","source_ref":format!("issue:{source}")});
        let draft = json!({"id":id(),"fields":{"title":"Maybe"},"mode":"draft","evidence":proof});
        let better = json!({"id":page,"expected":"1","slug":"notes","title":"Notes","markdown":"Better",
            "purpose":"knowledge","scope":"workspace","evidence":proof});
        let mut made = vec![];
        for (op, input) in [("issue.create", draft), ("page.save", better)] {
            let done = self.call(self.agent, op, input).await.unwrap();
            assert_eq!(done["value"]["state"], "pending", "{op}: {done}");
            made.push(done["value"]["id"].as_str().unwrap().to_owned());
        }
        made.try_into().unwrap()
    }
    async fn page(&self) -> String {
        let page = id();
        let input = json!({"id":page,"expected":"0","slug":"notes","title":"Notes","markdown":"Text",
            "purpose":"knowledge","scope":"workspace"});
        self.ok("page.save", input).await;
        page
    }
    async fn cards(&self) -> Vec<Value> {
        let page = self.ok("inbox.list", json!({})).await;
        page["items"].as_array().unwrap().clone()
    }
}
fn days(row: &Value) -> i64 {
    let until: Time = serde_json::from_value(row["expires_at"].clone()).unwrap();
    (until - chrono::Utc::now()).num_hours() / 24
}

#[tokio::test]
async fn a_week_without_an_answer_ends_a_draft_and_the_backlog() {
    let w = World::new().await;
    let issue = w.backlog("Later").await;
    let drafts = w.drafts(&w.page().await).await;
    for id in [&issue, &drafts[0], &drafts[1]] {
        assert_eq!(days(&w.row(id).await), 6);
    }
    assert_eq!(w.ended().await, (0, 0));
    w.a_year().await;
    assert_eq!(w.ended().await, (1, 2));
    assert_eq!(w.row(&issue).await["status"], "canceled");

    // Taken back after the switch, it stays like the others.
    w.expiry(false).await;
    let swept: Id = sqlx::query_scalar(
        "SELECT id FROM audit_events WHERE workspace_id=$1 AND op='sweep.backlog'",
    )
    .bind(w.ada.workspace)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    w.ok("event.undo", json!({"event_id":swept})).await;
    let back = w.row(&issue).await;
    assert_eq!(
        (&back["status"], &back["expires_at"]),
        (&json!("backlog"), &Value::Null)
    );
}

#[tokio::test]
async fn nothing_ends_by_itself_until_expiry_is_back() {
    let w = World::new().await;
    let page = w.page().await;
    let old = w.backlog("Old").await;
    let drafts = w.drafts(&page).await;
    // The backlog asks two days before its end, and stops asking.
    w.sql("UPDATE issues SET expires_at=now()+interval '1 hour' WHERE workspace_id=$1 AND status='backlog'").await;
    let asks = |cards: Vec<Value>| cards.iter().filter(|c| c["kind"] == "decay").count();
    assert_eq!(asks(w.cards().await), 1);
    // One is overdue, and no sweep has come by yet.
    let late = w.backlog("Late").await;
    w.sql("UPDATE issues SET expires_at=now()-interval '1 hour' WHERE workspace_id=$1 AND title='Late'").await;
    let rev = w.row(&old).await["rev"].clone();
    assert!(w.expiry(false).await);
    assert!(!w.expiry(false).await, "twice is once");
    assert_eq!(asks(w.cards().await), 0);
    // A change that waits on a computer without a connection still fits.
    assert_eq!(w.row(&old).await["rev"], rev);

    let new = w.backlog("New").await;
    let back = w.issue(json!({"title":"Back"})).await;
    for archived in [true, false] {
        let patch = json!({"archived":archived});
        w.patch(w.ada, &back, patch).await.unwrap();
    }
    w.a_year().await;
    assert_eq!(w.ended().await, (0, 0));
    // An older app may still ask for another week.
    w.patch(w.ada, &old, json!({"renew_backlog":true}))
        .await
        .unwrap();
    for id in [&old, &late, &new] {
        let row = w.row(id).await;
        assert_eq!(
            (&row["status"], &row["expires_at"]),
            (&json!("backlog"), &Value::Null)
        );
    }
    for id in &drafts {
        let row = w.row(id).await;
        assert_eq!(row["state"], "pending");
        assert_eq!(row["expires_at"], json!(zack_proto::parts::NEVER));
    }
    for card in w.cards().await {
        assert_eq!(card["expires_at"], Value::Null, "{card}");
    }
    // It leaves the backlog and comes back like always.
    for status in ["todo", "backlog"] {
        let rev = w.row(&new).await["rev"].clone();
        let to = json!({"id":new,"expected":rev,"status":status});
        w.ok("issue.transition", to).await;
    }

    assert!(w.expiry(true).await);
    assert_eq!(w.ended().await, (0, 0), "a full week first");
    for id in [&old, &late, &new, &drafts[0], &drafts[1]] {
        assert_eq!(days(&w.row(id).await), 6);
    }
    let approve = json!({"id":drafts[0],"expected":"1","decision":"approve"});
    w.ok("proposal.resolve", approve).await;
    w.a_year().await;
    assert_eq!(w.ended().await, (3, 1));
}

/// A draft whose week was over is not brought back, whatever happens to the others.
#[tokio::test]
async fn what_is_over_stays_over() {
    let w = World::new().await;
    let drafts = w.drafts(&w.page().await).await;
    w.sql("UPDATE proposals SET expires_at=now()-interval '1 hour' WHERE workspace_id=$1")
        .await;
    w.expiry(false).await;
    assert_eq!(w.ended().await, (0, 2));
    assert_eq!(w.row(&drafts[0]).await["state"], "expired");
}

#[tokio::test]
async fn a_draft_that_ended_while_the_switch_waited_stays_over() {
    let w = World::new().await;
    w.drafts(&w.page().await).await;
    let lock = "SELECT id FROM workspaces WHERE id=$1 FOR UPDATE";
    let workspace = w.ada.workspace;
    let mut first = w.pool.begin().await.unwrap();
    sqlx::query(lock)
        .bind(workspace)
        .execute(&mut *first)
        .await
        .unwrap();
    let mut waiting = w.pool.begin().await.unwrap();
    // End both proposals after the second transaction began, before it gets the lock.
    let (locked, ()) = tokio::join!(
        sqlx::query(lock).bind(workspace).execute(&mut *waiting),
        async {
            sqlx::query("UPDATE proposals SET expires_at=clock_timestamp() WHERE workspace_id=$1")
                .bind(workspace)
                .execute(&mut *first)
                .await
                .unwrap();
            first.commit().await.unwrap();
        }
    );
    locked.unwrap();
    parts::switch(&mut waiting, workspace, Part::Expiry, false)
        .await
        .unwrap();
    waiting.commit().await.unwrap();
    assert_eq!(w.ended().await, (0, 2));
}

#[tokio::test]
async fn a_replica_starts_over_when_the_ends_change() {
    let w = World::new().await;
    w.backlog("Later").await;
    let at = sync::sync_page(&w.pool, w.ada, Seq::ZERO, None, Some(500), None);
    let at = at.await.unwrap();
    w.expiry(false).await;
    let next = sync::sync_page(&w.pool, w.ada, at.through, Some(at.epoch), Some(500), None);
    assert_eq!(next.await.unwrap_err(), CursorExpired);
}
