//! Set DATABASE_URL to a dedicated local admin database to run this probe.
use sqlx::PgPool;
use std::path::Path;
#[tokio::test]
async fn postgres_inventory_and_tenant_isolation() -> Result<(), Box<dyn std::error::Error>> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return Ok(());
    };
    let pool = PgPool::connect(&url).await?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    for _ in 0..2 {
        zack_core::run_migrations(&pool, &path).await?;
    }
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM information_schema.tables WHERE table_schema='public' AND table_type='BASE TABLE' AND table_name<>'_sqlx_migrations'").fetch_one(&pool).await?;
    // Two more with pgvector: the passages that carry the vectors, and what is still to be read.
    let vectors: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_extension WHERE extname='vector'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(count, 106 + 2 * vectors);
    let forced:i64=sqlx::query_scalar("SELECT count(*) FROM pg_class WHERE relnamespace='public'::regnamespace AND relrowsecurity AND relforcerowsecurity").fetch_one(&pool).await?;
    assert_eq!(forced, 106 + 2 * vectors);
    // An unknown type compares to NULL, which an ordinary check lets pass.
    let mut tx = pool.begin().await?;
    let ws: String = sqlx::query_scalar(
        "INSERT INTO workspaces(slug) VALUES(gen_random_uuid()::text) RETURNING id::text",
    )
    .fetch_one(&mut *tx)
    .await?;
    for (config, accepted) in [
        (r#"{"type":"github"}"#, true),
        (r#"{"type":null}"#, false),
        (r#"{"type":"slack"}"#, false),
        ("{}", false),
    ] {
        sqlx::query("SAVEPOINT one").execute(&mut *tx).await?;
        let result = sqlx::query("INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle) VALUES($1::uuid,'github','1',$2::jsonb,'')")
            .bind(&ws)
            .bind(config)
            .execute(&mut *tx)
            .await;
        match result {
            Ok(_) => assert!(accepted, "{config}"),
            Err(e) => {
                assert!(!accepted, "{config}: {e}");
                assert_eq!(
                    e.as_database_error().unwrap().code().as_deref(),
                    Some("23514")
                );
            }
        }
        sqlx::query("ROLLBACK TO one").execute(&mut *tx).await?;
    }
    tx.rollback().await?;
    let extensions:Vec<(String,String)>=sqlx::query_as("SELECT extname::text,extversion FROM pg_extension WHERE extname IN ('pgcrypto','pg_trgm','vector')").fetch_all(&pool).await?;
    println!("{count} tables, {forced} forced RLS, {extensions:?}");
    for name in ["pgcrypto", "pg_trgm"] {
        assert!(extensions.iter().any(|(s, _)| s == name));
    }
    let embedding:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM information_schema.columns WHERE table_name='search_documents' AND column_name='embedding' AND udt_name='vector')").fetch_one(&pool).await?;
    assert_eq!(embedding, extensions.iter().any(|(s, _)| s == "vector"));
    let mut tx = pool.begin().await?;
    let ids:Vec<String>=sqlx::query_scalar("INSERT INTO workspaces(slug) SELECT gen_random_uuid()::text FROM generate_series(1,2) RETURNING id::text").fetch_all(&mut *tx).await?;
    sqlx::query("SET LOCAL ROLE zack_runtime")
        .execute(&mut *tx)
        .await?;
    for (tenant, n) in [("", 0i64), (ids[0].as_str(), 1)] {
        sqlx::query("SELECT set_config('zack.workspace_id',$1,true)")
            .bind(tenant)
            .execute(&mut *tx)
            .await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workspaces")
                .fetch_one(&mut *tx)
                .await?,
            n
        );
    }
    sqlx::query("INSERT INTO labels(workspace_id,name,color) VALUES ($1::uuid,'test','red')")
        .bind(&ids[0])
        .execute(&mut *tx)
        .await?;
    let error =
        sqlx::query("INSERT INTO labels(workspace_id,name,color) VALUES ($1::uuid,'test','red')")
            .bind(&ids[1])
            .execute(&mut *tx)
            .await
            .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
    tx.rollback().await?;
    Ok(())
}

#[tokio::test]
async fn a_queued_migration_yields_to_readers_and_retries() -> Result<(), Box<dyn std::error::Error>>
{
    competing_migration(false).await
}

#[tokio::test]
async fn a_migration_retries_when_postgres_picks_it_as_deadlock_victim()
-> Result<(), Box<dyn std::error::Error>> {
    competing_migration(true).await
}

async fn competing_migration(deadlock: bool) -> Result<(), Box<dyn std::error::Error>> {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use tokio::time::{Duration, sleep, timeout};
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return Ok(());
    };
    let name = format!("zack_ddl_{}", uuid::Uuid::new_v4().simple());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await?;
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir)?;
    std::fs::write(
        dir.join("0001_lock.sql"),
        "SELECT nextval('attempts');
         LOCK TABLE second_table IN ACCESS EXCLUSIVE MODE;
         ALTER TABLE notification_outbox ADD COLUMN queued boolean",
    )?;
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect_with(url.parse::<PgConnectOptions>()?.database(&name))
        .await?;
    sqlx::raw_sql(
        "CREATE SEQUENCE attempts;
        CREATE TABLE second_table(id uuid);
        CREATE TABLE notification_outbox(id uuid)",
    )
    .execute(&pool)
    .await?;
    let mut holder = pool.begin().await?;
    // The migration must detect a cycle before the competing transaction.
    sqlx::query("SET LOCAL deadlock_timeout='8s'")
        .execute(&mut *holder)
        .await?;
    sqlx::query("SELECT FROM notification_outbox")
        .execute(&mut *holder)
        .await?;
    let migrating = zack_core::run_migrations(&pool, &dir);
    let read = async {
        timeout(Duration::from_secs(8),async {
            while !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM pg_locks WHERE relation='notification_outbox'::regclass AND NOT granted)").fetch_one(&pool).await? {
                sleep(Duration::from_millis(20)).await;
            }
            Ok::<_,sqlx::Error>(())
        }).await??;
        if deadlock {
            // Hold the first table and request the one locked by the
            // migration. Postgres must cancel its ALTER with 40P01.
            sqlx::query("SELECT FROM second_table")
                .execute(&mut *holder)
                .await?;
        } else {
            // The first ALTER must time out before the original reader releases its lock.
            timeout(
                Duration::from_millis(2700),
                sqlx::query("SELECT FROM notification_outbox").execute(&pool),
            )
            .await??;
        }
        holder.commit().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (result, reader) = tokio::join!(migrating, read);
    reader?;
    result?;
    // Sequences survive transaction rollback. Check that the migration
    // actually ran again instead of succeeding on its first try.
    assert!(
        sqlx::query_scalar::<_, i64>("SELECT last_value FROM attempts")
            .fetch_one(&pool)
            .await?
            >= 2
    );
    sqlx::query("SELECT queued FROM notification_outbox")
        .execute(&pool)
        .await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SHOW lock_timeout")
            .fetch_one(&pool)
            .await?,
        "0"
    );
    pool.close().await;
    // A closed pool can still hold a connection that was just coming back.
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&admin)
        .await?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// An installation with collections that agents made: each goes to the agent's person, nobody
/// loses a right, and nothing else changes.
#[tokio::test]
async fn collections_of_agents_go_to_their_person() -> Result<(), Box<dyn std::error::Error>> {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use uuid::Uuid;
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return Ok(());
    };
    let name = format!("zack_owners_{}", Uuid::new_v4().simple());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await?;
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir)?;
    for file in std::fs::read_dir(&all)? {
        let file = file?;
        if file.file_name().to_string_lossy().as_ref() < "0069" {
            std::fs::copy(file.path(), dir.join(file.file_name()))?;
        }
    }
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(url.parse::<PgConnectOptions>()?.database(&name))
        .await?;
    zack_core::run_migrations(&pool, &dir).await?;

    let [ada, gone, agent, orphan] = [(); 4].map(|()| Uuid::new_v4());
    let mut spaces = vec![];
    // Two workspaces, since the migration has to pass the wall between them.
    for n in 0..2 {
        let ws: Uuid = sqlx::query_scalar("INSERT INTO workspaces(slug) VALUES($1) RETURNING id")
            .bind(format!("w{n}"))
            .fetch_one(&pool)
            .await?;
        for (id, kind, owner, enabled) in [
            (ada, "human", None, true),
            (gone, "human", None, false),
            (agent, "agent", Some(ada), true),
            (orphan, "agent", Some(gone), true),
        ] {
            sqlx::query(
                "INSERT INTO actors(workspace_id,id,name,handle,kind,owner_id,enabled) VALUES($1,$2,$3,$3,$4,$5,$6)",
            )
            .bind(ws)
            .bind(id)
            .bind(id.to_string())
            .bind(kind)
            .bind(owner)
            .bind(enabled)
            .execute(&pool)
            .await?;
        }
        for (slug, owner, writers) in [
            ("person", ada, vec![]),
            ("made", agent, vec![]),
            ("writes", agent, vec![agent, ada]),
            ("alone", orphan, vec![]),
        ] {
            sqlx::query(
                "INSERT INTO key_collections(workspace_id,slug,owner_id,purpose,visible_to,writers,approvers)
                 VALUES($1,$2,$3,'As before',$4,$5,$6)",
            )
            .bind(ws)
            .bind(slug)
            .bind(owner)
            .bind(vec![orphan])
            .bind(writers)
            .bind(vec![ada])
            .execute(&pool)
            .await?;
        }
        spaces.push(ws);
    }
    // Later migrations add the rule of the two yeses, which nobody has asked for yet.
    let rest = "SELECT array_agg(to_jsonb(c)-'owner_id'-'writers'-'rev'-'updated_at'-'two_yeses'-'end_asked_by'-'end_asked_at' ORDER BY workspace_id,id) FROM key_collections c";
    let before: Vec<serde_json::Value> = sqlx::query_scalar(rest).fetch_one(&pool).await?;
    zack_core::run_migrations(&pool, &all).await?;
    let after: Vec<serde_json::Value> = sqlx::query_scalar(rest).fetch_one(&pool).await?;
    assert_eq!(before, after);
    for ws in spaces {
        let rows: Vec<(String, Uuid, Vec<Uuid>, i64)> = sqlx::query_as(
            "SELECT slug,owner_id,writers,rev FROM key_collections WHERE workspace_id=$1 ORDER BY slug",
        )
        .bind(ws)
        .fetch_all(&pool)
        .await?;
        let row = |slug: &str, owner, writers: &[Uuid], rev| {
            (slug.to_owned(), owner, writers.to_vec(), rev)
        };
        assert_eq!(
            rows,
            [
                row("alone", orphan, &[], 1),
                row("made", ada, &[agent], 2),
                row("person", ada, &[], 1),
                row("writes", ada, &[agent, ada], 2),
            ]
        );
    }
    let open: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class WHERE relname IN ('key_collections','actors','connections') AND NOT relforcerowsecurity",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(open, 0);
    pool.close().await;
    // A closed pool can still hold a connection that was just coming back.
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&admin)
        .await?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// Every row of every table, without what differs from run to run: times and made-up ids.
async fn rows(pool: &PgPool) -> Result<Vec<(String, Vec<String>)>, sqlx::Error> {
    fn plain(value: &mut serde_json::Value) {
        use serde_json::Value;
        match value {
            Value::Array(all) => all.iter_mut().for_each(plain),
            Value::Object(all) => all.values_mut().for_each(plain),
            Value::String(text) => {
                let made_up = uuid::Uuid::parse_str(text).is_ok() && !text.starts_with(SEEDED);
                if made_up || chrono::DateTime::parse_from_rfc3339(text).is_ok() {
                    *text = "…".into();
                }
            }
            _ => {}
        }
    }
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE schemaname='public' AND tablename<>'_sqlx_migrations' ORDER BY 1",
    )
    .fetch_all(pool)
    .await?;
    let mut all = vec![];
    for table in tables {
        let found: Vec<serde_json::Value> =
            sqlx::query_scalar(&format!("SELECT to_jsonb(t) FROM {table} t"))
                .fetch_all(pool)
                .await?;
        let mut found: Vec<String> = found
            .into_iter()
            .map(|mut row| {
                plain(&mut row);
                row.to_string()
            })
            .collect();
        found.sort();
        all.push((table, found));
    }
    Ok(all)
}
/// How the ids of the seed begin.
const SEEDED: &str = "5eed0000-";
/// Two workspaces as an early server left them. `W` is the number of the workspace.
const EARLY: &str = "
INSERT INTO workspaces(id,slug,next_issue_number) VALUES ('5eed0000-000W-4000-8000-000000000001','wW',9);
INSERT INTO actors(workspace_id,id,name,handle,kind,owner_id,role) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000002','Ada','ada','human',NULL,'owner'),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000003','Codex','codex','agent','5eed0000-000W-4000-8000-000000000002','member');
INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000004','5eed0000-000W-4000-8000-000000000003','Laptop','zack-cli','');
INSERT INTO projects(workspace_id,id,slug,name,tier) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000005','shop','Shop','firma');
INSERT INTO issues(workspace_id,id,number,title,body,creator_id,assignee_id,project_id,status,archived_at) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000006',1,'Retry','See [[payments]]','5eed0000-000W-4000-8000-000000000002','5eed0000-000W-4000-8000-000000000003','5eed0000-000W-4000-8000-000000000005','in_progress',NULL),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000007',2,'Gone',NULL,'5eed0000-000W-4000-8000-000000000002',NULL,'5eed0000-000W-4000-8000-000000000005','todo',now());
INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000008','5eed0000-000W-4000-8000-000000000006','5eed0000-000W-4000-8000-000000000003','Read [[payments]] first');
INSERT INTO pages(workspace_id,id,slug,owner_id,author_id,scope,purpose,title,markdown,rev) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000009','payments','5eed0000-000W-4000-8000-000000000002','5eed0000-000W-4000-8000-000000000002','workspace','knowledge','Payments','Money moves. See Z-1.',2),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000010','diary','5eed0000-000W-4000-8000-000000000002','5eed0000-000W-4000-8000-000000000002','private','knowledge','Diary','Mine.',1);
INSERT INTO page_versions(workspace_id,id,page_id,rev,title,slug,markdown,author_id,evidence) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000011','5eed0000-000W-4000-8000-000000000009',1,'Payments','payments','Money.','5eed0000-000W-4000-8000-000000000002','{\"source_ref\":\"Z-1\"}'),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000012','5eed0000-000W-4000-8000-000000000009',2,'Payments','payments','Money moves. See Z-1.','5eed0000-000W-4000-8000-000000000002','{\"source_ref\":\"wiki:payments\"}'),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000013','5eed0000-000W-4000-8000-000000000010',1,'Diary','diary','Mine.','5eed0000-000W-4000-8000-000000000002',NULL);
INSERT INTO memory_facts(workspace_id,id,page_id,author_id,text,kind,source_ref,valid_from) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000014','5eed0000-000W-4000-8000-000000000009','5eed0000-000W-4000-8000-000000000002','Money moves at night','fact','Z-1','2026-12-01'),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000015','5eed0000-000W-4000-8000-000000000010','5eed0000-000W-4000-8000-000000000002','Mine','note','nothing-known','2026-12-01');
INSERT INTO connectors(workspace_id,id,provider,external_account_id,config,credential_handle) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000016','github','1','{\"type\":null,\"repo_id\":\"7\"}','');
INSERT INTO audit_events(workspace_id,id,actor_id,connection_id,sync_seq,op,subjects,safe_changes) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000017','5eed0000-000W-4000-8000-000000000003','5eed0000-000W-4000-8000-000000000004',3,'issue.transition',ARRAY['issue:5eed0000-000W-4000-8000-000000000006'],'[{\"field\":\"status\",\"after\":\"in_progress\"}]');
";
/// What came until the release: two connectors of one repository, a contact, and keys that an agent collected.
const RELEASED: &str = "
INSERT INTO connectors(workspace_id,id,provider,external_account_id,config,credential_handle,enabled,updated_at) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000021','github','1','{\"type\":\"github\",\"repo_id\":\"42\"}','',true,'2026-12-01'),
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000022','github','1','{\"type\":\"github\",\"repo_id\":\"42\"}','',true,'2026-12-02');
INSERT INTO contacts(workspace_id,id,project_id,creator_id,name) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000023','5eed0000-000W-4000-8000-000000000005','5eed0000-000W-4000-8000-000000000002','Noor');
INSERT INTO contact_notes(workspace_id,id,contact_id,author_id,kind,at,text) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000025','5eed0000-000W-4000-8000-000000000023','5eed0000-000W-4000-8000-000000000002','note','2026-12-01','Discuss [[prices]]');
INSERT INTO key_collections(workspace_id,id,slug,owner_id,purpose,approvers) VALUES
 ('5eed0000-000W-4000-8000-000000000001','5eed0000-000W-4000-8000-000000000024','mail','5eed0000-000W-4000-8000-000000000002','Mail',ARRAY['5eed0000-000W-4000-8000-000000000002'::uuid]);
";

/// Managed databases hand out a login that owns the tables and is bound by row security. Forced row security
/// hides every row from it, so a migration that forgets to lift it changes nothing there and says so to nobody.
#[tokio::test]
async fn an_owner_without_superuser_migrates_to_the_same() -> Result<(), Box<dyn std::error::Error>>
{
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return Ok(());
    };
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let id = uuid::Uuid::new_v4().simple().to_string();
    let role = format!("zack_owner_{id}");
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query(&format!(
        "CREATE ROLE {role} LOGIN PASSWORD 'own' NOSUPERUSER NOBYPASSRLS"
    ))
    .execute(&admin)
    .await?;
    // The files that the released server came with. Later ones have smaller numbers too.
    let released =
        |file: &str| file < "0073" && !["0059", "0060", "0061"].iter().any(|n| file.starts_with(n));
    type Has<'a> = &'a dyn Fn(&str) -> bool;
    let steps: [(&str, Has); 2] = [(EARLY, &|file| file < "0006"), (RELEASED, &released)];
    let mut results = vec![];
    // The superuser goes first and makes the role of the server if it is not there yet.
    for plain in [false, true] {
        let name = format!("zack_moves_{plain}_{id}");
        let owner = if plain {
            format!(" OWNER {role}")
        } else {
            String::new()
        };
        sqlx::query(&format!("CREATE DATABASE {name}{owner}"))
            .execute(&admin)
            .await?;
        let options = url.parse::<PgConnectOptions>()?.database(&name);
        let whole = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(options.clone())
            .await?;
        // Whoever runs the database adds this one. An owner may not.
        sqlx::query("DO $$ BEGIN CREATE EXTENSION vector; EXCEPTION WHEN OTHERS THEN NULL; END $$")
            .execute(&whole)
            .await?;
        let pool = match plain {
            true => {
                let options = options.username(&role).password("own");
                PgPoolOptions::new()
                    .max_connections(2)
                    .connect_with(options)
                    .await?
            }
            false => whole.clone(),
        };
        for (seed, has) in steps {
            let dir = std::env::temp_dir().join(&name);
            std::fs::create_dir(&dir)?;
            for file in std::fs::read_dir(&all)? {
                let file = file?;
                if has(&file.file_name().to_string_lossy()) {
                    std::fs::copy(file.path(), dir.join(file.file_name()))?;
                }
            }
            zack_core::run_migrations(&pool, &dir).await?;
            std::fs::remove_dir_all(dir)?;
            for n in ["1", "2"] {
                sqlx::raw_sql(&seed.replace('W', n)).execute(&whole).await?;
            }
        }
        zack_core::run_migrations(&pool, &all).await?;
        let open: Vec<String> = sqlx::query_scalar(
            "SELECT relname::text FROM pg_class WHERE relnamespace='public'::regnamespace AND relkind='r'
               AND relname<>'_sqlx_migrations' AND NOT (relrowsecurity AND relforcerowsecurity)",
        )
        .fetch_all(&whole)
        .await?;
        assert!(open.is_empty(), "without a wall: {open:?}");
        // The one that was changed last stays, in both workspaces.
        let on: Vec<String> =
            sqlx::query_scalar("SELECT id::text FROM connectors WHERE enabled ORDER BY id")
                .fetch_all(&whole)
                .await?;
        let last = |n| format!("5eed0000-000{n}-4000-8000-000000000022");
        assert_eq!(on, [last(1), last(2)]);
        let begun: i64 = sqlx::query_scalar("SELECT count(*) FROM runs")
            .fetch_one(&whole)
            .await?;
        assert_eq!(begun, 2);
        let mentions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM link_mentions m JOIN contact_notes n
          ON n.workspace_id=m.workspace_id AND n.id=m.object_id
          WHERE m.kind='contact_note' AND m.name='prices' AND n.contacts=ARRAY[n.contact_id]",
        )
        .fetch_one(&whole)
        .await?;
        assert_eq!(mentions, 2);
        results.push(rows(&whole).await?);
        pool.close().await;
        whole.close().await;
        // A closed pool can still hold a connection that was just coming back.
        sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
            .execute(&admin)
            .await?;
    }
    sqlx::query(&format!("DROP ROLE {role}"))
        .execute(&admin)
        .await?;
    let [whole, plain] = &results[..] else {
        unreachable!("two runs")
    };
    assert_eq!(whole.len(), plain.len());
    for (whole, plain) in whole.iter().zip(plain) {
        assert_eq!(whole, plain, "{} differs", whole.0);
    }
    Ok(())
}

/// The seed above cannot have a row for every migration that is still to come.
#[test]
fn a_migration_that_changes_rows_lifts_the_wall() {
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let mut changes = 0;
    for file in std::fs::read_dir(all).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().to_string_lossy().into_owned();
        let sql = std::fs::read_to_string(file.path()).unwrap();
        let lines = sql.lines().map(|line| line.split("--").next().unwrap());
        let sql = lines.collect::<Vec<_>>().join(" ");
        // The body of a function runs later, for one workspace. That of DO runs now, and may have others in it.
        let mut now = sql.clone();
        for mark in ["$f$", "$$"] {
            let whole = std::mem::take(&mut now);
            for (n, part) in whole.split(mark).enumerate() {
                let head = now.rsplit(';').next().unwrap();
                if n % 2 == 0 || !head.contains("FUNCTION") {
                    now += part;
                }
            }
        }
        for word in ["BEGIN", "THEN", "ELSE", "LOOP"] {
            now = now.replace(&format!("{word} "), ";");
        }
        let changed = now.split(';').any(|one| {
            let one = one.trim_start();
            ["UPDATE ", "DELETE FROM ", "INSERT INTO ", "WITH "]
                .iter()
                .any(|verb| one.starts_with(verb))
        });
        changes += usize::from(changed);
        assert!(
            !changed || sql.contains("NO FORCE ROW LEVEL SECURITY"),
            "{name} changes rows, and an owner who is no superuser sees none of them"
        );
    }
    assert!(changes >= 10, "{changes}");
}

/// Search is planned badly without them, see `zack_core::run_migrations`.
#[tokio::test]
async fn new_and_restored_databases_get_numbers_about_their_tables()
-> Result<(), Box<dyn std::error::Error>> {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return Ok(());
    };
    let name = format!("zack_numbers_{}", uuid::Uuid::new_v4().simple());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await?;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(url.parse::<PgConnectOptions>()?.database(&name))
        .await?;
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let known = "SELECT reltuples>=0 FROM pg_class WHERE oid='search_postings'::regclass";
    zack_core::run_migrations(&pool, &migrations).await?;
    assert!(
        sqlx::query_scalar::<_, bool>(known)
            .fetch_one(&pool)
            .await?
    );
    // A rewritten table is as unknown as one that a restore made.
    sqlx::raw_sql("TRUNCATE search_postings")
        .execute(&pool)
        .await?;
    assert!(
        !sqlx::query_scalar::<_, bool>(known)
            .fetch_one(&pool)
            .await?
    );
    zack_core::run_migrations(&pool, &migrations).await?;
    assert!(
        sqlx::query_scalar::<_, bool>(known)
            .fetch_one(&pool)
            .await?
    );
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&admin)
        .await?;
    Ok(())
}
