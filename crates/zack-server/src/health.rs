use crate::{App, AppRef, VERSION, json};
use axum::{Router, extract::State, response::Response, routing};
use std::{sync::Arc, time::Duration};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/health", routing::get(health))
}

/// One table that requests need from each migration that adds some.
const TABLES: [&str; 16] = [
    "actors",
    "connections",
    "auth_challenges",
    "token_families",
    "operation_receipts",
    "sync_log",
    "issues",
    "pages",
    "requests",
    "secret_versions",
    "api_tokens",
    "removed_logins",
    "connector_deliveries",
    "link_mentions",
    "search_sources",
    "search_postings",
];
/// Asks for the schema and the rights of the login that serves requests. That login
/// may not read the migration table, so 0006 and 0007 are known by the constraints
/// they left behind. Name a later one here when requests depend on it.
const READY: &str = "SELECT (SELECT count(restores) FROM workspaces WHERE false)=0
    AND (SELECT bool_and(coalesce(has_table_privilege(to_regclass(t)::oid,'SELECT')
        AND has_table_privilege(to_regclass(t)::oid,'INSERT'),false)) FROM unnest($1::text[]) t)
    AND EXISTS(SELECT FROM pg_constraint WHERE conrelid=to_regclass('memory_facts')
        AND conname='memory_facts_source_check')
    AND to_regclass('postings_by_term') IS NOT NULL
    AND EXISTS(SELECT FROM pg_constraint WHERE conrelid=to_regclass('connectors')
        AND conname='connectors_type_check')
    AND EXISTS(SELECT FROM pg_attribute WHERE attrelid=to_regclass('notification_outbox') AND attname='post_outcome')";

async fn health(State(app): AppRef) -> Response {
    let probe = sqlx::query_scalar::<_, bool>(READY)
        .bind(TABLES.as_slice())
        .fetch_one(&app.core.pool);
    let ready = matches!(
        tokio::time::timeout(Duration::from_secs(3), probe).await,
        Ok(Ok(true))
    );
    let mut slack = serde_json::json!({"running":false,"oldest_due_seconds":null});
    if ready
        && let Ok(Ok(Some(summary))) =
            tokio::time::timeout(Duration::from_secs(1), slack_health(&app)).await
    {
        slack = summary;
    }
    let body = serde_json::json!({
        "status": if ready { "ok" } else { "unavailable" },
        "meta": {
            "version": VERSION,
            "commit": app.config.commit.as_deref().unwrap_or("unknown"),
            "slack":slack,
            "pgvector": app.core.pgvector_enabled,
        }
    });
    json(if ready { 200 } else { 503 }, body.to_string())
}

async fn slack_health(app: &App) -> Result<Option<serde_json::Value>, zack_proto::ErrorCode> {
    let Some(ws) = app.home().await? else {
        return Ok(None);
    };
    let mut tx = app.scoped(ws, zack_proto::Id::nil()).await?;
    crate::slack::health(app, &mut tx, ws).await.map(Some)
}
