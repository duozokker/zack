//! Projects nobody touches step aside, and come back with the next thing that happens in them.

use crate::access::{accountable, db, json, object};
use crate::projects::told;
use crate::sync::{Audience, Frame, Origin, diff};
use crate::{Tx, issue_asked, ready};
use zack_proto::{EntityKind, ErrorCode, Id, Project, SignalKind, Time};

const QUIET_DAYS: i64 = 14;

/// The projects in which something happened, by the entries of alias `e` that match. A sweep is no
/// sign of life. An issue or page that left a project happened in that one too.
macro_rules! touched {
    ($entries:literal) => {
        concat!(
            "WITH entries AS MATERIALIZED (
               SELECT e.subjects,e.safe_changes FROM audit_events e
               WHERE e.workspace_id=$1 AND e.op NOT LIKE 'sweep.%' AND ", $entries, "
             ), refs AS MATERIALIZED (
               SELECT DISTINCT split_part(s,':',1) AS kind,
                 CASE WHEN s ~ '^[a-z_]+:[0-9a-f-]{36}$' THEN split_part(s,':',2)::uuid END AS id
               FROM entries,unnest(subjects) s
             ), left_behind AS (
               SELECT CASE WHEN c->>'before' ~ '^[0-9a-f-]{36}$' THEN (c->>'before')::uuid END AS id
               FROM entries,jsonb_array_elements(safe_changes) c WHERE c->>'field'='project'
             )
             SELECT id FROM refs WHERE kind='project'
             UNION SELECT id FROM left_behind
             UNION SELECT i.project_id FROM refs r JOIN issues i ON i.workspace_id=$1 AND i.id=r.id WHERE r.kind='issue'
             UNION SELECT i.project_id FROM refs r JOIN comments c ON c.workspace_id=$1 AND c.id=r.id
               JOIN issues i ON i.workspace_id=$1 AND i.id=c.issue_id WHERE r.kind='comment'
             UNION SELECT i.project_id FROM refs r JOIN requests q ON q.workspace_id=$1 AND q.id=r.id
               JOIN issues i ON i.workspace_id=$1 AND i.id=q.issue_id WHERE r.kind='request'
             UNION SELECT p.project_id FROM refs r JOIN pages p ON p.workspace_id=$1 AND p.id=r.id WHERE r.kind='page'
             UNION SELECT p.project_id FROM refs r JOIN memory_facts f ON f.workspace_id=$1 AND f.id=r.id
               JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id WHERE r.kind='fact'
             UNION SELECT m.project_id FROM refs r JOIN milestones m ON m.workspace_id=$1 AND m.id=r.id WHERE r.kind='milestone'
             UNION SELECT c.project_id FROM refs r JOIN cycles c ON c.workspace_id=$1 AND c.id=r.id WHERE r.kind='cycle'
             UNION SELECT k.project_id FROM refs r JOIN contacts k ON k.workspace_id=$1 AND k.id=r.id WHERE r.kind='contact'
             UNION SELECT k.project_id FROM refs r JOIN contact_notes n ON n.workspace_id=$1 AND n.id=r.id
               JOIN contacts k ON k.workspace_id=$1 AND k.id=n.contact_id WHERE r.kind='contact_note'
             UNION SELECT (c.config->>'project')::uuid FROM refs r JOIN connectors c ON c.workspace_id=$1 AND c.id=r.id
               WHERE r.kind='connector'
             UNION SELECT CASE WHEN o.op='project.save' THEN o.target_id ELSE coalesce(i.project_id,p.project_id,
                 (o.frozen_input->'fields'->>'project')::uuid,(o.frozen_input->>'project')::uuid) END
               FROM refs r JOIN proposals o ON o.workspace_id=$1 AND o.id=r.id
               LEFT JOIN issues i ON i.workspace_id=$1 AND i.id=o.target_id
               LEFT JOIN pages p ON p.workspace_id=$1 AND p.id=o.target_id WHERE r.kind='proposal'"
        )
    };
}

/// Archive every project without an entry for two weeks and tell its lead. Whatever still waits for
/// somebody, or for a day to come, keeps a project here.
pub(crate) async fn sweep(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let since = time - chrono::Duration::days(QUIET_DAYS);
    let still: Vec<(Id, Option<Id>)> = sqlx::query_as(concat!(
        "SELECT p.id,p.lead_id FROM projects p JOIN workspaces w ON w.id=p.workspace_id
         WHERE p.workspace_id=$1 AND p.archived_at IS NULL AND p.created_at<=$2 AND w.quiet_from<=$2
           AND (p.target_date IS NULL OR p.target_date<$3)
           AND NOT EXISTS(SELECT FROM milestones m WHERE m.workspace_id=$1 AND m.project_id=p.id AND m.archived_at IS NULL AND m.due_on>=$3)
           -- The end of a cycle is the first day after it.
           AND NOT EXISTS(SELECT FROM cycles c WHERE c.workspace_id=$1 AND c.project_id=p.id AND c.archived_at IS NULL AND c.end_date>$3)
           AND NOT EXISTS(SELECT FROM contacts k JOIN issues n ON n.workspace_id=$1 AND n.id=k.next_id
             WHERE k.workspace_id=$1 AND k.project_id=p.id AND k.archived_at IS NULL
               AND n.archived_at IS NULL AND n.status NOT IN ('done','canceled'))
           AND NOT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.project_id=p.id AND i.archived_at IS NULL AND (
             i.status IN ('in_progress','in_review')
             OR i.due_on>=$3 AND i.status NOT IN ('done','canceled')
             OR ",
        issue_asked!(),
        "    OR EXISTS(SELECT FROM agent_sessions s WHERE s.workspace_id=$1 AND s.issue_id=i.id AND s.archived_at IS NULL
                  AND s.state<>'idle' AND s.last_seen>clock_timestamp()-make_interval(secs=>$4))))
         ORDER BY p.id"
    ))
    .bind(workspace)
    .bind(since)
    .bind(time.date_naive())
    .bind(crate::auth::STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if still.is_empty() {
        return Ok(0);
    }
    let busy: Vec<Option<Id>> = sqlx::query_scalar(touched!("e.created_at>$2"))
        .bind(workspace)
        .bind(since)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let mut archived = 0;
    for (id, lead) in still {
        if busy.contains(&Some(id)) {
            continue;
        }
        let lead = match lead {
            Some(lead) => Some(accountable(tx, workspace, lead).await?),
            None => None,
        };
        let Some(actor) = (match lead {
            Some(lead) => Some(lead),
            None => somebody(tx, workspace).await?,
        }) else {
            continue;
        };
        let mut frame = Frame::default();
        let (event, project) = turn(tx, workspace, &mut frame, id, true).await?;
        frame.signal(
            event,
            SignalKind::Outcome,
            object("project", id),
            Some(format!("{} is quiet, archived", project.name)),
            lead.into_iter().collect(),
            None,
        );
        let origin = Origin {
            workspace,
            actor,
            connection: None,
        };
        frame.stage(tx, origin).await?;
        archived += 1;
    }
    Ok(archived)
}
/// Nobody leads it, so the entry stands under whoever has been here longest.
async fn somebody(tx: &mut Tx<'_>, workspace: Id) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar(
        "SELECT id FROM actors WHERE workspace_id=$1 AND kind='human' AND enabled AND archived_at IS NULL
         ORDER BY created_at,id LIMIT 1",
    )
    .bind(workspace)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}

/// Bring back the quiet projects in which the running commit did something. `next_seq` calls this,
/// so no way to write can forget it.
pub(crate) async fn wake(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    let quiet: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE workspace_id=$1 AND quiet_at IS NOT NULL ORDER BY id",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if quiet.is_empty() {
        return Ok(());
    }
    let next = crate::sync::pending_seq(tx, workspace).await?;
    // A save of the project itself says whether it is there. One that is only suggested would be
    // outdated at once if it moved the project it is about.
    let entries = touched!("e.sync_seq=$2 AND e.op<>'project.save'");
    let touched: Vec<Option<Id>> = sqlx::query_scalar(entries)
        .bind(workspace)
        .bind(next.get())
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let mut frame = Frame::default();
    for id in quiet.into_iter().filter(|id| touched.contains(&Some(*id))) {
        turn(tx, workspace, &mut frame, id, false).await?;
    }
    let by: Option<(Id, Option<Id>)> = sqlx::query_as(
        "SELECT actor_id,connection_id FROM audit_events WHERE workspace_id=$1 AND sync_seq=$2 AND op NOT LIKE 'sweep.%'
         ORDER BY id LIMIT 1",
    )
    .bind(workspace)
    .bind(next.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some((actor, connection)) = by else {
        return Ok(());
    };
    // An undo names the event it takes back on every entry. This one follows from the undo.
    sqlx::query("SELECT set_config('zack.undo','',true)")
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let origin = Origin {
        workspace,
        actor,
        connection,
    };
    frame.stage_any(tx, origin).await
}

/// Archive one project or bring it back, with the entry about it. An archived project makes its
/// issues wait, so they go along.
async fn turn(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    id: Id,
    quiet: bool,
) -> Result<(Id, Project), ErrorCode> {
    let find = crate::projects::projects;
    let gone = ErrorCode::Unavailable;
    let old = find(tx, workspace, &[id]).await?.pop().ok_or(gone)?;
    sqlx::query(
        "UPDATE projects SET archived_at=CASE WHEN $3 THEN now() END,quiet_at=CASE WHEN $3 THEN now() END,
           rev=rev+1,updated_at=now() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(id)
    .bind(quiet)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let new = find(tx, workspace, &[id]).await?.pop().ok_or(gone)?;
    zack_memory::index::refresh(tx, workspace, EntityKind::Project, id).await?;
    let subject = object("project", id);
    let changes = diff(&subject, Some(&told(json(&old)?)), Some(&told(json(&new)?)));
    let op = if quiet {
        "sweep.project"
    } else {
        "project.save"
    };
    let event = frame.event(op, vec![subject], changes, quiet, Audience::workspace());
    frame.upsert("project", id, new.rev);
    ready::follow(tx, workspace, frame, &[], Some(id)).await?;
    Ok((event, new))
}
