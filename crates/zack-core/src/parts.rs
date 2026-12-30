//! Which parts of Zack this company does not use.
use crate::Tx;
use crate::access::{Get, Why, because, db};
use sqlx::Row;
use zack_proto::{ErrorCode, Id, Input, Review, WorkspaceParts, parts::Part};

pub(crate) async fn rows(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<WorkspaceParts>, ErrorCode> {
    sqlx::query("SELECT id,rev,off FROM workspace_parts WHERE workspace_id=$1 AND id=ANY($2)")
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?
        .iter()
        .map(|row| {
            Ok(WorkspaceParts {
                id: row.get("id"),
                rev: row.rev_of("rev")?,
                off: row.get("off"),
            })
        })
        .collect()
}
pub async fn off(tx: &mut Tx<'_>, workspace: Id) -> Result<Vec<Part>, ErrorCode> {
    let rows = rows(tx, workspace, &[workspace]).await?;
    let off = rows.first().map(|row| zack_proto::parts::known(&row.off));
    Ok(off.unwrap_or_default())
}
/// Refuses an operation of a part that is off, whoever asks and by whatever way. What is stored stays.
pub async fn check(tx: &mut Tx<'_>, workspace: Id, op: &str) -> Result<(), ErrorCode> {
    let Some(part) = Part::of(op) else {
        return Ok(());
    };
    if off(tx, workspace).await?.contains(&part) {
        because(Why::Off(part));
        return Err(ErrorCode::Forbidden);
    }
    Ok(())
}
/// Any operation of the cycles. An issue names its cycle in a field.
const CYCLE: &str = "cycle.save";
/// The same for an input. To approve a proposal or to undo a change writes what that one was about.
pub(crate) async fn check_input(
    tx: &mut Tx<'_>,
    workspace: Id,
    input: &Input,
) -> Result<(), ErrorCode> {
    let cycle = match input {
        Input::IssueCreate(v) => v.fields.cycle.is_some(),
        Input::IssueUpdate(v) => v.patch.cycle.is_some(),
        _ => false,
    };
    if cycle {
        return check(tx, workspace, CYCLE).await;
    }
    let (about, id) = match input {
        Input::ProposalResolve(v) if v.decision == Review::Approve => (
            "CASE WHEN jsonb_path_exists(frozen_input,'$.**.cycle ? (@ != null)') THEN $3 ELSE op END FROM proposals",
            v.id,
        ),
        Input::EventUndo(v) => (
            "CASE WHEN op='issue.update' AND safe_changes @> '[{\"field\":\"cycle\"}]' THEN $3 ELSE op END FROM audit_events",
            v.event_id,
        ),
        _ => return check(tx, workspace, input.name()).await,
    };
    let sql = format!("SELECT {about} WHERE workspace_id=$1 AND id=$2");
    let about: Option<String> = sqlx::query_scalar(&sql)
        .bind(workspace)
        .bind(id)
        .bind(CYCLE)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
    match about {
        Some(op) => check(tx, workspace, &op).await,
        None => Ok(()),
    }
}
/// Switches one part and answers with the new revision, or `None` if it was like that already. The
/// caller holds the workspace lock and has asked who may do this.
pub async fn switch(
    tx: &mut Tx<'_>,
    workspace: Id,
    part: Part,
    on: bool,
) -> Result<Option<i64>, ErrorCode> {
    let rev = sqlx::query_scalar(
        "INSERT INTO workspace_parts AS p(workspace_id,id,off)
         SELECT $1,$1,ARRAY[$2] WHERE NOT $3 OR EXISTS(SELECT FROM workspace_parts WHERE workspace_id=$1)
         ON CONFLICT (workspace_id,id) DO UPDATE SET rev=p.rev+1,updated_at=clock_timestamp(),
           off=CASE WHEN $3 THEN array_remove(p.off,$2) ELSE array_append(p.off,$2) END
         WHERE ($2=ANY(p.off))=$3 RETURNING rev",
    )
    .bind(workspace)
    .bind(part.name())
    .bind(on)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if part == Part::Expiry && rev.is_some() {
        date_anew(tx, workspace).await.map_err(db)?;
        // Their new ends come without a new revision, so nobody's unsent change is in the way of
        // them. Every replica loads again instead.
        crate::sync::bump_epoch(tx, workspace).await?;
    }
    Ok(rev)
}
/// Gives everything that ends by itself the end it would have if it came in now: a full week, or none
/// while nothing expires. A proposal that is over already stays over.
pub(crate) async fn date_anew(tx: &mut Tx<'_>, workspace: Id) -> sqlx::Result<()> {
    for sql in [
        concat!(
            "UPDATE issues SET expires_at=",
            zack_memory::ends_at!("statement_timestamp()+interval '168 hours'"),
            " WHERE workspace_id=$1 AND status='backlog'"
        ),
        concat!(
            "UPDATE proposals SET expires_at=",
            zack_memory::ends_at!("statement_timestamp()+interval '168 hours'"),
            " WHERE workspace_id=$1 AND state='pending' AND expires_at>statement_timestamp()"
        ),
    ] {
        sqlx::query(sql).bind(workspace).execute(&mut **tx).await?;
    }
    Ok(())
}
