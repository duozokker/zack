//! A person's day. A plan stays on its original day until somebody changes it.
use super::*;

// Count days like customer follow-ups, including for a person's agents. An explicit
// zone applies to this read only. Postgres applies the offset in effect at this instant.
async fn local_day(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    zone: Option<&str>,
) -> Result<Date, ErrorCode> {
    if let Some(zone) = zone {
        return sqlx::query_scalar(
            "SELECT (clock_timestamp() AT TIME ZONE name)::date FROM pg_timezone_names WHERE name=$1",
        )
        .bind(zone)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(InvalidInput);
    }
    sqlx::query_scalar(&format!(
        "SELECT (clock_timestamp() AT TIME ZONE {})::date",
        crate::crm::query::ZONE
    ))
    .bind(viewer.workspace)
    .bind(viewer.owner)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

pub(crate) async fn today(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: IssueTodayInput,
) -> Result<IssueTodayOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let day = local_day(tx, &viewer, input.zone.as_deref()).await?;
    let limit = page_size(input.limit)?;
    let cursors = Cursor::new(call.auth, &("issue.today", day))?;
    let after: Option<(i32, i64)> = cursors.read(input.cursor.as_deref())?;
    let mut rows = sqlx::query(concat!(
        "WITH found AS (
           SELECT i.id,i.number,count(*) OVER () AS total,
             CASE WHEN i.due_on <= $5 THEN 1 WHEN i.planned_on = $5 THEN 2 ELSE 3 END AS rank
           FROM issues i WHERE i.workspace_id=$1 AND i.assignee_id=$2
             AND i.status NOT IN ('done','canceled') AND NOT i.withdrawn
             AND (i.planned_on <= $5 OR i.due_on <= $5) AND ",
        issue_live!(),
        " AND ",
        issue_visible!(),
        "
         )
         SELECT ",
        issue_columns!(),
        ",f.rank,f.total FROM found f
         JOIN issues i ON i.workspace_id=$1 AND i.id=f.id
         WHERE $6::integer IS NULL OR (f.rank,f.number)>($6,$7)
         ORDER BY f.rank,f.number LIMIT $8"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(day)
    .bind(after.map(|a| a.0))
    .bind(after.map(|a| a.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    Ok(IssueTodayOutput {
        day,
        cursor: match rows.last() {
            Some(r) if more => {
                Some(cursors.write(&(r.get::<i32, _>("rank"), r.get::<i64, _>("number")))?)
            }
            _ => None,
        },
        items: rows.iter().map(issue).collect::<Result<_, _>>()?,
        total_count: total(&rows)?,
    })
}

pub(crate) async fn next(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: IssueNextInput,
) -> Result<IssueNextOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let day = local_day(tx, &viewer, input.zone.as_deref()).await?;
    let row = sqlx::query(concat!(
        "SELECT ",
        issue_columns!(),
        ",
            CASE WHEN i.due_on < $5 THEN 1 WHEN i.due_on = $5 THEN 2
                 WHEN i.planned_on < $5 THEN 3 WHEN i.planned_on = $5 THEN 4
                 WHEN i.planned_on IS NULL THEN 5 ELSE 6 END AS rank
         FROM issues i WHERE i.workspace_id=$1 AND i.assignee_id=$2 AND NOT i.withdrawn AND ",
        issue_ready!(),
        " AND ",
        issue_visible!(),
        "
         ORDER BY rank,array_position(ARRAY['urgent','high','medium','low','none'],i.priority),
           i.due_on,i.planned_on,i.number LIMIT 1"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(day)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let reason = match row.as_ref().map(|r| r.get::<i32, _>("rank")) {
        Some(1) => "overdue",
        Some(2) => "due_today",
        Some(3) => "carried",
        Some(4) => "planned_today",
        Some(5) => "unplanned",
        Some(_) => "later",
        None => "none",
    };
    Ok(IssueNextOutput {
        issue: row.as_ref().map(issue).transpose()?,
        reason: reason.into(),
    })
}
