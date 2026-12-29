//! Everything that ends because its time is over. Run on startup and then every hour.

use crate::Core;
use crate::access::{Viewer, accountable, db, json, now, object};
use crate::sync::{Audience, Frame, Origin, hint, swept_seq};
use crate::{Tx, issue_live};
use sqlx::{PgPool, Row};
use zack_proto::{ErrorCode::*, *};

/// True for a file that came before its page. It leaves after 30 days when no page followed, which
/// leaves room for a page that was saved offline. Files from version 1 have no page either and stay.
/// Hours, because the length of a day depends on the time zone of the session.
pub const EARLY: &str = "f.deleted_at IS NOT DISTINCT FROM f.created_at + interval '720 hours'";

/// A file whose page never came, because the app ended in between.
fn lost() -> String {
    format!(
        "{EARLY} AND f.deleted_at<=now()
            AND NOT EXISTS (SELECT FROM pages p WHERE p.workspace_id=f.workspace_id AND p.id=f.id)"
    )
}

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
    pub quiet: u32,
    /// What was open to somebody outside until now.
    pub rooms: u32,
    /// Agents that fell silent at work.
    pub silent: u32,
    /// Notes about something planned that has happened by now.
    pub dates: u32,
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
        self.quiet += other.quiet;
        self.rooms += other.rooms;
        self.silent += other.silent;
        self.dates += other.dates;
    }
    fn changed(&self) -> bool {
        let own = Self {
            workspaces: 0,
            failed: 0,
            ..self.clone()
        };
        own != Self::default()
    }
}

/// Sweep every workspace in its own transaction, so one broken workspace cannot hold up the rest.
/// Listing the workspaces needs a pool that is not subject to row security, anything else is `Unavailable`.
pub async fn run_sweep_once(core: &Core) -> Result<SweepReport, ErrorCode> {
    crate::access::all_workspaces(&core.pool).await?;
    let workspaces: Vec<Id> = sqlx::query_scalar(&format!(concat!(
        "SELECT w.id FROM workspaces w WHERE
            EXISTS(SELECT FROM proposals WHERE workspace_id=w.id AND state='pending' AND expires_at<=now())
         OR EXISTS(SELECT FROM issues i WHERE i.workspace_id=w.id AND i.status='backlog' AND i.expires_at<=now() AND ",issue_live!(),")
         OR EXISTS(SELECT FROM requests WHERE workspace_id=w.id AND state IN ('pending','open','pending_release','released') AND deadline<=now())
         OR EXISTS(SELECT FROM key_leases WHERE workspace_id=w.id AND state='active' AND expires_at<=now())
         OR EXISTS(SELECT FROM one_use_secrets WHERE workspace_id=w.id AND wrapped_dek IS NOT NULL AND expires_at<=now())
         OR EXISTS(SELECT FROM projects WHERE workspace_id=w.id AND archived_at IS NULL AND quiet_from<=now()-interval '14 days')
         OR EXISTS(SELECT FROM rooms WHERE workspace_id=w.id AND ended_at IS NULL AND until<=now())
         OR EXISTS(SELECT FROM time_entries WHERE workspace_id=w.id AND agent AND ended_at IS NULL AND archived_at IS NULL)
         OR EXISTS(SELECT FROM rooms WHERE workspace_id=w.id AND ended_at IS NOT NULL AND notice_id IS NOT NULL)
         OR EXISTS(SELECT FROM files f WHERE f.workspace_id=w.id AND {lost})
         OR EXISTS(SELECT FROM contact_notes n WHERE n.workspace_id=w.id AND {arrived})
         ORDER BY w.id",
    ), lost = lost(), arrived = crate::crm::notes::arrived()))
    .fetch_all(&core.pool)
    .await
    .map_err(db)?;
    let talks: Vec<Id> = sqlx::query_scalar("SELECT DISTINCT workspace_id FROM talks")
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
    for workspace in talks {
        if crate::runner::talk::tidy(core, workspace).await.is_err() {
            report.failed += 1;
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
    // Also when nothing else is due.
    crate::runner::talk::tidy(core, workspace).await?;
    Ok(report)
}

/// Expired secrets are erased even when the rest of the sweep cannot finish.
async fn sweep(pool: &PgPool, workspace: Id) -> Result<(SweepReport, Option<Hint>), ErrorCode> {
    let swept = overdue(pool, workspace).await;
    let erased = zack_vault::one_use::purge_expired_one_use(pool, workspace).await?;
    let files = files(pool, workspace).await;
    let (mut report, hint) = swept?;
    // The next try repeats it, and what is done above is told to everybody anyway.
    report.failed += u32::from(files.is_err());
    report.credentials += u32::try_from(erased).map_err(|_| Unavailable)?;
    Ok((report, hint))
}

/// Takes the files without a page. Nobody could open them, so nobody has to hear of it.
async fn files(pool: &PgPool, workspace: Id) -> Result<(), ErrorCode> {
    let mut tx = pool.begin().await.map_err(db)?;
    crate::access::scope_tx(&mut tx, workspace, None).await?;
    // The lock every write takes first, so a page that is being saved right now keeps its file.
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let gone = format!("DELETE FROM files f WHERE f.workspace_id=$1 AND {}", lost());
    sqlx::query(&gone)
        .bind(workspace)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)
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
    report.silent = crate::time::sweep(&mut tx, workspace, time).await?;
    report.dates = crate::crm::notes::arrive(&mut tx, workspace).await?;
    report.quiet = quiet(&mut tx, workspace, time).await?;
    report.rooms = crate::rooms::expire(&mut tx, workspace).await?;
    if !report.changed() {
        tx.rollback().await.map_err(db)?;
        return Ok((report, None));
    }
    let through = swept_seq(&mut tx, workspace).await?;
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

/// Backlog nobody renewed within a week is canceled. The accountable person can undo it. In a project
/// that came back the week starts anew.
async fn backlog(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let due: Vec<(Id, Id)> = sqlx::query_as(concat!(
        "SELECT i.id,COALESCE(a.owner_id,a.id) FROM issues i
         JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=COALESCE(i.assignee_id,i.creator_id)
         WHERE i.workspace_id=$1 AND i.status='backlog' AND i.expires_at<=$2 AND ",issue_live!(),"
           AND NOT EXISTS(SELECT FROM projects p WHERE p.workspace_id=$1 AND p.id=i.project_id AND p.quiet_from>$2-interval '7 days')
         ORDER BY i.expires_at,i.id",
    ))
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

/// A project nobody touched for two weeks steps aside. Work that is under way, asked about or due
/// keeps it. What counts as a change here is what `projects::wake` looks for, and
/// what is private: whoever works there keeps the project.
async fn quiet(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<u32, ErrorCode> {
    let due: Vec<(Id, i64, Id)> = sqlx::query_as(
        "UPDATE projects p SET archived_at=now(),quiet_at=now(),rev=rev+1,updated_at=now()
         WHERE workspace_id=$1 AND archived_at IS NULL AND greatest(quiet_from,updated_at)<=$2
           AND NOT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.project_id=p.id AND NOT i.withdrawn AND (i.updated_at>$2
             OR i.archived_at IS NULL AND (i.status IN ('in_progress','in_review') OR i.due_on IS NOT NULL AND i.status NOT IN ('done','canceled'))
             OR EXISTS(SELECT FROM comments c WHERE c.workspace_id=$1 AND c.issue_id=i.id AND c.updated_at>$2)
             OR EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1 AND r.issue_id=i.id AND (r.updated_at>$2
               OR r.state IN ('pending','open','pending_release','released')))
             OR EXISTS(SELECT FROM pr_links l WHERE l.workspace_id=$1 AND l.issue_id=i.id AND l.updated_at>$2)))
           AND NOT EXISTS(SELECT FROM pages x WHERE x.workspace_id=$1 AND x.project_id=p.id AND (x.updated_at>$2
             OR EXISTS(SELECT FROM memory_facts f WHERE f.workspace_id=$1 AND f.page_id=x.id AND f.updated_at>$2)))
           AND NOT EXISTS(SELECT FROM milestones x WHERE x.workspace_id=$1 AND x.project_id=p.id AND x.updated_at>$2)
           AND NOT EXISTS(SELECT FROM cycles x WHERE x.workspace_id=$1 AND x.project_id=p.id AND x.updated_at>$2)
           AND NOT EXISTS(SELECT FROM contacts k WHERE k.workspace_id=$1 AND k.project_id=p.id AND (k.updated_at>$2
             OR EXISTS(SELECT FROM contact_notes n WHERE n.workspace_id=$1 AND n.contacts @> ARRAY[k.id] AND n.updated_at>$2)))
           AND NOT EXISTS(SELECT FROM deals x WHERE x.workspace_id=$1 AND x.project_id=p.id AND x.updated_at>$2)
           AND NOT EXISTS(SELECT FROM time_entries x WHERE x.workspace_id=$1 AND x.project_id=p.id AND (x.updated_at>$2 OR x.ended_at IS NULL AND x.archived_at IS NULL))
         RETURNING id,rev,COALESCE(lead_id,(SELECT a.id FROM actors a WHERE a.workspace_id=$1 AND a.kind='human'
           ORDER BY NOT a.enabled,a.role<>'owner',a.created_at,a.id LIMIT 1))",
    )
    .bind(workspace)
    .bind(time - chrono::Duration::days(14))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, rev, actor) in &due {
        zack_memory::index::refresh(tx, workspace, EntityKind::Project, *id).await?;
        let subject = object("project", *id);
        let change = Change {
            subject: subject.clone(),
            field: "archived".into(),
            before: Some(false.into()),
            after: Some(true.into()),
        };
        let mut frame = Frame::default();
        let everyone = Audience::workspace();
        frame.event("sweep.quiet", vec![subject], vec![change], true, everyone);
        frame.upsert("project", *id, Rev::new(*rev)?);
        let origin = Origin {
            workspace,
            actor: *actor,
            connection: None,
        };
        frame.stage(tx, origin).await?;
    }
    count(due.len())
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
