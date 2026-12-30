//! A saved chat can support a published sentence without joining its audience.
//! Keep the chat out of the general object resolver and the search index.
use crate::{
    Tx,
    scope::{Viewer, object_ref},
    wire::{db, nonblank},
};
use sha2::{Digest, Sha256};
use zack_proto::{ErrorCode::*, *};

pub(crate) fn id(reference: &Ref) -> Option<Id> {
    match reference {
        Ref::Object { kind, id } if kind == "saved" => Some(*id),
        _ => None,
    }
}

pub async fn scope(tx: &mut Tx<'_>, connection: Id) -> Result<(), ErrorCode> {
    sqlx::query("SELECT set_config('zack.saved_connection',$1,true)")
        .bind(connection.to_string())
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

/// Retain PostgreSQL character positions while collapsing whitespace.
fn positions(text: &str) -> impl Iterator<Item = (usize, char)> {
    let mut space = false;
    text.chars().enumerate().filter_map(move |(i, c)| {
        let previous = space;
        space = c.is_whitespace();
        (!space || !previous).then_some((i + 1, if space { ' ' } else { c }))
    })
}

fn normalized(s: &str) -> String {
    positions(s).map(|(_, c)| c).collect()
}

/// Store a position in the transcript instead of another copy of the passage.
/// After a redaction, never substitute different words at that position.
pub(crate) async fn verify(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    chat: Id,
    quote: Option<&str>,
) -> Result<Option<String>, ErrorCode> {
    scope(tx, viewer.connection).await?;
    viewer.may_change(true)?;
    let text: String = sqlx::query_scalar(
        "SELECT transcript FROM saved_chats
         WHERE workspace_id=$1 AND owner_id=$2 AND id=$3",
    )
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(chat)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    let location = if let Some(q) = quote {
        nonblank(q)?;
        if q.chars().count() > 4000 {
            return Err(InvalidInput);
        }
        let words = normalized(q.trim());
        let haystack = normalized(&text);
        let at = haystack.find(&words).ok_or(InvalidInput)?;
        let mut span = positions(&text)
            .skip(haystack[..at].chars().count())
            .take(words.chars().count());
        let (start, _) = span.next().ok_or(InvalidInput)?;
        let length = span.last().map_or(1, |(end, _)| end - start + 1);
        Some(format!("{start}:{length}:{:x}", Sha256::digest(words)))
    } else {
        None
    };
    Ok(location)
}

fn passage(excerpt: &str, location: &str) -> Option<String> {
    let words = normalized(excerpt);
    (format!("{:x}", Sha256::digest(&words)) == location.rsplit_once(':')?.1).then_some(words)
}

pub(crate) async fn proof(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    version: &mut PageVersion,
) -> Result<(), ErrorCode> {
    if let Some(proof) = &mut version.evidence
        && let Some(chat) = id(&proof.source_ref)
    {
        scope(tx, viewer.connection).await?;
        let excerpt: Option<Option<String>> = sqlx::query_scalar(
            "SELECT substr(transcript,split_part($4,':',1)::int,split_part($4,':',2)::int)
             FROM saved_chats WHERE workspace_id=$1 AND owner_id=$2 AND id=$3",
        )
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(chat)
        .bind(&proof.quote)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if let Some(text) = excerpt {
            proof.quote = text
                .zip(proof.quote.take())
                .and_then(|(t, l)| passage(&t, &l));
        } else {
            version.evidence = None;
        }
    }
    Ok(())
}

/// The fact itself cites its page. Only a live, private read gets the chat and its words.
pub async fn citations(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    facts: &mut [Fact],
) -> Result<(), ErrorCode> {
    let mut wanted: std::collections::HashMap<_, _> = facts
        .iter_mut()
        .filter(|f| f.source_ref == object_ref("page", f.page))
        .map(|f| (f.id, f))
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let viewer = Viewer::load(tx, auth).await?;
    if viewer.reader.is_nil() {
        return Ok(());
    }
    scope(tx, viewer.connection).await?;
    type Row = (Id, Id, String, Option<String>, Option<String>);
    let rows:Vec<Row> = sqlx::query_as(
        "SELECT f.fact_id,c.id,c.title,f.location,substr(c.transcript,
             split_part(f.location,':',1)::int,split_part(f.location,':',2)::int)
         FROM saved_citations f JOIN saved_chats c ON c.workspace_id=f.workspace_id AND c.id=f.chat_id
         WHERE c.workspace_id=$1 AND c.owner_id=$2 AND f.fact_id=ANY($3)",
    )
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(wanted.keys().copied().collect::<Vec<_>>())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, chat, title, location, excerpt) in rows {
        let fact = wanted.get_mut(&id).ok_or(Unavailable)?;
        fact.source_ref = object_ref("saved", chat);
        fact.source = Some(title);
        fact.quote = excerpt.zip(location).and_then(|(t, l)| passage(&t, &l));
    }
    Ok(())
}
