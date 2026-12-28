//! Signed provider deliveries. The raw body is verified before it is parsed,
//! only a verified recipient can select a versioned answer. The one
//! status change per event that an admin configured runs as an ordinary operation.
use crate::{
    App, AppRef, Problem, auth, db, fields, html, json,
    keys::{b64, random, sha256},
    read,
    sync::advance,
    text,
};
use axum::{
    Router,
    body::Bytes,
    extract::{Query, Request, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
    routing,
};
use chrono::Utc;
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json as object};
use sqlx::Row;
use std::{sync::Arc, time::Duration};
use zack_core::{
    Call, Core, Principal, Tx, access::Viewer, auth::Write, issues, rights, sync as frames,
};
use zack_proto::{ErrorCode, Hint, Id, Input, IssueTransitionInput, Proof, Ref, Rev, Status, Time};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            "/slack",
            routing::get(crate::slack::settings).post(crate::slack::save),
        )
        .route("/api/slack/install", routing::get(install))
        .route("/api/slack/callback", routing::get(callback))
        .route("/api/slack/events", routing::post(events))
        .route("/api/slack/actions", routing::post(actions))
        .route("/api/github/webhook", routing::post(github))
}

/// Constant-time check of a hex HMAC-SHA256.
fn signed(secret: &str, parts: &[&[u8]], signature: Option<&str>, prefix: &str) -> bool {
    let Some(tag) = signature
        .and_then(|s| s.strip_prefix(prefix))
        .and_then(|s| hex::decode(s).ok())
    else {
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hmac::verify(&key, &parts.concat(), &tag).is_ok()
}
fn unconfigured(provider: &str) -> Problem {
    tracing::error!(provider, "webhook secret is not configured");
    ErrorCode::Unavailable.into()
}
fn status(text: &str) -> Response {
    json(200, object!({ "status": text }).to_string())
}

#[derive(PartialEq, Debug)]
enum Intake {
    New(Id),
    Duplicate,
}
/// Stores a delivery once per connector. The same ID with another body is an error.
async fn intake(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    delivery: &str,
    body: &[u8],
    safe: &Value,
) -> Result<Intake, Problem> {
    let digest = sha256(body);
    let id: Option<Id> = sqlx::query_scalar(
        "INSERT INTO connector_deliveries(workspace_id,connector_id,delivery_id,body_digest,safe_payload,attempts)
         VALUES($1,$2,$3,$4,$5,1) ON CONFLICT (workspace_id,connector_id,delivery_id) DO NOTHING RETURNING id",
    )
    .bind(workspace)
    .bind(connector)
    .bind(delivery)
    .bind(digest.as_slice())
    .bind(safe)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if let Some(id) = id {
        return Ok(Intake::New(id));
    }
    let stored: Vec<u8> = sqlx::query_scalar(
        "SELECT body_digest FROM connector_deliveries
         WHERE workspace_id=$1 AND connector_id=$2 AND delivery_id=$3",
    )
    .bind(workspace)
    .bind(connector)
    .bind(delivery)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if stored != digest {
        tracing::warn!(target: "security", %connector, "delivery ID reused with another body");
        return Err(Problem::new(
            ErrorCode::IdempotencyConflict,
            "This delivery ID was already used for another body.",
        ));
    }
    Ok(Intake::Duplicate)
}
async fn settle(
    tx: &mut Tx<'_>,
    workspace: Id,
    delivery: Id,
    state: &str,
) -> Result<(), ErrorCode> {
    sqlx::query("UPDATE connector_deliveries SET state=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(delivery)
        .bind(state)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
fn delivery_id(id: Option<&str>) -> Result<&str, Problem> {
    id.filter(|id| (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| Problem::new(ErrorCode::InvalidInput, "The delivery ID is missing."))
}

// GitHub

#[derive(Deserialize)]
struct GithubEvent {
    installation: Option<Numbered>,
    repository: Option<Numbered>,
    pull_request: Option<PullRequest>,
}
#[derive(Deserialize)]
struct Numbered {
    id: i64,
}
#[derive(Deserialize)]
struct PullRequest {
    number: u32,
    html_url: String,
    state: String,
    #[serde(default)]
    merged: bool,
    merged_at: Option<Time>,
    head: Head,
    updated_at: Time,
}
#[derive(Deserialize)]
struct Head {
    sha: String,
}

async fn github(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let Some(secret) = &app.config.github_webhook_secret else {
        return Err(unconfigured("github"));
    };
    let signature = text(&parts.headers, "x-hub-signature-256");
    if !signed(secret, &[&body], signature, "sha256=") {
        return Err(Problem::new(
            ErrorCode::Unauthenticated,
            "The webhook signature does not match.",
        ));
    }
    let kind = text(&parts.headers, "x-github-event").unwrap_or_default();
    if kind == "ping" {
        return Ok(status("pong"));
    }
    let delivery = delivery_id(text(&parts.headers, "x-github-delivery"))?;
    let event: GithubEvent = serde_json::from_slice(&body).map_err(|_| {
        Problem::new(
            ErrorCode::InvalidInput,
            "The payload is not a GitHub event.",
        )
    })?;
    let (Some(installation), Some(repository)) = (&event.installation, &event.repository) else {
        return Ok(status("ignored"));
    };
    let mut tx = app.at_home().await?;
    let connectors: Vec<(Id, Id, Value)> = sqlx::query_as(
        "SELECT workspace_id,id,config FROM connectors WHERE provider='github' AND enabled
         AND archived_at IS NULL AND config->>'installation_id'=$1 AND config->>'repo_id'=$2 ORDER BY id",
    )
    .bind(installation.id.to_string())
    .bind(repository.id.to_string())
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    if connectors.is_empty() {
        return Ok(status("ignored"));
    }
    let pull = event.pull_request.filter(|_| kind == "pull_request");
    let safe = object!({
        "event": kind, "repo_id": repository.id.to_string(),
        "pull_request": pull.as_ref().map(|p| object!({
            "number": p.number, "url": p.html_url, "state": state(p),
            "head_sha": p.head.sha, "updated_at": p.updated_at,
        })),
    });
    let mut fresh = false;
    let mut waiting = Vec::new();
    for (workspace, connector, config) in connectors {
        let mut tx = app.scoped(workspace, Id::nil()).await?;
        let Intake::New(id) = intake(&mut tx, workspace, connector, delivery, &body, &safe).await?
        else {
            continue;
        };
        fresh = true;
        let mut hint = None;
        let outcome = match &pull {
            None => "ignored",
            Some(pull) => {
                // Links exist only after a reviewed binding. Nothing is created here.
                let changed =
                    update_links(&mut tx, workspace, connector, repository.id, pull).await?;
                // No person acted, so the delivery row is the record, not an audit event.
                let links: Vec<_> = changed.iter().map(|l| ("pr_link", l.id, l.rev)).collect();
                if !links.is_empty() {
                    hint = Some(advance(&mut tx, workspace, &links, None).await?);
                }
                let mut steps = Vec::new();
                // A push to an open pull request is not another opening.
                for link in changed.iter().filter(|l| l.moved) {
                    steps.extend(plan(&mut tx, workspace, &config, link, pull).await?);
                }
                if !steps.is_empty() {
                    record(&mut tx, workspace, id, &steps).await?;
                }
                if steps.iter().any(|s| s.outcome.is_none()) {
                    waiting.push((workspace, id));
                    "pending"
                } else {
                    "processed"
                }
            }
        };
        settle(&mut tx, workspace, id, outcome).await?;
        tx.commit().await.map_err(db)?;
        if let Some(hint) = hint {
            app.core.publish_hint(hint);
        }
    }
    // The delivery is stored. What cannot run now stays pending for `resume`.
    for (workspace, id) in waiting {
        if let Err(error) = carry_out(&app.core, workspace, id).await {
            tracing::warn!(?error, delivery = %id, "transition postponed");
        }
    }
    Ok(status(if fresh { "accepted" } else { "duplicate" }))
}

/// A configured status change, stored in the delivery with what became of it.
#[derive(Serialize, Deserialize)]
struct Step {
    issue: Id,
    link: Id,
    /// The state of the pull request that asked for the change.
    on: String,
    status: Status,
    /// The revision this was decided on. Any later edit wins over the webhook.
    expected: Rev,
    actor: Option<Id>,
    /// The connection the audit shows, which has no credential.
    connection: Option<Id>,
    /// The installation that recorded the binding. The step runs only while it lives.
    /// Deliveries stored by older servers lack it, and their steps no longer run.
    #[serde(default)]
    source_connection_id: Option<Id>,
    /// The comment that made the binding, and so its identity. Binding the same pull
    /// request again keeps the link and the issue revision, but it takes a new comment.
    comment: Option<Ref>,
    /// `applied` or `skipped`. Absent until it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}
impl Step {
    fn end(&mut self, result: Result<(), &str>) {
        self.outcome = Some(if result.is_ok() { "applied" } else { "skipped" }.into());
        self.reason = result.err().map(str::to_owned);
    }
}
struct Linked {
    id: Id,
    rev: i64,
    issue: Id,
    /// The pull request entered this state just now.
    moved: bool,
}

/// What `on_open` or `on_merge` asks for on one linked issue. The caller holds the
/// workspace lock, so the revision belongs to everything that was checked here.
async fn plan(
    tx: &mut Tx<'_>,
    workspace: Id,
    config: &Value,
    link: &Linked,
    pull: &PullRequest,
) -> Result<Option<Step>, ErrorCode> {
    let on = state(pull);
    let configured = match on {
        "merged" => &config["on_merge"],
        "open" => &config["on_open"],
        _ => return Ok(None),
    };
    if configured.is_null() {
        return Ok(None);
    }
    let status = Status::deserialize(configured).map_err(|_| ErrorCode::Unavailable)?;
    let row = sqlx::query(
        "SELECT rev,status,review_required,archived_at IS NULL AS live,project_id FROM issues
         WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(link.issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let current: Status = serde_json::from_value(row.get::<&str, _>("status").into())
        .map_err(|_| ErrorCode::Unavailable)?;
    let project = row.get::<Option<Id>, _>("project_id");
    let mut step = Step {
        issue: link.issue,
        link: link.id,
        on: on.into(),
        status,
        expected: Rev::new(row.get("rev"))?,
        actor: None,
        connection: None,
        source_connection_id: None,
        comment: None,
        outcome: None,
        reason: None,
    };
    let skip = if !row.get::<bool, _>("live") {
        Some("issue_archived")
    } else if project.map(|id| id.to_string()).as_deref() != config["project"].as_str() {
        Some("project_changed")
    } else if current == status {
        Some("unchanged")
    } else if matches!(current, Status::Done | Status::Canceled) {
        // Reopening finished work takes a person.
        Some("issue_closed")
    } else if status == Status::Done && row.get("review_required") {
        // A merge is not the review that this issue waits for.
        Some("review_required")
    } else {
        None
    };
    if let Some(reason) = skip {
        step.end(Err(reason));
        return Ok(Some(step));
    }
    // It acts for whoever recorded the reviewed binding, with no more rights than
    // that connection has. The connection of its own shows up in the audit, has no
    // credential, and stops the automation once it is revoked.
    let Some(bound) = binding(tx, workspace, link.issue, link.id).await? else {
        step.end(Err("binding_not_found"));
        return Ok(Some(step));
    };
    let Binding {
        actor,
        source,
        scopes,
        comment,
    } = bound;
    step.actor = Some(actor);
    step.source_connection_id = Some(source);
    step.comment = comment;
    if let Some(reason) = source_ended(tx, workspace, actor, source).await? {
        step.end(Err(reason));
        return Ok(Some(step));
    }
    let known: Option<Id> = sqlx::query_scalar(
        "SELECT id FROM connections WHERE workspace_id=$1 AND actor_id=$2 AND client_id='zack-github'
           AND scopes=$3 ORDER BY created_at LIMIT 1",
    )
    .bind(workspace)
    .bind(actor)
    .bind(&scopes)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let connection = match known {
        Some(id) => id,
        None => sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key,scopes)
             VALUES($1,$2,'GitHub','zack-github','',$3) RETURNING id",
        )
        .bind(workspace)
        .bind(actor)
        .bind(&scopes)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?,
    };
    step.connection = Some(connection);
    Ok(Some(step))
}
/// The reviewed binding of a pull request in effect, from the audit of the latest comment
/// that made one. The link stands for connector, repository, number and issue.
/// Comments of one batch share a sequence number, and the log keeps their order.
struct Binding {
    actor: Id,
    source: Id,
    scopes: Vec<String>,
    comment: Option<Ref>,
}
async fn binding(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    link: Id,
) -> Result<Option<Binding>, ErrorCode> {
    let row = sqlx::query(
        "SELECT e.actor_id,e.connection_id,e.subjects,c.scopes FROM audit_events e
         JOIN connections c ON c.workspace_id=e.workspace_id AND c.id=e.connection_id
         LEFT JOIN sync_log l ON l.workspace_id=e.workspace_id AND l.sync_seq=e.sync_seq
         WHERE e.workspace_id=$1 AND e.op='issue.comment' AND e.subjects @> ARRAY['issue:'||$2::text]
           AND e.safe_changes @> jsonb_build_array(jsonb_build_object('subject','pr_link:'||$3::text))
         ORDER BY e.sync_seq DESC,array_position(l.event_ids,e.id) DESC NULLS LAST,
           e.created_at DESC,e.id DESC LIMIT 1",
    )
    .bind(workspace)
    .bind(issue.to_string())
    .bind(link.to_string())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(row.map(|row| Binding {
        actor: row.get("actor_id"),
        source: row.get("connection_id"),
        scopes: row.get("scopes"),
        comment: row
            .get::<Vec<String>, _>("subjects")
            .iter()
            .find(|s| s.starts_with("comment:"))
            .and_then(|s| s.parse().ok()),
    }))
}
/// Why the installation behind a binding may not act any more. These are the rules for
/// its own requests: a live connection that may write, of an enabled person or agent.
async fn source_ended(
    tx: &mut Tx<'_>,
    workspace: Id,
    actor: Id,
    source: Id,
) -> Result<Option<&'static str>, ErrorCode> {
    let row: Option<(bool, bool)> = sqlx::query_as(
        "SELECT c.revoked_at IS NULL AND c.archived_at IS NULL AND NOT EXISTS(SELECT FROM api_tokens t
                  WHERE t.workspace_id=c.workspace_id AND t.id=c.id AND t.revoked_at IS NOT NULL),
                'write'=ANY(c.scopes) AND a.enabled AND a.archived_at IS NULL
                  AND (a.kind='human' OR coalesce(o.enabled AND o.archived_at IS NULL,false))
                  AND NOT EXISTS(SELECT FROM removed_logins r WHERE r.workspace_id=c.workspace_id
                    AND lower(r.email) IN (lower(a.verified_email),lower(o.verified_email)))
         FROM connections c JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         WHERE c.workspace_id=$1 AND c.id=$2 AND c.actor_id=$3",
    )
    .bind(workspace)
    .bind(source)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(match row {
        Some((true, true)) => None,
        Some((true, false)) => Some("actor_not_permitted"),
        _ => Some("source_installation_revoked"),
    })
}
async fn record(
    tx: &mut Tx<'_>,
    workspace: Id,
    delivery: Id,
    steps: &[Step],
) -> Result<(), ErrorCode> {
    let steps = serde_json::to_value(steps).map_err(|_| ErrorCode::Unavailable)?;
    sqlx::query(
        "UPDATE connector_deliveries SET safe_payload=jsonb_set(safe_payload,'{transitions}',$3)
         WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(delivery)
    .bind(steps)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// A delivery that failed this often needs a person.
const ATTEMPTS: i32 = 5;

/// Runs the open steps of one stored delivery, each in a transaction of its own that also
/// stores its outcome. A step that failed for a passing reason stays open.
async fn carry_out(core: &Core, workspace: Id, delivery: Id) -> Result<(), ErrorCode> {
    let mut tx = core.pool.begin().await.map_err(db)?;
    crate::set_scope(&mut tx, workspace, Id::nil()).await?;
    let open: Option<(i32, i32)> = sqlx::query_as(
        "UPDATE connector_deliveries SET attempts=attempts+1
         WHERE workspace_id=$1 AND id=$2 AND state='pending'
         RETURNING attempts,coalesce(jsonb_array_length(safe_payload->'transitions'),0)",
    )
    .bind(workspace)
    .bind(delivery)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    let Some((attempts, steps)) = open else {
        return Ok(());
    };
    let mut postponed = false;
    for n in 0..usize::try_from(steps).unwrap_or_default() {
        // Providers wait about ten seconds for the answer.
        let work = attempt(core, workspace, delivery, n);
        match tokio::time::timeout(Duration::from_secs(4), work).await {
            Ok(Ok(Some(hint))) => core.publish_hint(hint),
            Ok(Ok(None)) => {}
            Ok(Err(ErrorCode::Unavailable)) | Err(_) => postponed = true,
            Ok(Err(code)) => return Err(code),
        }
    }
    let state = match postponed {
        false => "processed",
        true if attempts >= ATTEMPTS => "failed",
        true => return Ok(()),
    };
    let mut tx = core.pool.begin().await.map_err(db)?;
    crate::set_scope(&mut tx, workspace, Id::nil()).await?;
    settle(&mut tx, workspace, delivery, state).await?;
    tx.commit().await.map_err(db)
}
/// One step under one workspace lock: what it rests on is read again, then the issue
/// changes and the outcome is stored, or neither. Revoking the installation, switching
/// off the connector and unlinking all wait for the same lock.
async fn attempt(
    core: &Core,
    workspace: Id,
    delivery: Id,
    n: usize,
) -> Result<Option<Hint>, ErrorCode> {
    let mut tx = core.pool.begin().await.map_err(db)?;
    crate::set_scope(&mut tx, workspace, Id::nil()).await?;
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let stored: Option<(Id, Value)> = sqlx::query_as(
        "SELECT connector_id,safe_payload FROM connector_deliveries
         WHERE workspace_id=$1 AND id=$2 AND state='pending' FOR UPDATE",
    )
    .bind(workspace)
    .bind(delivery)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some((connector, mut safe)) = stored else {
        return Ok(None);
    };
    let mut steps: Vec<Step> =
        serde_json::from_value(safe["transitions"].take()).map_err(|_| ErrorCode::Unavailable)?;
    // Somebody else may have run it while this waited for the lock.
    let Some(step) = steps.get_mut(n).filter(|s| s.outcome.is_none()) else {
        return Ok(None);
    };
    let mut hint = None;
    match authority(&mut tx, workspace, connector, step).await? {
        Err(reason) => step.end(Err(reason)),
        Ok(principal) => {
            let pull = &safe["pull_request"];
            let evidence = step.comment.clone().map(|source_ref| Proof {
                note: format!(
                    "Pull request {} at {} is {}.",
                    pull["url"].as_str().unwrap_or_default(),
                    pull["head_sha"].as_str().unwrap_or_default(),
                    step.on
                ),
                source_ref,
                quote: None,
            });
            let input = IssueTransitionInput {
                id: step.issue,
                expected: step.expected,
                status: step.status,
                evidence,
            };
            // Fixed, so running it again never changes an issue twice.
            let key = format!("github:{delivery}:{n}");
            crate::set_scope(&mut tx, workspace, principal.actor).await?;
            // A refusal undoes only what the operation itself wrote.
            let mut inner = sqlx::Acquire::begin(&mut tx).await.map_err(db)?;
            match transition(&mut inner, core, principal, input, &key).await {
                Ok(done) => {
                    inner.commit().await.map_err(db)?;
                    hint = done;
                    step.end(Ok(()));
                }
                Err(ErrorCode::Unavailable) => return Err(ErrorCode::Unavailable),
                Err(code) => {
                    inner.rollback().await.map_err(db)?;
                    let reason = serde_json::to_value(code).unwrap_or_default();
                    step.end(Err(reason.as_str().unwrap_or("refused")));
                }
            }
        }
    }
    if let Some(reason) = &step.reason {
        tracing::info!(%delivery, issue = %step.issue, reason, "transition skipped");
    }
    record(&mut tx, workspace, delivery, &steps).await?;
    tx.commit().await.map_err(db)?;
    Ok(hint)
}
/// Whom a step acts for, or why it may not run any more. The caller holds the workspace
/// lock to the end of the change.
async fn authority(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    step: &Step,
) -> Result<Result<Principal, &'static str>, ErrorCode> {
    let (Some(actor), Some(connection)) = (step.actor, step.connection) else {
        return Ok(Err("binding_not_found"));
    };
    // Looking the source up now would lend an old step the authority of a newer binding.
    let (Some(source), Some(comment)) = (step.source_connection_id, &step.comment) else {
        return Ok(Err("missing_binding_source"));
    };
    let Some(current) = binding(tx, workspace, step.issue, step.link).await? else {
        return Ok(Err("binding_not_found"));
    };
    if (current.actor, current.source, current.comment.as_ref()) != (actor, source, Some(comment)) {
        return Ok(Err("binding_superseded"));
    }
    if let Some(reason) = source_ended(tx, workspace, actor, source).await? {
        return Ok(Err(reason));
    }
    let linked: Option<(String, Option<Value>)> = sqlx::query_as(
        "SELECT p.state,(SELECT c.config||jsonb_build_object('same_project',
                    coalesce(c.config->>'project'=i.project_id::text,false))
                  FROM connectors c WHERE c.workspace_id=p.workspace_id AND c.id=p.connector_id
                    AND c.provider='github' AND c.enabled AND c.archived_at IS NULL
                    AND c.config->>'repo_id'=p.repo_id)
         FROM pr_links p JOIN issues i ON i.workspace_id=p.workspace_id AND i.id=p.issue_id
         WHERE p.workspace_id=$1 AND p.id=$2 AND p.connector_id=$3 AND p.issue_id=$4
           AND p.archived_at IS NULL",
    )
    .bind(workspace)
    .bind(step.link)
    .bind(connector)
    .bind(step.issue)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some((_, config)) = linked.filter(|(state, _)| *state == step.on) else {
        return Ok(Err("superseded"));
    };
    let Some(config) = config else {
        return Ok(Err("connector_disabled"));
    };
    let wanted = match step.on.as_str() {
        "merged" => &config["on_merge"],
        _ => &config["on_open"],
    };
    if Status::deserialize(wanted).ok() != Some(step.status) {
        return Ok(Err("connector_changed"));
    }
    if config["same_project"] != true {
        return Ok(Err("project_changed"));
    }
    Ok(Ok(Principal {
        workspace,
        actor,
        connection,
        private: false,
    }))
}
/// `issue.transition` inside the caller's transaction, which holds the workspace lock.
/// `Core::dispatch` opens its own, and then what was checked before could change in
/// between. Receipt and log entry are the ones it writes.
async fn transition(
    tx: &mut Tx<'_>,
    core: &Core,
    principal: Principal,
    input: IssueTransitionInput,
    key: &str,
) -> Result<Option<Hint>, ErrorCode> {
    let input = Input::IssueTransition(Box::new(input));
    input.validate()?;
    let call = Call {
        core,
        auth: principal,
        idempotency_key: Some(key),
        waits: false,
    };
    let digest = match zack_core::auth::prepare_write(tx, call, &input, key).await? {
        Write::Replay(_) => return Ok(None),
        Write::Fresh(digest) => digest,
    };
    // The same gate as for every write of whoever linked this. A card for a merge helps nobody, so
    // a move that has to wait is one that this actor may not make.
    let viewer = Viewer::load(tx, principal).await?;
    let waits = rights::gate(tx, &viewer, &input).await?;
    let call = Call { waits, ..call };
    let Input::IssueTransition(input) = input else {
        return Err(ErrorCode::Unavailable);
    };
    let output = issues::issue_transition(tx, call, *input).await?.done()?;
    let workspace = principal.workspace;
    let seq = frames::next_seq(tx, workspace).await?;
    let event: Id = sqlx::query_scalar(
        "UPDATE sync_log SET origin_keys=$3 WHERE workspace_id=$1 AND sync_seq=$2 RETURNING event_ids[1]",
    )
    .bind(workspace)
    .bind(seq.get())
    .bind(object!({ "connection": principal.connection, "keys": [key] }))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO operation_receipts(workspace_id,caller_connection_id,idempotency_key,op,keyed_digest,safe_result_ref,original_seq)
         SELECT $1,$2,$3,'issue.transition',$4,jsonb_build_object('event_id',id,'subjects',subjects,'result',$5::jsonb),$6
         FROM audit_events WHERE workspace_id=$1 AND id=$7",
    )
    .bind(workspace)
    .bind(principal.connection)
    .bind(key)
    .bind(digest.as_slice())
    .bind(serde_json::to_value(output).map_err(|_| ErrorCode::Unavailable)?)
    .bind(seq.get())
    .bind(event)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(Some(frames::hint(tx, workspace, seq).await?))
}
/// Transitions that an outage or a restart left behind. Runs with the sweep.
pub async fn resume(core: &Core, workspace: Id) -> Result<(), ErrorCode> {
    let mut tx = core.pool.begin().await.map_err(db)?;
    crate::set_scope(&mut tx, workspace, Id::nil()).await?;
    // Younger ones may still be running in the request that stored them. A connector that
    // is switched off by now ends its steps as skipped, so they do not come back later.
    let waiting: Vec<Id> = sqlx::query_scalar(
        "SELECT d.id FROM connector_deliveries d JOIN connectors c ON c.workspace_id=d.workspace_id AND c.id=d.connector_id
         WHERE d.workspace_id=$1 AND d.state='pending' AND c.provider='github'
           AND d.received_at<now()-interval '1 minute' ORDER BY d.received_at,d.id LIMIT 200",
    )
    .bind(workspace)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    for delivery in waiting {
        carry_out(core, workspace, delivery).await?;
    }
    Ok(())
}
fn state(pull: &PullRequest) -> &'static str {
    match (pull.merged, pull.state.as_str()) {
        (true, _) => "merged",
        (_, "open") => "open",
        _ => "closed",
    }
}
/// Older deliveries lose against the provider's own timestamp. A merge is final.
/// Returns the links that look different now. The timestamp moves on either way, or
/// a delayed event from before this one could still win later.
async fn update_links(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    repository: i64,
    pull: &PullRequest,
) -> Result<Vec<Linked>, ErrorCode> {
    if !pull.html_url.starts_with("https://") || pull.head.sha.len() > 64 {
        return Err(ErrorCode::InvalidInput);
    }
    // Workspace first, the lock order every write uses.
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let rows = sqlx::query(
        // A new link says `open` before the provider has reported anything.
        "UPDATE pr_links p SET state=$5,url=$6,head_sha=$7,provider_updated_at=$8,rev=p.rev+1,
            updated_at=clock_timestamp()
         FROM (SELECT id,state,provider_updated_at FROM pr_links WHERE workspace_id=$1) old
         WHERE p.workspace_id=$1 AND old.id=p.id AND p.connector_id=$2 AND p.repo_id=$3 AND p.pr_number=$4
           AND p.archived_at IS NULL AND p.provider_updated_at<=$8 AND NOT (p.state='merged' AND $5<>'merged')
           AND (p.state,p.url,p.head_sha) IS DISTINCT FROM ($5,$6,$7)
         RETURNING p.id,p.rev,p.issue_id,
           old.state<>$5 OR old.provider_updated_at=to_timestamp(0) AS moved",
    )
    .bind(workspace)
    .bind(connector)
    .bind(repository.to_string())
    .bind(i64::from(pull.number))
    .bind(state(pull))
    .bind(&pull.html_url)
    .bind(&pull.head.sha)
    .bind(pull.updated_at)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        // When it was merged, however late this delivery is. A link can be younger than the merge.
        "UPDATE pr_links SET provider_updated_at=greatest(provider_updated_at,$5),merged_at=coalesce(merged_at,$6)
         WHERE workspace_id=$1 AND connector_id=$2 AND repo_id=$3 AND pr_number=$4 AND archived_at IS NULL
           AND (provider_updated_at<$5 OR merged_at IS NULL AND $6 IS NOT NULL)",
    )
    .bind(workspace)
    .bind(connector)
    .bind(repository.to_string())
    .bind(i64::from(pull.number))
    .bind(pull.updated_at)
    .bind(pull.merged_at.filter(|_| pull.merged))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let linked = |r: &sqlx::postgres::PgRow| Linked {
        id: r.get("id"),
        rev: r.get("rev"),
        issue: r.get("issue_id"),
        moved: r.get("moved"),
    };
    Ok(rows.iter().map(linked).collect())
}

// Slack

fn slack_verified(app: &App, headers: &HeaderMap, body: &Bytes) -> Result<(), Problem> {
    let Some(secret) = &app.config.slack_signing_secret else {
        return Err(unconfigured("slack"));
    };
    let stamp = text(headers, "x-slack-request-timestamp").unwrap_or_default();
    let recent = stamp
        .parse::<i64>()
        .is_ok_and(|t| Utc::now().timestamp().abs_diff(t) <= 300);
    let parts: [&[u8]; 4] = [b"v0:", stamp.as_bytes(), b":", body];
    if !recent || !signed(secret, &parts, text(headers, "x-slack-signature"), "v0=") {
        return Err(Problem::new(
            ErrorCode::Unauthenticated,
            "The Slack signature does not match.",
        ));
    }
    Ok(())
}
/// Stores the delivery for every enabled connector of the team.
async fn slack_intake(
    app: &App,
    team: &str,
    delivery: &str,
    body: &[u8],
    safe: &Value,
) -> Result<&'static str, Problem> {
    let mut tx = app.at_home().await?;
    let connectors: Vec<(Id, Id)> = sqlx::query_as(
        "SELECT workspace_id,id FROM connectors WHERE workspace_id=zack_current_workspace() AND provider='slack' AND enabled
         AND archived_at IS NULL AND config->>'team_id'=$1 ORDER BY id",
    )
    .bind(team)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    let mut outcome = if connectors.is_empty() {
        "ignored"
    } else {
        "duplicate"
    };
    for (workspace, connector) in connectors {
        let mut tx = app.scoped(workspace, Id::nil()).await?;
        let mut hint = None;
        let uninstall = safe["type"] == "app_uninstalled";
        if uninstall {
            crate::slack::lock(&mut tx, workspace).await?;
        }
        if let Intake::New(id) = intake(&mut tx, workspace, connector, delivery, body, safe).await?
        {
            // An old uninstall must never disconnect a new installation.
            if uninstall && let Some(at) = safe["at"].as_i64() {
                let rev: Option<i64> = sqlx::query_scalar(
                    "SELECT rev FROM connectors
                    WHERE workspace_id=$1 AND id=$2 AND enabled AND slack_bot IS NOT NULL
                      AND external_account_id=$3 AND updated_at<=to_timestamp($4)",
                )
                .bind(workspace)
                .bind(connector)
                .bind(team)
                .bind(at as f64)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
                if let Some(rev) = rev {
                    hint = Some(
                        crate::slack::disable(&mut tx, workspace, connector, rev, "reconnect")
                            .await?,
                    );
                }
            }
            settle(&mut tx, workspace, id, "processed").await?;
            outcome = "accepted";
        }
        tx.commit().await.map_err(db)?;
        if let Some(hint) = hint {
            app.core.publish_hint(hint);
        }
    }
    Ok(outcome)
}
async fn events(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    slack_verified(&app, &parts.headers, &body)?;
    let payload: Value = serde_json::from_slice(&body)
        .map_err(|_| Problem::new(ErrorCode::InvalidInput, "The payload is not a Slack event."))?;
    if payload["type"] == "url_verification" {
        let challenge = payload["challenge"]
            .as_str()
            .ok_or(ErrorCode::InvalidInput)?;
        return Ok(json(200, object!({ "challenge": challenge }).to_string()));
    }
    let delivery = delivery_id(payload["event_id"].as_str())?;
    let team = payload["team_id"].as_str().ok_or(ErrorCode::InvalidInput)?;
    let safe = if payload["event"]["type"] == "app_uninstalled" {
        object!({"type":"app_uninstalled","at":payload["event_time"].as_i64()})
    } else {
        object!({"type":"ignored"})
    };
    Ok(status(
        slack_intake(&app, team, delivery, &body, &safe).await?,
    ))
}
/// Legacy links never authorize an answer.
async fn actions(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    #[derive(Deserialize)]
    struct Form {
        payload: String,
    }
    let (parts, body) = read(request).await?;
    slack_verified(&app, &parts.headers, &body)?;
    let form: Form = fields(&parts.headers, &body).await?;
    let payload: Value =
        serde_json::from_str(&form.payload).map_err(|_| ErrorCode::InvalidInput)?;
    let action = &payload["actions"][0];
    let team = payload["team"]["id"]
        .as_str()
        .ok_or(ErrorCode::InvalidInput)?;
    if payload["type"] == "view_submission" {
        let view = &payload["view"];
        if view["callback_id"] != "zack.write" {
            return Err(ErrorCode::Forbidden.into());
        }
        let nonce = delivery_id(view["id"].as_str())?;
        let answer = view["state"]["values"]["answer"]["text"]["value"]
            .as_str()
            .unwrap_or_default();
        if answer.trim().is_empty() || answer.chars().count() > 3000 || answer.contains('\0') {
            return Ok(json(200,object!({"response_action":"errors","errors":{"answer":"Enter an answer of up to 3,000 characters."}}).to_string()));
        }
        return answer_button(&app, team, nonce, &body, &payload).await;
    }
    let nonce = action["action_ts"]
        .as_str()
        .or(payload["trigger_id"].as_str());
    let nonce = delivery_id(nonce)?;
    if action["action_id"]
        .as_str()
        .is_some_and(|s| s.starts_with("zack.answer.") || s == "zack.write")
    {
        return answer_button(&app, team, nonce, &body, &payload).await;
    }
    let subject: Option<Id> = action["value"].as_str().and_then(|v| v.parse().ok());
    let safe = object!({ "type": "action", "subject": subject });
    let outcome = slack_intake(&app, team, &format!("action:{nonce}"), &body, &safe).await?;
    let (Some(subject), "accepted") = (subject, outcome) else {
        return Ok(status(outcome));
    };
    let link = format!("{}/approve/{subject}", app.core.public_origin);
    Ok(json(
        200,
        object!({
            "response_type": "ephemeral", "replace_original": false,
            "text": format!("Decide this in Zack: {link}"),
        })
        .to_string(),
    ))
}

const STATE_COOKIE: &str = "zack_slack_state";
/// Starts the Slack grant for a signed-in admin. The state is stored once and
/// bound to this browser.
async fn install(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let caller = auth::authenticate(&app, &parts, &[]).await?;
        if !caller.human || !caller.admin || caller.via != auth::Via::Cookie {
            return Err(ErrorCode::Forbidden);
        }
        let client = app
            .config
            .slack_client_id
            .as_deref()
            .ok_or(ErrorCode::Unavailable)?;
        let state = b64(&random::<32>());
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        sqlx::query(
            "INSERT INTO auth_challenges(workspace_id,actor_id,kind,purpose,lookup_digest,expires_at)
             VALUES($1,$2,'oauth_state','slack-install',$3,now()+interval '10 minutes')",
        )
        .bind(p.workspace)
        .bind(p.actor)
        .bind(sha256(state.as_bytes()).as_slice())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        let url = reqwest::Url::parse_with_params(
            "https://slack.com/oauth/v2/authorize",
            [
                ("client_id", client),
                ("scope", crate::slack::SCOPES),
                ("state", &state),
                (
                    "redirect_uri",
                    &format!("{}/api/slack/callback", app.core.public_origin),
                ),
            ],
        )
        .map_err(|_| ErrorCode::Unavailable)?;
        let mut reply = html::redirect(url.as_str());
        reply.headers_mut().insert(
            header::SET_COOKIE,
            auth::set_cookie(&app, STATE_COOKIE, &state, 600),
        );
        Ok(reply)
    };
    run.await
        .unwrap_or_else(|code: ErrorCode| Problem::from(code).into_response())
}
/// Consume the state before exchanging the short-lived code.
async fn callback(State(app): AppRef, request: Request) -> Response {
    #[derive(Deserialize)]
    struct Params {
        state: Option<String>,
        code: Option<String>,
        error: Option<String>,
    }
    let (parts, _) = request.into_parts();
    let run = async {
        let caller = auth::authenticate(&app, &parts, &[]).await?;
        // The rights may have changed while the person was at Slack.
        if !caller.human || !caller.admin || caller.via != auth::Via::Cookie {
            return Err(ErrorCode::Forbidden);
        }
        let Query(params) =
            Query::<Params>::try_from_uri(&parts.uri).map_err(|_| ErrorCode::InvalidInput)?;
        let state = params.state.ok_or(ErrorCode::InvalidInput)?;
        if auth::cookie(&parts.headers, STATE_COOKIE) != Some(&state) {
            return Err(ErrorCode::Forbidden);
        }
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        let used = sqlx::query(
            "UPDATE auth_challenges SET state='consumed',consumed_at=now() WHERE workspace_id=$1
             AND actor_id=$2 AND kind='oauth_state' AND purpose='slack-install' AND lookup_digest=$3
             AND state='pending' AND expires_at>now()",
        )
        .bind(p.workspace)
        .bind(p.actor)
        .bind(sha256(state.as_bytes()).as_slice())
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        tx.commit().await.map_err(db)?;
        if used != 1 {
            return Err(ErrorCode::Expired);
        }
        if params.error.is_some() || params.code.is_none() {
            return Ok(Some(false));
        }
        if app.config.slack_client_secret.is_none() {
            return Ok(None);
        }
        crate::slack::exchange(&app, p, params.code.unwrap()).await?;
        Ok(Some(true))
    };
    let (status, title, body) = match run.await {
        Ok(Some(true)) => (
            200,
            "Slack connected",
            "Manage direct messages and quiet hours at /slack.",
        ),
        Ok(None) => (
            501,
            "Slack is not connected",
            "Ask the administrator to configure Slack OAuth on this server.",
        ),
        Ok(Some(false)) => (
            200,
            "Slack was not connected",
            "The request was canceled in Slack. Nothing changed.",
        ),
        Err(code) => (
            code.http_status(),
            "This Slack link does not work",
            "Start again from Zack while signed in as an admin.",
        ),
    };
    let mut reply = html::notice(status, title, body);
    reply.headers_mut().insert(
        header::SET_COOKIE,
        auth::set_cookie(&app, STATE_COOKIE, "", 0),
    );
    reply
}

/// A typed answer is sealed until the same membership and revision checks
/// as an option click succeed. Older, option-only deliveries remain readable.
#[derive(Serialize, Deserialize)]
struct Tap {
    outbox: Id,
    expected: i64,
    digest: [u8; 32],
    index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
    team: String,
    uid: String,
    channel: String,
    ts: String,
}

async fn answer_button(
    app: &Arc<App>,
    team: &str,
    nonce: &str,
    body: &[u8],
    payload: &Value,
) -> Result<Response, Problem> {
    // A timeout before confirmation must never be reported as a stored
    // press. After commit, recovery owns it even if verification is slow.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
    let Some((ws, intake)) =
        tokio::time::timeout_at(deadline, store_button(app, team, nonce, body, payload))
            .await
            .map_err(|_| ErrorCode::Unavailable)??
    else {
        return Ok(status("opened"));
    };
    let acknowledge = |state| {
        if payload["type"] == "view_submission" {
            json(200, r#"{"response_action":"clear"}"#)
        } else {
            status(state)
        }
    };
    let Intake::New(delivery) = intake else {
        return Ok(acknowledge("duplicate"));
    };
    let app = app.clone();
    let task = tokio::spawn(async move { process_answer(&app, ws, delivery).await });
    let until = deadline.min(tokio::time::Instant::now() + Duration::from_millis(1200));
    match tokio::time::timeout_at(until, task).await {
        Ok(Ok(Ok(reply))) => Ok(reply),
        Ok(Ok(Err(err))) if err.0.code != ErrorCode::Unavailable => Err(err),
        _ => Ok(acknowledge("accepted")),
    }
}

async fn store_button(
    app: &Arc<App>,
    team: &str,
    nonce: &str,
    body: &[u8],
    payload: &Value,
) -> Result<Option<(Id, Intake)>, Problem> {
    use zack_proto::ErrorCode::*;
    let action = &payload["actions"][0];
    let submitting = payload["type"] == "view_submission";
    let opening = payload["type"] == "block_actions" && action["action_id"] == "zack.write";
    let uid = payload["user"]["id"].as_str().ok_or(Forbidden)?;
    let (token, channel, ts): (&str, &str, &str) = if submitting {
        serde_json::from_str(
            payload["view"]["private_metadata"]
                .as_str()
                .ok_or(Forbidden)?,
        )
        .map_err(|_| Forbidden)?
    } else {
        (
            action["value"].as_str().ok_or(Forbidden)?,
            payload["channel"]["id"].as_str().ok_or(Forbidden)?,
            payload["container"]["message_ts"]
                .as_str()
                .ok_or(Forbidden)?,
        )
    };
    let (outbox, expected, digest, index) = crate::slack::verify_answer(app, token)?;
    if index == crate::slack::WRITE {
        if !opening && !submitting {
            return Err(Forbidden.into());
        }
    } else if payload["type"] != "block_actions"
        || action["action_id"] != format!("zack.answer.{index}")
    {
        return Err(Forbidden.into());
    }
    let ws = app.home().await?.ok_or(Forbidden)?;
    let mut tx = app.scoped(ws, Id::nil()).await?;
    let row=sqlx::query(&format!(
        "SELECT c.*,o.recipient FROM notification_outbox o
         JOIN workspaces w ON w.id=o.workspace_id AND w.slack_active
           AND o.recipient=ANY(w.slack_people)
         JOIN connectors c ON c.workspace_id=o.workspace_id AND c.id=o.connector_id AND c.enabled AND c.archived_at IS NULL
         JOIN actors a ON a.workspace_id=o.workspace_id AND a.id=o.recipient AND a.enabled AND a.archived_at IS NULL
         WHERE o.workspace_id=$1 AND o.id=$2 AND c.external_account_id=$3 AND a.slack_user_id=$4
           AND o.dm=$5 AND o.provider_receipt=$6 AND o.status='sent'
           AND (NOT $7 OR EXISTS(SELECT FROM requests r WHERE r.workspace_id=o.workspace_id
             AND o.item='request:'||r.id::text AND r.target_id=a.id AND r.kind='ask'
             AND r.rev=$8 AND r.archived_at IS NULL AND r.body->>'notice' IS DISTINCT FROM 'true' AND {}
             AND (r.state='fallback' OR (r.state='pending' AND r.deadline>now()))))",
         zack_core::slack_request_visible_sql(None)))
        .bind(ws).bind(outbox).bind(team).bind(uid).bind(channel).bind(ts).bind(opening).bind(expected)
        .fetch_optional(&mut *tx).await.map_err(db)?.ok_or(Forbidden)?;
    let connector = row.get("id");
    if !crate::slack::enabled_for(app, row.get("recipient")) {
        return Err(Forbidden.into());
    }
    let nonce = format!("action:{nonce}");
    if opening {
        let trigger = payload["trigger_id"].as_str().ok_or(InvalidInput)?;
        let safe = object!({"type":"write"});
        if let Intake::New(id) = intake(&mut tx, ws, connector, &nonce, body, &safe).await? {
            settle(&mut tx, ws, id, "processed").await?;
            tx.commit().await.map_err(db)?;
            let metadata = object!([token, channel, ts]).to_string();
            crate::slack::open_answer(app, &row, trigger, metadata).await?;
        }
        return Ok(None);
    }
    let sealed = if submitting {
        let text = payload["view"]["state"]["values"]["answer"]["text"]["value"]
            .as_str()
            .ok_or(InvalidInput)?;
        Some(b64(&app.keys.seal(
            "slack.answer",
            &[ws.as_bytes(), outbox.as_bytes(), nonce.as_bytes()],
            text.as_bytes(),
        )))
    } else {
        None
    };
    let tap = Tap {
        outbox,
        expected,
        digest,
        index,
        sealed,
        team: team.into(),
        uid: uid.into(),
        channel: channel.into(),
        ts: ts.into(),
    };
    let safe = object!({"type":"answer","tap":tap});
    let delivery = intake(&mut tx, ws, connector, &nonce, body, &safe).await?;
    tx.commit().await.map_err(db)?;
    Ok(Some((ws, delivery)))
}

pub(crate) async fn recover_answer(app: &App, ws: Id) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    let pending:Option<Id>=sqlx::query_scalar(
        "UPDATE connector_deliveries SET attempts=attempts+1,slack_next_attempt=now()+make_interval(secs=>least(900,30*(1<<least(attempts,5))))
         WHERE workspace_id=$1 AND id=(
           SELECT d.id FROM connector_deliveries d JOIN connectors c ON c.workspace_id=d.workspace_id AND c.id=d.connector_id
           WHERE d.workspace_id=$1 AND d.state='pending' AND d.safe_payload->>'type'='answer'
           AND EXISTS(SELECT FROM notification_outbox o WHERE o.workspace_id=d.workspace_id
             AND o.id=(d.safe_payload->'tap'->>'outbox')::uuid AND o.recipient=ANY($2))
           AND coalesce(d.slack_next_attempt,d.received_at+interval '15 seconds')<=now()
           AND (c.slack_retry_at IS NULL OR c.slack_retry_at<=now())
           ORDER BY received_at LIMIT 1 FOR UPDATE OF d SKIP LOCKED) RETURNING id")
        .bind(ws).bind(crate::slack::audience(app).unwrap_or_default()).fetch_optional(&mut *tx).await.map_err(db)?;
    tx.commit().await.map_err(db)?;
    if let Some(id) = pending {
        let _ = process_answer(app, ws, id).await;
    }
    Ok(())
}

async fn process_answer(app: &App, ws: Id, delivery: Id) -> Result<Response, Problem> {
    let result = apply_answer(app, ws, delivery).await;
    if let Err(ref err) = result {
        let mut tx = app.scoped(ws, Id::nil()).await?;
        crate::slack::lock(&mut tx, ws).await?;
        let failed:Option<bool>=sqlx::query_scalar("UPDATE connector_deliveries d SET state=CASE WHEN $3 AND EXISTS(
              SELECT FROM notification_outbox o JOIN requests r ON r.workspace_id=o.workspace_id
                AND r.id=split_part(o.item,':',2)::uuid
              WHERE o.workspace_id=d.workspace_id AND o.id=(d.safe_payload->'tap'->>'outbox')::uuid
                AND r.archived_at IS NULL AND (r.state='fallback' OR (r.state='pending' AND r.deadline>now())))
              THEN 'pending' ELSE 'failed' END
            WHERE workspace_id=$1 AND id=$2 AND state='pending' RETURNING state='failed'")
            .bind(ws).bind(delivery).bind(err.0.code==ErrorCode::Unavailable).fetch_optional(&mut *tx).await.map_err(db)?;
        if failed == Some(true) {
            refresh_tap(&mut tx, ws, delivery, true).await?;
        }
        tx.commit().await.map_err(db)?;
    }
    result
}

// A tap can outlive the card revision or the request. Queue the refresh
// atomically with settlement and only for the already addressed DM.
async fn refresh_tap(tx: &mut Tx<'_>, ws: Id, delivery: Id, failed: bool) -> Result<(), ErrorCode> {
    sqlx::query("INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,recipient,item,commit_seq)
        SELECT o.workspace_id,o.event_id,o.connector_id,'tap:'||d.id::text,
            jsonb_build_object('event','edit','tap_failed',$3::bool),o.recipient,o.item,w.sync_seq
        FROM connector_deliveries d JOIN notification_outbox o ON o.workspace_id=d.workspace_id
            AND o.id=(d.safe_payload->'tap'->>'outbox')::uuid AND o.connector_id=d.connector_id
        JOIN workspaces w ON w.id=o.workspace_id AND w.slack_active AND o.recipient=ANY(w.slack_people)
        JOIN connectors c ON c.workspace_id=w.id AND c.id=o.connector_id AND c.enabled
        WHERE d.workspace_id=$1 AND d.id=$2 AND ($3 OR NOT EXISTS(
          SELECT FROM notification_outbox n WHERE n.workspace_id=w.id AND n.item=o.item
          AND n.connector_id=o.connector_id AND n.recipient=o.recipient AND n.status='pending'
          AND n.template_args->>'event'='edit'))
        ON CONFLICT DO NOTHING").bind(ws).bind(delivery).bind(failed).execute(&mut **tx).await.map_err(db)?;
    Ok(())
}

async fn apply_answer(app: &App, ws: Id, delivery: Id) -> Result<Response, Problem> {
    use zack_proto::{ErrorCode::*, Reply, RequestAnswerInput};
    let mut tx = app.scoped(ws, Id::nil()).await?;
    let (value, nonce): (Value, String) = sqlx::query_as(
        "SELECT safe_payload->'tap',delivery_id FROM connector_deliveries
        WHERE workspace_id=$1 AND id=$2 AND state='pending'",
    )
    .bind(ws)
    .bind(delivery)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    let Tap {
        outbox,
        expected,
        digest,
        index,
        sealed,
        team,
        uid,
        channel,
        ts,
    } = serde_json::from_value(value).map_err(|_| InvalidInput)?;
    let email = crate::slack::confirm(app, ws, outbox, &team, &uid).await?;
    let mut tx = app.scoped(ws, Id::nil()).await?;
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(ws)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
    let pending:bool=sqlx::query_scalar("SELECT state='pending' FROM connector_deliveries WHERE workspace_id=$1 AND id=$2 FOR UPDATE")
        .bind(ws).bind(delivery).fetch_one(&mut *tx).await.map_err(db)?;
    if !pending {
        return Ok(status("duplicate"));
    }
    let row=sqlx::query(&format!(
        "SELECT r.id,r.rev,r.state,r.body,r.deadline<=clock_timestamp() AS expired,a.id AS person FROM notification_outbox o
         JOIN connectors c ON c.workspace_id=o.workspace_id AND c.id=o.connector_id AND c.enabled AND c.archived_at IS NULL
         JOIN actors a ON a.workspace_id=o.workspace_id AND a.id=o.recipient AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
         JOIN requests r ON r.workspace_id=o.workspace_id AND o.item LIKE 'request:%' AND r.id=split_part(o.item,':',2)::uuid AND r.target_id=a.id
         WHERE o.workspace_id=$1 AND o.id=$2 AND c.external_account_id=$3 AND a.slack_user_id=$4
           AND NOT EXISTS(SELECT FROM removed_logins l WHERE l.workspace_id=a.workspace_id AND lower(l.email)=lower(a.verified_email))
           AND lower(a.verified_email)=lower($5) AND o.dm=$6 AND o.provider_receipt=$7 AND o.status='sent'
           AND r.kind='ask' AND r.archived_at IS NULL AND r.body->>'notice' IS DISTINCT FROM 'true' AND {}",
         zack_core::slack_request_visible_sql(None)))
        .bind(ws).bind(outbox).bind(team).bind(uid).bind(email).bind(channel).bind(ts)
        .fetch_optional(&mut *tx).await.map_err(db)?.ok_or(Forbidden)?;
    let actor: Id = row.get("person");
    let id: Id = row.get("id");
    let card: Value = row.get("body");
    if row.get::<i64, _>("rev") != expected
        || !matches!(row.get::<&str, _>("state"), "pending" | "fallback")
        || (row.get::<&str, _>("state") == "pending"
            && row.get::<Option<bool>, _>("expired") == Some(true))
        || digest != sha256(card.to_string().as_bytes())
        // A message from before may still have the buttons.
        || crate::hides(&card)
    {
        settle(&mut tx, ws, delivery, "ignored").await?;
        refresh_tap(
            &mut tx,
            ws,
            delivery,
            row.get::<&str, _>("state") != "answered",
        )
        .await?;
        tx.commit().await.map_err(db)?;
        if index == crate::slack::WRITE {
            return Ok(json(200,object!({"response_action":"errors","errors":{"answer":"This question changed. Open the latest card."}}).to_string()));
        }
        return Ok(status("stale"));
    }
    let text = if index == crate::slack::WRITE {
        let bytes = sealed
            .as_deref()
            .and_then(crate::keys::unb64)
            .ok_or(Forbidden)?;
        let plain = app
            .keys
            .open(
                "slack.answer",
                &[ws.as_bytes(), outbox.as_bytes(), nonce.as_bytes()],
                &bytes,
            )
            .ok_or(Forbidden)?;
        String::from_utf8(plain).map_err(|_| InvalidInput)?
    } else {
        card["options"][index].as_str().ok_or(Forbidden)?.to_owned()
    };
    crate::set_scope(&mut tx, ws, actor).await?;
    // Give this signed action its own non-login audit identity. It is never
    // exposed as an active installation and borrows no device credentials.
    let connection = sqlx::query_scalar(
        "WITH person AS (UPDATE actors SET slack_action_id=coalesce(slack_action_id,gen_random_uuid())
             WHERE workspace_id=$1 AND id=$2 RETURNING slack_action_id)
         INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key)
         SELECT $1,slack_action_id,$2,'Slack answer','slack-action','' FROM person
         ON CONFLICT(workspace_id,id) DO UPDATE SET revoked_at=NULL
           WHERE connections.actor_id=$2 AND connections.client_id='slack-action' AND connections.revoked_at IS NOT NULL
         RETURNING id",
    )
    .bind(ws)
    .bind(actor)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    let principal = Principal {
        workspace: ws,
        actor,
        connection,
        private: false,
    };
    let call = Call {
        core: &app.core,
        auth: principal,
        idempotency_key: nonce.strip_prefix("action:"),
        waits: false,
    };
    let input = RequestAnswerInput {
        id,
        expected: Rev::new(expected)?,
        reply: Reply::Answer { text },
    };
    Input::RequestAnswer(Box::new(input.clone())).validate()?;
    zack_core::requests::request_answer(&mut tx, call, input).await?;
    sqlx::query("UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND id=$2")
        .bind(ws)
        .bind(connection)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    sqlx::query("UPDATE connector_deliveries SET state='processed',safe_payload=safe_payload #- '{tap,sealed}'
        WHERE workspace_id=$1 AND id=$2")
        .bind(ws).bind(delivery).execute(&mut *tx).await.map_err(db)?;
    let seq = frames::next_seq(&mut tx, ws).await?;
    let hint = frames::hint(&mut tx, ws, seq).await?;
    tx.commit().await.map_err(db)?;
    app.core.publish_hint(hint);
    if index == crate::slack::WRITE {
        return Ok(json(200, r#"{"response_action":"clear"}"#));
    }
    Ok(status("answered"))
}
