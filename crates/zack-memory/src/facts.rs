//! Temporal facts with half-open validity `[valid_from, valid_until)`.
use crate::{
    Tx, index,
    scope::{self, Viewer, object_ref, open},
    wire::{
        Cursor, count, db, from_micros, instant, micros, nonblank, page_size, rev, unword, word,
    },
};
use zack_proto::*;

type Row = (
    Id,
    i64,
    Id,
    String,
    String,
    String,
    Id,
    Time,
    Option<Time>,
    Option<String>,
    Option<String>,
    Option<Id>,
);
const COLUMNS: &str = "f.id,f.rev,f.page_id,f.kind,f.text,f.source_ref,f.author_id,f.valid_from,f.valid_until,f.source,f.quote";

fn fact(row: Row) -> Result<Fact, ErrorCode> {
    let (
        id,
        number,
        page,
        kind,
        text,
        source_ref,
        author,
        valid_from,
        valid_until,
        source,
        quote,
        superseded_by,
    ) = row;
    Ok(Fact {
        id,
        rev: rev(number)?,
        page,
        kind: unword(kind)?,
        text,
        source_ref: source_ref.parse().map_err(|_| ErrorCode::Unavailable)?,
        source,
        quote,
        author,
        valid_from,
        valid_until,
        superseded_by,
    })
}

/// Newest validity first. A page of results keeps the instant of its first call.
pub async fn list(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: FactListInput,
) -> Result<FactListOutput, ErrorCode> {
    let size = page_size(input.limit)?;
    let viewer = &Viewer::load(tx, auth).await?;
    let history = input.history == Some(true);
    let cursor = Cursor::new(viewer, "fact.list", (input.page, input.as_of, history));
    let (mut at, mut after) = (instant(input.as_of), None);
    if let Some([pinned, from, id]) = cursor.decode::<3>(input.cursor.as_deref())? {
        at = from_micros(&pinned)?;
        let id: Id = id.parse().map_err(|_| ErrorCode::InvalidInput)?;
        after = Some((from_micros(&from)?, id));
    }
    scope::resolve(tx, viewer, &object_ref("page", input.page)).await?;
    let matching = format!(
        "WITH matching AS (
            SELECT f.* FROM memory_facts f WHERE f.workspace_id=$1 AND f.page_id=$3
            AND ($4 OR f.valid_from<=$5 AND (f.valid_until IS NULL OR f.valid_until>$5)) AND {})",
        open("'fact'", "f.id")
    );
    // A successor the reader may not see stays unnamed.
    let successor = format!(
        "CASE WHEN {} THEN f.superseded_by END",
        open("'fact'", "f.superseded_by")
    );
    let total: i64 = sqlx::query_scalar(&format!("{matching} SELECT count(*) FROM matching"))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(input.page)
        .bind(history)
        .bind(at)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{matching} SELECT {COLUMNS},{successor} FROM matching f
         WHERE $6::timestamptz IS NULL OR f.valid_from<$6 OR f.valid_from=$6 AND f.id>$7
         ORDER BY f.valid_from DESC,f.id LIMIT $8"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(input.page)
    .bind(history)
    .bind(at)
    .bind(after.map(|a| a.0))
    .bind(after.map(|a| a.1))
    .bind(size as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(fact)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(List {
        cursor: items.last().filter(|_| more).map(|f| {
            cursor.encode(&[
                at.timestamp_micros().to_string(),
                f.valid_from.timestamp_micros().to_string(),
                f.id.to_string(),
            ])
        }),
        items,
        total_count: count(total),
    })
}

/// Records a fact under the id the caller chose, unless that id is already used by a fact
/// they cannot see. The id in the reply is the one that counts.
pub async fn record(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: FactRecordInput,
) -> Result<FactRecordOutput, ErrorCode> {
    record_with_grant(tx, auth, input, false).await
}

/// The grant comes from the owner's policy for the caller's connection.
pub async fn record_with_grant(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: FactRecordInput,
    writes_pages: bool,
) -> Result<FactRecordOutput, ErrorCode> {
    nonblank(&input.text)?;
    let (from, until) = (micros(input.valid_from), input.valid_until.map(micros));
    if input.text.chars().count() > 4000 || until.is_some_and(|u| u <= from) {
        return Err(ErrorCode::InvalidInput);
    }
    let viewer = &Viewer::load(tx, auth).await?;
    let caller = scope::caller(tx, viewer).await?;
    let page = scope::resolve(tx, viewer, &object_ref("page", input.page)).await?;
    let source = scope::resolve(tx, viewer, &input.source_ref).await?;
    // A shared page must not republish what a private source says.
    let private = scope::is_private(tx, viewer.workspace, &page).await?;
    if !private && scope::is_private(tx, viewer.workspace, &source).await? {
        return Err(ErrorCode::Forbidden);
    }
    if private
        && caller.kind == ActorKind::Agent
        && !(writes_pages && caller.owner == Some(viewer.reader))
    {
        return Err(ErrorCode::Forbidden);
    }
    if let Some(label) = &input.source {
        nonblank(label)?;
        if label.chars().count() > 400 {
            return Err(ErrorCode::InvalidInput);
        }
    }
    if let Some(quote) = &input.quote {
        nonblank(quote)?;
        if quote.chars().count() > 4000
            || !(source.title.contains(quote) || source.body.contains(quote))
        {
            return Err(ErrorCode::InvalidInput);
        }
    }
    let taken: Option<bool> = sqlx::query_scalar(&format!(
        "SELECT {}<2 FROM memory_facts f WHERE f.workspace_id=$1 AND f.id=$3",
        scope::standing("'fact'", "f.id", "$2", "$2")
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(input.id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let id = match taken {
        Some(true) => return Err(ErrorCode::StaleRevision),
        // Refusing would confirm that someone else's private fact has this id. The new
        // fact gets another one, and the reply names it.
        Some(false) => Id::new_v4(),
        None => input.id,
    };
    let old = match &input.supersedes {
        Some(old) => Some(supersede(tx, viewer, old, input.page, id, from).await?),
        None => None,
    };
    // The database gives the fact the audience of its page.
    let row: Row = sqlx::query_as(&format!(
        "INSERT INTO memory_facts AS f(workspace_id,id,page_id,author_id,text,kind,source_ref,valid_from,valid_until,source,quote)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) RETURNING {COLUMNS},f.superseded_by"
    ))
    .bind(viewer.workspace)
    .bind(id)
    .bind(input.page)
    .bind(viewer.actor)
    .bind(&input.text)
    .bind(word(input.kind))
    .bind(source.canonical().to_string())
    .bind(from)
    .bind(until)
    .bind(input.source.unwrap_or_else(|| source.title.chars().take(400).collect()))
    .bind(input.quote)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    for id in old.into_iter().chain([id]) {
        index::refresh(tx, viewer.workspace, EntityKind::Fact, id).await?;
    }
    fact(row)
}

/// Closes the predecessor at the successor's start. Its text never changes.
async fn supersede(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: &VersionedRef,
    on: Id,
    successor: Id,
    from: Time,
) -> Result<Id, ErrorCode> {
    let Ref::Object { kind, id } = &old.r#ref else {
        return Err(ErrorCode::InvalidInput);
    };
    if kind != "fact" {
        return Err(ErrorCode::InvalidInput);
    }
    scope::resolve(tx, viewer, &old.r#ref).await?;
    let (page, number, start, end, superseded): (Id, i64, Time, Option<Time>, bool) =
        sqlx::query_as(
            "SELECT page_id,rev,valid_from,valid_until,superseded_by IS NOT NULL FROM memory_facts
         WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
        )
        .bind(viewer.workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    if page != on {
        return Err(ErrorCode::InvalidInput);
    }
    if number != old.rev.get() {
        return Err(ErrorCode::StaleRevision);
    }
    if superseded {
        return Err(ErrorCode::InvalidTransition);
    }
    if from <= start || end.is_some_and(|end| from >= end) {
        return Err(ErrorCode::InvalidInput);
    }
    sqlx::query(
        "UPDATE memory_facts SET valid_until=$3,superseded_by=$4,rev=rev+1,updated_at=now()
         WHERE workspace_id=$1 AND id=$2",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(from)
    .bind(successor)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(*id)
}
