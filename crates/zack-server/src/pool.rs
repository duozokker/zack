//! Runtime connections only. Startup migrations and offline maintenance use the owner pool.
use sqlx::{Connection, postgres::PgPoolOptions};
use std::time::Duration;

/// How often Postgres looks whether the client is still there. One on Windows cannot, and refuses
/// anything but 0. The server runs there only to prove the installer.
const LOOKS: &str = if cfg!(windows) { "0" } else { "100ms" };

pub fn runtime() -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(24)
        .acquire_timeout(Duration::from_secs(14))
        .after_connect(|conn, _| {
            Box::pin(async move {
                // Let a write wait its turn until just before the operation deadline.
                // Sync and export can run many statements per call.
                sqlx::query(
                    "SELECT set_config('statement_timeout','14s',false),
                           set_config('lock_timeout','14s',false),
                           set_config('client_connection_check_interval',$1,false)",
                )
                .bind(LOOKS)
                .execute(conn)
                .await?;
                Ok(())
            })
        })
        .after_release(|conn, _| {
            Box::pin(async move {
                // Dropping a future queues ROLLBACK behind the abandoned statement.
                // Drain normal rollbacks. If still busy, close the socket before
                // SQLx's unbounded return-to-pool ping. Postgres checks for disconnects
                // even during query execution. Never cancel a later borrower's work.
                match tokio::time::timeout(Duration::from_millis(150), conn.flush()).await {
                    Ok(result) => result.map(|()| true),
                    Err(_) => Ok(false),
                }
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{sleep, timeout};

    #[tokio::test]
    async fn a_dropped_query_releases_the_slot_and_stops_in_postgres() {
        let url = std::env::var("DATABASE_URL").unwrap();
        let pool = runtime().max_connections(1).connect(&url).await.unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let (pid, bounded): (i32, bool) = sqlx::query_as(
            "SELECT pg_backend_pid(),current_setting('statement_timeout')::interval > interval '0'",
        )
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        assert!(bounded);
        assert!(
            timeout(
                Duration::from_millis(100),
                sqlx::query("SELECT pg_sleep(20)").execute(&mut *conn)
            )
            .await
            .is_err()
        );
        drop(conn);
        timeout(Duration::from_secs(3), async {
            loop {
                let active: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE pid=$1 AND state='active' AND pid<>pg_backend_pid())"
                ).bind(pid).fetch_one(&pool).await.unwrap();
                if !active { break; }
                sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("abandoned query still occupies a backend");
    }
}
