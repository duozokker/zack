use crate::{App, AppRef, VERSION, json};
use axum::{Router, extract::State, response::Response, routing};
use std::{sync::Arc, time::Duration};

pub fn routes() -> Router<Arc<App>> {
    // One extra runtime connection shared by all probes, including the
    // notification summary. Saturating the request pool cannot hide readiness.
    let probe = Arc::new(std::sync::OnceLock::new());
    Router::new().route(
        "/api/health",
        routing::get(move |State(app): AppRef| async move {
            let pool = probe.get_or_init(|| {
                app.core
                    .pool
                    .options()
                    .clone()
                    .min_connections(0)
                    .max_connections(1)
                    .connect_lazy_with((*app.core.pool.connect_options()).clone())
            });
            health(&app, pool).await
        }),
    )
}

/// One table that requests need from each migration that adds some.
const TABLES: [&str; 42] = [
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
    "contacts",
    "contact_notes",
    "companies",
    "deals",
    "crm_fields",
    "crm_pipelines",
    "crm_settings",
    "crm_merges",
    "crm_imports",
    "time_entries",
    "time_projects",
    "time_locks",
    "key_calls",
    "talks",
    "talk_shares",
    "runs",
    "key_yeses",
    "invites",
    "passes",
    "hub_calls",
    "google_accounts",
    "workspace_parts",
    "project_sources",
    "machines",
    "visits",
    "file_reads",
];
/// Asks for the schema and the rights of the login that serves requests. That login
/// may not read the migration table, so 0006 and 0007 are known by the constraints
/// they left behind. Name a later one here when requests depend on it.
const READY: &str = "SELECT (SELECT count(restores) FROM workspaces WHERE false)=0
    AND (SELECT bool_and(coalesce(has_table_privilege(to_regclass(t)::oid,'SELECT')
        AND has_table_privilege(to_regclass(t)::oid,'INSERT'),false)) FROM unnest($1::text[]) t)
    AND (SELECT count(audience_verified) FROM page_versions WHERE false)=0
    -- 0122 adds review state to pages and their versions, and citations to facts.
    AND (SELECT count(review) FROM pages WHERE false)=0
    AND (SELECT count(review) FROM page_versions WHERE false)=0
    AND (SELECT count(source) + count(quote) FROM memory_facts WHERE false)=0
    AND EXISTS(SELECT FROM pg_constraint WHERE conrelid=to_regclass('memory_facts')
        AND conname='memory_facts_source_check')
    AND to_regprocedure('zack_customer_text(contact_notes)') IS NOT NULL
    AND to_regclass('postings_by_term') IS NOT NULL
    AND EXISTS(SELECT FROM pg_constraint WHERE conrelid=to_regclass('connectors')
        AND conname='connectors_type_check')
    AND EXISTS(SELECT FROM pg_attribute WHERE attrelid=to_regclass('notification_outbox') AND attname='slack_redacted')";

async fn health(app: &App, pool: &sqlx::PgPool) -> Response {
    let probe = sqlx::query_scalar::<_, bool>(READY)
        .bind(TABLES.as_slice())
        .fetch_one(pool);
    let ready = !app.core.pool.is_closed()
        && matches!(
            tokio::time::timeout(Duration::from_secs(3), probe).await,
            Ok(Ok(true))
        );
    let mut slack = serde_json::json!({"running":false,"oldest_due_seconds":null,"invalid_audience":false,"audience_mismatch":false});
    if ready
        && let Ok(Ok(Some(summary))) =
            tokio::time::timeout(Duration::from_secs(1), slack_health(app, pool)).await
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
            "web": app.web.is_some(),
            "browser": app.web.as_ref().is_some_and(|web| web.browsers.is_some()),
            "search_model": app.core.model.get().map(|m| m.name().to_owned()),
        }
    });
    json(if ready { 200 } else { 503 }, body.to_string())
}

async fn slack_health(
    app: &App,
    pool: &sqlx::PgPool,
) -> Result<Option<serde_json::Value>, zack_proto::ErrorCode> {
    let Some(ws) = app.home_in(pool).await? else {
        return Ok(None);
    };
    let mut tx = pool.begin().await.map_err(crate::db)?;
    crate::set_scope(&mut tx, ws, zack_proto::Id::nil()).await?;
    crate::slack::health(app, &mut tx, ws).await.map(Some)
}
