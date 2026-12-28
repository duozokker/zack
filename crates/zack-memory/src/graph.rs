//! Typed edges between workspace objects. An edge is readable only by someone who may
//! read both endpoints and the source that supports it, now and when it was recorded.
use crate::{
    Tx, index,
    scope::{self, Viewer, object_ref, open},
    wire::{Cursor, count, db, nonblank, page_size, rev, word},
};
use zack_proto::*;

/// `edges`: every edge the human $2 may read, with its endpoints. An edge touching or citing
/// something that was taken away is gone with it. A source in an older form names no record.
pub(crate) fn edges() -> String {
    format!(
        "edges AS (
    SELECT e.id,e.rev,a.kind AS from_kind,a.object_id AS from_object,b.kind AS to_kind,b.object_id AS to_object,
        e.predicate,e.source_ref,e.source_at
    FROM memory_edges e
    JOIN memory_entities a ON a.workspace_id=$1 AND a.id=e.from_id
    JOIN memory_entities b ON b.workspace_id=$1 AND b.id=e.to_id
    WHERE e.workspace_id=$1 AND e.archived_at IS NULL AND (e.scope='workspace' OR e.owner_id=$2)
    AND NOT EXISTS (SELECT FROM (VALUES (a.kind,a.object_id::text),(b.kind,b.object_id::text),
            (split_part(e.source_ref,':',1),split_part(e.source_ref,':',2))) r(kind,id)
        WHERE r.kind !~ '^(wiki$|Z-|ZCK-)' AND NOT {})
)",
        open("r.kind", "r.id::uuid")
    )
}

pub async fn get(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: GraphGetInput,
) -> Result<GraphGetOutput, ErrorCode> {
    let size = page_size(input.limit)?;
    let viewer = &Viewer::load(tx, auth).await?;
    let root = scope::resolve(tx, viewer, &input.r#ref).await?;
    let cursor = Cursor::new(viewer, "graph.get", (root.kind, root.id, input.direction));
    let after = match cursor.decode::<1>(input.cursor.as_deref())? {
        Some([id]) => Some(id.parse::<Id>().map_err(|_| ErrorCode::InvalidInput)?),
        None => None,
    };
    let visible = format!(
        "WITH {}, visible AS (
            SELECT id,rev,from_kind,from_object,to_kind,to_object,predicate,source_ref FROM edges
            WHERE $5<>'in' AND from_kind=$3 AND from_object=$4 OR $5<>'out' AND to_kind=$3 AND to_object=$4)",
        edges()
    );
    let total: i64 = sqlx::query_scalar(&format!("{visible} SELECT count(*) FROM visible"))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(word(root.kind))
        .bind(root.id)
        .bind(word(input.direction))
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    type Row = (Id, i64, String, Id, String, Id, String, String);
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{visible} SELECT * FROM visible WHERE $6::uuid IS NULL OR id>$6 ORDER BY id LIMIT $7"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(word(root.kind))
    .bind(root.id)
    .bind(word(input.direction))
    .bind(after)
    .bind(size as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(
            |(id, number, from_kind, from, to_kind, to, predicate, source)| {
                Ok(GraphEdge {
                    id,
                    rev: rev(number)?,
                    from: object_ref(&from_kind, from),
                    to: object_ref(&to_kind, to),
                    predicate,
                    source_ref: source.parse().map_err(|_| ErrorCode::Unavailable)?,
                    removed: false,
                })
            },
        )
        .collect::<Result<Vec<_>, ErrorCode>>()?;
    Ok(List {
        cursor: items
            .last()
            .filter(|_| more)
            .map(|e| cursor.encode(&[e.id.to_string()])),
        items,
        total_count: count(total),
    })
}

/// `expected` is zero for an edge that does not exist (or was removed), otherwise the
/// current revision. Removal leaves a tombstone so a later link keeps its identity.
/// An edge resting on anything private stays private when that is shared later. Linking
/// again then records a separate shared edge.
pub async fn link(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: GraphLinkInput,
) -> Result<GraphLinkOutput, ErrorCode> {
    let predicate = input.predicate.trim();
    nonblank(predicate)?;
    if predicate.chars().count() > 180 || predicate.eq_ignore_ascii_case("wikilink") {
        return Err(ErrorCode::InvalidInput);
    }
    let viewer = &Viewer::load(tx, auth).await?;
    scope::caller(tx, viewer).await?;
    let from = scope::resolve(tx, viewer, &input.from).await?;
    let to = scope::resolve(tx, viewer, &input.to).await?;
    let source = scope::resolve(tx, viewer, &input.source_ref).await?;
    if (from.kind, from.id) == (to.kind, to.id) {
        return Err(ErrorCode::InvalidInput);
    }
    let private_end = scope::is_private(tx, viewer.workspace, &from).await?
        || scope::is_private(tx, viewer.workspace, &to).await?;
    let private = private_end || scope::is_private(tx, viewer.workspace, &source).await?;
    // A relation between shared objects must not rest on a private source.
    if !input.remove && private && !private_end {
        return Err(ErrorCode::Forbidden);
    }
    // Everything private the caller can name belongs to the same human.
    let owner = private.then_some(viewer.reader);
    let from_entity = index::refresh(tx, viewer.workspace, from.kind, from.id).await?;
    let to_entity = index::refresh(tx, viewer.workspace, to.kind, to.id).await?;
    let source_ref = source.canonical();
    // A removal also reaches an edge recorded for another audience than today's.
    let stored: Option<(Id, i64, bool, bool)> = sqlx::query_as(
        "SELECT id,rev,archived_at IS NOT NULL,scope='private' FROM memory_edges
         WHERE workspace_id=$1 AND from_id=$2 AND to_id=$3 AND predicate=$4 AND source_ref=$5
         AND (owner_id IS NOT DISTINCT FROM $6 OR $7 AND (scope='workspace' OR owner_id=$8))
         ORDER BY archived_at IS NOT NULL,rev=$9 DESC,owner_id IS NOT DISTINCT FROM $6 DESC LIMIT 1 FOR UPDATE",
    )
    .bind(viewer.workspace)
    .bind(from_entity)
    .bind(to_entity)
    .bind(predicate)
    .bind(source_ref.to_string())
    .bind(owner)
    .bind(input.remove)
    .bind(viewer.reader)
    .bind(input.expected.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    viewer.may_change(private || stored.is_some_and(|(.., private)| private))?;
    let live = stored.filter(|(_, _, removed, _)| !removed);
    if input.remove && live.is_none() {
        return Err(ErrorCode::NotFound);
    }
    let revived = live.is_none() && input.expected == Rev::ZERO;
    if !revived && stored.map_or(0, |(_, rev, ..)| rev) != input.expected.get() {
        return Err(ErrorCode::StaleRevision);
    }
    let (id, number): (Id, i64) = match stored {
        Some((id, ..)) => sqlx::query_as(
            "UPDATE memory_edges SET source_rev=$3,source_at=$4,rev=rev+1,updated_at=now(),archived_at=CASE WHEN $5 THEN now() END
             WHERE workspace_id=$1 AND id=$2 RETURNING id,rev",
        )
        .bind(viewer.workspace)
        .bind(id)
        .bind(source.rev)
        .bind(source.changed_at)
        .bind(input.remove),
        None => sqlx::query_as(
            "INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev,source_at,scope,owner_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,CASE WHEN $8::uuid IS NULL THEN 'workspace' ELSE 'private' END,$8) RETURNING id,rev",
        )
        .bind(viewer.workspace)
        .bind(from_entity)
        .bind(to_entity)
        .bind(predicate)
        .bind(source_ref.to_string())
        .bind(source.rev)
        .bind(source.changed_at)
        .bind(owner),
    }
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(GraphEdge {
        id,
        rev: rev(number)?,
        from: from.canonical(),
        to: to.canonical(),
        predicate: predicate.into(),
        source_ref,
        removed: input.remove,
    })
}
