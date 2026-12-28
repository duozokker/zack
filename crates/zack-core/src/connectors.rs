//! Provider bindings. Metadata only: credentials live in deployment vault handles.

use crate::access::{Cursor, Get, Viewer, db, json, object, page_size, total, wire};
use crate::sync::{Audience, Frame, diff};
use crate::{Call, Tx};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode::*, *};

fn connector(row: &PgRow) -> Result<Connector, ErrorCode> {
    Ok(Connector {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        provider: row.code("provider")?,
        config: row.document("config")?.ok_or(Unavailable)?,
        enabled: row.get("enabled"),
    })
}
async fn stored(tx: &mut Tx<'_>, workspace: Id, ids: &[Id]) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query("SELECT * FROM connectors WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL ORDER BY id")
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)
}
pub(crate) async fn connectors(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Connector>, ErrorCode> {
    let rows = stored(tx, workspace, ids).await?;
    rows.iter().map(connector).collect()
}
/// The same for lists and replicas. One damaged row must not take everything else down with it, so
/// it is left out and named in the log.
pub(crate) async fn readable(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Connector>, ErrorCode> {
    let rows = stored(tx, workspace, ids).await?;
    Ok(rows.iter().filter_map(legible).collect())
}
fn legible(row: &PgRow) -> Option<Connector> {
    let found = connector(row).ok();
    if found.is_none() {
        let id: Id = row.get("id");
        tracing::warn!(connector = %id, "this connector cannot be read and is left out");
    }
    found
}

pub async fn connector_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ConnectorListInput,
) -> Result<ConnectorListOutput, ErrorCode> {
    let limit = page_size(input.limit)?;
    let cursors = Cursor::new(call.auth, &("connector.list", input.provider))?;
    let after: Option<Id> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(
        "WITH found AS (SELECT *,count(*) OVER () AS total FROM connectors WHERE workspace_id=$1 AND archived_at IS NULL
           AND ($2::text IS NULL OR provider=$2))
         SELECT * FROM found WHERE $3::uuid IS NULL OR id>$3 ORDER BY id LIMIT $4",
    )
    .bind(call.auth.workspace)
    .bind(input.provider.as_ref().map(wire))
    .bind(after)
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let page = &rows[..rows.len().min(limit as usize)];
    let items = page.iter().filter_map(legible).collect();
    Ok(List {
        cursor: match page.last() {
            Some(last) if rows.len() > page.len() => Some(cursors.write(&last.get::<Id, _>("id"))?),
            _ => None,
        },
        items,
        total_count: total(&rows)?,
    })
}

pub async fn connector_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ConnectorSaveInput,
) -> Result<ConnectorSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if !viewer.admin {
        return Err(Forbidden);
    }
    // The handle names where the deployment keeps the installation's credential.
    let (provider, account, project) = match &input.config {
        Config::Github {
            installation_id,
            repo_id,
            project,
            ..
        } if !repo_id.trim().is_empty() => (Provider::Github, installation_id, *project),
        Config::Slack {
            team_id,
            channel_id,
            project,
            events,
        } if !channel_id.trim().is_empty()
            && events.iter().all(|e| {
                matches!(
                    e.as_str(),
                    "issue.assigned"
                        | "issue.review"
                        | "issue.done"
                        | "request.opened"
                        | "request.answered"
                )
            }) =>
        {
            (Provider::Slack, team_id, *project)
        }
        _ => return Err(InvalidInput),
    };
    if provider != input.provider || account.trim().is_empty() {
        return Err(InvalidInput);
    }
    if crate::projects::projects(tx, viewer.workspace, &[project])
        .await?
        .is_empty()
    {
        return Err(NotFound);
    }
    let before = connectors(tx, viewer.workspace, &[input.id]).await?.pop();
    match (&before, input.expected) {
        (None, Rev::ZERO) => {}
        (None, _) => return Err(NotFound),
        (Some(b), expected) if b.rev == expected => {}
        _ => return Err(StaleRevision),
    }
    // Links and deliveries refer to one provider account for their whole life.
    if before.as_ref().is_some_and(|b| b.provider != provider) {
        return Err(InvalidInput);
    }
    let name = wire(&provider);
    let row = sqlx::query(
        "INSERT INTO connectors(workspace_id,id,provider,external_account_id,config,credential_handle,enabled)
         VALUES($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT(workspace_id,id) DO UPDATE SET external_account_id=excluded.external_account_id,config=excluded.config,
           credential_handle=excluded.credential_handle,enabled=excluded.enabled,rev=connectors.rev+1,updated_at=now() RETURNING *",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .bind(&name)
    .bind(account)
    .bind(json(&input.config)?)
    .bind(format!("{name}:{account}"))
    .bind(input.enabled)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = connector(&row)?;
    let subject = object("connector", saved.id);
    let old = before.as_ref().map(json).transpose()?;
    let changes = diff(&subject, old.as_ref(), Some(&json(&saved)?));
    let mut frame = Frame::default();
    frame.event(
        "connector.save",
        vec![subject],
        changes,
        false,
        Audience::workspace(),
    );
    frame.upsert("connector", saved.id, saved.rev);
    frame.stage(tx, call.auth).await?;
    // Nothing leaves through a connector that was just switched off.
    if !saved.enabled {
        sqlx::query(
            "UPDATE notification_outbox SET status='canceled' WHERE workspace_id=$1 AND connector_id=$2 AND status='pending'",
        )
        .bind(viewer.workspace)
        .bind(saved.id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    Ok(saved)
}
