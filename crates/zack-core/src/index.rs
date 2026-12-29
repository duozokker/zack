//! Provider notifications that commit together with their cause, and leaving the search index.

use crate::Tx;
use crate::access::db;
use zack_proto::{ErrorCode, Id, Issue, Scope, SignalKind};

/// Take a deleted or tombstoned record out of retrieval. Its history stays.
pub async fn forget(tx: &mut Tx<'_>, workspace: Id, kind: &str, id: Id) -> Result<(), ErrorCode> {
    sqlx::query(
        "WITH gone AS (UPDATE memory_entities SET archived_at=now(),updated_at=now()
           WHERE workspace_id=$1 AND kind=$2 AND object_id=$3 RETURNING id)
         DELETE FROM search_documents d USING gone WHERE d.workspace_id=$1 AND d.entity_id=gone.id",
    )
    .bind(workspace)
    .bind(kind)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// A live request (alias r) can outlast its issue, and its words can be taken back. Pass the recipient's SQL
/// bind for a private link, or None for text and buttons visible in Slack.
pub fn slack_request_visible_sql(reader: Option<&str>) -> String {
    let reader = reader.unwrap_or("NULL::uuid");
    let standing = zack_memory::scope::standing("'issue'", "r.issue_id", reader, reader);
    format!(
        "((r.issue_id IS NULL OR {standing}<2) AND r.body->'_hidden' IS DISTINCT FROM 'true'::jsonb)"
    )
}

/// Only identifiers go into the queue. Resolve content and DM membership again
/// at delivery. An edit never starts a conversation on its own.
async fn enqueue(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
    item: String,
    name: &str,
    people: &[Id],
) -> Result<(), ErrorCode> {
    sqlx::query(
        "INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,
                                        recipient,item,commit_seq,status,reason)
         SELECT c.workspace_id,e.id,c.id,a.id::text||':'||$3,jsonb_build_object('event',$4::text),
                a.id,$3,e.sync_seq,CASE WHEN w.slack_active AND a.id=ANY(w.slack_people)
                  THEN 'pending' ELSE 'skipped' END,
                CASE WHEN NOT w.slack_active THEN 'disabled'
                  WHEN NOT a.id=ANY(w.slack_people) THEN 'not_enabled' END
         FROM connectors c JOIN workspaces w ON w.id=c.workspace_id
         JOIN audit_events e ON e.workspace_id=w.id AND e.id=$2
         JOIN actors a ON a.workspace_id=w.id AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
         WHERE w.id=$1 AND c.slack_bot IS NOT NULL AND c.enabled AND c.archived_at IS NULL
           AND (a.id=ANY($5) OR ($4='edit' AND EXISTS (
             SELECT 1 FROM notification_outbox o WHERE o.workspace_id=w.id AND o.connector_id=c.id
             AND o.item=$3 AND o.recipient=a.id AND o.status IN ('sent','claimed','pending'))))
           -- Whoever made it in Slack already has its message there. That one changes, no second one comes.
           AND NOT ($4='issue.done' AND EXISTS (
             SELECT 1 FROM notification_outbox o WHERE o.workspace_id=w.id AND o.connector_id=c.id AND o.item=$3
             AND o.recipient=a.id AND o.template_args->>'event'='issue.made' AND o.status IN ('sent','claimed','pending')))
         ON CONFLICT DO NOTHING",
    ).bind(workspace).bind(event).bind(item).bind(name).bind(people)
    .execute(&mut **tx).await.map_err(db)?;
    Ok(())
}

/// Somebody made this issue in Slack, so its message there is the one that follows it.
pub async fn announce_made(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    person: Id,
) -> Result<(), ErrorCode> {
    let event: Option<Id> = sqlx::query_scalar(
        "SELECT e.id FROM audit_events e JOIN issues i ON i.workspace_id=e.workspace_id AND i.id=$2 AND i.scope='workspace'
         WHERE e.workspace_id=$1 AND e.subjects[1]='issue:'||$2::text AND e.op='issue.create' ORDER BY e.sync_seq DESC LIMIT 1",
    )
    .bind(workspace)
    .bind(issue)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(event) = event else { return Ok(()) };
    let item = format!("issue:{issue}");
    enqueue(tx, workspace, event, item, "issue.made", &[person]).await
}

pub async fn announce_issue(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
    name: &str,
    issue: &Issue,
) -> Result<(), ErrorCode> {
    let item = format!("issue:{}", issue.id);
    if name == "issue.assigned" && issue.scope == Some(Scope::Workspace) {
        let recipients=sqlx::query_scalar(
            "SELECT $3::uuid FROM audit_events e JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
             WHERE e.workspace_id=$1 AND e.id=$2 AND a.kind='human' AND a.id<>$3 AND e.op<>'event.undo'"
        ).bind(workspace).bind(event).bind(issue.assignee).fetch_all(&mut **tx).await.map_err(db)?;
        enqueue(tx, workspace, event, item.clone(), name, &recipients).await?;
    }
    if name == "issue.done" {
        // A prerequisite can unblock several issues owned by the same person.
        // Include agents working on the dependent issue even with Slack off.
        let mut waiting:Vec<Id>=sqlx::query_scalar(
            "WITH dependents AS (
               SELECT i.id,coalesce(i.assignee_id,i.creator_id) AS who FROM issue_relations r
               JOIN issues i ON i.workspace_id=r.workspace_id AND i.id=r.to_id
               WHERE r.workspace_id=$1 AND r.from_id=$2 AND r.relation='blocks'
               AND i.archived_at IS NULL AND i.status NOT IN ('done','canceled')),
             assignment AS (
               SELECT e.actor_id AS who,i.assignee_id FROM issues i JOIN audit_events e ON e.workspace_id=i.workspace_id
                 AND e.subjects[1]='issue:'||$2::text
                 AND e.safe_changes @> '[{\"field\":\"assignee\"}]'::jsonb
               WHERE i.workspace_id=$1 AND i.id=$2 AND i.assignee_id IS NOT NULL
                 AND e.safe_changes @> jsonb_build_array(jsonb_build_object('field','assignee','after',i.assignee_id))
               ORDER BY e.sync_seq DESC LIMIT 1)
             SELECT who FROM dependents UNION
             SELECT c.actor_id FROM dependents d JOIN agent_sessions s ON s.workspace_id=$1 AND s.issue_id=d.id
             JOIN connections c ON c.workspace_id=$1 AND c.id=s.connection_id
             WHERE s.archived_at IS NULL AND c.revoked_at IS NULL AND s.state='waiting_for_human'
             UNION SELECT who FROM assignment WHERE who<>assignee_id"
        ).bind(workspace).bind(issue.id).fetch_all(&mut **tx).await.map_err(db)?;
        if !waiting.is_empty() {
            let actor: Id = sqlx::query_scalar(
                "SELECT actor_id FROM audit_events WHERE workspace_id=$1 AND id=$2",
            )
            .bind(workspace)
            .bind(event)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
            waiting.retain(|person| *person != actor);
            let mut frame = crate::sync::Frame::default();
            frame.signal(
                event,
                SignalKind::Outcome,
                crate::access::object("issue", issue.id),
                None,
                waiting.clone(),
                None,
            );
            frame
                .stage(
                    tx,
                    crate::sync::Origin {
                        workspace,
                        actor,
                        connection: None,
                    },
                )
                .await?;
            if issue.scope == Some(Scope::Workspace) {
                let people = sqlx::query_scalar(
                    "SELECT id FROM actors WHERE workspace_id=$1 AND id=ANY($2)
                     AND kind='human' AND enabled AND archived_at IS NULL",
                )
                .bind(workspace)
                .bind(&waiting)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?;
                enqueue(tx, workspace, event, item.clone(), name, &people).await?;
            }
        }
    }
    if issue.scope == Some(Scope::Workspace) {
        enqueue(tx, workspace, event, item, "edit", &[]).await?;
    }
    Ok(())
}

/// Use the same approval signals that address the inbox. Opening a handoff
/// is not a decision. Its release, after an agent claims it, is.
pub(crate) async fn announce_request(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
    request: Id,
    signal: Option<(SignalKind, &[Id])>,
) -> Result<(), ErrorCode> {
    let item = format!("request:{request}");
    match signal {
        Some((SignalKind::Approval, [recipient])) => {
            let people = sqlx::query_scalar(
                "SELECT $3::uuid FROM requests WHERE workspace_id=$1 AND id=$2 AND
                  ((kind IN ('ask','key') AND state='pending' AND target_id=$3)
                   OR (kind='handoff' AND state='pending_release'))",
            )
            .bind(workspace)
            .bind(request)
            .bind(recipient)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
            if !people.is_empty() {
                enqueue(
                    tx,
                    workspace,
                    event,
                    item.clone(),
                    "request.opened",
                    &people,
                )
                .await?;
            }
        }
        Some((SignalKind::Outcome | SignalKind::Answer, to)) => {
            let people=sqlx::query_scalar(
                "SELECT requester_id FROM requests WHERE workspace_id=$1 AND id=$2 AND requester_id=ANY($3)
                  AND ((kind='ask' AND state='answered') OR (kind='handoff' AND state='delivered'))"
            ).bind(workspace).bind(request).bind(to).fetch_all(&mut **tx).await.map_err(db)?;
            if !people.is_empty() {
                enqueue(
                    tx,
                    workspace,
                    event,
                    item.clone(),
                    "request.answered",
                    &people,
                )
                .await?;
            }
        }
        _ => {}
    }
    enqueue(tx, workspace, event, item, "edit", &[]).await
}

/// One silent edit per original message, including any send still in flight.
/// The source row supplies the exact DM and timestamp even after a remap.
/// Each edit has its own lease, so a failed update can be retried on its own.
pub(crate) async fn redact_cards(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
    issue: Id,
) -> Result<(), ErrorCode> {
    queue_redactions(tx, workspace, Some(event), Some(issue), &[]).await
}
/// The same for requests whose words were taken back.
pub(crate) async fn redact_requests(
    tx: &mut Tx<'_>,
    workspace: Id,
    requests: &[Id],
) -> Result<(), ErrorCode> {
    queue_redactions(tx, workspace, None, None, requests).await
}

/// Called under the workspace lock on activation and installation. Never
/// reuse a receipt with another team's bot, even if the DM IDs coincide.
pub async fn catch_up_redactions(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    queue_redactions(tx, workspace, None, None, &[]).await
}

async fn queue_redactions(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Option<Id>,
    issue: Option<Id>,
    requests: &[Id],
) -> Result<(), ErrorCode> {
    // Without an issue and without requests it is about everything.
    sqlx::query(
        "WITH private AS (
            SELECT id FROM issues WHERE workspace_id=$1 AND scope='private' AND ($3::uuid IS NULL OR id=$3) AND $4::uuid[]='{}'
         ), items AS (
            SELECT 'issue:'||id::text AS item FROM private UNION ALL
            SELECT 'request:'||r.id::text FROM requests r JOIN private i ON i.id=r.issue_id WHERE r.workspace_id=$1
            UNION SELECT 'request:'||r.id::text FROM requests r WHERE r.workspace_id=$1 AND r.body->'_hidden'='true'::jsonb
              AND $3::uuid IS NULL AND ($4::uuid[]='{}' OR r.id=ANY($4))
         )
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,
                                        recipient,item,commit_seq)
         SELECT o.workspace_id,coalesce(e.id,o.event_id),c.id,'redact:'||gen_random_uuid()::text,
                jsonb_build_object('event','edit','redact',o.id),o.recipient,o.item,coalesce(e.sync_seq,w.sync_seq)
         FROM items JOIN notification_outbox o USING(item)
         JOIN workspaces w ON w.id=o.workspace_id AND w.slack_active
         JOIN connectors src ON src.workspace_id=w.id AND src.id=o.connector_id
         JOIN connectors c ON c.workspace_id=w.id AND c.enabled AND c.archived_at IS NULL
           AND c.slack_bot=src.slack_bot AND c.external_account_id=src.external_account_id
         LEFT JOIN audit_events e ON e.workspace_id=w.id AND e.id=$2
         WHERE w.id=$1 AND o.template_args->>'event'<>'edit' AND NOT o.slack_redacted
           AND ((o.status='sent' AND o.provider_receipt IS NOT NULL)
             OR o.uncertain OR (o.connector_id=c.id AND o.status='claimed'))
         ON CONFLICT DO NOTHING"
    ).bind(workspace).bind(event).bind(issue).bind(requests).execute(&mut **tx).await.map_err(db)?;
    Ok(())
}
