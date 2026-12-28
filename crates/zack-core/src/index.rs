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

/// The comments of an issue go and come with it. What they say stays indexed: the search asks for the
/// issue anyway.
pub(crate) async fn shelve(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    comments: &[Id],
    archived: bool,
) -> Result<(), ErrorCode> {
    sqlx::query(
        "UPDATE memory_entities SET archived_at=CASE WHEN $4 THEN now() END,updated_at=now()
         WHERE workspace_id=$1 AND (kind='issue' AND object_id=$2 OR kind='comment' AND object_id=ANY($3))",
    )
    .bind(workspace)
    .bind(issue)
    .bind(comments)
    .bind(archived)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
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
                a.id,$3,e.sync_seq,CASE WHEN w.slack_active AND (cardinality(w.slack_people)=0 OR a.id=ANY(w.slack_people))
                  THEN 'pending' ELSE 'skipped' END,
                CASE WHEN NOT w.slack_active THEN 'disabled'
                  WHEN cardinality(w.slack_people)>0 AND NOT a.id=ANY(w.slack_people) THEN 'not_enabled' END
         FROM connectors c JOIN workspaces w ON w.id=c.workspace_id
         JOIN audit_events e ON e.workspace_id=w.id AND e.id=$2
         JOIN actors a ON a.workspace_id=w.id AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
         WHERE w.id=$1 AND c.slack_bot IS NOT NULL AND c.enabled AND c.archived_at IS NULL
           AND (a.id=ANY($5) OR ($4='edit' AND EXISTS (
             SELECT 1 FROM notification_outbox o WHERE o.workspace_id=w.id AND o.connector_id=c.id
             AND o.item=$3 AND o.recipient=a.id AND o.status IN ('sent','claimed','pending'))))
         ON CONFLICT DO NOTHING",
    ).bind(workspace).bind(event).bind(item).bind(name).bind(people)
    .execute(&mut **tx).await.map_err(db)?;
    Ok(())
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
                  ((kind IN ('ask','takeover','key') AND state='pending' AND target_id=$3)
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
    sqlx::query(
        "WITH items AS (
            SELECT 'issue:'||$3::uuid::text AS item UNION ALL
            SELECT 'request:'||id::text FROM requests WHERE workspace_id=$1 AND issue_id=$3
         )
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,
                                        recipient,item,commit_seq)
         SELECT o.workspace_id,e.id,c.id,'redact:'||o.id::text,
                jsonb_build_object('event','edit','redact',o.id),o.recipient,o.item,e.sync_seq
         FROM items JOIN notification_outbox o USING(item)
         JOIN workspaces w ON w.id=o.workspace_id AND w.slack_active
         JOIN connectors c ON c.workspace_id=w.id AND c.id=o.connector_id AND c.enabled AND c.archived_at IS NULL
         JOIN audit_events e ON e.workspace_id=w.id AND e.id=$2
         WHERE w.id=$1 AND c.slack_bot IS NOT NULL AND o.template_args->>'event'<>'edit'
           AND (o.status IN ('sent','claimed') OR (o.status='pending' AND o.uncertain))
           AND (cardinality(w.slack_people)=0 OR o.recipient=ANY(w.slack_people))
         ON CONFLICT DO NOTHING"
    ).bind(workspace).bind(event).bind(issue).execute(&mut **tx).await.map_err(db)?;
    Ok(())
}
