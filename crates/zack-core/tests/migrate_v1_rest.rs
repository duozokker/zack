//! What v2 keeps in another shape than v1, and the archive: with a new import, and added later to a
//! workspace that the first released importer brought over.
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;
use zack_core::migrate_v1::rest::{Kind, RestReport, Run, migrate_v1_rest};
use zack_core::migrate_v1::{migrate_v1, migrate_v1_contacts};
use zack_core::{Core, Envelope, Output, Principal};
use zack_proto::{Id, operation};

const KEK: [u8; 32] = [1; 32];
const HANDBUCH: &str = "40000000-0000-4000-8000-000000000001";
const PLAN: &str = "40000000-0000-4000-8000-000000000003";
const UNLOGGED: &str = "page:40000000-0000-4000-8000-000000000004";
const ARCHIVE: &str = include_str!("../../../migrations/0025_legacy_records.sql");
const REPAIR: &str = include_str!("../../../migrations/0009_import_audience.sql");

/// A v1 database and an empty v2, both gone again when the test ends, also when it fails.
async fn between_databases<F: Future<Output = ()> + Send + 'static>(test: impl FnOnce(World) -> F) {
    let base = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
    let base = base.rsplit_once('/').unwrap().0.to_owned();
    let server = PgPool::connect(&format!("{base}/postgres")).await.unwrap();
    let names = ["v1", "v2"].map(|n| format!("zack_test_rest_{n}_{}", Id::new_v4().simple()));
    for name in &names {
        run(&server, &format!("CREATE DATABASE {name}")).await;
    }
    let [source, target] = names.clone().map(|n| format!("{base}/{n}"));
    let world = World {
        v1: PgPool::connect(&source).await.unwrap(),
        v2: PgPool::connect(&target).await.unwrap(),
        source,
    };
    for sql in [
        include_str!("fixtures/v1_schema.sql"),
        include_str!("fixtures/v1_seed.sql"),
        include_str!("fixtures/v1_history.sql"),
    ] {
        run(&world.v1, sql).await;
    }
    zack_core::run_migrations(&world.v2, &migrations())
        .await
        .unwrap();
    let result = tokio::spawn(test(world)).await;
    // A test that stopped between two renames leaves the other name.
    for name in names.iter().flat_map(|n| [n.clone(), format!("{n}_b")]) {
        let sql = format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)");
        run(&server, &sql).await;
    }
    result.unwrap();
}
fn migrations() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations")
}
/// Look first, and apply what was looked at.
async fn repair(source: &str, v2: &PgPool, dry: bool) -> Result<RestReport, String> {
    let preview = rest_run(source, v2, Run::Preview).await?;
    if dry {
        return Ok(preview);
    }
    let go = preview.apply_with.unwrap_or_default();
    rest_run(source, v2, Run::Apply(&go)).await
}
/// In the database that is meant.
async fn rest_run(source: &str, v2: &PgPool, run: Run<'_>) -> Result<RestReport, String> {
    migrate_v1_rest(source, v2, &name_of(v2).await, run).await
}
/// As a person asks for it, see docs/from-v1.md.
async fn name_of(pool: &PgPool) -> String {
    let sql = "SELECT current_database()||'@'||system_identifier FROM pg_control_system()";
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}
struct World {
    v1: PgPool,
    v2: PgPool,
    source: String,
}
impl World {
    async fn import(&self) -> Value {
        let report = migrate_v1(&self.source, Some(&self.v2), false, Some(KEK), None)
            .await
            .unwrap();
        assert_eq!(report.blockers, Vec::<String>::new());
        assert!(report.applied);
        json!(report)
    }
    /// The first released import, and the migration after it.
    async fn earlier(&self) {
        self.import().await;
        as_first_released(&self.v2).await;
        run(&self.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
    }
    async fn rest(&self, dry: bool) -> Value {
        json!(repair(&self.source, &self.v2, dry).await.unwrap())
    }
    /// Everything of the first import and of the repair, one after the other in the same place.
    async fn both(&self) -> [Vec<String>; 2] {
        self.import().await;
        let fresh = self.shared().await;
        as_first_released(&self.v2).await;
        run(&self.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
        assert_eq!(self.rest(false).await["applied"], true);
        [fresh, self.shared().await]
    }
    /// Fill the archive, and tell what was left out.
    async fn archive_only(&self, repaired: bool) -> Value {
        let report = self.import().await;
        if !repaired {
            return report["rest"]["not_possible"].clone();
        }
        as_first_released(&self.v2).await;
        run(&self.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
        let report = self.rest(false).await;
        assert_eq!(report["applied"], true);
        report["not_possible"].clone()
    }
    /// Texts, names and facts of the agent's page that other people read.
    async fn shared(&self) -> Vec<String> {
        let mut all: Vec<_> = plan(&self.v2)
            .await
            .into_iter()
            .filter(|(_, scope, _)| scope == "workspace")
            .map(|(what, ..)| what)
            .collect();
        all.dedup();
        all
    }
    /// What somebody reads in the archive, as the server would ask for it.
    async fn archive(&self, who: &str, filter: &str) -> i64 {
        let mut runtime = self.v2.acquire().await.unwrap();
        sqlx::query("SELECT set_config('zack.workspace_id',workspace_id::text,false),set_config('zack.actor_id',id::text,false) FROM actors WHERE handle=$1")
            .bind(who)
            .execute(&mut *runtime)
            .await
            .unwrap();
        sqlx::query("SET ROLE zack_runtime")
            .execute(&mut *runtime)
            .await
            .unwrap();
        let rows = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM legacy_records WHERE {filter}"
        ))
        .fetch_one(&mut *runtime)
        .await
        .unwrap();
        sqlx::query("RESET ROLE")
            .execute(&mut *runtime)
            .await
            .unwrap();
        rows
    }
}
/// What other people read of the agent's page: what it says today, and its facts.
const PUBLIC: [&str; 5] = [
    "Agreed",
    "Final text",
    "plan",
    "Rough idea",
    "Verified on 2025-01-09, to be checked again every 30 days. Carried over from Zack v1.",
];

#[tokio::test]
async fn what_v1_had_beyond_the_import_follows() {
    between_databases(follows).await;
}

#[tokio::test]
async fn a_log_with_gaps_publishes_nothing() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "DELETE FROM event WHERE at<'2025-01-06Z' AND entity='doc'",
        )
        .await;
        assert_eq!(w.both().await, [PUBLIC, PUBLIC]);
    })
    .await;
}

#[tokio::test]
async fn texts_from_the_moment_of_publication_stay_private() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "UPDATE doc_version SET at='2025-01-04Z' WHERE body_md IN ('First sketch','Text at release');
             UPDATE doc_entry SET created_at='2025-01-04Z' WHERE text='Rough idea';
             UPDATE event SET at='2025-01-04Z',created_at='2025-01-04Z' WHERE summary='Page renamed';
             UPDATE event SET created_at='2025-01-04 00:00:00.01Z' WHERE summary='Page published'",
        )
        .await;
        assert_eq!(w.both().await, [PUBLIC, PUBLIC]);
    })
    .await;
}

#[tokio::test]
async fn a_human_author_does_not_prove_that_a_page_was_public() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "DELETE FROM event WHERE entity='doc';
             UPDATE doc SET created_by=owner_id WHERE slug='plan';
             UPDATE doc_version SET actor_id='10000000-0000-4000-8000-000000000001' WHERE body_md='First sketch'",
        )
        .await;
        assert_eq!(w.both().await, [PUBLIC, PUBLIC]);
    })
    .await;
}

#[tokio::test]
async fn facts_have_the_readers_of_their_page() {
    // With a new import, and with an earlier one that was repaired.
    for repaired in [false, true] {
        between_databases(async move |w: World| readers(w, repaired).await).await;
    }
}
async fn readers(w: World, repaired: bool) {
    run(
        &w.v1,
        "INSERT INTO actor(id,kind,handle,name,owner_id,role) VALUES
            ('10000000-0000-4000-8000-000000000005','agent','bob-agent','Other agent','10000000-0000-4000-8000-000000000002','member');
         INSERT INTO doc_entry(doc_id,at,kind,text,source,review_state,actor_id) VALUES
            ('40000000-0000-4000-8000-000000000002','2025-01-02Z','note','For Bob alone','chat','accepted','10000000-0000-4000-8000-000000000002'),
            ('40000000-0000-4000-8000-000000000003','2025-01-02Z','note','Not decided','chat','pending','10000000-0000-4000-8000-000000000003'),
            ('40000000-0000-4000-8000-000000000003','2025-01-02Z','note','Refused','chat','rejected','10000000-0000-4000-8000-000000000003')",
    )
    .await;
    let shared = ["Agreed", "Rough idea", PUBLIC[4]];
    w.import().await;
    if repaired {
        as_first_released(&w.v2).await;
        run(&w.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
        assert_eq!(w.rest(false).await["applied"], true);
    }
    let mut people = vec![];
    for (who, person) in [
        ("ada", "ada"),
        ("ada-agent", "ada"),
        ("bob", "bob"),
        ("bob-agent", "bob"),
    ] {
        people.push((who, person, signed_in(&w.v2, who).await));
    }
    // An agent reads what is private to its person only on a connection that person allowed it for.
    for granted in [false, true] {
        if granted {
            run(&w.v2, "UPDATE connections SET scopes='{private}'").await;
        }
        for (who, person, reader) in &people {
            let case = format!("{who} granted {granted} repaired {repaired}");
            assert_eq!(facts(&w.v2, *reader, PLAN).await, shared, "{case}");
            let own: &[&str] = if *who == "bob" || granted && *person == "bob" {
                &["For Bob alone"]
            } else {
                &[]
            };
            assert_eq!(facts(&w.v2, *reader, QUIET).await, own, "{case}");
        }
    }
    // Nobody finds what was never accepted, in the archive only the owner of the page.
    let waiting = "source_table='doc_entry' AND data->>'text' IN ('Not decided','Refused')";
    assert_eq!(
        (
            w.archive("ada", waiting).await,
            w.archive("bob", waiting).await
        ),
        (2, 0)
    );

    // The page turns private and back. Its facts go with it, like one written in v2.
    let ada = people[0].2;
    call(&w.v2, ada, "fact.record", json!({"id":Id::new_v4(),"page":PLAN,"kind":"note","text":"New","source_ref":format!("page:{PLAN}"),
            "valid_from":"2025-03-01T00:00:00Z"})).await;
    let mut all = shared.to_vec();
    all.insert(1, "New");
    for scope in ["private", "workspace"] {
        let page = call(
            &w.v2,
            ada,
            "page.get",
            json!({"ref":format!("page:{PLAN}")}),
        )
        .await;
        call(
            &w.v2,
            ada,
            "page.save",
            json!({"id":PLAN,"expected":page["rev"],"slug":page["slug"],"title":page["title"],
                "markdown":page["markdown"],"purpose":page["purpose"],"scope":scope}),
        )
        .await;
        for (who, person, reader) in &people {
            let expected: &[&str] = if scope == "workspace" || *person == "ada" {
                &all
            } else {
                &[]
            };
            assert_eq!(
                facts(&w.v2, *reader, PLAN).await,
                expected,
                "{who} {scope} {repaired}"
            );
        }
    }
}
/// The first lines of all facts of a page that somebody may read, by name.
async fn facts(pool: &PgPool, who: Principal, page: &str) -> Vec<String> {
    let Ok(found) = ask(pool, who, "fact.list", json!({"page":page,"history":true})).await else {
        return vec![];
    };
    let mut texts: Vec<_> = found["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            f["text"]
                .as_str()
                .unwrap()
                .split('\n')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    texts.sort();
    texts
}

#[tokio::test]
async fn another_copy_of_v1_is_refused_whatever_is_missing() {
    // Each on its own copy, so that no other difference stands in for the one meant.
    for (sql, counts) in [
        (
            "DELETE FROM doc_version WHERE body_md='Final text'",
            [0, 0, 1],
        ),
        (
            "DELETE FROM doc_version WHERE body_md='Text at release'",
            [0, 0, 1],
        ),
        ("UPDATE key_version SET ciphertext='x'", [1, 0, 0]),
        (
            "INSERT INTO project(slug,name,tier) VALUES('late','Late','firma')",
            [0, 1, 0],
        ),
    ] {
        between_databases(async move |w: World| {
            w.earlier().await;
            assert_eq!(w.rest(true).await["blockers"], json!([]));
            let before = everything(&w.v2).await;
            run(&w.v1, sql).await;
            let report = w.rest(false).await;
            let [other, new, gone] = counts;
            assert_eq!(report["blockers"], json!([format!(
                "this is not the v1 copy that was imported: {other} rows differ, {new} were never imported and {gone} imported ones are missing"
            )]), "{sql}");
            assert_eq!(report["applied"], false, "{sql}");
            assert_eq!(everything(&w.v2).await, before);
        })
        .await;
    }
}

#[tokio::test]
async fn only_the_copy_that_was_previewed_is_applied() {
    between_databases(previewed).await;
}
async fn previewed(w: World) {
    w.earlier().await;
    let before = everything(&w.v2).await;
    let looked = w.rest(true).await;
    let copy = looked["copy"]["digest"].as_str().unwrap().to_owned();
    assert_eq!(w.rest(true).await["apply_with"], looked["apply_with"]);
    let seen = looked["apply_with"].as_str().unwrap().to_owned();
    let apply = async || {
        let report = rest_run(&w.source, &w.v2, Run::Apply(&seen)).await.unwrap();
        (report.applied, report.blockers)
    };
    let refused = async |what: &str| {
        let (applied, why) = apply().await;
        assert!(!applied, "{what}");
        assert_eq!(why.len(), 1, "{what}: {why:?}");
        assert!(why[0].starts_with("this is not the copy that was previewed"));
        assert_eq!(everything(&w.v2).await, before, "{what}");
    };
    // The first import recorded none of these, only the digest can tell.
    for (change, back) in [
        (
            "UPDATE client SET name='Another'",
            "UPDATE client SET name='Client'",
        ),
        (
            "INSERT INTO session(id,token) VALUES('s2','x')",
            "DELETE FROM session WHERE id='s2'",
        ),
        (
            "ALTER TABLE client RENAME note TO remark",
            "ALTER TABLE client RENAME remark TO note",
        ),
        ("CREATE TABLE late(id uuid)", "DROP TABLE late"),
    ] {
        run(&w.v1, change).await;
        refused(change).await;
        run(&w.v1, back).await;
    }
    // The same rows in a database with another name.
    closed(&w.v1).await;
    let name = w.source.rsplit_once('/').unwrap().1;
    let other = format!("{name}_b");
    renamed(&w.v2, name, &other).await;
    let moved = rest_run(&w.source.replace(name, &other), &w.v2, Run::Apply(&seen))
        .await
        .unwrap();
    assert!(!moved.applied && moved.blockers[0].starts_with("this is not the copy"));
    renamed(&w.v2, &other, name).await;
    assert_eq!(everything(&w.v2).await, before);

    assert_eq!(apply().await, (true, vec![]));
    let done = everything(&w.v2).await;
    let v1 = PgPool::connect(&w.source).await.unwrap();
    run(&v1, "INSERT INTO client(name) VALUES('Another')").await;
    let later = w.rest(false).await;
    assert_eq!(later["applied"], false);
    let why = later["blockers"][0].as_str().unwrap();
    assert!(why.starts_with(&format!(
        "this workspace was already repaired from copy {copy}"
    )));
    assert_eq!(everything(&w.v2).await, done);
}
/// Waits until the last connection to it is gone. The pools have to be [`closed`] before.
async fn renamed(server: &PgPool, from: &str, to: &str) {
    nobody_left(server, "datname", from).await;
    run(server, &format!("ALTER DATABASE {from} RENAME TO {to}")).await;
}
/// `close` alone can leave a connection open for as long as the pool lives: one that comes back to the
/// pool while `close` waits for it. A second call finds it.
async fn closed(pool: &PgPool) {
    pool.close().await;
    while pool.size() > 0 {
        pool.close().await;
    }
}
/// The server needs a moment to end a session. If one stays, say whose it is.
async fn nobody_left(server: &PgPool, column: &str, name: &str) {
    let sql = format!(
        "SELECT concat_ws(' | ',pid,backend_type,application_name,state,backend_start,left(query,200)) FROM pg_stat_activity WHERE {column}=$1"
    );
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let left: Vec<String> = sqlx::query_scalar(&sql)
            .bind(name)
            .fetch_all(server)
            .await
            .unwrap();
        if left.is_empty() {
            return;
        }
        assert!(Instant::now() < until, "still in {name}: {left:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
#[tokio::test]
async fn a_closed_pool_holds_no_session() {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
    let options: PgConnectOptions = url.parse().unwrap();
    let server = PgPool::connect_with(options.clone()).await.unwrap();
    let name = format!("zack-test-{}", Id::new_v4().simple());
    // Its connection is on the way back for longer than usual.
    let pool = PgPoolOptions::new()
        .after_release(|_, _| {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                Ok(true)
            })
        })
        .connect_with(options.application_name(&name))
        .await
        .unwrap();
    run(&pool, "SELECT 1").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    closed(&pool).await;
    nobody_left(&server, "application_name", &name).await;
}

/// The columns that v2 holds itself, unless the import changed the value. Everything else has to be in
/// the archive as it was, so a new column of v1 that somebody forgets makes this test fail.
const HELD: &[(&str, &str)] = &[
    (
        "actor",
        "id created_at kind handle name slack_user_id autonomy_preset action_policy capability_profile",
    ),
    ("project", "id created_at slug name tier note archived_at"),
    (
        "task",
        "id created_at updated_at num title body project_id priority status assignee_id creator_id planned_on due_on options selections answer blocker tags trashed_at",
    ),
    ("task_link", "id created_at from_id to_id kind"),
    ("comment", "id created_at task_id author_id kind body"),
    (
        "doc",
        "id created_at updated_at updated_by body_md stand_md agent_notes project_id draft archived_at",
    ),
    // v2 has only one time of a version, so the other one is always there.
    (
        "doc_version",
        "id doc_id title body_md stand_md agent_notes actor_id at",
    ),
    (
        "doc_entry",
        "id created_at doc_id at kind text source source_ref quote said_by review_state actor_id",
    ),
    (
        "crm_contact",
        "id created_at updated_at archived_at project_id created_by owner_id next_task_id name company email phone stage notes",
    ),
    (
        "crm_interaction",
        "id created_at occurred_at contact_id actor_id kind title summary",
    ),
];
/// Left in v1 on purpose, so the report has to name them.
const LEFT: &[(&str, &str)] = &[
    (
        "actor",
        "user_id invite_email worker_delivery run_default workspace_run_default wake_after wake_enabled",
    ),
    ("task", "uncertain_run_id run_preference previous_run"),
];
fn listed(list: &[(&str, &str)], table: &str, column: &str) -> bool {
    list.iter()
        .any(|(t, columns)| *t == table && columns.split(' ').any(|c| c == column))
}

#[tokio::test]
async fn every_other_column_is_in_the_archive_as_it_was() {
    // Nothing, what looks like nothing, and something.
    for values in [
        ["NULL"; 5],
        ["0", "false", "''", "'{}'", "'[]'"],
        ["7", "true", "'x'", "'{x}'", "'{\"x\":0}'"],
    ] {
        between_databases(async move |w: World| arrives(w, values).await).await;
    }
}
async fn arrives(w: World, values: [&str; 5]) {
    run(&w.v1, "ALTER TABLE doc ADD COLUMN later integer; UPDATE event SET after='{}' WHERE summary='Task done';
        UPDATE actor SET invite_email=handle||'@example.test' WHERE kind='human'").await;
    let columns: Vec<(String, String, String, bool)> = sqlx::query_as(
        "SELECT table_name::text,column_name::text,data_type::text,is_nullable='YES' FROM information_schema.columns
         WHERE table_schema='public' AND table_name=ANY($1)",
    )
    .bind(HELD.iter().map(|(t, _)| *t).collect::<Vec<_>>())
    .fetch_all(&w.v1)
    .await
    .unwrap();
    for (table, column, kind, nullable) in &columns {
        // An agent needs its person, and v1 allows three words and NULL here.
        let fixed = [("actor", "owner_id"), ("project", "health")];
        if fixed.contains(&(table.as_str(), column.as_str()))
            || listed(HELD, table, column)
            || listed(LEFT, table, column)
        {
            continue;
        }
        let [number, yes, text, list, json] = values;
        let value = match kind.as_str() {
            "integer" | "bigint" | "real" | "double precision" | "numeric" => number,
            "boolean" => yes,
            "text" => text,
            "ARRAY" => list,
            "jsonb" => json,
            _ if number == "NULL" => "NULL",
            _ => continue,
        };
        if value != "NULL" || *nullable {
            run(&w.v1, &format!("UPDATE {table} SET {column}={value}")).await;
        }
    }
    let report = w.import().await;
    let mut source = w.v1.acquire().await.unwrap();
    sqlx::query("SET TIME ZONE 'UTC'")
        .execute(&mut *source)
        .await
        .unwrap();
    for (table, _) in HELD {
        let rows: Vec<Value> = sqlx::query_scalar(&format!("SELECT to_jsonb(t) FROM {table} t"))
            .fetch_all(&mut *source)
            .await
            .unwrap();
        assert!(!rows.is_empty(), "{table}");
        for mut row in rows {
            let id = row["id"].as_str().unwrap().to_owned();
            let (taken, mut kept): (bool, Option<Value>) = sqlx::query_as(
                "SELECT EXISTS(SELECT FROM migration_map WHERE source_table=$1 AND source_id=$2),
                    (SELECT data FROM legacy_records WHERE source_table=$1 AND source_id=$2)",
            )
            .bind(table)
            .bind(&id)
            .fetch_one(&w.v2)
            .await
            .unwrap();
            // What did not come over is in the archive whole. A value that v2 has in another form can
            // be there beside it, then as it was.
            let own = |c: &str| taken && listed(HELD, table, c);
            if let Some(Value::Object(kept)) = &mut kept {
                kept.retain(|c, v| !own(c) || *v != row[c.as_str()]);
            }
            row.as_object_mut()
                .unwrap()
                .retain(|c, _| !listed(LEFT, table, c) && !own(c));
            assert_eq!(kept, Some(row), "{table} {id}");
        }
    }
    let left = &report["rest"]["not_possible"];
    let rows = |reason: &str, name: &str| left[reason][name].clone();
    assert_eq!(
        rows(
            "sessions, tokens and sign-in stay in v1",
            "actor.invite_email"
        ),
        3
    );
    assert_eq!(
        rows(
            "state of machines and agent sessions is over",
            "actor.wake_after"
        ),
        4
    );
    assert_eq!(
        rows(
            "it stands beside the changes that say who may read an event",
            "event.after"
        ),
        1
    );
}

/// Values the import cuts, trims, reorders, replaces or drops: table, end of the id, column, value.
const CHANGED: &[(&str, &str, &str, &str)] = &[
    ("task", "30%001", "title", "'  Blanks around  '"),
    ("task", "30%001", "body", "'  '"),
    ("task", "30%001", "tags", "'{ui,bug}'"),
    ("task", "30%001", "options", "'{\"\",b}'"),
    ("task", "30%001", "selections", "'{}'"),
    ("task", "30%001", "answer", "' '"),
    ("task", "30%001", "blocker", "''"),
    ("task", "30%001", "trashed_at", "'2025-02-03Z'"),
    ("task", "30%004", "title", "' '||repeat('a',200)"),
    ("task", "30%004", "tags", "array[repeat('b',200)]"),
    ("task", "30%003", "trashed_at", "NULL"),
    ("task", "30%005", "title", "'Draft '"),
    ("task", "30%005", "body", "'  '||repeat('long ',1000)"),
    ("task", "30%005", "tags", "'{\" bug\"}'"),
    ("doc", "40%001", "stand_md", "E'The state \\n'"),
    ("doc", "40%001", "body_md", "E'The body \\n'"),
    ("doc", "40%002", "stand_md", "''"),
    ("doc", "40%002", "agent_notes", "' '"),
    (
        "doc_version",
        "41%01",
        "title",
        "repeat('a',180)||'ENDMARK'",
    ),
    ("doc_version", "41%01", "stand_md", "E'Early \\n'"),
    ("doc_version", "41%01", "agent_notes", "''"),
    (
        "doc_version",
        "41%01",
        "created_at",
        "'2025-01-02 00:00:01Z'",
    ),
    ("doc_entry", "42%001", "source", "''"),
    ("doc_entry", "42%001", "source_ref", "' '"),
    ("doc_entry", "42%001", "quote", "''"),
    ("doc_entry", "42%001", "said_by", "''"),
    ("key_bundle", "00%b", "name", "'Große Schlüssel'"),
    ("key_bundle", "00%b", "purpose", "''"),
    ("key_bundle", "00%b", "rotation_url", "' '"),
];
#[tokio::test]
async fn what_the_import_changes_is_in_the_archive_as_it_was() {
    between_databases(changed).await;
}
async fn changed(w: World) {
    run(
        &w.v1,
        "UPDATE doc SET agent_notes='Notes' WHERE slug='handbuch';
         INSERT INTO doc_version(id,doc_id,title,body_md,actor_id,at,created_at) VALUES
            ('41000000-0000-4000-8000-0000000000f1','40000000-0000-4000-8000-000000000001','Handbuch','Second','10000000-0000-4000-8000-000000000001','2025-01-02 10:00Z','2025-01-02 10:02Z'),
            ('41000000-0000-4000-8000-0000000000f2','40000000-0000-4000-8000-000000000001','Handbuch','First','10000000-0000-4000-8000-000000000001','2025-01-02 10:00Z','2025-01-02 10:01Z')",
    )
    .await;
    for (table, id, column, value) in CHANGED {
        let sql = format!("UPDATE {table} SET {column}={value} WHERE id::text LIKE '{id}'");
        let done = sqlx::raw_sql(&sql).execute(&w.v1).await.unwrap();
        assert_eq!(done.rows_affected(), 1, "{sql}");
    }
    let mut source = w.v1.acquire().await.unwrap();
    sqlx::query("SET TIME ZONE 'UTC'")
        .execute(&mut *source)
        .await
        .unwrap();
    // The relation between the fourth and the first issue is turned around in v2.
    let turned = [
        ("task_link", "31%003", "from_id", ""),
        ("task_link", "31%003", "to_id", ""),
    ];
    let report = w.import().await;
    for repaired in [false, true] {
        if repaired {
            as_first_released(&w.v2).await;
            run(&w.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
            assert_eq!(w.rest(false).await["applied"], true);
        }
        for (table, id, column, _) in CHANGED.iter().chain(&turned) {
            let was: (String, Value) = sqlx::query_as(&format!(
                "SELECT id::text,to_jsonb(t)->'{column}' FROM {table} t WHERE id::text LIKE '{id}'"
            ))
            .fetch_one(&mut *source)
            .await
            .unwrap();
            let kept: Option<Value> = sqlx::query_scalar(
                "SELECT data->$3 FROM legacy_records WHERE source_table=$1 AND source_id=$2",
            )
            .bind(table)
            .bind(&was.0)
            .bind(column)
            .fetch_optional(&w.v2)
            .await
            .unwrap()
            .flatten();
            assert_eq!(kept, Some(was.1), "{table}.{column} repaired {repaired}");
        }
        // What came over whole is not there a second time.
        let twice = "SELECT count(*) FROM legacy_records WHERE (source_table='doc_version' AND data?'actor_id')
            OR (source_table='comment' AND source_id LIKE '32%001' AND data?'body') OR (source_table='project' AND data?'name')";
        assert_eq!(count(&w.v2, twice).await, 0);
        // Names of key collections are for their owner, and nothing about the keys is there.
        let keys = "source_table='key_bundle'";
        assert_eq!(w.archive("ada", keys).await, 1);
        assert_eq!(w.archive("bob", keys).await, 0);
        let inside = "SELECT count(*) FROM legacy_records WHERE source_table='key_bundle' AND data?|array['variables','machines','standing','aliases','rules']";
        assert_eq!(count(&w.v2, inside).await, 0);
        if !repaired {
            let order: Vec<String> = sqlx::query_scalar(
                "SELECT markdown FROM page_versions WHERE markdown IN ('First','Second') ORDER BY rev",
            )
            .fetch_all(&w.v2)
            .await
            .unwrap();
            assert_eq!(order, ["First", "Second"]);
        }
    }
    let left = &report["rest"]["not_possible"];
    let sign_in = &left["sessions, tokens and sign-in stay in v1"];
    assert_eq!(
        (&sign_in["removed_login.email"], &sign_in["user"]),
        (&json!(1), &json!(2))
    );
    let keys = &left["stored keys and who used them stay in v1"];
    assert_eq!(keys["key_bundle.standing"], 1);
}

#[tokio::test]
async fn the_preview_of_an_import_shows_no_zero_it_does_not_know() {
    between_databases(async |w: World| {
        const UNKNOWN: &str = "not known in the preview";
        let mut found = vec![];
        for target in [None, Some(&w.v2)] {
            let preview = migrate_v1(&w.source, target, true, Some(KEK), None)
                .await
                .unwrap();
            let rest = json!(preview)["rest"].take();
            for name in ["archive", "held_back", "not_possible", "removed_secrets"] {
                assert_eq!(rest[name], UNKNOWN, "{name}");
            }
            let kinds = rest["kinds"].as_object().unwrap().clone();
            assert_eq!(kinds.len(), 7);
            for (name, kind) in &kinds {
                for number in [
                    "taken_over",
                    "already_there",
                    "changed_in_v2",
                    "archive_only",
                ] {
                    assert_eq!(kind[number], UNKNOWN, "{name} {number}");
                }
            }
            found.push(kinds);
        }
        let done = w.import().await;
        for (name, kind) in done["rest"]["kinds"].as_object().unwrap() {
            assert!(kind["taken_over"].is_u64(), "{name}");
            for kinds in &found {
                assert_eq!(kinds[name]["found"], kind["found"], "{name}");
            }
        }
        assert!(done["rest"]["archive"]["client"]["written"].is_u64());
    })
    .await;
}

#[tokio::test]
async fn search_finds_what_the_repair_wrote_and_keeps_private_things_private() {
    // With a new import, one that was repaired, and one from before the search tables of 0020 to 0023.
    for way in ["import", "repair", "deploy"] {
        between_databases(async move |w: World| searched(w, way).await).await;
    }
}
async fn searched(w: World, way: &str) {
    run(
        &w.v1,
        "UPDATE doc SET verified_at='2025-02-11Z' WHERE slug='geheim'",
    )
    .await;
    match way {
        "import" => {
            w.import().await;
        }
        "repair" => w.earlier().await,
        _ => {
            before_the_release(&w).await;
            deploy(&w, &migrations()).await.unwrap();
        }
    }
    if way != "import" {
        assert_eq!(w.rest(false).await["applied"], true, "{way}");
    }
    let bob = signed_in(&w.v2, "bob").await;
    let mut readers = vec![("bob", bob)];
    for who in ["ada", "ada-agent"] {
        readers.push((who, signed_in(&w.v2, who).await));
    }
    let id =
        async |sql: &str| -> String { sqlx::query_scalar(sql).fetch_one(&w.v2).await.unwrap() };
    let done = id("SELECT id::text FROM comments WHERE body LIKE 'Done on%'").await;
    let resolved = id("SELECT id::text FROM comments WHERE body LIKE 'Resolved on%'").await;
    let verified =
        id("SELECT id::text FROM memory_facts WHERE text LIKE 'Verified on 2025-01-09%'").await;
    let quiet =
        id("SELECT id::text FROM memory_facts WHERE text LIKE 'Verified on 2025-02-11%'").await;
    for (query, what, private) in [
        ("Done on 2025-02-05", done.as_str(), false),
        ("Resolved on 2025-02-03", &resolved, false),
        ("Verified on 2025-01-09", &verified, false),
        ("Verified on 2025-02-11", &quiet, true),
        ("Final text", PLAN, false),
        ("For me only", "40000000-0000-4000-8000-000000000002", true),
        ("Trash", "30000000-0000-4000-8000-000000000003", true),
        ("Backlog", "30000000-0000-4000-8000-000000000004", false),
    ] {
        for (who, reader) in &readers {
            let found = call(&w.v2, *reader, "search", json!({"query":query})).await;
            // The third issue is archived, so nobody finds it.
            let expected = !private || *who == "bob" && query != "Trash";
            assert_eq!(
                found.to_string().contains(what),
                expected,
                "{way}: {who} looks for {query}"
            );
        }
    }
    // Every document has its terms, and nothing the repair wrote waits for its document.
    let missing = "SELECT count(*) FROM search_documents d WHERE NOT EXISTS (SELECT FROM search_postings p WHERE p.document_id=d.id)";
    assert_eq!(count(&w.v2, missing).await, 0, "{way}");
    let waiting = "SELECT count(*) FROM search_sources s JOIN migration_map m ON m.target_ref=s.kind||':'||s.object_id
        WHERE m.source_table IN ('task#done','comment#resolved','doc#verified') AND s.rev IS DISTINCT FROM s.document_rev";
    assert_eq!(count(&w.v2, waiting).await, 0, "{way}");
}

#[tokio::test]
async fn a_suggestion_does_not_carry_a_private_page_out() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "INSERT INTO doc_suggestion(doc_id,author_id,recipient_id,title,base) VALUES
                ('40000000-0000-4000-8000-000000000002','10000000-0000-4000-8000-000000000003',
                 '10000000-0000-4000-8000-000000000002','Louder page','{\"title\":\"Quiet page\"}')",
        )
        .await;
        let private = "SELECT count(*) FROM proposals WHERE frozen_input::text LIKE '%For me only%'";
        let fresh = w.import().await;
        assert_eq!(count(&w.v2, private).await, 0);
        assert_eq!(fresh["rest"]["kinds"]["page suggestions"]["archive_only"]["the page is private"], 1);
        for who in ["ada", "ada-agent"] {
            let who = signed_in(&w.v2, who).await;
            let open = call(&w.v2, who, "proposal.list", json!({})).await;
            assert!(!open.to_string().contains("For me only"));
        }
        // Its owner finds it in the archive.
        let louder = "source_table='doc_suggestion' AND data->>'title'='Louder page'";
        assert_eq!(w.archive("bob", louder).await, 1);
        assert_eq!(w.archive("ada", louder).await, 0);

        // The same for a page that somebody made private since.
        as_first_released(&w.v2).await;
        run(&w.v2, &format!("BEGIN;{REPAIR};COMMIT;UPDATE pages SET scope='private' WHERE slug='handbuch'")).await;
        let later = w.rest(false).await;
        assert_eq!(later["applied"], true);
        assert_eq!(later["kinds"]["page suggestions"]["changed_in_v2"], 1);
        assert_eq!(count(&w.v2, "SELECT count(*) FROM proposals WHERE kind='suggestion'").await, 1);
        assert_eq!(count(&w.v2, private).await, 0);
    })
    .await;
}

#[tokio::test]
async fn suggestions_for_one_page_arrive_as_one() {
    for repaired in [false, true] {
        between_databases(async move |w: World| joined(w, repaired).await).await;
    }
}
async fn joined(w: World, repaired: bool) {
    // In this order: two notes, a text that rewrites what an earlier one rewrites, a third note.
    run(
        &w.v1,
        &format!(
            "INSERT INTO doc_suggestion(id,created_at,doc_id,author_id,recipient_id,agent_notes,body_md,base,reason) VALUES
                ('61000000-0000-4000-8000-000000000011',now()+interval '1 s','{PLAN}','{AGENT}','{ADA}','Note one',NULL,'{{\"agentNotes\":null}}','Wants the first'),
                ('61000000-0000-4000-8000-000000000012',now()+interval '2 s','{PLAN}','{BOB}','{ADA}','Note two',NULL,'{{\"agentNotes\":null}}',E'Wants\n the second'),
                ('61000000-0000-4000-8000-000000000013',now()+interval '3 s','{PLAN}','{BOB}','{ADA}',NULL,'Worse text','{{\"bodyMd\":\"Final text\"}}','No'),
                ('61000000-0000-4000-8000-000000000014',now()+interval '4 s','{PLAN}','{BOB}','{ADA}','Note three',NULL,'{{\"agentNotes\":null}}',NULL),
                ('61000000-0000-4000-8000-000000000015',now()+interval '5 s','{PLAN}','{AGENT}','{BOB}','For Bob to decide',NULL,'{{\"agentNotes\":null}}',NULL)"
        ),
    )
    .await;
    if repaired {
        w.earlier().await;
        let looked = w.rest(true).await;
        let done = w.rest(false).await;
        assert_eq!(done["applied"], true);
        for part in ["kinds", "archive", "not_possible"] {
            assert_eq!(looked[part], done[part], "{part}");
        }
    } else {
        w.import().await;
    }
    let again = json!(repair(&w.source, &w.v2, false).await.unwrap());
    let clash = "it contradicts an earlier suggestion for the same page";
    let told = &again["kinds"]["page suggestions"];
    let stale = "the page had already changed in v1";
    assert_eq!(
        (&told["found"], &told["already_there"]),
        (&json!(8), &json!(6))
    );
    assert_eq!(told["archive_only"], json!({clash:1,stale:1}));
    assert_eq!(again["not_possible"][clash], json!({"doc_suggestion":1}));
    let written = again["archive"].as_object().unwrap().values();
    assert!(written.into_iter().all(|a| a["written"] == 0));
    assert_eq!(told["taken_over"], 0);
    let left = "source_table='doc_suggestion' AND data->>'body_md'='Worse text'";
    assert_eq!(w.archive("ada", left).await, 1);

    // One for each person who decides. What two people wrote is only for the one it was written to.
    // What an agent wrote alone, its person sees as well, as everywhere.
    let of = async |who: &str| {
        let who = signed_in(&w.v2, who).await;
        let subject = json!({"subject":format!("page:{PLAN}")});
        let mut open = call(&w.v2, who, "proposal.list", subject).await["items"].take();
        let open = std::mem::take(open.as_array_mut().unwrap()).into_iter();
        let (own, rest): (Vec<_>, Vec<_>) = open.partition(|p| p["reviewer"] == json!(who.actor));
        (own, rest)
    };
    let counted = |(own, rest): (Vec<Value>, Vec<Value>)| (own.len(), rest.len());
    assert_eq!(counted(of("ada").await), (1, 1));
    assert_eq!(counted(of("bob").await), (1, 0));
    let agents = of("ada-agent").await.1;
    assert_eq!(agents.len(), 1, "{agents:?}");
    assert!(agents[0].to_string().contains("For Bob to decide"));
    let one = of("ada").await.0.remove(0);
    let text = "Better text\n\n## Agent notes\n\nNote one\n\nNote two\n\nNote three";
    assert_eq!(one["input"]["markdown"], text, "{one}");
    assert_eq!(
        one["evidence"]["note"],
        "4 suggestions from Zack v1:\n@ada-agent: Clearer\n@ada-agent: Wants the first\n@bob: Wants the second\n@bob: the notes for agents"
    );
    let ada = signed_in(&w.v2, "ada").await;
    let approve = json!({"id":one["id"],"expected":one["rev"],"decision":"approve"});
    call(&w.v2, ada, "proposal.resolve", approve).await;
    let page = call(
        &w.v2,
        ada,
        "page.get",
        json!({"ref":format!("page:{PLAN}")}),
    )
    .await;
    assert_eq!(page["markdown"], text);
    assert_eq!(w.rest(false).await["kinds"]["page suggestions"], *told);
}

#[tokio::test]
async fn backlog_nobody_touched_gets_two_weeks_once() {
    for repaired in [false, true] {
        between_databases(async move |w: World| backlog(w, repaired).await).await;
    }
}
async fn backlog(w: World, repaired: bool) {
    // 4 is in the seed. 14 was changed by a person, 15 by an agent, 16 has time, the last is overdue.
    run(
        &w.v1,
        &format!(
            "INSERT INTO task(id,num,title,priority,status,creator_id,expires_at) SELECT
                ('30000000-0000-4000-8000-0000000000'||n)::uuid,n,'Later '||n,'mid','backlog','{ADA}',
                now()+CASE n WHEN 16 THEN interval '30 days' ELSE interval '1 day' END FROM generate_series(14,17) n"
        ),
    )
    .await;
    let left = "SELECT count(*) FROM issues WHERE status='backlog' AND expires_at BETWEEN now()+interval '13 days 23 hours' AND now()+interval '14 days'";
    let kind = |report: &Value| report["kinds"]["backlog dates"].clone();
    let time = "it has more than 14 days left";
    if !repaired {
        w.import().await;
        assert_eq!(count(&w.v2, left).await, 4);
        let again = kind(&w.rest(false).await);
        assert_eq!(
            (&again["found"], &again["already_there"]),
            (&json!(5), &json!(4))
        );
        assert_eq!(again["archive_only"], json!({time:1}));
        return;
    }
    w.earlier().await;
    run(
        &w.v2,
        "UPDATE issues SET expires_at=now()+interval '30 days' WHERE number=16;
        UPDATE issues SET expires_at=now()-interval '1 hour' WHERE number=17",
    )
    .await;
    for (who, number) in [("ada", 14), ("ada-agent", 15)] {
        let who = signed_in(&w.v2, who).await;
        let id = format!("30000000-0000-4000-8000-0000000000{number}");
        let patch = json!({"id":id,"expected":"1","patch":{"title":"Changed"},
            "evidence":{"note":"Clearer","source_ref":format!("issue:{id}")}});
        let changed = ask(&w.v2, who, "issue.update", patch).await;
        assert!(changed.is_ok(), "{number}: {changed:?}");
    }
    let looked = w.rest(true).await;
    assert_eq!(count(&w.v2, left).await, 0);
    let done = w.rest(false).await;
    assert_eq!(kind(&looked), kind(&done));
    let expected = json!({"found":5,"taken_over":2,"already_there":0,"changed_in_v2":2,"archive_only":{time:1}});
    assert_eq!(kind(&done), expected);
    let who = format!("{left} AND number IN (4,15)");
    assert_eq!((count(&w.v2, left).await, count(&w.v2, &who).await), (2, 2));
    // Once: whatever time is left later, no run adds to it.
    run(
        &w.v2,
        "UPDATE issues SET expires_at=now()+interval '1 day' WHERE number=4",
    )
    .await;
    assert_eq!(kind(&w.rest(false).await)["already_there"], 2);
    assert_eq!(count(&w.v2, left).await, 1);
}

/// The old backlog comes in the way this workspace keeps its own.
#[tokio::test]
async fn old_backlog_gets_no_end_where_nothing_expires() {
    between_databases(async |w: World| {
        let looked = migrate_v1(&w.source, Some(&w.v2), true, Some(KEK), None);
        let workspace = looked.await.unwrap().workspace;
        run(
            &w.v2,
            &format!(
                "INSERT INTO workspaces(id,slug) VALUES('{workspace}','zack');
                 INSERT INTO workspace_parts(workspace_id,id,off) VALUES('{workspace}','{workspace}','{{expiry}}')"
            ),
        )
        .await;
        w.import().await;
        let ends = "SELECT count(*) FROM issues WHERE status='backlog' AND expires_at<'9999-01-01'";
        let stays = "SELECT count(*) FROM issues WHERE status='backlog' AND expires_at>'9999-01-01'";
        assert_eq!(count(&w.v2, ends).await, 0);
        assert!(count(&w.v2, stays).await > 0);
    })
    .await;
}

#[tokio::test]
async fn a_label_that_is_several_becomes_several() {
    for repaired in [false, true] {
        between_databases(async move |w: World| labels(w, repaired).await).await;
    }
}
async fn labels(w: World, repaired: bool) {
    // The trash keeps its labels too. A draft and a choice made in v2 hold theirs together.
    run(
        &w.v1,
        "UPDATE task SET tags='{\"ui, new,,bug\"}' WHERE num IN (2,3);
         UPDATE task SET tags='{\"a,b\"}' WHERE num=4; UPDATE task SET tags='{\"c,d\"}' WHERE num=7",
    )
    .await;
    let names = "SELECT string_agg(i.number||' '||l.name,'|' ORDER BY i.number,l.name) FROM issue_labels x
        JOIN issues i ON i.id=x.issue_id JOIN labels l ON l.id=x.label_id WHERE l.archived_at IS NULL";
    let shown = async || {
        let all: String = sqlx::query_scalar(names).fetch_one(&w.v2).await.unwrap();
        all
    };
    let kind = |report: &Value| report["kinds"]["labels that are several"].clone();
    let draft = json!({"a draft names it":1});
    if repaired {
        w.earlier().await;
        assert_eq!(
            shown().await,
            "1 bug|1 ui|2 ui, new,,bug|3 ui, new,,bug|4 a,b"
        );
        let ada = signed_in(&w.v2, "ada").await;
        let ui: Id = sqlx::query_scalar("SELECT id FROM labels WHERE name='ui'")
            .fetch_one(&w.v2)
            .await
            .unwrap();
        let ab: Id = sqlx::query_scalar("SELECT id FROM labels WHERE name='a,b'")
            .fetch_one(&w.v2)
            .await
            .unwrap();
        let id = "30000000-0000-4000-8000-000000000004";
        let patch = json!({"id":id,"expected":"1","patch":{"labels":[ui,ab]}});
        call(&w.v2, ada, "issue.update", patch).await;
        let looked = w.rest(true).await;
        let done = w.rest(false).await;
        assert_eq!(kind(&looked), kind(&done));
        let expected = json!({"found":3,"taken_over":1,"already_there":0,"changed_in_v2":1,"archive_only":draft});
        assert_eq!(kind(&done), expected);
        assert_eq!(
            shown().await,
            "1 bug|1 ui|2 bug|2 new|2 ui|3 bug|3 new|3 ui|4 a,b|4 ui"
        );
    } else {
        w.import().await;
        assert_eq!(
            shown().await,
            "1 bug|1 ui|2 bug|2 new|2 ui|3 bug|3 new|3 ui|4 a|4 b"
        );
    }
    // The ones that were there are used again, and what v1 had is in the archive.
    let same =
        "SELECT count(*) FROM labels WHERE name IN ('bug','ui','new') AND archived_at IS NULL";
    assert_eq!(count(&w.v2, same).await, 3);
    let was = "source_table='task' AND data->'tags'='[\"ui, new,,bug\"]'";
    assert_eq!(w.archive("ada", was).await, 2);
    let before = everything(&w.v2).await;
    let again = w.rest(false).await;
    assert_eq!(kind(&again)["archive_only"], draft);
    assert_eq!(kind(&again)["taken_over"], 0);
    assert_eq!(everything(&w.v2).await, before);
}

#[tokio::test]
async fn the_archive_keeps_to_the_readers_v1_named() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "INSERT INTO event(at,actor_id,op,entity,entity_id,summary,changes,audience)
             SELECT '2025-02-07Z','10000000-0000-4000-8000-000000000001','idea.note','idea',id,'Heard '||name,
                jsonb_build_array(jsonb_build_object('entity','idea','id',id,'after',jsonb_build_object('text','Heard '||name))),audience
             FROM (VALUES
                ('63000000-0000-4000-8000-000000000001'::uuid,'by nobody','[]'::jsonb),
                ('63000000-0000-4000-8000-000000000002','by a stranger','[\"10000000-0000-4000-8000-0000000000ff\"]'),
                ('63000000-0000-4000-8000-000000000003','by the one who left','[\"10000000-0000-4000-8000-000000000004\"]'),
                ('63000000-0000-4000-8000-000000000004','by an agent','[\"10000000-0000-4000-8000-000000000003\"]'),
                ('63000000-0000-4000-8000-000000000005','by nothing','null'),
                ('63000000-0000-4000-8000-000000000006','by one','[\"10000000-0000-4000-8000-000000000002\",\"10000000-0000-4000-8000-0000000000ff\"]'),
                ('63000000-0000-4000-8000-000000000007','by everybody',NULL)) e(id,name,audience);
             INSERT INTO request(requester_id,owner_id,question,deadline) VALUES
                ('10000000-0000-4000-8000-000000000003','10000000-0000-4000-8000-000000000004','{\"question\":\"Still here?\"}','2025-01-02Z')",
        )
        .await;
        let report = w.import().await;
        let heard = "data->>'summary' LIKE 'Heard%'";
        assert_eq!(count(&w.v2, &format!("SELECT count(*) FROM legacy_records WHERE {heard}")).await, 2);
        assert_eq!(w.archive("ada", heard).await, 1);
        assert_eq!(w.archive("ada", "data->>'summary'='Heard by everybody'").await, 1);
        assert_eq!(w.archive("bob", heard).await, 1);
        assert_eq!(w.archive("bob", "data->>'summary'='Heard by one'").await, 1);
        assert_eq!(count(&w.v2, "SELECT count(*) FROM legacy_records WHERE data::text LIKE '%Still here?%'").await, 0);
        let left = &report["rest"]["not_possible"]["nobody who may read it is left"];
        assert_eq!((&left["event"], &left["request"]), (&json!(5), &json!(1)), "{left}");
    })
    .await;
}

#[tokio::test]
async fn the_archive_tells_nobody_else_about_a_page() {
    between_databases(async |w: World| {
        run(
            &w.v1,
            "UPDATE actor SET role='owner' WHERE handle='bob';
             UPDATE event SET changes=jsonb_set(changes,'{0,before,bodyMd}','\"Said before\"') WHERE summary='Page published';
             INSERT INTO event(at,actor_id,op,entity,entity_id,summary,changes) VALUES
                ('2025-02-09Z','10000000-0000-4000-8000-000000000001','project.update','project','20000000-0000-4000-8000-000000000001','With a page',
                 '[{\"entity\":\"doc\",\"id\":\"40000000-0000-4000-8000-000000000003\",\"after\":{\"draft\":false,\"bodyMd\":\"Said aside\"}}]'),
                ('2025-02-08Z','10000000-0000-4000-8000-000000000001','doc.merge','doc','40000000-0000-4000-8000-000000000003','Two owners',
                 '[{\"entity\":\"doc\",\"id\":\"40000000-0000-4000-8000-000000000003\",\"after\":{\"draft\":false}},
                   {\"entity\":\"doc_entry\",\"id\":\"42000000-0000-4000-8000-000000000001\",\"before\":{\"docId\":\"40000000-0000-4000-8000-000000000002\"},
                    \"after\":{\"docId\":\"40000000-0000-4000-8000-000000000003\"}}]')",
        )
        .await;
        let report = w.import().await;
        for text in ["working-name", "Said before", "shared-name", "Said aside"] {
            let found = format!("data::text LIKE '%{text}%'");
            assert!(w.archive("ada", &found).await > 0, "{text}");
            assert_eq!(w.archive("bob", &found).await, 0, "{text}");
        }
        // Nothing is split, so what concerns the pages of two people reaches neither.
        let both = "data->>'summary'='Two owners'";
        assert_eq!((w.archive("ada", both).await, w.archive("bob", both).await), (0, 0));
        assert_eq!(report["rest"]["not_possible"]["it holds private things of more than one person"]["event"], 1);
        assert!(w.archive("bob", "source_table='event' AND private_to IS NULL").await > 0);
    })
    .await;
}

#[tokio::test]
async fn people_who_left_and_pages_that_moved_in_v2_are_respected() {
    between_databases(async |w: World| {
        w.earlier().await;
        run(
            &w.v2,
            &format!(
                "INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev)
                 SELECT a.workspace_id,a.id,b.id,'part of','page:{PLAN}',1 FROM memory_entities a,memory_entities b
                 WHERE 'page:'||a.object_id='page:{PLAN}' AND 'page:'||b.object_id='{UNLOGGED}'"
            ),
        )
        .await;
        assert!(w.rest(true).await["kinds"]["open requests"]["taken_over"] == 1);
        run(&w.v2, "UPDATE actors SET enabled=false,archived_at=now() WHERE handle='ada-agent'").await;
        let report = w.rest(false).await;
        assert_eq!(report["applied"], true);
        for (kind, found) in [("open requests", 1), ("page suggestions", 2), ("page hierarchy", 1)] {
            assert_eq!(report["kinds"][kind]["changed_in_v2"], found, "{kind}");
        }
        assert_eq!(count(&w.v2, "SELECT count(*) FROM requests").await, 0);
        assert_eq!(count(&w.v2, "SELECT count(*) FROM proposals WHERE kind='suggestion'").await, 0);
        let parents = "SELECT count(*) FROM memory_edges e JOIN memory_entities c ON c.id=e.from_id
            WHERE e.predicate='part of' AND e.archived_at IS NULL AND c.object_id='40000000-0000-4000-8000-000000000003'";
        assert_eq!(count(&w.v2, parents).await, 1);
        // What was asked is not lost.
        assert_eq!(w.archive("ada", "data::text LIKE '%Which port?%'").await, 1);
    })
    .await;
}

#[tokio::test]
async fn an_agent_with_another_person_behind_it_asks_nobody() {
    between_databases(async |w: World| {
        w.earlier().await;
        run(&w.v2, "UPDATE actors SET owner_id=(SELECT id FROM actors WHERE handle='bob') WHERE handle='ada-agent'").await;
        let report = w.rest(false).await;
        assert_eq!(report["kinds"]["open requests"]["changed_in_v2"], 1);
        assert_eq!(count(&w.v2, "SELECT count(*) FROM requests").await, 0);
    })
    .await;
}

#[tokio::test]
async fn the_migration_gives_up_when_somebody_holds_a_table() {
    between_databases(gives_up).await;
}
async fn gives_up(w: World) {
    run(&w.v2, "DROP TABLE legacy_records").await;
    let mut busy = w.v2.begin().await.unwrap();
    sqlx::query("LOCK TABLE pages IN ACCESS SHARE MODE")
        .execute(&mut *busy)
        .await
        .unwrap();
    for sql in [REPAIR.to_owned(), ARCHIVE.to_owned()] {
        if sql.contains("legacy_records") {
            sqlx::query("LOCK TABLE actors IN ROW EXCLUSIVE MODE")
                .execute(&mut *busy)
                .await
                .unwrap();
        }
        let sql = format!("ROLLBACK;BEGIN;{sql};COMMIT;");
        let run = sqlx::raw_sql(&sql).execute(&w.v2);
        let gave_up = tokio::time::timeout(Duration::from_secs(30), run)
            .await
            .expect("it queues in front of the running server")
            .unwrap_err();
        let code = gave_up.as_database_error().and_then(|e| e.code());
        assert_eq!(code.as_deref(), Some("55P03"));
    }
}

/// The workspace of the first released import, before the release with this command.
async fn before_the_release(w: &World) {
    w.import().await;
    as_first_released(&w.v2).await;
    // Written while everybody knew the page by its old name.
    let ada = signed_in(&w.v2, "ada").await;
    let comment = json!({"id":Id::new_v4(),"issue":"30000000-0000-4000-8000-000000000008","body":"See [[working-name]]"});
    call(&w.v2, ada, "issue.comment", comment).await;
    run(
        &w.v2,
        "DROP TABLE IF EXISTS import_before,import_seen,import_links,import_rows,crm_imports;
         DROP TRIGGER search_imported_note ON contact_notes;
         DROP FUNCTION zack_imported_note(),zack_note_document(contact_notes),
             zack_customer_text(contacts),zack_customer_text(companies),zack_customer_text(deals),zack_customer_text(contact_notes);
         DROP TABLE crm_merges,crm_settings,crm_fields,deals,crm_pipelines,companies;
         ALTER TABLE saved_views DROP COLUMN customers;
         ALTER TABLE issues DROP COLUMN about_contacts,DROP COLUMN about_companies,DROP COLUMN about_deals,
             DROP COLUMN task,DROP COLUMN due_time;
         DROP TABLE time_imports,time_locks,time_projects,time_entries,visits,legacy_records,contact_notes,contacts,link_mentions,search_sources,search_postings;
         ALTER TABLE workspaces DROP COLUMN company;
         DROP FUNCTION zack_index_contact,zack_index_mentions,zack_mentions,zack_search_source,zack_search_document CASCADE;
         DROP FUNCTION zack_search_terms;
         DROP INDEX private_issues,private_pages,private_facts,facts_by_source,edges_by_source,entities_by_object;
         DELETE FROM _sqlx_migrations WHERE version IN (9,15,20,21,22,23,25,77,88,101,102,103,104)",
    )
    .await;
}
/// A container that starts, with its own connections, and stops again.
async fn deploy(w: &World, files: &Path) -> Result<(), String> {
    let pool = PgPool::connect_with((*w.v2.connect_options()).clone())
        .await
        .unwrap();
    let result = zack_core::run_migrations(&pool, files).await;
    pool.close().await;
    result.map_err(|e| format!("{e:?}"))
}

#[tokio::test]
async fn the_numbers_are_known_before_the_deployment() {
    between_databases(numbers).await;
}
async fn numbers(w: World) {
    before_the_release(&w).await;
    let before = everything(&w.v2).await;
    let early = w.rest(false).await;
    assert_eq!(early["applied"], false);
    assert!(
        early["blockers"][0].as_str().unwrap().contains("0009"),
        "{early}"
    );
    let tried = rest_run(&w.source, &w.v2, Run::BeforeDeploy).await.unwrap();
    assert_eq!((tried.blockers.len(), tried.applied), (0, false));
    assert_eq!(everything(&w.v2).await, before);
    let held = json!({"facts":0,"links":1,"names":3,"versions":4});
    assert_eq!(json!(tried.newly_held_back), held);

    deploy(&w, &migrations()).await.unwrap();
    let after = rest_run(&w.source, &w.v2, Run::Preview).await.unwrap();
    assert_eq!(json!(after.held_back), held);
    assert_eq!(json!(after.held_back), json!(tried.held_back));
    assert_eq!(json!(after.kinds), json!(tried.kinds));
    assert_eq!(json!(after.archive), json!(tried.archive));
    assert_eq!(json!(after.not_possible), json!(tried.not_possible));
}

#[tokio::test]
async fn a_deployment_that_stopped_half_way_goes_through_the_second_time() {
    between_databases(half_way).await;
}
async fn half_way(w: World) {
    before_the_release(&w).await;
    // The first start got as far as 0009.
    let first = std::env::temp_dir().join(format!("zack-half-way-{}", Id::new_v4().simple()));
    std::fs::create_dir(&first).unwrap();
    for file in std::fs::read_dir(migrations()).unwrap() {
        let file = file.unwrap();
        if !file.file_name().to_string_lossy().starts_with("0025") {
            std::fs::copy(file.path(), first.join(file.file_name())).unwrap();
        }
    }
    let started = deploy(&w, &first).await;
    std::fs::remove_dir_all(&first).unwrap();
    started.unwrap();
    let mut busy = w.v2.begin().await.unwrap();
    sqlx::query("LOCK TABLE actors IN ROW EXCLUSIVE MODE")
        .execute(&mut *busy)
        .await
        .unwrap();
    // It tries again for a minute. This one is stopped before that.
    let started = tokio::time::timeout(Duration::from_secs(5), deploy(&w, &migrations())).await;
    assert!(started.is_err(), "it waits for the lock");
    busy.rollback().await.unwrap();
    // Old texts are held back already, and the command waits for the rest.
    let held = "SELECT count(*) FROM page_versions WHERE NOT audience_verified";
    let half = count(&w.v2, held).await;
    assert!(half > 0);
    let why = w.rest(false).await;
    assert!(
        why["blockers"][0].as_str().unwrap().contains("0025"),
        "{why}"
    );

    deploy(&w, &migrations()).await.unwrap();
    assert_eq!(count(&w.v2, held).await, half);
    assert_eq!(w.rest(false).await["applied"], true);
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}
async fn run(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(sql)
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}
/// Every row of every table.
async fn everything(pool: &PgPool) -> Vec<(String, Option<String>)> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema='public' AND table_type='BASE TABLE' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut all = Vec::new();
    for table in tables {
        let rows = sqlx::query_scalar(&format!(
            "SELECT md5(string_agg(t::text,'|' ORDER BY t::text)) FROM \"{table}\" t"
        ))
        .fetch_one(pool)
        .await
        .unwrap();
        all.push((table, rows));
    }
    all
}
/// Old texts, names and facts of the page an agent began as a draft, with who may read them.
async fn plan(pool: &PgPool) -> Vec<(String, String, bool)> {
    sqlx::query_as(
        "SELECT markdown,scope,audience_verified FROM page_versions WHERE page_id=$1
         UNION ALL SELECT slug,scope,audience_verified FROM page_aliases WHERE page_id=$1
         UNION ALL SELECT split_part(text,E'\n',1),scope,audience_verified FROM memory_facts WHERE page_id=$1 AND source_ref IS NOT NULL
         ORDER BY 1",
    )
    .bind(PLAN.parse::<Id>().unwrap())
    .fetch_all(pool)
    .await
    .unwrap()
}
fn kind(report: &RestReport, name: &str) -> Kind {
    report.kinds[name].clone()
}
fn all_there(found: u64, never: &[&str]) -> Kind {
    Kind {
        found,
        taken_over: found - never.len() as u64,
        archive_only: never.iter().map(|r| ((*r).to_owned(), 1)).collect(),
        ..Kind::default()
    }
}
async fn signed_in(pool: &PgPool, handle: &str) -> Principal {
    let (workspace, actor): (Id, Id) =
        sqlx::query_as("SELECT workspace_id,id FROM actors WHERE handle=$1")
            .bind(handle)
            .fetch_one(pool)
            .await
            .unwrap();
    let connection = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'t','t','') RETURNING id",
    )
    .bind(workspace)
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap();
    Principal {
        workspace,
        actor,
        connection,
        private: true,
    }
}
async fn call(pool: &PgPool, who: Principal, op: &str, input: Value) -> Value {
    ask(pool, who, op, input)
        .await
        .unwrap_or_else(|e| panic!("{op}: {e:?}"))
}
async fn ask(
    pool: &PgPool,
    who: Principal,
    op: &str,
    input: Value,
) -> Result<Value, zack_proto::ErrorCode> {
    let envelope = Envelope {
        input: operation(op)
            .unwrap()
            .parse(input.to_string().as_bytes(), true)
            .unwrap(),
        idempotency_key: Some(Id::new_v4().to_string()),
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    match Core::new(pool.clone(), None)
        .dispatch(who, envelope, deadline)
        .await?
    {
        Output::Public(v) => Ok(v),
        _ => panic!("{op}: unexpected secret"),
    }
}

/// Turn a new import into what the first released importer left behind: nothing in another shape,
/// everything old readable like its page, and the current text as the last old version once more.
async fn as_first_released(pool: &PgPool) {
    run(
        pool,
        "BEGIN; SET LOCAL session_replication_role=replica;
         DELETE FROM comments c USING migration_map m WHERE m.source_table IN ('task#done','comment#resolved') AND m.target_ref='comment:'||c.id;
         DELETE FROM memory_facts f USING migration_map m WHERE m.source_table='doc#verified' AND m.target_ref LIKE '%:'||f.id;
         DELETE FROM memory_edges WHERE predicate='part of';
         DELETE FROM requests; DELETE FROM proposals WHERE kind='suggestion'; DELETE FROM legacy_records;
         DELETE FROM contact_notes; DELETE FROM contacts; DELETE FROM link_mentions WHERE kind='contact'; DELETE FROM search_sources WHERE kind='contact';
         CREATE TEMP TABLE gone ON COMMIT DROP AS SELECT e.id FROM memory_entities e
            WHERE e.kind IN ('contact','contact_note') OR (e.kind='comment' AND NOT EXISTS (SELECT FROM comments c WHERE c.id=e.object_id))
               OR (e.kind='fact' AND NOT EXISTS (SELECT FROM memory_facts f WHERE f.id=e.object_id));
         DELETE FROM search_documents WHERE entity_id IN (SELECT id FROM gone);
         DELETE FROM memory_edges WHERE from_id IN (SELECT id FROM gone) OR to_id IN (SELECT id FROM gone);
         DELETE FROM memory_entities WHERE id IN (SELECT id FROM gone);
         DELETE FROM migration_map WHERE source_table LIKE 'legacy:%' OR source_table LIKE 'crm%' OR source_table IN
            ('task#done','comment#resolved','doc#verified','doc#parent','request','doc_suggestion','task#backlog','task.tags#split','copy');
         UPDATE issues SET expires_at=now()+interval '7 days' WHERE expires_at IS NOT NULL;
         DELETE FROM issue_labels; DELETE FROM labels l WHERE NOT EXISTS
            (SELECT FROM migration_map m WHERE m.source_table='task.tags' AND m.source_id=l.id::text);
         UPDATE labels SET archived_at=NULL,rev=1;
         INSERT INTO issue_labels(workspace_id,issue_id,label_id)
            SELECT workspace_id,split_part(source_id,'/',1)::uuid,split_part(source_id,'/',2)::uuid FROM migration_map WHERE source_table='task#labels';
         UPDATE issues SET rev=1; UPDATE search_sources SET rev=1,document_rev=1 WHERE kind='issue' AND document_rev IS NOT NULL;
         UPDATE search_documents SET source_rev=1 WHERE entity_id IN (SELECT id FROM memory_entities WHERE kind='issue');
         UPDATE page_versions v SET scope='workspace',audience_verified=true FROM pages p WHERE p.id=v.page_id AND p.scope='workspace';
         UPDATE page_aliases v SET scope='workspace',audience_verified=true FROM pages p WHERE p.id=v.page_id AND p.scope='workspace';
         UPDATE memory_facts v SET scope='workspace',audience_verified=true FROM pages p WHERE p.id=v.page_id AND p.scope='workspace';
         UPDATE memory_edges SET scope='workspace',owner_id=NULL,audience_verified=true WHERE predicate='wikilink' AND NOT audience_verified;
         UPDATE page_versions SET rev=4 WHERE page_id='40000000-0000-4000-8000-000000000003' AND rev=3;
         UPDATE pages SET rev=4 WHERE id='40000000-0000-4000-8000-000000000003';
         UPDATE search_documents SET source_rev=4 WHERE entity_id=(SELECT id FROM memory_entities WHERE kind='page' AND object_id='40000000-0000-4000-8000-000000000003');
         DELETE FROM search_postings p WHERE NOT EXISTS (SELECT FROM search_documents d WHERE d.id=p.document_id);
         DELETE FROM search_sources s WHERE s.kind IN ('comment','fact')
            AND NOT EXISTS (SELECT FROM memory_entities e WHERE e.kind=s.kind AND e.object_id=s.object_id);
         UPDATE search_sources SET rev=4,document_rev=4 WHERE object_id='40000000-0000-4000-8000-000000000003';
         INSERT INTO page_versions(workspace_id,id,created_at,page_id,rev,title,slug,markdown,author_id,scope,owner_id,audience_verified)
            SELECT workspace_id,'41000000-0000-4000-8000-000000000013',created_at,page_id,3,title,slug,markdown,author_id,scope,owner_id,true
            FROM page_versions WHERE page_id='40000000-0000-4000-8000-000000000003' AND rev=4;
         INSERT INTO migration_map(workspace_id,source_instance,source_table,source_id,target_ref,digest)
            SELECT id,id::text,'doc_version','41000000-0000-4000-8000-000000000013','page:40000000-0000-4000-8000-000000000003','\\x00' FROM workspaces ON CONFLICT DO NOTHING;
         COMMIT;",
    )
    .await;
}

async fn follows(world: World) {
    let World { v1, v2, source } = world;
    let rest = async |dry: bool| repair(&source, &v2, dry).await;
    let early = rest(false).await.unwrap_err();
    assert!(early.contains("never imported"), "{early}");

    // A new import brings everything at once.
    let fresh = migrate_v1(&source, Some(&v2), false, Some(KEK), None)
        .await
        .unwrap();
    assert_eq!(fresh.blockers, Vec::<String>::new());
    assert!(fresh.applied);
    let archived = "the page was already archived in v1";
    for (name, expected) in [
        ("done dates", all_there(1, &[])),
        ("resolved marks", all_there(1, &[])),
        ("page hierarchy", all_there(3, &[archived])),
        ("verified dates", all_there(2, &[archived])),
        ("open requests", all_there(2, &["its deadline has passed"])),
        (
            "page suggestions",
            all_there(3, &["the page had already changed in v1"]),
        ),
    ] {
        assert_eq!(kind(&fresh.rest, name), expected, "{name}");
    }
    // What v2 has no field for is named, and the last old version is not a second current text.
    assert_eq!(
        fresh.notes["doc.verified_at is in the archive as it was"],
        2
    );
    assert_eq!(
        fresh.notes["last versions that are the current text of their page"],
        1
    );
    let seen = |rows: &[(&str, &str, bool)]| -> Vec<(String, String, bool)> {
        rows.iter()
            .map(|(what, scope, sure)| ((*what).to_owned(), (*scope).to_owned(), *sure))
            .collect()
    };
    assert_eq!(
        plan(&v2).await,
        seen(&[
            ("Agreed", "workspace", true),
            ("Final text", "workspace", true),
            ("First sketch", "private", false),
            ("plan", "workspace", true),
            ("Rough idea", "workspace", true),
            ("shared-name", "private", false),
            ("Text at release", "private", false),
            (
                "Verified on 2025-01-09, to be checked again every 30 days. Carried over from Zack v1.",
                "workspace",
                true
            ),
            ("working-name", "private", false),
        ])
    );
    let unlogged = "SELECT count(*) FROM page_versions WHERE markdown='Before' AND scope='private' AND NOT audience_verified";
    assert_eq!(count(&v2, unlogged).await, 1);
    let before = everything(&v2).await;
    let again = rest(false).await.unwrap();
    assert_eq!((again.changes(), again.applied), (0, true), "{again:?}");
    assert_eq!(everything(&v2).await, before);

    // The same workspace as the first released importer left it, and somebody has worked in it since.
    as_first_released(&v2).await;
    let (ada, bob) = (signed_in(&v2, "ada").await, signed_in(&v2, "bob").await);
    let read = json!({"ref":format!("page:{HANDBUCH}")});
    let page = call(&v2, ada, "page.get", read.clone()).await;
    let edit = json!({"id":HANDBUCH,"expected":page["rev"],"slug":"handbuch","title":"Handbuch","markdown":"Written in v2",
        "purpose":page["purpose"],"scope":"workspace"});
    call(&v2, ada, "page.save", edit).await;

    // Others keep what is public today and the facts: no old text, no other name.
    let epoch = "SELECT access_epoch FROM workspaces";
    let started = count(&v2, epoch).await;
    let held = "SELECT (SELECT count(*) FROM page_versions WHERE NOT audience_verified)*100
        +(SELECT count(*) FROM page_aliases WHERE NOT audience_verified)*10+(SELECT count(*) FROM memory_facts WHERE NOT audience_verified)";
    run(&v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
    // Of the page edited above that includes the text the import ended with.
    assert_eq!(count(&v2, held).await, 530);
    assert_eq!(count(&v2, epoch).await, started + 1);
    let repaired = everything(&v2).await;
    run(&v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
    assert_eq!(everything(&v2).await, repaired);
    let history = json!({"page":PLAN});
    let shown = call(&v2, bob, "page.history", history.clone()).await;
    assert!(!shown.to_string().contains("Text at release"));
    assert!(!shown.to_string().contains("First sketch"));

    // Looking changes nothing, and neither does a run that breaks near its end.
    let dry = rest(true).await.unwrap();
    assert!(dry.dry_run && !dry.applied && dry.changes() > 0);
    assert_eq!(everything(&v2).await, repaired);
    run(&v2, "CREATE FUNCTION stop() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RAISE EXCEPTION ''no''; END';
        CREATE TRIGGER stop BEFORE INSERT ON legacy_records FOR EACH ROW WHEN (NEW.source_table='client') EXECUTE FUNCTION stop()").await;
    let broken = rest(false).await.unwrap_err();
    assert!(broken.contains("archive"), "{broken}");
    assert_eq!(everything(&v2).await, repaired);
    run(&v2, "DROP FUNCTION stop CASCADE").await;

    let done = rest(false).await.unwrap();
    assert_eq!(done.blockers, Vec::<String>::new());
    assert!(done.applied);
    assert_eq!(json!(done.kinds), json!(dry.kinds));
    assert_eq!(json!(done.archive), json!(dry.archive));
    // The suggestion rests on a text that is gone, so what was written in v2 stands.
    let suggestions = kind(&done, "page suggestions");
    assert_eq!((suggestions.taken_over, suggestions.changed_in_v2), (1, 1));
    assert_eq!(
        call(&v2, ada, "page.get", read).await["markdown"],
        "Written in v2"
    );
    let report = json!(done).to_string();
    for text in [
        "Final text",
        "Which port",
        "Client\"",
        "zk_",
        "never-copied",
    ] {
        assert!(!report.contains(text), "{text}");
    }
    assert_eq!(
        plan(&v2).await,
        seen(&[
            ("Agreed", "workspace", true),
            ("Final text", "workspace", true),
            ("Final text", "workspace", true),
            ("First sketch", "private", false),
            ("plan", "workspace", true),
            ("Rough idea", "workspace", true),
            ("shared-name", "private", false),
            ("Text at release", "private", false),
            (
                "Verified on 2025-01-09, to be checked again every 30 days. Carried over from Zack v1.",
                "workspace",
                true
            ),
            ("working-name", "private", false),
        ])
    );
    assert_eq!(count(&v2, unlogged).await, 1);
    let shown = call(&v2, bob, "page.history", history).await.to_string();
    assert!(
        shown.contains("Final text")
            && !shown.contains("Text at release")
            && !shown.contains("First sketch")
    );
    for (sql, expected) in [
        (
            "SELECT count(*) FROM comments c JOIN actors a ON a.id=c.author_id WHERE a.handle='bob'
               AND c.body='Done on 2025-02-05. Carried over from Zack v1.' AND c.created_at='2025-02-05Z'",
            1,
        ),
        (
            "SELECT count(*) FROM comments WHERE body='Resolved on 2025-02-03: the comment by @bob from 2025-02-01. Carried over from Zack v1.'",
            1,
        ),
        (
            "SELECT count(*) FROM memory_edges e JOIN memory_entities c ON c.id=e.from_id JOIN memory_entities p ON p.id=e.to_id
             WHERE e.predicate='part of' AND e.scope='workspace' AND c.object_id='40000000-0000-4000-8000-000000000003'
               AND p.object_id='40000000-0000-4000-8000-000000000001'",
            1,
        ),
        (
            "SELECT count(*) FROM memory_edges e JOIN actors a ON a.id=e.owner_id WHERE e.predicate='part of' AND e.scope='private' AND a.handle='bob'",
            1,
        ),
        // A name from the draft leads nowhere for people who should not know it.
        (
            "SELECT count(*) FROM memory_edges e JOIN memory_entities p ON p.id=e.to_id WHERE e.predicate='wikilink'
               AND e.scope='workspace' AND p.object_id='40000000-0000-4000-8000-000000000003'",
            0,
        ),
        (
            "SELECT count(*) FROM requests WHERE state='pending' AND body::text LIKE '%Which port?%It is free%'",
            1,
        ),
        // Sessions, stored keys and the token in a note never get here.
        (
            "SELECT count(*) FROM legacy_records WHERE data::text ~ 'never-copied|zk_ABC' OR source_table IN ('session','key_version')",
            0,
        ),
        (
            "SELECT count(*) FROM legacy_records WHERE source_table='client' AND data->>'name'='Client' AND private_to IS NULL",
            1,
        ),
    ] {
        assert_eq!(count(&v2, sql).await, expected, "{sql}");
    }
    assert!(done.removed_secrets >= 1);

    // Owners read the archive, people what was theirs alone, agents nothing, and nobody writes.
    let mut runtime = v2.acquire().await.unwrap();
    let mut reads = async |who: &str, sql: &str| -> Result<i64, sqlx::Error> {
        let actor: Id = sqlx::query_scalar("SELECT id FROM actors WHERE handle=$1")
            .bind(who)
            .fetch_one(&v2)
            .await?;
        sqlx::query(
            "SELECT set_config('zack.workspace_id',$1,false),set_config('zack.actor_id',$2,false)",
        )
        .bind(ada.workspace.to_string())
        .bind(actor.to_string())
        .execute(&mut *runtime)
        .await?;
        sqlx::query("SET ROLE zack_runtime")
            .execute(&mut *runtime)
            .await?;
        let rows = sqlx::query_scalar(sql).fetch_one(&mut *runtime).await;
        sqlx::query("RESET ROLE").execute(&mut *runtime).await?;
        rows
    };
    let shared = "SELECT count(*) FROM legacy_records WHERE private_to IS NULL";
    let own = "SELECT count(*) FROM legacy_records WHERE private_to IS NOT NULL";
    assert!(reads("ada", shared).await.unwrap() > 0);
    assert!(reads("ada", own).await.unwrap() > 0);
    assert_eq!(reads("bob", shared).await.unwrap(), 0);
    let quiet = "SELECT count(*) FROM legacy_records WHERE subject='page:40000000-0000-4000-8000-000000000002'";
    assert!(reads("bob", quiet).await.unwrap() > 0);
    assert_eq!(reads("ada", quiet).await.unwrap(), 0);
    let all = "SELECT count(*) FROM legacy_records";
    assert_eq!(reads("ada-agent", all).await.unwrap(), 0);
    let write = "WITH d AS (DELETE FROM legacy_records RETURNING 1) SELECT count(*) FROM d";
    assert!(reads("ada", write).await.is_err());
    drop(runtime);

    // Twice in a row, the second run finds nothing left to do.
    let before = everything(&v2).await;
    let again = rest(false).await.unwrap();
    assert_eq!((again.changes(), again.applied), (0, true), "{again:?}");
    assert_eq!(everything(&v2).await, before);

    // What came over works like anything made in v2.
    let open = call(&v2, ada, "proposal.list", json!({})).await["items"].clone();
    let suggestion = open
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "suggestion")
        .unwrap()
        .clone();
    let approve = json!({"id":suggestion["id"],"expected":suggestion["rev"],"decision":"approve"});
    call(&v2, ada, "proposal.resolve", approve).await;
    let page = call(&v2, bob, "page.get", json!({"ref":format!("page:{PLAN}")})).await;
    assert_eq!(page["markdown"], "Better text");
    // And stays, whatever is run again.
    let last = rest(false).await.unwrap();
    assert_eq!(last.changes(), 0, "{last:?}");

    // Another copy of v1 adds nothing any more, and neither does the import itself.
    run(
        &v1,
        "UPDATE doc SET body_md='Changed in v1' WHERE slug='plan'",
    )
    .await;
    let before = everything(&v2).await;
    let other = rest(false).await.unwrap();
    assert!(!other.applied);
    assert!(
        other.blockers[0].contains("already repaired from copy"),
        "{:?}",
        other.blockers
    );
    let other = migrate_v1(&source, Some(&v2), false, Some(KEK), None)
        .await
        .unwrap();
    assert!(!other.applied);
    assert!(
        other
            .blockers
            .iter()
            .any(|b| b.contains("already repaired from copy")),
        "{:?}",
        other.blockers
    );
    assert_eq!(everything(&v2).await, before);
}

const ADA: &str = "10000000-0000-4000-8000-000000000001";
const AGENT: &str = "10000000-0000-4000-8000-000000000003";
const BOB: &str = "10000000-0000-4000-8000-000000000002";
const QUIET: &str = "40000000-0000-4000-8000-000000000002";
const SEVERAL: &str = "it holds private things of more than one person";
const UNKNOWN: &str = "nothing in it proves whose it is";
const GONE: &str = "nobody who may read it is left";

/// An entry in the history of v1. Without `audience` it was for everybody.
async fn told(v1: &PgPool, entity: &str, id: &str, summary: &str, changes: Value) {
    sqlx::query("INSERT INTO event(at,actor_id,op,entity,entity_id,summary,changes) VALUES('2025-03-01Z',$1::uuid,'x',$2,$3::uuid,$4,$5)")
        .bind(ADA)
        .bind(entity)
        .bind(id)
        .bind(summary)
        .bind(changes)
        .execute(v1)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_archive_says_no_unless_it_is_proven_whose_a_thing_is() {
    for repaired in [false, true] {
        between_databases(async move |w: World| says_no(w, repaired).await).await;
    }
}
async fn says_no(w: World, repaired: bool) {
    let without = w.archive_only(repaired).await;
    const DRAFT: &str = "30000000-0000-4000-8000-000000000009";
    const SERIES: &str = "68000000-0000-4000-8000-000000000001";
    const ASKED: &str = "68000000-0000-4000-8000-000000000002";
    const PROPOSED: &str = "68000000-0000-4000-8000-000000000003";
    const SHARED: &str = "65000000-0000-4000-8000-000000000002";
    const TALK: &str = "65000000-0000-4000-8000-000000000001";
    const NOWHERE: &str = "40000000-0000-4000-8000-0000000000ff";
    run(
        &w.v1,
        &format!(
            "UPDATE actor SET role='owner' WHERE id='{BOB}';
             INSERT INTO task(id,num,title,status,creator_id,created_at,updated_at) VALUES('{DRAFT}',9,'Draft of Bob','draft','{BOB}','2025-02-01Z','2025-02-01Z');
             INSERT INTO meeting_series(id,key,owner_id) VALUES('{SERIES}','bob row series','{BOB}');
             INSERT INTO meeting(id,title,started_at,owner_id,shared_at) VALUES('{SHARED}','all row meeting','2025-02-03Z','{BOB}','2025-02-04Z');
             INSERT INTO request(id,requester_id,owner_id,question,deadline) VALUES('{ASKED}','{ADA}','{BOB}','{{\"question\":\"bob row question\"}}','2025-01-02Z');
             INSERT INTO portfolio_suggestion(id,author_id,recipient_id,op,input,title) VALUES('{PROPOSED}','{ADA}','{BOB}','x','{{}}','bob row suggestion');
             INSERT INTO doc_link(from_doc_id,target_kind,target_doc_id,raw_target) VALUES
                ('{PLAN}','doc','{HANDBUCH}','ada row link'),('{PLAN}','doc','{QUIET}','no row link'),('{QUIET}','doc','{PLAN}','bob row link');
             INSERT INTO doc_suggestion(doc_id,author_id,recipient_id,title,base,merge_doc_id) VALUES('{PLAN}','{ADA}','{ADA}','no row merge','{{}}','{QUIET}');
             INSERT INTO task_link(id,from_id,to_id,kind,created_by) VALUES
                ('31000000-0000-4000-8000-0000000000f1','{DRAFT}','30000000-0000-4000-8000-000000000005','relates','{BOB}')"
        ),
    )
    .await;
    let after = |entity: &str, id: &str, after: Value| json!([{"entity":entity,"id":id,"before":null,"after":after}]);
    for (entity, id, summary, changes) in [
        // A kind that can be private, and nothing that says what it was about.
        ("request", ASKED, "no change 1", json!([])),
        ("portfolio_suggestion", PROPOSED, "no change 2", json!([])),
        ("task", DRAFT, "no change 3", json!([])),
        ("meeting_series", SERIES, "no change 4", json!([])),
        // The same when only something else is left of the changes.
        (
            "request",
            NOWHERE,
            "no change 5",
            after("project", PLAN, json!({})),
        ),
        (
            "doc",
            PLAN,
            "no change 6",
            after("inbox_item", PLAN, json!({})),
        ),
        (
            "doc_entry",
            NOWHERE,
            "no page",
            after("doc_entry", NOWHERE, json!({"docId":NOWHERE})),
        ),
        (
            "task",
            NOWHERE,
            "no task",
            after("task", NOWHERE, json!({"title":"Gone"})),
        ),
        (
            "project",
            PLAN,
            "no meeting",
            after("timeline", PLAN, json!({"meetingId":NOWHERE})),
        ),
        (
            "meeting_series",
            SERIES,
            "bob event series",
            after("meeting_series", SERIES, json!({"ownerId":BOB})),
        ),
        (
            "request",
            ASKED,
            "bob event question",
            after("project", PLAN, json!({})),
        ),
        (
            "task",
            DRAFT,
            "bob event draft",
            after("task", DRAFT, json!({"title":"Draft"})),
        ),
        (
            "meeting",
            TALK,
            "bob event talk",
            after("meeting", TALK, json!({"title":"Talk"})),
        ),
        (
            "project",
            PLAN,
            "bob event deep",
            after("project", PLAN, json!({"note":{"seen":[{"taskId":DRAFT}]}})),
        ),
        (
            "meeting",
            SHARED,
            "all event meeting",
            after("meeting", SHARED, json!({"title":"Talk"})),
        ),
        // A kind nobody knows takes the whole event along. One that stays in v1 is only cut out, but
        // what it names counts.
        (
            "project",
            PLAN,
            "no alien",
            after("alien_widget", NOWHERE, json!({"docId":QUIET})),
        ),
        (
            "task",
            "30000000-0000-4000-8000-000000000001",
            "all event notice",
            json!([
            {"entity":"task","id":"30000000-0000-4000-8000-000000000001","before":null,"after":{"title":"Doing"}},
            {"entity":"inbox_item","id":NOWHERE,"before":null,"after":{"actorId":BOB,"taskId":"30000000-0000-4000-8000-000000000001","kind":"cut out"}}]),
        ),
        (
            "project",
            PLAN,
            "bob event notice",
            after("inbox_item", NOWHERE, json!({"actorId":BOB,"taskId":DRAFT})),
        ),
        (
            "doc_link",
            NOWHERE,
            "no event link",
            after(
                "doc_link",
                NOWHERE,
                json!({"fromDocId":PLAN,"targetDocId":QUIET}),
            ),
        ),
        (
            "doc_suggestion",
            NOWHERE,
            "no event merge",
            after(
                "doc_suggestion",
                NOWHERE,
                json!({"docId":PLAN,"mergeDocId":QUIET}),
            ),
        ),
        (
            "doc",
            PLAN,
            "no event handover",
            json!([{"entity":"doc","id":PLAN,"before":{"ownerId":BOB},"after":{"ownerId":ADA}}]),
        ),
        (
            "task_link",
            NOWHERE,
            "no event drafts",
            after(
                "task_link",
                NOWHERE,
                json!({"fromId":DRAFT,"toId":"30000000-0000-4000-8000-000000000005"}),
            ),
        ),
    ] {
        told(&w.v1, entity, id, summary, changes).await;
    }
    run(
        &w.v2,
        "DELETE FROM migration_map; TRUNCATE workspaces CASCADE",
    )
    .await;
    let left = w.archive_only(repaired).await;
    // Who reads what is the first word of each text.
    for (word, ada, bob) in [("no", 0, 0), ("ada", 1, 0), ("bob", 0, 10), ("all", 3, 3)] {
        let found = format!("data::text ~ '\"{word} (row|event|change|page|task|meeting|alien)'");
        let seen = (
            w.archive("ada", &found).await,
            w.archive("bob", &found).await,
        );
        assert_eq!(seen, (ada, bob), "{word} {repaired}");
    }
    // The recording belongs to the meeting nobody else could open, and so does the link to it.
    for table in ["source", "meeting"] {
        let talk = format!("source_table='{table}' AND data::text ~ 'The talk|Recording'");
        assert_eq!(
            (w.archive("ada", &talk).await, w.archive("bob", &talk).await),
            (0, 1)
        );
    }
    // Everything that reaches nobody is counted.
    let more = |why: &str, table: &str| {
        let number = |report: &Value| report[why][table].as_u64().unwrap_or(0);
        number(&left) - number(&without)
    };
    assert_eq!((more(UNKNOWN, "event"), more(SEVERAL, "event")), (9, 4));
    assert_eq!(
        more(
            "it tells of a kind of thing that this version does not know",
            "event"
        ),
        1
    );
    let cut =
        "SELECT count(*) FROM legacy_records WHERE data::text ~ 'inbox_item|cut out|alien_widget'";
    assert_eq!(count(&w.v2, cut).await, 0);
    for table in ["doc_link", "doc_suggestion", "task_link"] {
        assert_eq!(
            (more(UNKNOWN, table), more(SEVERAL, table)),
            (0, 1),
            "{table}"
        );
    }
}

#[tokio::test]
async fn what_turned_private_in_v2_is_private_in_the_archive() {
    between_databases(async |w: World| {
        const EVE: &str = "66000000-0000-4000-8000-000000000001";
        const OTHER: &str = "69000000-0000-4000-8000-000000000001";
        const TASK: &str = "30000000-0000-4000-8000-000000000002";
        const THEIRS: &str = "40000000-0000-4000-8000-000000000004";
        run(
            &w.v1,
            &format!(
                "UPDATE actor SET role='owner' WHERE id='{BOB}'; UPDATE doc SET owner_id='{BOB}' WHERE id='{THEIRS}';
                 UPDATE task SET title=repeat('T',190)||'bob title',creator_id='{BOB}' WHERE id='{TASK}';
                 UPDATE crm_contact SET role='ada role' WHERE id='{EVE}';
                 INSERT INTO doc_link(from_doc_id,target_kind,target_doc_id,raw_target) VALUES('{PLAN}','doc','{THEIRS}','no link')"
            ),
        )
        .await;
        let after = |entity: &str, id: &str, after: Value| json!([{"entity":entity,"id":id,"before":null,"after":after}]);
        told(&w.v1, "task", TASK, "bob event", after("task", TASK, json!({"title":"x"}))).await;
        told(&w.v1, "comment", OTHER, "bob comment", after("comment", OTHER, json!({"taskId":TASK}))).await;
        told(&w.v1, "crm_contact", EVE, "ada event", after("crm_contact", EVE, json!({"role":"x"}))).await;
        told(&w.v1, "crm_interaction", OTHER, "ada talk", after("crm_interaction", OTHER, json!({"contactId":EVE}))).await;
        told(&w.v1, "project", PLAN, "no two", json!([
            {"entity":"task","id":TASK,"before":null,"after":{}},{"entity":"crm_contact","id":EVE,"before":null,"after":{}}])).await;
        w.earlier().await;
        let contacts = migrate_v1_contacts(&w.source, Some(&w.v2), false).await.unwrap();
        assert!(contacts.applied);
        let seen = async |word: &str| {
            let found = format!("data::text ~ '{word} (title|role|event|comment|talk|link|two)'");
            (w.archive("ada", &found).await, w.archive("bob", &found).await)
        };
        // The contacts brought their part of the archive. Here it was still for both.
        assert_eq!(seen("ada").await, (1, 1));
        run(&w.v2, "DELETE FROM legacy_records; DELETE FROM migration_map WHERE source_table LIKE 'legacy:%'").await;
        run(
            &w.v2,
            &format!(
                "UPDATE issues SET scope='private',rev=rev+1 WHERE id='{TASK}'; UPDATE contacts SET scope='private',rev=rev+1 WHERE id='{EVE}';
                 UPDATE pages SET scope='private',rev=rev+1 WHERE id='{THEIRS}'; DELETE FROM contacts WHERE name='Frank Moor'"
            ),
        )
        .await;
        let report = w.rest(false).await;
        assert_eq!(report["applied"], true, "{report}");
        assert_eq!(seen("ada").await, (3, 0));
        assert_eq!(seen("bob").await, (0, 3));
        assert_eq!(seen("no").await, (0, 0));
        let left = &report["not_possible"];
        assert_eq!((&left[SEVERAL]["event"], &left[SEVERAL]["doc_link"]), (&json!(1), &json!(1)));
        // Gone in v2, so nobody can say whether it was hidden.
        assert_eq!(left[UNKNOWN]["crm_contact"], 1);
    })
    .await;
}

#[tokio::test]
async fn nobody_stands_in_for_the_owner_of_a_private_page() {
    between_databases(async |w: World| {
        const STRANGER: &str = "10000000-0000-4000-8000-0000000000ff";
        // A shared page without its owner goes to the owner of the workspace, as before.
        run(&w.v1, &format!("UPDATE doc SET owner_id='{STRANGER}' WHERE slug='unlogged'")).await;
        w.earlier().await;
        let ada = "SELECT count(*) FROM pages p JOIN actors a ON a.id=p.owner_id WHERE p.slug='unlogged' AND a.handle='ada'";
        assert_eq!(count(&w.v2, ada).await, 1);
        let before = everything(&w.v2).await;
        run(&w.v1, &format!("UPDATE doc SET owner_id='{STRANGER}' WHERE id='{QUIET}'")).await;
        let named = |blockers: &Value| {
            let all = blockers.as_array().unwrap().iter();
            let mut all = all.filter_map(Value::as_str);
            all.any(|b| b.contains(QUIET) && b.contains("nobody knows whose it is"))
        };
        let preview = migrate_v1(&w.source, None, true, Some(KEK), None).await.unwrap();
        assert!(named(&json!(preview.blockers)), "{:?}", preview.blockers);
        for dry in [true, false] {
            let import = migrate_v1(&w.source, Some(&w.v2), dry, Some(KEK), None).await.unwrap();
            assert!(!import.applied && named(&json!(import.blockers)));
            let repair = w.rest(dry).await;
            assert!(repair["applied"] == false && named(&repair["blockers"]), "{repair}");
        }
        assert_eq!(everything(&w.v2).await, before);
    })
    .await;
}

#[tokio::test]
async fn who_left_v2_gets_nothing_from_the_archive() {
    for left in ["enabled=false", "archived_at=now()"] {
        between_databases(async move |w: World| {
            w.earlier().await;
            let bobs = format!("SELECT count(*) FROM legacy_records WHERE private_to='{BOB}'");
            let there = w.rest(true).await["not_possible"][GONE].clone();
            run(
                &w.v2,
                &format!("UPDATE actors SET {left} WHERE handle='bob'"),
            )
            .await;
            let report = w.rest(false).await;
            assert_eq!(report["applied"], true);
            assert_eq!(count(&w.v2, &bobs).await, 0, "{left}");
            assert_eq!(there["meeting"], Value::Null);
            assert_eq!(report["not_possible"][GONE]["meeting"], 1, "{left}");
        })
        .await;
    }
}

#[tokio::test]
async fn a_name_from_before_a_page_turned_private_is_not_public_later() {
    between_databases(async |w: World| {
        w.import().await;
        as_first_released(&w.v2).await;
        let (ada, bob) = (signed_in(&w.v2, "ada").await, signed_in(&w.v2, "bob").await);
        let save = async |slug: &str, scope: &str| {
            let page = call(
                &w.v2,
                ada,
                "page.get",
                json!({"ref":format!("page:{HANDBUCH}")}),
            )
            .await;
            call(
                &w.v2,
                ada,
                "page.save",
                json!({"id":HANDBUCH,"expected":page["rev"],"slug":slug,"title":page["title"],
                "markdown":page["markdown"],"purpose":page["purpose"],"scope":scope}),
            )
            .await;
        };
        save("handbuch", "private").await;
        run(&w.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
        save("renamed", "workspace").await;
        let by = async |who: Principal, name: &str| {
            ask(
                &w.v2,
                who,
                "page.get",
                json!({"ref":format!("wiki:{name}")}),
            )
            .await
            .is_ok()
        };
        assert!(by(bob, "renamed").await);
        assert!(!by(bob, "handbuch").await);
        assert!(by(ada, "handbuch").await);
    })
    .await;
}

#[tokio::test]
async fn a_long_title_is_in_the_archive_whatever_the_text_says() {
    between_databases(async |w: World| {
        let long = format!("{}TASK", "c".repeat(191));
        let cases = [
            ("30000000-0000-4000-8000-000000000002", long.clone(), "Extra\n\nBody"),
            ("30000000-0000-4000-8000-000000000004", format!("{long}\n\nExtra"), "Body"),
        ];
        for (id, title, body) in &cases {
            sqlx::query("UPDATE task SET title=$2,body=$3 WHERE id=$1::uuid")
                .bind(id).bind(title).bind(body).execute(&w.v1).await.unwrap();
        }
        w.import().await;
        for repaired in [false, true] {
            if repaired {
                as_first_released(&w.v2).await;
                run(&w.v2, &format!("BEGIN;{REPAIR};COMMIT;")).await;
                assert_eq!(w.rest(false).await["applied"], true);
            }
            for (id, title, _) in &cases {
                let kept: Option<String> = sqlx::query_scalar("SELECT data->>'title' FROM legacy_records WHERE source_table='task' AND source_id=$1")
                    .bind(id).fetch_one(&w.v2).await.unwrap();
                assert_eq!(kept.as_ref(), Some(title), "{id} {repaired}");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn only_the_database_that_was_named_is_touched() {
    between_databases(async |w: World| {
        w.earlier().await;
        let before = everything(&w.v2).await;
        let here = name_of(&w.v2).await;
        let (name, number) = here.split_once('@').unwrap();
        let go = w.rest(true).await["apply_with"]
            .as_str()
            .unwrap()
            .to_owned();
        for other in [
            format!("{name}_b@{number}"),
            format!("{name}@1{number}"),
            name.to_owned(),
            String::new(),
        ] {
            for run in [Run::Preview, Run::BeforeDeploy, Run::Apply(&go)] {
                let report = migrate_v1_rest(&w.source, &w.v2, &other, run)
                    .await
                    .unwrap();
                assert!(
                    !report.applied
                        && report.workspace.is_none()
                        && report.copy.is_none()
                        && report.apply_with.is_none()
                );
                assert!(
                    report.blockers[0].contains(&here)
                        && report.blockers[0].contains("which was named")
                );
                assert_eq!(report.target.unwrap().database, here);
            }
        }
        assert_eq!(everything(&w.v2).await, before);
        // What a test copy says cannot be applied anywhere.
        assert!(
            rest_run(&w.source, &w.v2, Run::BeforeDeploy)
                .await
                .unwrap()
                .apply_with
                .is_none()
        );

        // The same data in a database with another name: its own preview is needed.
        let (options, second) = ((*w.v2.connect_options()).clone(), format!("{name}_b"));
        closed(&w.v2).await;
        renamed(&w.v1, name, &second).await;
        let moved = PgPool::connect_with(options.clone().database(&second))
            .await
            .unwrap();
        let refused = rest_run(&w.source, &moved, Run::Apply(&go)).await.unwrap();
        assert!(
            !refused.applied
                && refused.blockers[0].contains("not the database it was previewed for")
        );
        assert_eq!(everything(&moved).await, before);
        closed(&moved).await;
        renamed(&w.v1, &second, name).await;
        let back = PgPool::connect_with(options).await.unwrap();
        assert!(
            rest_run(&w.source, &back, Run::Apply(&go))
                .await
                .unwrap()
                .applied
        );
    })
    .await;
}

#[tokio::test]
async fn contacts_come_with_every_way_into_v2() {
    for way in [
        "import",
        "repair",
        "contacts, then repair",
        "repair, then contacts",
        "deploy",
    ] {
        between_databases(async move |w: World| contacts(w, way).await).await;
    }
}
async fn contacts(w: World, way: &str) {
    const EVE: &str = "66000000-0000-4000-8000-000000000001";
    let only = async || {
        let report = migrate_v1_contacts(&w.source, Some(&w.v2), false)
            .await
            .unwrap();
        assert_eq!(report.blockers, Vec::<String>::new(), "{way}");
    };
    if way == "deploy" {
        before_the_release(&w).await;
        let tried = rest_run(&w.source, &w.v2, Run::BeforeDeploy).await.unwrap();
        assert_eq!(kind(&tried, "contacts"), all_there(2, &[]));
        deploy(&w, &migrations()).await.unwrap();
    } else if way == "import" {
        w.import().await;
    } else {
        w.earlier().await;
    }
    let mut stage = "talking";
    if way.starts_with("contacts") {
        only().await;
        // Somebody works on in v2, and v1 says something else by now.
        run(
            &w.v2,
            "UPDATE contacts SET stage='won',rev=rev+1 WHERE name='Eve Stone'",
        )
        .await;
        run(
            &w.v1,
            "UPDATE crm_contact SET notes='Another note' WHERE name='Eve Stone'",
        )
        .await;
        stage = "won";
    }
    if way != "import" {
        let report = w.rest(false).await;
        assert_eq!(report["applied"], true, "{way}: {report}");
        for (name, found) in [("contacts", 2), ("contact notes", 3)] {
            let kind = &report["kinds"][name];
            let there = if way.starts_with("contacts") {
                found
            } else {
                0
            };
            assert_eq!(
                (&kind["found"], &kind["already_there"]),
                (&json!(found), &json!(there)),
                "{way}: {kind}"
            );
        }
    }
    let before = everything(&w.v2).await;
    only().await;
    assert_eq!(everything(&w.v2).await, before, "{way}");

    for (sql, rows) in [
        (format!("SELECT count(*) FROM contacts c JOIN actors a ON a.id=c.owner_id JOIN issues i ON i.id=c.next_id WHERE c.id='{EVE}' AND a.handle='bob' AND i.number=1 AND c.stage='{stage}' AND c.scope='workspace'"), 1),
        // The next step of the other one is a draft. Only who decides about it knows of it.
        ("SELECT count(*) FROM contacts WHERE name='Frank Moor' AND next_id IS NULL AND archived_at='2025-02-03Z'".into(), 1),
        ("SELECT count(*) FROM contact_notes".into(), 3),
        ("SELECT count(*) FROM legacy_records WHERE source_table='crm_contact' AND data->>'role'='Buyer' AND data->>'value_cents'='1250000' AND data->>'stage'='meeting' AND private_to IS NULL".into(), 1),
        ("SELECT count(*) FROM legacy_records WHERE source_table='crm_contact' AND data?'name'".into(), 0),
        ("SELECT count(*) FROM migration_map WHERE source_table LIKE 'crm%'".into(), 5),
    ] {
        assert_eq!(count(&w.v2, &sql).await, rows, "{way}: {sql}");
    }
    // The meeting and the draft are named only for the people they belong to.
    for (filter, ada, bob) in [
        (
            "source_table='crm_interaction' AND data?'meeting_id' AND data->>'meeting_id' IS NOT NULL",
            0,
            1,
        ),
        (
            "source_table='crm_contact' AND data->>'next_task_id' IS NOT NULL",
            1,
            0,
        ),
    ] {
        let seen = (
            w.archive("ada", filter).await,
            w.archive("bob", filter).await,
        );
        assert_eq!(seen, (ada, bob), "{way}: {filter}");
    }
    // Everybody finds an open contact by what was said, nobody an archived one.
    for who in ["ada", "bob", "ada-agent"] {
        let reader = signed_in(&w.v2, who).await;
        for (query, contact, found) in [
            ("Asked for a price", EVE, true),
            ("Met at the fair", EVE, true),
            ("Frank Moor", "66000000-0000-4000-8000-000000000002", false),
        ] {
            let hits = call(&w.v2, reader, "search", json!({"query":query})).await;
            assert_eq!(
                hits.to_string().contains(contact),
                found,
                "{way}: {who} looks for {query}"
            );
        }
    }
}
