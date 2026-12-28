//! Live acceptance schedules. Only setup, independent storage checks and teardown use admin.
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgConnectOptions};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
use tokio::{sync::Barrier, time::Instant};
use zack_core::{Core, Envelope, Output, Principal, auth, sync};
use zack_proto::{ErrorCode::*, *};
use zack_vault::VaultRoot;

const CANARY: &str = "CANARY_CONCURRENT_RACE_55129";

fn key() -> String {
    Id::new_v4().to_string()
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
fn clean(value: &Value) {
    assert!(
        !value.to_string().contains(CANARY),
        "secret in a public response"
    );
}

struct World {
    admin: PgPool,
    core: Core,
    owner: Principal,
}

// Delete dependent rows first. The back-reference from requests to key_batches is deferred.
const TABLES: &[&str] = &[
    "notification_outbox",
    "operation_receipts",
    "sync_log",
    "audit_events",
    "search_documents",
    "memory_edges",
    "memory_entities",
    "memory_facts",
    "page_aliases",
    "page_versions",
    "pages",
    "one_use_secrets",
    "key_leases",
    "key_batches",
    "secret_versions",
    "secrets",
    "key_collections",
    "request_messages",
    "requests",
    "proposals",
    "comments",
    "issue_relations",
    "issues",
    "connections",
    "actors",
];

// Keep the fixture outside the test task so even a failed assertion runs teardown.
async fn isolated<F: Future<Output = ()> + Send + 'static>(test: impl FnOnce(Arc<World>) -> F) {
    let url = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
    let admin = PgPool::connect(&url).await.unwrap();
    zack_core::run_migrations(
        &admin,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations"),
    )
    .await
    .unwrap();
    let options = url
        .parse::<PgConnectOptions>()
        .unwrap()
        .options([("role", "zack_runtime")]);
    let pool = PgPool::connect_with(options).await.unwrap();
    let enforced: bool = sqlx::query_scalar(
        "SELECT current_user='zack_runtime' AND bool_and(relforcerowsecurity AND row_security_active(c.oid))
         FROM pg_class c WHERE c.relnamespace='public'::regnamespace AND c.relname::text=ANY($1)",
    )
    .bind(TABLES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(enforced);
    let owner = auth::bootstrap_workspace(
        &admin,
        &format!("races-{}", key()),
        "Ada",
        "ada@example.test",
    )
    .await
    .unwrap();
    let world = Arc::new(World {
        admin,
        core: Core::new(pool, Some(VaultRoot::new(1, [7; 32]))),
        owner,
    });
    let result = tokio::spawn(test(world.clone())).await;
    world.core.pool.close().await;
    let mut tx = world.admin.begin().await.unwrap();
    for table in TABLES {
        sqlx::query(&format!("DELETE FROM {table} WHERE workspace_id=$1"))
            .bind(owner.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let removed = sqlx::query("DELETE FROM workspaces WHERE id=$1")
        .bind(owner.workspace)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(removed.rows_affected(), 1);
    tx.commit().await.unwrap();
    result.unwrap();
}

type Reply = Result<Value, ErrorCode>;
#[derive(Clone)]
struct Call(Principal, &'static str, Value, String);
fn call(who: Principal, op: &'static str, input: Value) -> Call {
    Call(who, op, input, key())
}

impl World {
    async fn actor(&self, handle: &str, owner: Option<Id>) -> Principal {
        let actor = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,owner_id)
             VALUES($1,$2,$2,CASE WHEN $3::uuid IS NULL THEN 'human' ELSE 'agent' END,$3) RETURNING id",
        )
        .bind(self.owner.workspace)
        .bind(handle)
        .bind(owner)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        self.connect(actor).await
    }
    async fn connect(&self, actor: Id) -> Principal {
        let connection = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
             VALUES($1,$2,'test','test','') RETURNING id",
        )
        .bind(self.owner.workspace)
        .bind(actor)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        Principal {
            actor,
            connection,
            ..self.owner
        }
    }
    async fn number(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.owner.workspace)
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }
    async fn count(&self, table: &str) -> i64 {
        self.number(&format!(
            "SELECT count(*) FROM {table} WHERE workspace_id=$1"
        ))
        .await
    }
    async fn dispatch(&self, Call(who, op, input, token): Call) -> Reply {
        let spec = operation(op).unwrap();
        let envelope = Envelope {
            input: spec
                .parse(input.to_string().as_bytes(), who.private)
                .unwrap(),
            idempotency_key: (spec.kind != Kind::Read).then_some(token),
        };
        match self.core.dispatch(who, envelope, deadline()).await {
            Ok(Output::Public(v)) => {
                clean(&v);
                assert!(!matches!(op, "key.receive" | "key.redeem"));
                Ok(v)
            }
            Ok(Output::Secret(s)) => {
                assert_eq!(op, "key.receive");
                assert!(s.expose() == CANARY);
                Ok(Value::Null)
            }
            Ok(Output::SecretMap(m)) => {
                assert_eq!(op, "key.redeem");
                assert!(m["TOKEN"].expose() == CANARY);
                Ok(Value::Null)
            }
            Err(e) => {
                assert!(!format!("{e:?} {e}").contains(CANARY));
                Err(e)
            }
        }
    }
    async fn ok(&self, who: Principal, op: &'static str, input: Value) -> Value {
        self.dispatch(call(who, op, input))
            .await
            .unwrap_or_else(|e| panic!("{op}: {e:?}"))
    }
    async fn race(self: &Arc<Self>, calls: Vec<Call>) -> Vec<Reply> {
        let start = Arc::new(Barrier::new(calls.len()));
        let mut tasks = vec![];
        for request in calls {
            let (w, start) = (self.clone(), start.clone());
            tasks.push(tokio::spawn(async move {
                start.wait().await;
                w.dispatch(request).await
            }));
        }
        let mut results = vec![];
        for task in tasks {
            results.push(task.await.unwrap());
        }
        results
    }
    async fn issue(&self, title: &str) -> Id {
        let id = Id::new_v4();
        self.ok(
            self.owner,
            "issue.create",
            json!({"id":id,"mode":"commit","fields":{"title":title}}),
        )
        .await;
        id
    }
    /// The front matter approves the page for export, which nothing does by default.
    async fn page(&self, id: Id, expected: &str, scope: &str) {
        self.ok(
            self.owner,
            "page.save",
            json!({"id":id,"expected":expected,"slug":"orchid",
            "title":"Orchid","markdown":"---\nportable: true\n---\nOrchid procedure","purpose":"procedure","scope":scope}),
        )
        .await;
    }
    async fn handoff(&self, target: Principal, form: &str) -> Value {
        self.ok(
            self.owner,
            "request.handoff",
            json!({"id":key(),"domain":"code","need":"Review","reason":"Audit",
            "success":"Verified","form":form,"target":target.actor,"deadline":chrono::Utc::now()+chrono::Duration::hours(1)}),
        )
        .await
    }
    async fn single_commit(self: &Arc<Self>, calls: Vec<Call>) -> (usize, Value) {
        let frames = self.count("sync_log").await;
        let receipts = self.count("operation_receipts").await;
        let replies = self.race(calls).await;
        let mut wins = vec![];
        for (i, r) in replies.into_iter().enumerate() {
            match r {
                Ok(v) => wins.push((i, v)),
                Err(StaleRevision | InvalidTransition) => (),
                Err(e) => panic!("unexpected loser {i}: {e:?}"),
            }
        }
        assert_eq!(wins.len(), 1);
        assert_eq!(self.count("sync_log").await, frames + 1);
        assert_eq!(self.count("operation_receipts").await, receipts + 1);
        for table in [
            "notification_outbox",
            "key_leases",
            "issue_relations",
            "memory_edges",
        ] {
            assert_eq!(self.count(table).await, 0, "{table}");
        }
        wins.pop().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_or_withdraw() {
    isolated(async |w| {
        let member = w.actor("bob", None).await;
        let request = w.handoff(member, "text").await;
        let calls = (0..16)
            .map(|i| {
                if i % 2 == 0 {
                    call(
                        member,
                        "request.claim",
                        json!({"id":request["id"],"expected":"1"}),
                    )
                } else {
                    call(
                        w.owner,
                        "request.stop",
                        json!({"id":request["id"],"expected":"1","reason":"Withdraw"}),
                    )
                }
            })
            .collect();
        let (i, winner) = w.single_commit(calls).await;
        let expected = if i % 2 == 0 { "released" } else { "withdrawn" };
        assert_eq!(winner["state"], expected);
        assert_eq!(w.count("requests").await, 1);
        let (state, rev, claimant): (String, i64, Option<Id>) =
            sqlx::query_as("SELECT state,rev,claimed_by FROM requests WHERE workspace_id=$1")
                .bind(w.owner.workspace)
                .fetch_one(&w.admin)
                .await
                .unwrap();
        assert_eq!(
            (state.as_str(), rev, claimant),
            (expected, 2, (i % 2 == 0).then_some(member.actor))
        );
        assert_eq!(w.count("audit_events").await, 2);
    })
    .await;
}

#[tokio::test]
async fn undo_or_edit_same_title() {
    isolated(async |w| {
        let member = w.actor("bob", None).await;
        let issue = w.issue("Before").await;
        w.ok(
            w.owner,
            "issue.update",
            json!({"id":issue,"expected":"1","patch":{"title":"After"}}),
        )
        .await;
        let events = w.ok(w.owner, "event.list", json!({})).await;
        let event = events["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == "issue.update")
            .unwrap();
        let (i, _) = w
            .single_commit(vec![
                call(w.owner, "event.undo", json!({"event_id":event["id"]})),
                call(
                    member,
                    "issue.update",
                    json!({"id":issue,"expected":"2","patch":{"title":"Edited"}}),
                ),
            ])
            .await;
        let result = w.ok(w.owner, "issue.get", json!({"ref":"Z-1"})).await;
        assert_eq!(result["rev"], "3");
        assert_eq!(result["title"], ["Before", "Edited"][i]);
        assert_eq!(w.count("audit_events").await, 3);
        assert_eq!(
            w.number(
                "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND inverse_of IS NOT NULL"
            )
            .await,
            i64::from(i == 0)
        );
    })
    .await;
}

#[tokio::test]
async fn two_superseders_one_interval_boundary() {
    isolated(async |w| {
        let page = Id::new_v4();
        w.page(page, "0", "workspace").await;
        let fact = |text: &str, minutes: i64| {
            json!({"id":key(),"page":page,"kind":"decision","text":text,
            "source_ref":format!("page:{page}"),"valid_from":chrono::Utc::now()-chrono::Duration::minutes(minutes)})
        };
        let base = w.ok(w.owner, "fact.record", fact("Base", 10)).await;
        let calls = ["First", "Second"].map(|text| {
            let mut input = fact(text, 1);
            input["supersedes"] = json!({"ref":format!("fact:{}",base["id"].as_str().unwrap()),"rev":base["rev"]});
            call(w.owner, "fact.record", input)
        });
        let (_, winner) = w.single_commit(calls.into()).await;
        assert_eq!(w.count("audit_events").await, 3);
        assert_eq!(w.count("memory_facts").await, 2);
        let pair: (Id, Id) = sqlx::query_as(
            "SELECT a.id,b.id FROM memory_facts a JOIN memory_facts b
            ON a.workspace_id=b.workspace_id AND a.superseded_by=b.id WHERE a.workspace_id=$1
            AND a.valid_from<a.valid_until AND a.valid_until=b.valid_from AND b.valid_until IS NULL
            AND b.superseded_by IS NULL AND a.rev=2 AND b.rev=1",
        )
        .bind(w.owner.workspace)
        .fetch_one(&w.admin)
        .await
        .unwrap();
        assert_eq!(json!(pair), json!([base["id"], winner["id"]]));
    })
    .await;
}

async fn draft(w: &World) -> (Id, Id) {
    let agent = w.actor("agent", Some(w.owner.actor)).await;
    let source = w.issue("Evidence").await;
    let target = Id::new_v4();
    let draft = w
        .ok(
            agent,
            "issue.create",
            json!({"id":target,"mode":"draft","fields":{"title":"Draft"},
            "evidence":{"note":"Checked","source_ref":format!("issue:{source}")}}),
        )
        .await;
    assert_eq!(draft["type"], "proposal");
    (
        target,
        serde_json::from_value(draft["value"]["id"].clone()).unwrap(),
    )
}

#[tokio::test]
async fn expiry_beats_late_approval() {
    isolated(async |w| {
        let (_, proposal) = draft(&w).await;
        sqlx::query("UPDATE proposals SET expires_at=clock_timestamp() WHERE workspace_id=$1")
            .bind(w.owner.workspace)
            .execute(&w.admin)
            .await
            .unwrap();
        let approve = call(
            w.owner,
            "proposal.resolve",
            json!({"id":proposal,"expected":"1","decision":"approve"}),
        );
        let (decision, report) = tokio::join!(
            w.dispatch(approve),
            zack_core::sweep::sweep_workspace(&w.core, w.owner.workspace)
        );
        assert!(
            matches!(decision, Err(Expired | StaleRevision)),
            "{decision:?}"
        );
        assert_eq!(report.unwrap().proposals, 1);
        assert_eq!(w.count("issues").await, 1);
        assert_eq!(
            w.number("SELECT next_issue_number FROM workspaces WHERE id=$1")
                .await,
            2
        );
        assert_eq!(w.count("sync_log").await, 3);
        assert_eq!(w.count("audit_events").await, 3);
        assert_eq!(w.count("operation_receipts").await, 2);
        assert_eq!(
            w.number(
                "SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='expired' AND rev=2"
            )
            .await,
            1
        );
    })
    .await;
}

#[tokio::test]
async fn approve_or_reject_one_draft() {
    isolated(async |w| {
        let (target, proposal) = draft(&w).await;
        let calls = ["approve", "reject"].map(|decision| {
            call(
                w.owner,
                "proposal.resolve",
                json!({"id":proposal,"expected":"1","decision":decision}),
            )
        });
        let (i, winner) = w.single_commit(calls.into()).await;
        assert_eq!(winner["proposal"]["state"], ["accepted", "rejected"][i]);
        let created = i64::from(i == 0);
        assert_eq!(w.count("audit_events").await, 3 + created);
        assert_eq!(w.count("issues").await, 1 + created);
        assert_eq!(
            w.number("SELECT next_issue_number FROM workspaces WHERE id=$1")
                .await,
            2 + created
        );
        let actual: Option<Id> =
            sqlx::query_scalar("SELECT id FROM issues WHERE workspace_id=$1 AND number=2")
                .bind(w.owner.workspace)
                .fetch_optional(&w.admin)
                .await
                .unwrap();
        assert_eq!(actual, (i == 0).then_some(target));
    })
    .await;
}

#[derive(Debug, PartialEq, Clone)]
struct Replica {
    rows: BTreeMap<(String, Id), Value>,
    through: Seq,
    epoch: Seq,
}

impl World {
    async fn snapshot(&self, who: Principal) -> Replica {
        let page = sync::sync_page(&self.core.pool, who, Seq::ZERO, None, Some(500), None)
            .await
            .unwrap();
        clean(&json!(page));
        assert_eq!(page.mode, SyncMode::Snapshot);
        assert!(!page.more);
        Replica {
            through: page.through,
            epoch: page.epoch,
            rows: page
                .objects
                .unwrap()
                .into_iter()
                .map(|r| ((r.kind.clone(), r.id), json!(r)))
                .collect(),
        }
    }
    async fn replay(&self, who: Principal, mut replica: Replica) -> Result<Replica, ErrorCode> {
        let mut cursor = None;
        loop {
            let page = sync::sync_page(
                &self.core.pool,
                who,
                replica.through,
                Some(replica.epoch),
                Some(2),
                cursor.as_deref(),
            )
            .await?;
            clean(&json!(page));
            assert_eq!(page.mode, SyncMode::Delta);
            let mut last = replica.through;
            for frame in page.frames.unwrap() {
                assert!(frame.seq > last && frame.seq <= page.through);
                last = frame.seq;
                for change in frame.changes {
                    match change {
                        Delta::Upsert { row } => {
                            replica.rows.insert((row.kind.clone(), row.id), json!(row))
                        }
                        Delta::Remove { kind, id, .. } => replica.rows.remove(&(kind, id)),
                    };
                }
            }
            assert!(!page.more || page.through > replica.through);
            replica.through = page.through;
            cursor = page.cursor;
            if !page.more {
                return Ok(replica);
            }
        }
    }

    // The first item stages a real issue, event and index entry. The second must abort all three.
    async fn rollback(&self, issue: Id) {
        let items = [
            (
                "issue.create",
                json!({"id":key(),"mode":"commit","fields":{"title":"RolledBack"}}),
            ),
            (
                "issue.update",
                json!({"id":issue,"expected":"999","patch":{"title":"Stale"}}),
            ),
        ]
        .map(|(op, value)| {
            (
                operation(op)
                    .unwrap()
                    .parse(value.to_string().as_bytes(), true)
                    .unwrap(),
                key(),
            )
        });
        let result = self
            .core
            .dispatch_batch(self.owner, &key(), items.into(), deadline())
            .await;
        assert_eq!(result.err(), Some((1, StaleRevision)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropped_hints_rollbacks_and_pruning_converge() {
    isolated(async |w| {
        let member = w.actor("bob", None).await;
        let issues = [w.issue("One").await, w.issue("Two").await, w.issue("Three").await];
        let first = w.snapshot(member).await;
        let mut replica = first.clone();
        let schedule = std::env::var("ZACK_RACE_SCHEDULE")
            .map(|s| s.parse::<Id>().expect("UUID schedule"))
            .unwrap_or_else(|_| Id::new_v4());
        eprintln!("Replay input order with ZACK_RACE_SCHEDULE={schedule}");
        let mut revisions = [1; 3];
        // Consume no hints. Each random byte picks a row, writer and order of dispatch.
        for (round, &byte) in schedule.as_bytes()[..8].iter().enumerate() {
            let index = byte as usize % issues.len();
            let issue = issues[index];
            let writer = if byte & 8 == 0 { w.owner } else { member };
            let mut calls = vec![
                call(
                    writer,
                    "issue.update",
                    json!({"id":issue,"expected":revisions[index].to_string(),"patch":{"title":format!("Round {round}")}}),
                ),
                call(member, "issue.comment", json!({"id":key(),"issue":issue,"body":format!("Comment {round}")})),
                call(w.owner, "issue.create", json!({"id":key(),"mode":"commit","fields":{"title":format!("Issue {round}")}})),
            ];
            if byte & 16 != 0 {
                calls.reverse();
            }
            let (results, ()) = tokio::join!(w.race(calls), w.rollback(issue));
            for r in results {
                r.unwrap();
            }
            revisions[index] += 1;
            let previous = replica.through;
            replica = w.replay(member, replica).await.unwrap();
            assert_eq!(replica.through.get(), previous.get() + 3);
            assert_eq!(replica, w.snapshot(member).await, "schedule {schedule}, round {round}");
            assert_eq!(w.count("issues").await, 4 + round as i64);
            for table in ["audit_events", "operation_receipts", "sync_log"] {
                assert_eq!(w.count(table).await, replica.through.get(), "{table}");
            }
        }
        assert_eq!(w.replay(member, first.clone()).await.unwrap(), replica);
        assert_eq!(w.ok(member, "search", json!({"query":"RolledBack"})).await["total_count"], 0);
        let mut tx = w.admin.begin().await.unwrap();
        sqlx::query("UPDATE workspaces SET retained_from=sync_seq WHERE id=$1")
            .bind(w.owner.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM sync_log WHERE workspace_id=$1")
            .bind(w.owner.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(w.replay(member, first).await.unwrap_err(), CursorExpired);
        let reset = w.snapshot(member).await;
        assert_eq!(reset, replica);
        w.issue("After pruning").await;
        assert_eq!(w.replay(member, reset).await.unwrap(), w.snapshot(member).await);
    })
    .await;
}

#[tokio::test]
async fn revocation_hides_history_edges_and_export() {
    isolated(async |w| {
        let member = w.actor("bob", None).await;
        let issue = w.issue("Orchid issue").await;
        let page = Id::new_v4();
        w.page(page, "0", "workspace").await;
        let (issue_ref, page_ref) = (format!("issue:{issue}"), format!("page:{page}"));
        let fact = Id::new_v4();
        w.ok(
            w.owner,
            "fact.record",
            json!({"id":fact,"page":page,"kind":"decision","text":"Orchid decision",
            "source_ref":page_ref,"valid_from":chrono::Utc::now()-chrono::Duration::minutes(1)}),
        )
        .await;
        let edge = w
            .ok(
                w.owner,
                "graph.link",
                json!({"from":page_ref,"to":issue_ref,"source_ref":format!("fact:{fact}"),
            "predicate":"Orchid link","remove":false,"expected":"0"}),
            )
            .await;
        let direct = [
            ("issue.get", json!({"ref":issue_ref})),
            ("page.get", json!({"ref":page_ref})),
            ("fact.list", json!({"page":page,"history":true})),
            ("graph.get", json!({"ref":page_ref,"direction":"both"})),
        ];
        let lists = [
            ("search", json!({"query":"Orchid"})),
            ("event.list", json!({"limit":100})),
            ("skill.export", json!({"pages":[page]})),
        ];
        for (op, input) in direct.iter().chain(&lists) {
            let before = w.ok(member, op, input.clone()).await;
            assert!(
                before.to_string().contains("Orchid"),
                "no positive control for {op}"
            );
        }
        let old = w.snapshot(member).await;
        for id in [issue, page, fact] {
            assert!(old.rows.keys().any(|k| k.1 == id));
        }
        let cursor = sync::sync_page(&w.core.pool, member, Seq::ZERO, None, Some(1), None)
            .await
            .unwrap()
            .cursor
            .unwrap();
        w.ok(
            w.owner,
            "issue.update",
            json!({"id":issue,"expected":"1","patch":{"scope":"private"}}),
        )
        .await;
        // The page is still readable. Its edge must already be gone from the public endpoint.
        assert_eq!(
            w.ok(member, "graph.get", direct[3].1.clone()).await["total_count"],
            0
        );
        let middle = w.snapshot(member).await;
        assert!(middle.epoch > old.epoch);
        assert_eq!(w.replay(member, old).await.unwrap_err(), CursorExpired);
        w.page(page, "1", "private").await;
        let fresh = w.snapshot(member).await;
        assert!(fresh.epoch > middle.epoch);
        assert_eq!(w.replay(member, middle).await.unwrap_err(), CursorExpired);
        assert_eq!(
            sync::sync_page(
                &w.core.pool,
                member,
                Seq::ZERO,
                None,
                Some(1),
                Some(&cursor)
            )
            .await
            .err(),
            Some(CursorExpired)
        );
        let hidden = [
            issue.to_string(),
            page.to_string(),
            fact.to_string(),
            edge["id"].as_str().unwrap().to_owned(),
            "orchid".into(),
        ];
        let check = |s: String| {
            for term in &hidden {
                assert!(
                    !s.to_lowercase().contains(term),
                    "private reference {term} leaked"
                );
            }
        };
        check(format!("{:?}", fresh.rows));
        for (op, input) in direct {
            assert_eq!(
                w.dispatch(call(member, op, input)).await,
                Err(NotFound),
                "{op}"
            );
        }
        for (op, input) in lists {
            let value = w.ok(member, op, input).await;
            check(value.to_string());
            if op != "skill.export" {
                assert_eq!(value["total_count"], 0, "{op}");
            }
        }
        assert_eq!(
            w.ok(
                w.owner,
                "graph.get",
                json!({"ref":page_ref,"direction":"both"})
            )
            .await["total_count"],
            1
        );
    })
    .await;
}

fn target(who: Principal) -> Value {
    json!({"actor":who.actor,"connection":who.connection})
}
fn redeem(lease: &Value) -> Value {
    json!({"refs":lease["refs"],"leases":[lease["id"]]})
}
impl World {
    async fn grant(&self, batch: &Value) -> Value {
        let granted = self
            .ok(
                self.owner,
                "key.grant",
                json!({"id":batch["id"],"expected":batch["rev"],
            "decision":"approve","target":batch["target"],"minutes":batch["minutes"]}),
            )
            .await;
        assert_eq!(granted["state"], "approved");
        assert_eq!(granted["leases"].as_array().unwrap().len(), 1);
        granted["leases"][0].clone()
    }
    async fn scan(&self, readers: &[Principal]) {
        for table in TABLES {
            let sql = format!(
                "SELECT count(*) FROM {table} t WHERE workspace_id=$1 AND strpos(to_jsonb(t)::text,$2)>0"
            );
            let matches = sqlx::query_scalar::<_, i64>(&sql)
                .bind(self.owner.workspace)
                .bind(CANARY)
                .fetch_one(&self.admin)
                .await
                .unwrap();
            assert_eq!(matches, 0, "canary in {table}");
        }
        for &who in readers {
            for (op, input) in [
                ("prime", json!({})),
                ("key.list", json!({})),
                ("inbox.list", json!({})),
                ("event.list", json!({"limit":100})),
                ("request.list", json!({"limit":100})),
                ("search", json!({"query":"CANARY"})),
                ("skill.export", json!({})),
            ] {
                self.ok(who, op, input).await;
            }
            self.snapshot(who).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hundred_requests_one_card_and_machine_bound_leases() {
    isolated(async |w| {
        let first = w.actor("agent", Some(w.owner.actor)).await;
        let second = w.connect(first.actor).await;
        w.ok(
            w.owner,
            "key.collection",
            json!({"id":key(),"expected":"0","slug":"service",
            "purpose":"Deployment","visible_to":[first.actor],"writers":[],"approvers":[w.owner.actor]}),
        )
        .await;
        w.ok(w.owner, "key.set", json!({"ref":"service/TOKEN","expected":"0","value":CANARY})).await;
        let before = w.snapshot(first).await;
        let input = json!({"refs":[{"ref":"service/TOKEN","version":"1"}],"target":target(first),"minutes":15,"reason":"Deploy"});
        let request = call(first, "key.request", input.clone());
        let replies = w.race(vec![request.clone(); 100]).await;
        let batch = replies[0].as_ref().unwrap();
        assert_eq!(batch["state"], "pending");
        assert_eq!(replies.len(), 100);
        assert!(replies.iter().all(|r| r.as_ref() == Ok(batch)));
        let mut changed = input.clone();
        changed["reason"] = json!("Another purpose");
        assert_eq!(w.dispatch(Call(first, "key.request", changed, request.3.clone())).await, Err(IdempotencyConflict));
        assert_eq!(w.count("key_batches").await, 1);
        assert_eq!(w.count("requests").await, 1);
        assert_eq!(w.number("SELECT count(*) FROM operation_receipts WHERE workspace_id=$1 AND op='key.request'").await, 1);
        assert_eq!(w.snapshot(first).await.through.get(), before.through.get()+1);
        let root = w.grant(batch).await;
        assert_eq!(w.dispatch(call(second, "key.redeem", redeem(&root))).await, Err(TargetMismatch));
        let mut wrong = redeem(&root);
        wrong["refs"][0]["version"] = json!("2");
        assert_eq!(w.dispatch(call(first, "key.redeem", wrong)).await, Err(KeyChanged));
        let child = w.ok(w.owner, "key.extend", json!({"id":root["id"],"expected":root["rev"],"target":target(second)})).await;
        assert_eq!(child["root_id"], root["id"]);
        assert_eq!(child["expires_at"], root["expires_at"]);
        assert_eq!(child["target"], target(second));
        w.ok(first, "key.redeem", redeem(&root)).await;
        w.ok(second, "key.redeem", redeem(&child)).await;
        w.ok(w.owner, "key.revoke", json!({"id":root["id"],"expected":root["rev"]})).await;
        assert_eq!(
            w.number("SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND state='revoked' AND revoked_at IS NOT NULL")
                .await,
            2
        );
        for (who, lease) in [(first, &root), (second, &child)] {
            assert_eq!(w.dispatch(call(who, "key.redeem", redeem(lease))).await, Err(Forbidden));
        }
        // The idempotency key belongs to the calling connection.
        let mut other = input.clone();
        other["target"] = target(second);
        let separate = w.dispatch(Call(second, "key.request", other, request.3)).await.unwrap();
        assert_ne!(separate["id"], batch["id"]);
        let expiring = w.grant(&separate).await;
        sqlx::query("UPDATE key_leases SET expires_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2")
            .bind(w.owner.workspace)
            .bind(expiring["id"].as_str().unwrap().parse::<Id>().unwrap())
            .execute(&w.admin)
            .await
            .unwrap();
        assert_eq!(w.dispatch(call(second, "key.redeem", redeem(&expiring))).await, Err(Expired));
        let current = w.grant(&w.ok(first, "key.request", input).await).await;
        w.ok(first, "key.redeem", redeem(&current)).await;
        w.ok(w.owner, "key.set", json!({"ref":"service/TOKEN","expected":"1","value":"replacement"})).await;
        assert_eq!(w.dispatch(call(first, "key.redeem", redeem(&current))).await, Err(KeyChanged));
        w.ok(first, "key.get", json!({"ref":"service/TOKEN"})).await;
        w.replay(first, before).await.unwrap();
        w.scan(&[w.owner, first, second]).await;
    })
    .await;
}

#[tokio::test]
async fn one_use_double_receive() {
    isolated(async |w| {
        let member = w.actor("bob", None).await;
        let source = w.issue("Credential evidence").await;
        let before = w.snapshot(w.owner).await;
        let request = w.handoff(member, "credential").await;
        w.ok(member, "request.claim", json!({"id":request["id"],"expected":"1"})).await;
        w.ok(
            member,
            "request.deliver",
            json!({"id":request["id"],"expected":"2",
            "result":{"type":"credential","value":CANARY},
            "evidence":{"note":"Checked","source_ref":format!("issue:{source}")}}),
        )
        .await;
        let view = w.ok(w.owner, "request.list", json!({"id":request["id"]})).await;
        let once = &view["items"][0]["outcome"]["one_use"];
        let id = once["ref"].as_str().unwrap().split_once(':').unwrap().1;
        let input = json!({"id":id,"expected":once["rev"]});
        let wrong = w.connect(w.owner.actor).await;
        assert_eq!(w.dispatch(call(wrong, "key.receive", input.clone())).await, Err(TargetMismatch));
        let results = w.race((0..2).map(|_| call(w.owner, "key.receive", input.clone())).collect()).await;
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results.contains(&Err(Consumed)));
        assert_eq!(w.count("one_use_secrets").await, 1);
        assert_eq!(
            w.number("SELECT count(*) FROM one_use_secrets WHERE workspace_id=$1 AND consumed_at IS NOT NULL AND ciphertext IS NULL AND wrapped_dek IS NULL")
                .await,
            1
        );
        w.replay(w.owner, before).await.unwrap();
        w.scan(&[w.owner, member, wrong]).await;
    })
    .await;
}
