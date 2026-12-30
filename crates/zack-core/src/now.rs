//! What the agents of a person do right now.
//!
//! A computer tells it for its own sessions, and only the person the agent belongs to and the agent
//! itself read it. It stays out of the replica rows, which go to everybody, and changes no revision:
//! nobody is woken, and the log of changes does not grow.
use crate::access::{Get, Viewer, db};
use crate::auth::STALE_SECONDS;
use crate::sync::{Audience, Frame};
use crate::{Tx, issue_live, issue_visible};
use sqlx::Row;
use zack_proto::{
    ErrorCode, Id, Time,
    now::{Did, Doing, Heard, Live, Now, Other, SESSIONS, Told},
};

/// Longer than this ago says no more than this.
const AGES: u32 = 30 * 24 * 3600;

/// Whether issue `i` is what a session of connection `c` is at work on: it is in progress, that very
/// computer began it last, and no other agent has it by now. The word of a session alone does not
/// count, because a computer does not hear when somebody else moves the issue.
macro_rules! at_work {
    () => {
        "(i.status='in_progress' AND c.id=(SELECT r.connection_id FROM runs r WHERE r.workspace_id=i.workspace_id
             AND r.issue_id=i.id ORDER BY r.seq DESC LIMIT 1)
           AND NOT EXISTS(SELECT FROM actors _w WHERE _w.workspace_id=i.workspace_id AND _w.id=i.assignee_id
             AND _w.kind='agent' AND _w.id<>c.actor_id))"
    };
}
/// The issue that a session says it has, if this connection is at work on it.
pub(crate) async fn at_work(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Option<Id>,
) -> Result<Option<Id>, ErrorCode> {
    let Some(issue) = issue else {
        return Ok(None);
    };
    sqlx::query_scalar(concat!(
        "SELECT i.id FROM issues i JOIN connections c ON c.workspace_id=i.workspace_id AND c.id=$2
         WHERE i.workspace_id=$1 AND i.id=$3 AND ",
        at_work!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .bind(issue)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// Takes an issue off the sessions that are no longer at work on it.
pub(crate) async fn release(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    let freed = sqlx::query(concat!(
        "UPDATE agent_sessions s SET issue_id=NULL,rev=s.rev+1,updated_at=now() FROM issues i,connections c
         WHERE s.workspace_id=$1 AND s.issue_id=$2 AND i.workspace_id=$1 AND i.id=$2
           AND c.workspace_id=$1 AND c.id=s.connection_id AND NOT ",
        at_work!(),
        " RETURNING s.id,s.rev"
    ))
    .bind(workspace)
    .bind(issue)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for row in freed {
        let (id, rev) = (row.get("id"), row.rev_of("rev")?);
        frame.follow("agent_session", id, rev, Audience::workspace());
    }
    Ok(())
}

/// Notes that these sessions of the calling connection are still there, and what they do. One row of
/// each is all that changes: no lock on the workspace, no receipt, no number in the log. Returns those
/// that the server has as open.
pub async fn tell(tx: &mut Tx<'_>, viewer: &Viewer, told: &Told) -> Result<Heard, ErrorCode> {
    let plain = |did: &Did| did.doing.as_ref().is_none_or(Doing::plain);
    if viewer.human || told.sessions.len() > SESSIONS || !told.sessions.iter().all(plain) {
        return Err(ErrorCode::InvalidInput);
    }
    let (mut ids, mut verbs, mut objects, mut ages) = (vec![], vec![], vec![], vec![]);
    for s in &told.sessions {
        ids.push(s.session);
        verbs.push(s.doing.as_ref().map(|d| d.verb.code()));
        objects.push(s.doing.as_ref().and_then(|d| d.object.as_deref()));
        ages.push(s.ago.map(|ago| ago.min(AGES) as i32));
    }
    let known = sqlx::query_scalar(
        "UPDATE agent_sessions s SET last_seen=clock_timestamp(),doing_verb=n.verb,doing_object=n.object,
           sign_at=clock_timestamp()-make_interval(secs=>n.ago)
         FROM unnest($3::uuid[],$4::text[],$5::text[],$6::int[]) AS n(session,verb,object,ago)
         WHERE s.workspace_id=$1 AND s.connection_id=$2 AND s.session_id=n.session AND s.archived_at IS NULL
           AND s.listener AND s.last_seen>clock_timestamp()-make_interval(secs=>$7)
         RETURNING s.session_id",
    )
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .bind(ids)
    .bind(verbs)
    .bind(objects)
    .bind(ages)
    .bind(STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(Heard { known })
}

/// A session with the words for a page that has no replica beside it.
pub struct Shown {
    pub live: Live,
    pub agent: String,
    pub machine: String,
    pub issue: Option<(String, String)>,
    pub project: Option<String>,
}

/// The sessions that are open right now: the caller's own, or for a person those of their agents.
/// A computer that only waits for work beats under the id of its connection and is no session.
pub async fn shown(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<(Time, Vec<Shown>), ErrorCode> {
    let at = crate::access::now(tx).await?;
    let rows = sqlx::query(concat!(
        "SELECT s.id,s.state,s.doing_verb,s.doing_object,s.sign_at,a.id AS actor,a.name AS agent,c.device_label,
                i.id AS issue,zack_issue_key(i) AS key,i.title,p.name AS project
         FROM agent_sessions s
         JOIN connections c ON c.workspace_id=s.workspace_id AND c.id=s.connection_id
         JOIN actors a ON a.workspace_id=s.workspace_id AND a.id=c.actor_id
         LEFT JOIN issues i ON i.workspace_id=s.workspace_id AND i.id=s.issue_id
           AND ", at_work!(), " AND ", issue_live!(), " AND ", issue_visible!(),
        " LEFT JOIN projects p ON p.workspace_id=i.workspace_id AND p.id=i.project_id
         WHERE s.workspace_id=$1 AND s.archived_at IS NULL AND c.revoked_at IS NULL
           AND a.kind='agent' AND a.enabled AND a.archived_at IS NULL AND (a.id=$2 OR a.owner_id=$2)
           AND s.listener AND s.last_seen>clock_timestamp()-make_interval(secs=>$5)
           AND s.session_id<>s.connection_id
         ORDER BY s.created_at,s.id LIMIT 200"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let one = |row: &sqlx::postgres::PgRow| {
        let verb: Option<String> = row.get("doing_verb");
        let doing = match verb {
            Some(_) => Some(Doing {
                verb: row.code("doing_verb")?,
                object: row.get("doing_object"),
            }),
            None => None,
        };
        let issue: Option<Id> = row.get("issue");
        Ok(Shown {
            live: Live {
                session: row.get("id"),
                actor: row.get("actor"),
                issue,
                state: row.code("state")?,
                doing,
                sign: row.get("sign_at"),
            },
            agent: row.get("agent"),
            machine: row.get("device_label"),
            issue: issue.map(|_| (row.get("key"), row.get("title"))),
            project: row.get("project"),
        })
    };
    let all = rows.iter().map(one).collect::<Result<_, ErrorCode>>()?;
    Ok((at, all))
}
pub async fn now(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Now, ErrorCode> {
    let (at, all) = shown(tx, viewer).await?;
    let others = match viewer.human {
        true => Some(others(tx, viewer).await?),
        false => None,
    };
    Ok(Now {
        at,
        sessions: all.into_iter().map(|s| s.live).collect(),
        others,
    })
}
/// The sessions of everybody else's agents that are not idle, by the same clock as the own ones.
pub async fn others(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Vec<Other>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT s.id,s.state FROM agent_sessions s
         JOIN connections c ON c.workspace_id=s.workspace_id AND c.id=s.connection_id
         JOIN actors a ON a.workspace_id=s.workspace_id AND a.id=c.actor_id
         WHERE s.workspace_id=$1 AND s.archived_at IS NULL AND c.revoked_at IS NULL
           AND a.kind='agent' AND a.enabled AND a.archived_at IS NULL AND a.owner_id IS DISTINCT FROM $2
           AND s.listener AND s.last_seen>clock_timestamp()-make_interval(secs=>$3)
           AND s.session_id<>s.connection_id AND s.state<>'idle'
         ORDER BY s.created_at,s.id",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let one = |row: &sqlx::postgres::PgRow| {
        Ok(Other {
            session: row.get("id"),
            state: row.code("state")?,
        })
    };
    rows.iter().map(one).collect()
}
