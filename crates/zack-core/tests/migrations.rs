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
    assert_eq!(count, 49);
    let forced:i64=sqlx::query_scalar("SELECT count(*) FROM pg_class WHERE relnamespace='public'::regnamespace AND relrowsecurity AND relforcerowsecurity").fetch_one(&pool).await?;
    assert_eq!(forced, 49);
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
    sqlx::query(&format!("DROP DATABASE {name}"))
        .execute(&admin)
        .await?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
