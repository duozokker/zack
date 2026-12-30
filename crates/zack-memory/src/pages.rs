//! Compiled pages: current Markdown, immutable versions, reserved slugs and agent suggestions.
use crate::{
    Tx, index, links,
    scope::{self, Viewer, object_ref, open, open_ref},
    wire::{Cursor, count, db, json, nonblank, page_size, rev, unword, word},
};
use std::collections::HashMap;
use zack_proto::*;

mod list;
pub use list::list;
mod review;
pub use review::{due, review};

const MAX_MARKDOWN: usize = 256 * 1024;

pub async fn get(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageGetInput,
) -> Result<PageGetOutput, ErrorCode> {
    let viewer = &Viewer::load(tx, auth).await?;
    let page = scope::resolve(tx, viewer, &input.r#ref).await?;
    if page.kind != EntityKind::Page {
        return Err(ErrorCode::NotFound);
    }
    load(tx, viewer, page.id, input.version).await
}

/// Assembles a page the caller has already been authorized to read. Links come from the
/// Markdown of the requested revision and the targets visible now. A revision written
/// while the page was private stays with its owner.
async fn load(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    version: Option<Rev>,
) -> Result<Page, ErrorCode> {
    load_many(tx, viewer, &[id], version, 0)
        .await?
        .pop()
        .ok_or(ErrorCode::NotFound)
}

/// A snapshot block uses one viewer, one link resolution and one reverse lookup.
pub async fn current(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    ids: &[Id],
) -> Result<Vec<Page>, ErrorCode> {
    let viewer = Viewer::load(tx, auth).await?;
    load_many(tx, &viewer, ids, None, 0).await
}

/// `worst` is how far from open a page may be, as [`scope::standing`] counts it.
async fn load_many(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    version: Option<Rev>,
    worst: i32,
) -> Result<Vec<Page>, ErrorCode> {
    type Row = (
        Id,
        i64,
        String,
        String,
        String,
        Option<Id>,
        String,
        String,
        Id,
        Time,
        Option<sqlx::types::Json<PageReview>>,
    );
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT p.id,coalesce(v.rev,p.rev),coalesce(v.slug,p.slug),coalesce(v.title,p.title),coalesce(v.markdown,p.markdown),
            p.project_id,p.purpose,p.scope,coalesce(v.author_id,p.author_id),coalesce(v.created_at,p.updated_at),
            CASE WHEN v.rev IS NULL THEN p.review ELSE v.review END
         FROM pages p LEFT JOIN page_versions v ON v.workspace_id=$1 AND v.page_id=p.id AND v.rev=$3
            AND (v.scope='workspace' OR v.owner_id=$4)
         WHERE p.workspace_id=$1 AND p.id=ANY($2) AND {}<=$5
         AND ($3 IS NULL OR v.rev IS NOT NULL) ORDER BY p.id",
        scope::standing("'page'", "p.id", "$4", "$4")
    ))
    .bind(viewer.workspace)
    .bind(ids)
    .bind(version.map(Rev::get))
    .bind(viewer.reader)
    .bind(worst)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut pages = Vec::with_capacity(rows.len());
    if rows.is_empty() {
        return Ok(pages);
    }
    let mut incoming = backlinks(tx, viewer, ids).await?;
    for (id, number, slug, title, markdown, project, purpose, scope, author, updated_at, review) in
        rows
    {
        pages.push(Page {
            id,
            rev: rev(number)?,
            slug,
            title,
            markdown,
            project,
            purpose: unword(purpose)?,
            scope: unword(scope)?,
            author,
            updated_at,
            review: review.map(|r| r.0),
            links: Vec::new(),
            backlinks: incoming.remove(&id).unwrap_or_default(),
        });
    }
    links::visible(tx, viewer, &mut pages).await?;
    Ok(pages)
}

/// `edges`: every edge the human $2 may read, with its endpoints. An edge touching or citing
/// something that was taken away is gone with it. A source in an older form names no record.
fn edges() -> String {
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

/// Objects pointing at the page, by distinct visible supporting sources, then newest
/// supporting revision, then stable id.
async fn backlinks(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<HashMap<Id, Vec<Ref>>, ErrorCode> {
    let rows: Vec<(Id, String, Id)> = sqlx::query_as(&format!(
        "WITH {}
         SELECT e.to_object,e.from_kind,e.from_object FROM edges e
         WHERE e.to_kind='page' AND e.to_object=ANY($3) AND e.from_object<>e.to_object
         GROUP BY e.to_object,e.from_kind,e.from_object
         ORDER BY e.to_object,count(DISTINCT e.source_ref) DESC,max(e.source_at) DESC,e.from_object",
        edges()
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut incoming = HashMap::<Id, Vec<Ref>>::new();
    for (page, kind, id) in rows {
        incoming
            .entry(page)
            .or_default()
            .push(object_ref(&kind, id));
    }
    Ok(incoming)
}

struct Stored {
    review: Option<PageReview>,
    slug: String,
    archived: bool,
    rev: i64,
    scope: Scope,
    owner: Id,
    project: Option<Id>,
}

pub async fn save(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageSaveInput,
) -> Result<PageSaveOutput, ErrorCode> {
    save_with_grant(tx, auth, input, false).await
}

/// The grant comes from the owner's policy for the caller's connection.
pub async fn save_with_grant(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageSaveInput,
    writes_pages: bool,
) -> Result<PageSaveOutput, ErrorCode> {
    if input.markdown.len() > MAX_MARKDOWN {
        return Err(ErrorCode::TooLarge);
    }
    nonblank(&input.title)?;
    if input.title.chars().count() > 180
        || input.markdown.contains('\0')
        || !matches!(format!("wiki:{}", input.slug).parse(), Ok(Ref::Wiki(_)))
    {
        return Err(ErrorCode::InvalidInput);
    }
    let viewer = &Viewer::load(tx, auth).await?;
    let caller = scope::caller(tx, viewer).await?;
    let stored = lock(tx, viewer, input.id).await?;
    let fixed = stored
        .as_ref()
        .and_then(|s| s.review.as_ref())
        .is_some_and(|r| r.fixed);
    let private = writes_pages && caller.owner == Some(viewer.reader);
    // Existing private text must never land on a shared suggestion card.
    if caller.kind == ActorKind::Agent
        && stored.as_ref().is_some_and(|s| s.scope == Scope::Private)
        && (!private || fixed || input.scope != Scope::Private)
    {
        return Err(ErrorCode::Forbidden);
    }
    if input.archived.is_some() && caller.kind == ActorKind::Agent {
        return Err(ErrorCode::Forbidden);
    }
    // An archived page is gone for everything but the save that brings it back.
    if stored.as_ref().is_some_and(|s| s.archived) && input.archived != Some(false) {
        return Err(ErrorCode::NotFound);
    }
    if stored.is_none() && input.archived == Some(true) {
        return Err(ErrorCode::NotFound);
    }
    if stored.as_ref().map_or(0, |s| s.rev) != input.expected.get() {
        return Err(match stored {
            Some(_) => ErrorCode::StaleRevision,
            None => ErrorCode::NotFound,
        });
    }
    let input = match House::of(&input.slug) {
        Some(house) => PageSaveInput {
            title: house.title().into(),
            ..input
        },
        None => input,
    };
    house(&caller, viewer.actor, &input, stored.as_ref())?;
    // Whoever brings a page back may never have seen what was in it when it was put away.
    let back = stored.as_ref().is_some_and(|s| s.archived);
    let input = if back {
        as_put_away(tx, viewer, input).await?
    } else {
        input
    };
    let new_name = claim(tx, viewer, &input).await?;
    if let Some(project) = input.project.filter(|_| !back) {
        scope::resolve(tx, viewer, &object_ref("project", project)).await?;
    }
    let owner = if caller.kind == ActorKind::Agent {
        let owner = caller.owner.ok_or(ErrorCode::Forbidden)?;
        if !writes_pages
            || fixed
            || House::reserved(&input.slug)
            || input.scope == Scope::Private && !private
            || stored
                .as_ref()
                .is_some_and(|s| s.owner != owner || s.scope != input.scope)
        {
            let value = suggest(tx, viewer, input, stored, owner).await?;
            return Ok(PageOrProposal::Proposal { value });
        }
        owner
    } else {
        viewer.actor
    };
    let evidence = match &input.evidence {
        Some(evidence) => Some(verify(tx, viewer, evidence, input.scope == Scope::Private).await?),
        None => None,
    };
    // Only the owner decides who can see the page.
    if stored
        .as_ref()
        .is_some_and(|s| s.scope != input.scope && s.owner != viewer.actor)
    {
        return Err(ErrorCode::Forbidden);
    }
    let moved = stored.is_some_and(|s| s.project != input.project || s.archived);
    write(tx, viewer, owner, &input, evidence).await?;
    // An archived page leaves the index with its audit entry.
    if input.archived != Some(true) {
        index::refresh(tx, viewer.workspace, EntityKind::Page, input.id).await?;
    }
    if new_name || moved {
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT slug FROM page_aliases WHERE workspace_id=$1 AND page_id=$2 AND ($3 OR slug=$4)",
        )
        .bind(viewer.workspace)
        .bind(input.id)
        .bind(moved)
        .bind(&input.slug)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        links::revisit(tx, viewer.workspace, &names, None).await?;
    }
    // The answer to an archive is the page as it was put away. Nobody can open it from here on.
    let worst = i32::from(input.archived == Some(true));
    let mut saved = load_many(tx, viewer, &[input.id], None, worst).await?;
    let value = saved.pop().ok_or(ErrorCode::NotFound)?;
    Ok(PageOrProposal::Page { value })
}

/// The house rules are orders to every agent, so their pages stay what they are: written by a person
/// (an agent only ever proposes), at their address for good, open to the team, never archived, no
/// longer than their budget, and a person's own page by that person alone.
fn house(
    caller: &scope::Caller,
    actor: Id,
    input: &PageSaveInput,
    stored: Option<&Stored>,
) -> Result<(), ErrorCode> {
    let now = House::of(&input.slug);
    let was = stored.and_then(|s| House::of(&s.slug));
    // Born at its address: no page moves into one, out of one or below them.
    if (House::reserved(&input.slug) && now.is_none()) || (stored.is_some() && now != was) {
        return Err(ErrorCode::InvalidInput);
    }
    let Some(house) = now else { return Ok(()) };
    if input.scope != Scope::Workspace || input.project.is_some() || input.archived == Some(true) {
        return Err(ErrorCode::InvalidInput);
    }
    if input.markdown.len() > house.budget() {
        return Err(ErrorCode::TooLarge);
    }
    if let House::Own(person) = house {
        let writer = match caller.kind {
            ActorKind::Agent => caller.owner,
            _ => Some(actor),
        };
        if writer != Some(person) {
            return Err(ErrorCode::Forbidden);
        }
    }
    Ok(())
}

/// The save that brings a page back, with everything the page had when it went away.
async fn as_put_away(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    input: PageSaveInput,
) -> Result<PageSaveInput, ErrorCode> {
    type Row = (String, String, String, Option<Id>, String, String);
    let (slug, title, markdown, project, purpose, scope): Row = sqlx::query_as(
        "SELECT slug,title,markdown,project_id,purpose,scope FROM pages WHERE workspace_id=$1 AND id=$2",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(PageSaveInput {
        slug,
        title,
        markdown,
        project,
        purpose: unword(purpose)?,
        scope: unword(scope)?,
        ..input
    })
}

/// Checks that the page may use the slug. Only names the caller can know about count as
/// taken: another member's private name is no obstacle and no hint. Returns true when
/// the save makes the name resolvable for someone new.
async fn claim(tx: &mut Tx<'_>, viewer: &Viewer, input: &PageSaveInput) -> Result<bool, ErrorCode> {
    let (held, shared, own): (Option<String>, bool, bool) = sqlx::query_as(
        "SELECT max(scope) FILTER (WHERE page_id=$3),
            coalesce(bool_or(page_id<>$3 AND scope='workspace'),false),
            coalesce(bool_or(page_id<>$3 AND owner_id=$4),false)
         FROM page_aliases WHERE workspace_id=$1 AND slug=$2",
    )
    .bind(viewer.workspace)
    .bind(&input.slug)
    .bind(input.id)
    .bind(viewer.reader)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let held: Option<Scope> = held.map(unword).transpose()?;
    let (taken, new) = match held {
        Some(scope) if scope == Scope::Workspace || scope == input.scope => (false, false),
        Some(_) => (shared, true),
        None => (shared || own, true),
    };
    if taken {
        return Err(ErrorCode::InvalidInput);
    }
    Ok(new)
}

/// Locks the row. A page hidden from the caller is reported as missing.
async fn lock(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Option<Stored>, ErrorCode> {
    type Row = (
        i64,
        String,
        Id,
        Option<Id>,
        bool,
        String,
        Option<sqlx::types::Json<PageReview>>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT rev,scope,owner_id,project_id,archived_at IS NOT NULL,slug,review FROM pages WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(viewer.workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some((rev, scope, owner, project, archived, slug, review)) = row else {
        return Ok(None);
    };
    let scope = unword(scope)?;
    let private = scope == Scope::Private;
    if private && owner != viewer.reader {
        return Err(ErrorCode::NotFound);
    }
    Ok(Some(Stored {
        review: review.map(|r| r.0),
        slug,
        archived,
        rev,
        scope,
        owner,
        project,
    }))
}

async fn write(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    owner: Id,
    input: &PageSaveInput,
    evidence: Option<Proof>,
) -> Result<(), ErrorCode> {
    // Triggers reserve the current name, keep earlier ones and give the version the
    // audience of this save.
    let sql = if input.expected == Rev::ZERO {
        "INSERT INTO pages(workspace_id,id,slug,title,markdown,project_id,purpose,scope,owner_id,author_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$10,$9)"
    } else {
        "UPDATE pages SET slug=$3,title=$4,markdown=$5,project_id=$6,purpose=$7,scope=$8,author_id=$9,
         archived_at=CASE WHEN $10 THEN now() END,rev=rev+1,updated_at=now(),
         review=CASE
           WHEN scope='private' AND $8='workspace' THEN review-'checked_by'-'checked_at'
           WHEN review ? 'checked_at' AND (title<>$4 OR markdown<>$5) THEN review || '{\"due\":true}'::jsonb
           ELSE review END
         WHERE workspace_id=$1 AND id=$2"
    };
    let query = sqlx::query(sql)
        .bind(viewer.workspace)
        .bind(input.id)
        .bind(&input.slug)
        .bind(&input.title)
        .bind(&input.markdown)
        .bind(input.project)
        .bind(word(input.purpose))
        .bind(word(input.scope))
        .bind(viewer.actor);
    let query = if input.expected == Rev::ZERO {
        query.bind(owner)
    } else {
        query.bind(input.archived == Some(true))
    };
    query.execute(&mut **tx).await.map_err(db)?;
    snapshot(tx, viewer, input.id, evidence).await
}

async fn snapshot(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    evidence: Option<Proof>,
) -> Result<(), ErrorCode> {
    sqlx::query(
        "INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id,evidence,review)
         SELECT workspace_id,id,current_rev,title,slug,markdown,author_id,$3,review FROM pages WHERE workspace_id=$1 AND id=$2",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(evidence.map(sqlx::types::Json))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Checks provenance: the source is visible, a quote occurs in it, and evidence for a
/// shared page does not come from a private source. Returns it with the source's canonical
/// reference, the only form visibility checks look for.
async fn verify(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    evidence: &Proof,
    private: bool,
) -> Result<Proof, ErrorCode> {
    nonblank(&evidence.note)?;
    let source = scope::resolve(tx, viewer, &evidence.source_ref).await?;
    if let Some(quote) = &evidence.quote {
        nonblank(quote)?;
        if !source.body.contains(quote.as_str()) && !source.title.contains(quote.as_str()) {
            return Err(ErrorCode::InvalidInput);
        }
    }
    if !private && scope::is_private(tx, viewer.workspace, &source).await? {
        return Err(ErrorCode::Forbidden);
    }
    Ok(Proof {
        source_ref: source.canonical(),
        ..evidence.clone()
    })
}

/// Freeze the whole save for a human reviewer: the page
/// owner, or its own owner for a new page.
async fn suggest(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    mut input: PageSaveInput,
    stored: Option<Stored>,
    owner: Id,
) -> Result<Proposal, ErrorCode> {
    let evidence = input.evidence.as_ref().ok_or(ErrorCode::InvalidInput)?;
    let evidence = verify(tx, viewer, evidence, false).await?;
    // The frozen input repeats the proof, so it names the source in the same way.
    input.evidence = Some(evidence.clone());
    let preferred = stored.map_or(owner, |s| s.owner);
    let reviewer: Id = sqlx::query_scalar(
        "SELECT id FROM actors WHERE workspace_id=$1 AND id IN ($2,$3) AND kind='human' AND enabled
         AND archived_at IS NULL ORDER BY id=$2 DESC LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(preferred)
    .bind(owner)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(ErrorCode::Forbidden)?;
    let (id, number, expires_at): (Id, i64, Time) = sqlx::query_as(
        "INSERT INTO proposals(workspace_id,kind,target_id,base_rev,op,frozen_input,evidence,author_id,reviewer_id,expires_at)
         VALUES ($1,'suggestion',$2,$3,'page.save',$4,$5,$6,$7,now()+interval '168 hours') RETURNING id,rev,expires_at",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .bind(input.expected.get())
    .bind(sqlx::types::Json(&input))
    .bind(sqlx::types::Json(&evidence))
    .bind(viewer.actor)
    .bind(reviewer)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(Proposal {
        id,
        rev: rev(number)?,
        kind: ProposalKind::Suggestion,
        state: ProposalState::Pending,
        author: viewer.actor,
        reviewer,
        op: ProposalOp::PageSave,
        input: Box::new(TypedInput::PageSave(input)),
        evidence: Some(evidence),
        expires_at,
    })
}

pub async fn history(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageHistoryInput,
) -> Result<PageHistoryOutput, ErrorCode> {
    let size = page_size(input.limit)?;
    let viewer = &Viewer::load(tx, auth).await?;
    let cursor = Cursor::new(viewer, "page.history", input.page);
    let before = match cursor.decode::<1>(input.cursor.as_deref())? {
        Some([rev]) => Some(rev.parse::<i64>().map_err(|_| ErrorCode::InvalidInput)?),
        None => None,
    };
    scope::known(tx, viewer, "page", input.page).await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM page_versions WHERE workspace_id=$1 AND page_id=$2 AND (scope='workspace' OR owner_id=$3)",
    )
    .bind(viewer.workspace)
    .bind(input.page)
    .bind(viewer.reader)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    type Row = (
        i64,
        String,
        String,
        String,
        Id,
        Time,
        Option<serde_json::Value>,
        Option<sqlx::types::Json<PageReview>>,
    );
    // Older forms of a reference the migration could not resolve name no record, so they stay out.
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT v.rev,v.title,v.slug,v.markdown,v.author_id,v.created_at,
            CASE WHEN v.evidence IS NULL THEN NULL WHEN {} THEN v.evidence END,v.review
         FROM page_versions v WHERE v.workspace_id=$1 AND v.page_id=$3 AND (v.scope='workspace' OR v.owner_id=$2)
            AND ($4::bigint IS NULL OR v.rev<$4)
         ORDER BY v.rev DESC LIMIT $5",
        open_ref("(v.evidence->>'source_ref')")
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(input.page)
    .bind(before)
    .bind(size as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(
            |(number, title, slug, markdown, author, at, evidence, review)| {
                Ok(PageVersion {
                    page: input.page,
                    rev: rev(number)?,
                    title,
                    slug,
                    markdown,
                    author,
                    at,
                    evidence: evidence.map(json).transpose()?,
                    review: review.map(|r| r.0),
                })
            },
        )
        .collect::<Result<Vec<_>, ErrorCode>>()?;
    Ok(List {
        cursor: items
            .last()
            .filter(|_| more)
            .map(|v| cursor.encode(&[v.rev.to_string()])),
        items,
        total_count: count(total),
    })
}
