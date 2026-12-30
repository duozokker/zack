//! Private originals. Receipts hold only the address and revision. A chat never
//! becomes a replica record, shared search document or source of instructions.
use crate::access::{
    Cursor, Viewer, db, object, open_sql, page_size, resolve, total, unwire, wire,
};
use crate::sync::{Audience, Frame};
use crate::{Principal, Tx};
use sha2::{Digest, Sha256};
use sqlx::{Row as _, postgres::PgRow};
use zack_proto::{ErrorCode::*, *};

mod redact;
pub(super) use redact::redact;

async fn reader(tx: &mut Tx<'_>, auth: Principal) -> Result<Viewer, ErrorCode> {
    let viewer = Viewer::load(tx, auth).await?;
    zack_memory::saved::scope(tx, viewer.connection).await?;
    Ok(viewer)
}

fn receipt(id: Id, rev: i64) -> Result<SavedReceipt, ErrorCode> {
    Ok(SavedReceipt {
        id,
        rev: Rev::new(rev)?,
        url: format!("/wiki/saved/{id}"),
    })
}

async fn revision(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<i64, ErrorCode> {
    sqlx::query_scalar(
        "SELECT rev FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND id=$3",
    )
    .bind(viewer.workspace)
    .bind(viewer.reader())
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)
}

pub(super) async fn check_receipt(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
) -> Result<(), ErrorCode> {
    zack_memory::saved::scope(tx, viewer.connection).await?;
    revision(tx, viewer, id).await?;
    Ok(())
}

// The grant belongs to one connection. Naming the saving agent in the audience
// would let its other installations see the event too.
async fn record(tx: &mut Tx<'_>, auth: Principal, owner: Id, op: &str) -> Result<(), ErrorCode> {
    let mut frame = Frame::default();
    frame.event(op, vec![], vec![], false, Audience::private(owner, owner));
    frame.stage(tx, auth).await
}

pub(super) async fn add(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedAddInput,
) -> Result<SavedReceipt, ErrorCode> {
    let viewer = reader(tx, auth).await?;
    if !viewer.delegated {
        return Err(Forbidden);
    }
    // The CLI also checks its environment. Other clients must not put a
    // recognizable key in a field a delegated installation could read.
    for value in [&input.app, &input.session, &input.title, &input.text]
        .into_iter()
        .chain(&input.folder)
        .chain(&input.note)
    {
        if secrets::censor(value, "").1 != 0 {
            return Err(InvalidInput);
        }
    }
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM deleted_saved_sessions
         WHERE workspace_id=$1 AND owner_id=$2 AND session_hash=$3)",
    )
    .bind(auth.workspace)
    .bind(viewer.owner)
    .bind(Sha256::digest(input.session.as_bytes()).as_slice())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if deleted {
        return Err(NotFound);
    }
    let part = i32::try_from(input.part).map_err(|_| InvalidInput)?;
    let digest = Sha256::digest(input.text.as_bytes());
    // The dispatcher's workspace lock serializes a retry with a different key.
    let found: Option<(Id, i64)> = sqlx::query_as(
        "SELECT id,rev FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND session=$3
         AND part=$4 AND digest=$5",
    )
    .bind(auth.workspace)
    .bind(viewer.owner)
    .bind(&input.session)
    .bind(part)
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let (id, rev) = match found {
        Some(row) => row,
        None => sqlx::query_as(
            "INSERT INTO saved_chats(workspace_id,owner_id,actor_id,app,session,part,digest,title,
             folder,started_at,ended_at,note,transcript,urgent)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING id,rev",
        )
        .bind(auth.workspace)
        .bind(viewer.owner)
        .bind(auth.actor)
        .bind(input.app)
        .bind(input.session)
        .bind(part)
        .bind(digest.as_slice())
        .bind(input.title)
        .bind(input.folder)
        .bind(input.started_at)
        .bind(input.ended_at)
        .bind(input.note)
        .bind(input.text)
        .bind(input.urgent.unwrap_or_default())
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?,
    };
    record(tx, auth, viewer.owner, "saved.add").await?;
    receipt(id, rev)
}

fn chat(row: &PgRow) -> Result<SavedChat, ErrorCode> {
    Ok(SavedChat {
        id: row.get("id"),
        rev: Rev::new(row.get("rev"))?,
        owner: row.get("owner_id"),
        actor: row.get("actor_id"),
        app: row.get("app"),
        session: row.get("session"),
        part: row
            .get::<i32, _>("part")
            .try_into()
            .map_err(|_| Unavailable)?,
        title: row.get("title"),
        state: unwire(row.get("state"))?,
        urgent: row.get("urgent"),
        created_at: row.get("created_at"),
        started_at: row.get("started_at"),
        ended_at: row.get("ended_at"),
    })
}

const FIELDS: &str =
    "id,rev,owner_id,actor_id,app,session,part,title,state,urgent,created_at,started_at,ended_at";

pub(super) async fn list(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedListInput,
) -> Result<List<SavedChat>, ErrorCode> {
    let viewer = reader(tx, auth).await?;
    let limit = page_size(input.limit)?;
    let cursors = Cursor::new(auth, &("saved.list", input.state, &input.query))?;
    let after: Option<(Time, Id)> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(&format!(
        "WITH found AS (SELECT {FIELDS},count(*) OVER () AS total FROM saved_chats
         WHERE workspace_id=$1 AND owner_id=$2 AND ($3::text IS NULL OR state=$3)
           AND ($4::text IS NULL OR strpos(lower(title),lower($4))>0
             OR strpos(lower(note),lower($4))>0 OR strpos(lower(transcript),lower($4))>0))
         SELECT * FROM found WHERE $5::timestamptz IS NULL OR (created_at,id)<($5,$6::uuid)
         ORDER BY created_at DESC,id DESC LIMIT $7"
    ))
    .bind(auth.workspace)
    .bind(viewer.reader())
    .bind(input.state.as_ref().map(wire))
    .bind(input.query.as_deref().filter(|q| !q.is_empty()))
    .bind(after.map(|a| a.0))
    .bind(after.map(|a| a.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = total(&rows)?;
    let items = rows
        .iter()
        .take(limit as usize)
        .map(chat)
        .collect::<Result<Vec<_>, _>>()?;
    let cursor = items
        .last()
        .filter(|_| rows.len() > items.len())
        .map(|last| cursors.write(&(last.created_at, last.id)))
        .transpose()?;
    Ok(List {
        items,
        cursor,
        total_count,
    })
}

pub(super) async fn get(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedGetInput,
) -> Result<SavedGetOutput, ErrorCode> {
    const CHARS: i32 = 16_384;
    let viewer = reader(tx, auth).await?;
    let cursors = Cursor::new(auth, &("saved.get", input.id))?;
    let start: i32 = cursors.read(input.cursor.as_deref())?.unwrap_or(1);
    // Replacing short passages can make a part longer than the original upload limit.
    if !(1..=i32::MAX - CHARS).contains(&start) {
        return Err(CursorExpired);
    }
    // PostgreSQL counts characters here, so a page never splits a UTF-8 sequence.
    let row = sqlx::query(&format!(
        "SELECT {FIELDS},folder,note,result,page_ids,substr(transcript,$4,$5) AS part_text
         FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND id=$3"
    ))
    .bind(auth.workspace)
    .bind(viewer.reader())
    .bind(input.id)
    .bind(start)
    .bind(CHARS + 1)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    let mut text: String = row.get("part_text");
    let cursor = if text.chars().count() > CHARS as usize {
        text.pop();
        Some(cursors.write(&(start + CHARS))?)
    } else {
        None
    };
    let pages = sqlx::query(&format!(
        "SELECT p.id,p.slug,p.title FROM pages p WHERE p.workspace_id=$1 AND p.id=ANY($5)
         AND {} ORDER BY array_position($5,p.id)",
        open_sql("'page'", "p.id")
    ))
    .bind(auth.workspace)
    .bind(auth.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(row.get::<Vec<Id>, _>("page_ids"))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(|r| SavedPage {
        page: r.get("id"),
        slug: r.get("slug"),
        title: r.get("title"),
    })
    .collect();
    Ok(SavedGetOutput {
        chat: chat(&row)?,
        folder: row.get("folder"),
        note: row.get("note"),
        text,
        result: row.get("result"),
        pages,
        cursor,
    })
}

pub(super) async fn mark(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedMarkInput,
) -> Result<SavedReceipt, ErrorCode> {
    let viewer = reader(tx, auth).await?;
    if revision(tx, &viewer, input.id).await? != input.expected.get() {
        return Err(StaleRevision);
    }
    let mut pages = vec![];
    for name in input.pages.unwrap_or_default() {
        let reference = match name.parse() {
            Ok(id) => object("page", id),
            Err(_) => Ref::Wiki(name),
        };
        let (_, id) = resolve(tx, &viewer, &reference).await?;
        if !pages.contains(&id) {
            pages.push(id);
        }
    }
    if input
        .result
        .as_ref()
        .is_some_and(|s| secrets::censor(s, "").1 != 0)
    {
        return Err(InvalidInput);
    }
    let rev = sqlx::query_scalar(
        "UPDATE saved_chats SET state=$4,result=$5,page_ids=$6,rev=rev+1,updated_at=now()
         WHERE workspace_id=$1 AND owner_id=$2 AND id=$3 RETURNING rev",
    )
    .bind(auth.workspace)
    .bind(viewer.reader())
    .bind(input.id)
    .bind(wire(&input.state))
    .bind(input.result)
    .bind(pages)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    record(tx, auth, viewer.owner, "saved.mark").await?;
    receipt(input.id, rev)
}

/// A stored MCP answer can quote titles as well as transcripts.
pub async fn still_visible(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    since: Seq,
) -> Result<bool, ErrorCode> {
    zack_memory::saved::scope(tx, viewer.connection).await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND id=ANY($3)
         AND NOT EXISTS(SELECT FROM audit_events e JOIN actors a ON a.workspace_id=$1 AND a.id=e.actor_id
            WHERE e.workspace_id=$1 AND e.op='saved.redact' AND e.sync_seq>$4 AND coalesce(a.owner_id,a.id)=$2)",
    )
    .bind(viewer.workspace)
    .bind(viewer.reader())
    .bind(ids)
    .bind(since.get())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(count as usize == ids.len())
}

pub(super) async fn delete(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedDeleteInput,
) -> Result<SavedDeleteOutput, ErrorCode> {
    let viewer = reader(tx, auth).await?;
    if !viewer.human {
        return Err(Forbidden);
    }
    let (session, rev): (String, i64) = sqlx::query_as(
        "SELECT session,rev FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND id=$3",
    )
    .bind(auth.workspace)
    .bind(auth.actor)
    .bind(input.id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    if rev != input.expected.get() {
        return Err(StaleRevision);
    }
    // The workspace lock also covers adds, including parts arriving out of order.
    sqlx::query(
        "INSERT INTO deleted_saved_sessions(workspace_id,owner_id,session_hash) VALUES($1,$2,$3)",
    )
    .bind(auth.workspace)
    .bind(auth.actor)
    .bind(Sha256::digest(session.as_bytes()).as_slice())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query("DELETE FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND session=$3")
        .bind(auth.workspace)
        .bind(auth.actor)
        .bind(session)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    record(tx, auth, auth.actor, "saved.delete").await?;
    Ok(SavedDeleteOutput { deleted: true })
}
