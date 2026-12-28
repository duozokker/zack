//! Everything that ends because its time is over. Run on startup and then every hour.

use crate::Core;
use crate::Tx;
use crate::access::{Viewer, accountable, db, json, now, object};
use crate::sync::{Audience, Frame, Origin, hint, next_seq};
use sqlx::{PgPool, Row};
use zack_proto::{ErrorCode::*, *};

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SweepReport {
    pub workspaces: u32,
    /// Workspaces that could not be swept now. The next run tries them again.
    pub failed: u32,
    pub proposals: u32,
    pub backlog: u32,
    pub requests: u32,
    pub leases: u32,
    pub credentials: u32,
    pub projects: u32,
    /// Questions about quiet projects.
    pub asked: u32,
}
impl SweepReport {
    fn add(&mut self, other: &Self) {
        self.workspaces += other.workspaces;
        self.failed += other.failed;
        self.proposals += other.proposals;
        self.backlog += other.backlog;
        self.requests += other.requests;
        self.leases += other.leases;
        self.credentials += other.credentials;
        self.projects += other.projects;
        self.asked += other.asked;
    }
    fn changed(&self) -> bool {
        self.proposals
            + self.backlog
            + self.requests
            + self.leases
            + self.credentials
            + self.projects
            + self.asked
            > 0
    }
}

/// Sweep every workspace in its own transaction, so one broken workspace cannot hold up the rest.
/// Listing the workspaces needs a pool that is not subject to row security, anything else is `Unavailable`.
pub async fn run_sweep_once(core: &Core) -> Result<SweepReport, ErrorCode> {
    crate::access::all_workspaces(&core.pool).await?;
    let workspaces: Vec<Id> = sqlx::query_scalar(
        "SELECT w.id FROM workspaces w WHERE
            EXISTS(SELECT FROM proposals WHERE workspace_id=w.id AND state='pending' AND expires_at<=now())
         OR EXISTS(SELECT FROM issues WHERE workspace_id=w.id AND status='backlog' AND archived_at IS NULL AND expires_at<=now())
         OR EXISTS(SELECT FROM requests WHERE workspace_id=w.id AND state IN ('pending','open','pending_release','released') AND deadline<=now())
         OR EXISTS(SELECT FROM key_leases WHERE workspace_id=w.id AND state='active' AND expires_at<=now())
         OR EXISTS(SELECT FROM one_use_secrets WHERE workspace_id=w.id AND wrapped_dek IS NOT NULL AND expires_at<=now())
         OR EXISTS(SELECT FROM projects WHERE workspace_id=w.id AND archived_at IS NULL
              AND quiet_from<=now()-interval '14 days')
         ORDER BY w.id",
    )
    .fetch_all(&core.pool)
    .await
    .map_err(db)?;
    let mut report = SweepReport::default();
    for workspace in workspaces {
        match sweep_workspace(core, workspace).await {
            Ok(one) => report.add(&one),
            Err(_) => report.failed += 1,
        }
    }
    Ok(report)
}

/// All overdue records of one workspace, with the hint for whoever listens on this process.
pub async fn sweep_workspace(core: &Core, workspace: Id) -> Result<SweepReport, ErrorCode> {
    let (report, hint) = sweep(&core.pool, workspace).await?;
    if let Some(hint) = hint {
        core.publish_hint(hint);
    }
    Ok(report)
}

/// The same for a caller that knows its workspace and has no `Core`. It works under row security,
/// so a server can run it with its ordinary role at startup and every hour.
pub async fn run_sweep_for_workspace(
    pool: &PgPool,
    workspace_id: Id,
) -> Result<SweepReport, ErrorCode> {
    Ok(sweep(pool, workspace_id).await?.0)
}

/// Expired secrets are erased even when the rest of the sweep cannot finish.
async fn sweep(pool: &PgPool, workspace: Id) -> Result<(SweepReport, Option<Hint>), ErrorCode> {
    let swept = overdue(pool, workspace).await;
    let erased = zack_vault::one_use::purge_expired_one_use(pool, workspace).await?;
    let (mut report, hint) = swept?;
    report.credentials += u32::try_from(erased).map_err(|_| Unavailable)?;
    Ok((report, hint))
}

/// One commit for everything that is due.
async fn overdue(pool: &PgPool, workspace: Id) -> Result<(SweepReport, Option<Hint>), ErrorCode> {
    let mut tx = pool.begin().await.map_err(db)?;
    crate::access::scope_tx(&mut tx, workspace, None).await?;
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    let time = now(&mut tx).await?;
    let mut report = SweepReport {
        workspaces: 1,
        proposals: proposals(&mut tx, workspace, time).await?,
        backlog: backlog(&mut tx, workspace, time).await?,
        ..SweepReport::default()
    };
    // Parents first: closing a handoff also closes its takeover and its undecided key batch.
    let due: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM requests WHERE workspace_id=$1 AND state IN ('pending','open','pending_release','released')
           AND archived_at IS NULL AND deadline<=$2 ORDER BY kind='key',deadline,id",
    )
    .bind(workspace)
    .bind(time)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    for id in due {
        if crate::requests::sweep(&mut tx, workspace, id, time).await? {
            report.requests += 1;
        }
    }
    report.leases = leases(&mut tx, workspace, time).await?;
    report.credentials = credentials(&mut tx, workspace, time).await?;
    // Last, so that a question which just ran out holds nothing up any more.
    let quiet = crate::quiet::sweep(&mut tx, workspace, time).await?;
    (report.projects, report.asked) = (quiet.archived, quiet.asked);
    report.requests += quiet.closed;
    if !report.changed() {
        // A yes that nothing is left of is used up all the same. Nobody has to hear of it.
        if quiet.settled {
            tx.commit().await.map_err(db)?;
        } else {
            tx.rollback().await.map_err(db)?;
        }
        return Ok((report, None));
    }
    let through = next_seq(&mut tx, workspace).await?;
    let hint = hint(&mut tx, workspace, through).await?;
    tx.commit().await.map_err(db)?;
    Ok((report, Some(hint)))
}

fn state(subject: &Ref, before: &str, after: &str) -> Change {
    Change {
        subject: subject.clone(),
        field: "state".into(),
        before: Some(before.into()),
        after: Some(after.into()),
    }
}

async fn proposals(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let rows = sqlx::query(
        "UPDATE proposals SET state='expired',rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND state='pending' AND expires_at<=$2 RETURNING id,rev,author_id,reviewer_id",
    )
    .bind(workspace)
    .bind(time)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for row in &rows {
        let (id, author, reviewer): (Id, Id, Id) =
            (row.get("id"), row.get("author_id"), row.get("reviewer_id"));
        let owner = accountable(tx, workspace, author).await?;
        let subject = object("proposal", id);
        let mut frame = Frame::default();
        let event = frame.event(
            "sweep.proposal",
            vec![subject.clone()],
            vec![state(&subject, "pending", "expired")],
            false,
            Audience {
                workspace: false,
                owners: vec![owner, reviewer],
                actors: vec![author, reviewer],
            },
        );
        frame.upsert("proposal", id, Rev::new(row.get("rev"))?);
        frame.signal(
            event,
            SignalKind::Outcome,
            subject,
            Some("expired".into()),
            vec![author],
            None,
        );
        let origin = Origin {
            workspace,
            actor: owner,
            connection: None,
        };
        frame.stage(tx, origin).await?;
    }
    count(rows.len())
}

/// Backlog nobody renewed within a week is canceled. The accountable person can undo it.
async fn backlog(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let due: Vec<(Id, Id)> = sqlx::query_as(
        "SELECT i.id,COALESCE(a.owner_id,a.id) FROM issues i
         JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=COALESCE(i.assignee_id,i.creator_id)
         WHERE i.workspace_id=$1 AND i.status='backlog' AND i.archived_at IS NULL AND i.expires_at<=$2 ORDER BY i.expires_at,i.id",
    )
    .bind(workspace)
    .bind(time)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let found = due.len();
    for (id, person) in due {
        let creator: Id =
            sqlx::query_scalar("SELECT creator_id FROM issues WHERE workspace_id=$1 AND id=$2")
                .bind(workspace)
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .map_err(db)?;
        let owner = accountable(tx, workspace, creator).await?;
        // The sweep reads with the rights of the person who owns the record.
        let system = Viewer {
            workspace,
            actor: owner,
            connection: Id::nil(),
            human: true,
            owner,
            admin: false,
            delegated: true,
            capabilities: vec![],
            policy: serde_json::Value::Null,
            head: Seq::ZERO,
            epoch: Seq::ZERO,
            retained_from: Seq::ZERO,
        };
        let old = crate::issues::lock(tx, &system, id).await?;
        let step = fsm::issue::step(
            Some(fsm::issue::State {
                status: old.issue.status,
                expires_at: old.issue.expires_at,
            }),
            fsm::issue::Event::Sweep,
            fsm::issue::Ctx {
                auth: system.context(time, true, old.issue.rev, old.issue.rev),
                owner,
                review_required: false,
                blocked: false,
                proof: None,
            },
        )?;
        let mut issue = old.issue.clone();
        issue.status = step.0.status;
        issue.expires_at = step.0.expires_at;
        let saved = crate::issues::store(tx, &system, &issue, old.evidence.as_ref()).await?;
        let subject = object("issue", id);
        let changes = crate::sync::diff(&subject, Some(&old.snapshot()?), Some(&saved.snapshot()?));
        let mut frame = Frame::default();
        let event = frame.event(
            "sweep.backlog",
            vec![subject.clone()],
            changes,
            true,
            saved.audience(),
        );
        frame.upsert("issue", id, saved.issue.rev);
        frame.signal(
            event,
            SignalKind::Outcome,
            subject,
            Some("canceled".into()),
            vec![person],
            None,
        );
        let origin = Origin {
            workspace,
            actor: person,
            connection: None,
        };
        frame.stage(tx, origin).await?;
    }
    count(found)
}

/// Redemption already refuses elapsed leases. This closes them for every reader.
async fn leases(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    // A root takes its children along, whatever their own end says.
    let rows = sqlx::query(
        "UPDATE key_leases l SET state='expired',rev=rev+1,updated_at=clock_timestamp()
         WHERE l.workspace_id=$1 AND l.state='active' AND (l.expires_at<=$2 OR EXISTS(SELECT FROM key_leases r
             WHERE r.workspace_id=l.workspace_id AND r.id=l.root_id AND r.state='active' AND r.expires_at<=$2))
         RETURNING l.id,l.batch_id,l.target_actor_id,l.target_connection_id",
    )
    .bind(workspace)
    .bind(time)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for row in &rows {
        let batch: Id = row.get("batch_id");
        let subject = object("request", batch);
        let lease = object("key_lease", row.get("id"));
        let (requester, rev): (Id, i64) =
            sqlx::query_as("SELECT requester_id,rev FROM requests WHERE workspace_id=$1 AND id=$2")
                .bind(workspace)
                .bind(batch)
                .fetch_one(&mut **tx)
                .await
                .map_err(db)?;
        let audience = crate::requests::audience(tx, workspace, batch).await?;
        let mut frame = Frame::default();
        let event = frame.event(
            "sweep.lease",
            vec![subject.clone()],
            vec![state(&lease, "active", "expired")],
            false,
            audience,
        );
        frame.upsert("request", batch, Rev::new(rev)?);
        frame.signal(
            event,
            SignalKind::Lease,
            subject,
            None,
            vec![row.get("target_actor_id")],
            Some(row.get("target_connection_id")),
        );
        let origin = Origin {
            workspace,
            actor: accountable(tx, workspace, requester).await?,
            connection: None,
        };
        frame.stage(tx, origin).await?;
    }
    count(rows.len())
}

/// Erase one-use credentials nobody fetched in time.
async fn credentials(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let rows: Vec<(Id, Id, i64)> = sqlx::query_as(
        "UPDATE one_use_secrets s SET revoked_at=clock_timestamp(),updated_at=clock_timestamp(),rev=s.rev+1,wrapped_dek=NULL,ciphertext=NULL
         FROM requests r WHERE s.workspace_id=$1 AND r.workspace_id=$1 AND r.id=s.request_id
           AND s.wrapped_dek IS NOT NULL AND s.expires_at<=$2 RETURNING r.id,r.requester_id,r.rev",
    )
    .bind(workspace)
    .bind(time)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let found = rows.len();
    for (request, requester, rev) in rows {
        let subject = object("request", request);
        let mut frame = Frame::default();
        frame.event(
            "sweep.credential",
            vec![subject.clone()],
            vec![Change {
                subject,
                field: "one_use".into(),
                before: None,
                after: Some(json(&"expired")?),
            }],
            false,
            crate::requests::audience(tx, workspace, request).await?,
        );
        frame.upsert("request", request, Rev::new(rev)?);
        let origin = Origin {
            workspace,
            actor: accountable(tx, workspace, requester).await?,
            connection: None,
        };
        frame.stage(tx, origin).await?;
    }
    count(found)
}

fn count(n: usize) -> Result<u32, ErrorCode> {
    n.try_into().map_err(|_| Unavailable)
}
