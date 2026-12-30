//! Entities and search documents. Callers refresh inside the transaction that wrote the object.
use crate::{
    Tx, links,
    scope::{OBJECTS, object_ref},
    wire::{db, word},
};
use sha2::{Digest, Sha256};
use zack_proto::{EntityKind, ErrorCode, Id, Time};

/// Search form of objects `o`: folded, single spaced. Names borrowed from a parent
/// page or issue stay out of the index because the parent can be renamed.
pub(crate) const FOLDED: &str = r"CASE WHEN o.kind IN ('fact','comment','contact_note') THEN '' ELSE o.title END AS title,
    lower(regexp_replace(normalize(coalesce(o.body,'')),'\s+',' ','g')) AS body";

/// Reads the stored object and brings its graph node, search document and derived
/// wikilinks up to its current revision. Call after any insert or content update of an
/// issue, project, actor, comment or contact; pages and facts call it themselves.
/// Returns the entity id.
pub async fn refresh(
    tx: &mut Tx<'_>,
    workspace: Id,
    kind: EntityKind,
    id: Id,
) -> Result<Id, ErrorCode> {
    let word = word(kind);
    type Row = (i64, Time, String, String, String, String);
    let (rev, changed_at, name, markdown, title, body): Row =
        sqlx::query_as(&format!(
            "WITH {OBJECTS} SELECT o.rev,o.changed_at,CASE WHEN o.kind='fact' THEN left(o.body,180) ELSE o.title END,
             coalesce(o.body,''),f.title,f.body FROM objects o CROSS JOIN LATERAL (SELECT {FOLDED}) f
             WHERE o.kind=$2 AND o.id=$3"
        ))
        .bind(workspace)
        .bind(&word)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(ErrorCode::NotFound)?;
    let source = object_ref(&word, id);
    let entity: Id = sqlx::query_scalar(
        "INSERT INTO memory_entities AS e(workspace_id,kind,object_id,display_name,canonical_ref) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (workspace_id,kind,object_id) DO UPDATE SET display_name=EXCLUDED.display_name,
         updated_at=now(),rev=e.rev+(e.display_name<>EXCLUDED.display_name)::int RETURNING id",
    )
    .bind(workspace)
    .bind(&word)
    .bind(id)
    .bind(name)
    .bind(source.to_string())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    // As written: `MW` and `mW` fold to the same words and mean something else.
    let digest = Sha256::digest(format!("{title}\0{markdown}")).to_vec();
    let first = document(tx, workspace, entity, rev, &title, &body, digest).await?;
    match kind {
        EntityKind::Page
        | EntityKind::Issue
        | EntityKind::Comment
        | EntityKind::Contact
        | EntityKind::Company
        | EntityKind::Deal
        | EntityKind::ContactNote => {
            let text = links::Text {
                entity,
                source: &source,
                rev,
                changed_at,
                markdown: &markdown,
            };
            links::sync(tx, workspace, text).await?;
        }
        _ => {}
    }
    // Text links written before their target existed become edges now, and links through
    // the previous name of a project stop being edges.
    let key: Option<String> = match kind {
        EntityKind::Issue => {
            // The mention index keeps the lowercase and numeric runs of a link.
            let names: Vec<String> = sqlx::query_scalar(
                "SELECT '-'||number FROM issues WHERE workspace_id=$1 AND id=$2 AND $3
                 UNION SELECT substring(key FROM '[0-9]*-[0-9]+$') FROM issue_aliases
                 WHERE workspace_id=$1 AND issue_id=$2",
            )
            .bind(workspace)
            .bind(id)
            .bind(first)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
            if !names.is_empty() {
                links::revisit(tx, workspace, &names, None).await?;
            }
            return Ok(entity);
        }
        EntityKind::Project => {
            sqlx::query_scalar("SELECT slug FROM projects WHERE workspace_id=$1 AND id=$2")
        }
        _ => return Ok(entity),
    }
    .bind(workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if let Some(key) = key {
        let project = (kind == EntityKind::Project).then_some(id);
        links::revisit(tx, workspace, &[key], project).await?;
    }
    Ok(entity)
}

/// Resolve links written before a project took this prefix, also after an import.
pub async fn revisit_project_keys(
    tx: &mut Tx<'_>,
    workspace: Id,
    project: Id,
) -> Result<(), ErrorCode> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT substring(key FROM '[0-9]*-[0-9]+$') FROM issue_aliases
         WHERE workspace_id=$1 AND project_id=$2",
    )
    .bind(workspace)
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    links::revisit(tx, workspace, &names, None).await
}

/// Keeps one document per entity. Unchanged text, to the letter, keeps its row and embedding,
/// changed content gets a new row without one. Returns true for the first document.
async fn document(
    tx: &mut Tx<'_>,
    workspace: Id,
    entity: Id,
    rev: i64,
    title: &str,
    body: &str,
    digest: Vec<u8>,
) -> Result<bool, ErrorCode> {
    let removed = sqlx::query(
        "DELETE FROM search_documents WHERE workspace_id=$1 AND entity_id=$2 AND id IS DISTINCT FROM (
            SELECT id FROM search_documents WHERE workspace_id=$1 AND entity_id=$2 AND content_digest=$3
            ORDER BY source_rev DESC LIMIT 1)",
    )
    .bind(workspace)
    .bind(entity)
    .bind(&digest)
    .execute(&mut **tx)
    .await
    .map_err(db)?
    .rows_affected();
    let kept = sqlx::query(
        "UPDATE search_documents SET source_rev=$3 WHERE workspace_id=$1 AND entity_id=$2",
    )
    .bind(workspace)
    .bind(entity)
    .bind(rev)
    .execute(&mut **tx)
    .await
    .map_err(db)?
    .rows_affected();
    if kept > 0 {
        return Ok(false);
    }
    // A tsvector holds at most 1 MiB. Text made of many distinct compounds can exceed
    // that, so index the longest prefix that fits instead of refusing the write.
    let mut end = body.len();
    loop {
        sqlx::query("SAVEPOINT search_document")
            .execute(&mut **tx)
            .await
            .map_err(db)?;
        let inserted = sqlx::query(
            "INSERT INTO search_documents(workspace_id,entity_id,source_rev,title,normalized_text,content_digest)
             VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(workspace)
        .bind(entity)
        .bind(rev)
        .bind(title)
        .bind(&body[..end])
        .bind(&digest)
        .execute(&mut **tx)
        .await
        .map_err(db);
        let finish = match inserted {
            Ok(_) => "RELEASE SAVEPOINT search_document",
            Err(ErrorCode::TooLarge) if end > 1024 => "ROLLBACK TO SAVEPOINT search_document",
            Err(e) => return Err(e),
        };
        sqlx::query(finish).execute(&mut **tx).await.map_err(db)?;
        if inserted.is_ok() {
            return Ok(removed == 0);
        }
        end /= 2;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
    }
}
