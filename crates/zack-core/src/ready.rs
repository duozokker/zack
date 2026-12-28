//! What blocks an issue, when it is ready, who accepts it, and what waits behind it.
//!
//! These rules exist once. The guard of a transition, the flags on an issue record, the filter of
//! `issue.list`, the inbox and whatever starts work later all use the ones below.

use crate::Tx;
use crate::access::db;
use crate::sync::{Audience, Frame};
use zack_proto::{ErrorCode, Id, Rev};

/// Whether an open issue blocks issue alias `i`. It counts every blocker, also one the reader may
/// not see: a hidden blocker blocks as well. Readers get the answer and never the name.
#[macro_export]
macro_rules! issue_blocked {
    () => {
        "EXISTS(SELECT FROM issue_relations br JOIN issues b ON b.workspace_id=br.workspace_id AND b.id=br.from_id
           WHERE br.workspace_id=i.workspace_id AND br.to_id=i.id AND br.relation='blocks'
             AND b.archived_at IS NULL AND b.status NOT IN ('done','canceled'))"
    };
}
/// Whether somebody still waits for an answer on issue alias `i`. After the deadline nobody can give
/// one any more, although the sweep may not have been there yet.
#[macro_export]
macro_rules! issue_asked {
    () => {
        "EXISTS(SELECT FROM requests q WHERE q.workspace_id=i.workspace_id AND q.issue_id=i.id AND q.archived_at IS NULL
           AND q.state IN ('pending','open','pending_release','released')
           AND (q.deadline IS NULL OR q.deadline>clock_timestamp()))"
    };
}
/// Whether somebody could start issue alias `i` now. A parent is not ready while a child is open,
/// or its work would be done twice.
#[macro_export]
macro_rules! issue_ready {
    () => {
        concat!(
            "(i.status='todo' AND i.archived_at IS NULL AND NOT ",
            $crate::issue_blocked!(),
            " AND NOT EXISTS(SELECT FROM issues c WHERE c.workspace_id=i.workspace_id AND c.parent_id=i.id
                 AND c.archived_at IS NULL AND c.status NOT IN ('done','canceled'))
              AND NOT EXISTS(SELECT FROM projects p WHERE p.workspace_id=i.workspace_id AND p.id=i.project_id
                 AND p.archived_at IS NOT NULL))"
        )
    };
}
/// The person who accepts the finished work of issue alias `i`: whoever is behind its creator, else
/// its project lead, else whoever is behind its assignee. Only the first may see a private issue.
#[macro_export]
macro_rules! issue_acceptor {
    () => {
        concat!(
            "(SELECT p.id FROM unnest(ARRAY[",
            $crate::human_of!("i.workspace_id", "i.creator_id"),
            ",",
            $crate::human_of!(
                "i.workspace_id",
                "(SELECT l.lead_id FROM projects l WHERE l.workspace_id=i.workspace_id AND l.id=i.project_id)"
            ),
            ",",
            $crate::human_of!("i.workspace_id", "i.assignee_id"),
            "]) WITH ORDINALITY u(id,n)
               JOIN actors p ON p.workspace_id=i.workspace_id AND p.id=u.id AND p.enabled AND p.archived_at IS NULL
              WHERE i.scope='workspace' OR u.n=1 ORDER BY u.n LIMIT 1)"
        )
    };
}
/// How many open issues wait behind the issue with this id in workspace $1, over any number of
/// steps. A closed issue holds nothing up, and neither does what comes after it.
macro_rules! issues_waiting {
    ($issue:literal) => {
        concat!(
            "(WITH RECURSIVE behind(id) AS (
                SELECT o.id FROM issues o WHERE o.workspace_id=$1 AND o.id=",
            $issue,
            " AND o.archived_at IS NULL AND o.status NOT IN ('done','canceled')
                UNION SELECT w.id FROM behind JOIN issue_relations r ON r.workspace_id=$1 AND r.from_id=behind.id AND r.relation='blocks'
                  JOIN issues w ON w.workspace_id=$1 AND w.id=r.to_id AND w.archived_at IS NULL AND w.status NOT IN ('done','canceled'))
              SELECT count(*) FROM behind WHERE id<>", $issue, ")"
        )
    };
}
pub(crate) use issues_waiting;

pub async fn blocked(tx: &mut Tx<'_>, workspace: Id, issue: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.id=$2 AND ",
        issue_blocked!(),
        ")"
    ))
    .bind(workspace)
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Open issues whose flags hang on these issues: whatever they block, and their parents.
pub(crate) async fn neighbors(
    tx: &mut Tx<'_>,
    workspace: Id,
    issues: &[Id],
) -> Result<Vec<(Id, Rev)>, ErrorCode> {
    if issues.is_empty() {
        return Ok(vec![]);
    }
    named(
        sqlx::query_as(
            "SELECT i.id,i.rev FROM issues i WHERE i.workspace_id=$1 AND i.archived_at IS NULL
               AND i.status NOT IN ('done','canceled') AND i.id IN (
                 SELECT to_id FROM issue_relations WHERE workspace_id=$1 AND from_id=ANY($2) AND relation='blocks'
                 UNION SELECT parent_id FROM issues WHERE workspace_id=$1 AND id=ANY($2))
             ORDER BY i.id",
        )
        .bind(workspace)
        .bind(issues)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?,
    )
}
fn named(rows: Vec<(Id, i64)>) -> Result<Vec<(Id, Rev)>, ErrorCode> {
    rows.into_iter()
        .map(|(id, rev)| Ok((id, Rev::new(rev)?)))
        .collect()
}

/// Name issues whose flags changed although nobody wrote them. The commit itself names what hangs on
/// a written issue. This is for what the rows no longer tell: a former parent, a removed relation,
/// and a project that was archived or came back.
pub(crate) async fn follow(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    issues: &[Id],
    project: Option<Id>,
) -> Result<(), ErrorCode> {
    let rows = sqlx::query_as(
        "SELECT id,rev FROM issues WHERE workspace_id=$1 AND archived_at IS NULL
           AND (id=ANY($2) OR project_id=$3 AND status='todo') ORDER BY id",
    )
    .bind(workspace)
    .bind(issues)
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, rev) in named(rows)? {
        frame.follow("issue", id, rev, Audience::workspace());
    }
    Ok(())
}
