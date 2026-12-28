//! What happened in the workspace, for those who may know, and taking it back.

use crate::access::{
    Cursor, Get, Viewer, cited, concealed, db, json, object, page_size, resolve, unjson,
    veil_filter, withheld,
};
use crate::backlinks::Around;
use crate::sync::{Audience, Frame, after, before, bump_epoch};
use crate::{Call, Output, Tx, index};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode::*, *};

pub fn new_event_id() -> Id {
    uuid::Uuid::now_v7()
}

fn event(row: &PgRow) -> Result<Event, ErrorCode> {
    Ok(Event {
        id: row.get("id"),
        seq: Seq::new(row.get("sync_seq"))?,
        actor: row.get("actor_id"),
        op: row.get("op"),
        subjects: row
            .get::<Vec<String>, _>("subjects")
            .iter()
            .map(|s| s.parse())
            .collect::<Result<_, _>>()?,
        at: row.get("created_at"),
        changes: row.document("safe_changes")?.unwrap_or_default(),
        undoable: row.get("open"),
        inverse_of: row.get("inverse_of"),
    })
}

/// The entry as this viewer may read it. A quoted source has its own rights, and they may have
/// narrowed since, so evidence is checked again apart from the record that cites it.
async fn shown(tx: &mut Tx<'_>, viewer: &Viewer, row: &PgRow) -> Result<Event, ErrorCode> {
    let mut entry = event(row)?;
    let mut kept = Vec::with_capacity(entry.changes.len());
    for mut change in entry.changes {
        let mut open = true;
        // The next step of a contact is an issue, and so are the parent and the neighbor of one. An
        // issue has its own rights as well. The ends of a relation are subjects of their entry.
        let names = match &change.subject {
            Ref::Object { kind, .. } => (kind.as_str(), change.field.as_str()),
            _ => ("", ""),
        };
        match names {
            ("contact", "next") => {
                for next in [&change.before, &change.after].into_iter().flatten() {
                    let next = object("issue", unjson(next.clone())?);
                    open &= !concealed(tx, viewer, &next).await?;
                }
            }
            ("issue", "parent") => {
                for parent in [&change.before, &change.after].into_iter().flatten() {
                    open &= !withheld(tx, viewer, "issue", unjson(parent.clone())?).await?;
                }
            }
            // That the issue moved is no secret. Behind which one can be.
            ("issue", "after") => {
                for behind in [&mut change.before, &mut change.after] {
                    if let Some(id) = behind
                        && withheld(tx, viewer, "issue", unjson(id.clone())?).await?
                    {
                        *behind = None;
                    }
                }
            }
            ("saved_view", "filter") => {
                for filter in [&mut change.before, &mut change.after]
                    .into_iter()
                    .flatten()
                {
                    let mut seen = unjson(filter.clone())?;
                    veil_filter(tx, viewer, &mut seen).await?;
                    *filter = json(&seen)?;
                }
            }
            _ => {}
        }
        if change.field == "evidence" {
            for proof in [&change.before, &change.after].into_iter().flatten() {
                let proof: Proof = unjson(proof.clone())?;
                open &= !concealed(tx, viewer, &proof.source_ref).await?;
            }
        }
        if open {
            kept.push(change);
        }
    }
    entry.changes = kept;
    Ok(entry)
}

/// The audience at commit time and today's rights both have to allow an entry. Alias `e`, binds
/// $2 actor, $3 owning human, $4 delegated. What an entry is about may have been taken away since,
/// that is what a history is for, but it has to be a record that is not hidden.
///
/// The subjects are materialized before any tenant table is probed. Otherwise row security can force
/// a full scan for every event.
fn readable_sql() -> String {
    format!(
        "SELECT e.*,e.undoable AND (SELECT u.id FROM audit_events u WHERE u.workspace_id=e.workspace_id AND u.inverse_of=e.id) IS NULL AS open
         FROM audit_events e LEFT JOIN LATERAL (SELECT audiences FROM sync_log WHERE workspace_id=e.workspace_id AND sync_seq=e.sync_seq LIMIT 1) l ON true
         CROSS JOIN LATERAL (SELECT l.audiences->(e.id::text) AS a) s
         WHERE e.workspace_id=$1 AND (CASE WHEN s.a IS NULL THEN e.actor_id=$2
           ELSE (s.a->>'workspace')::boolean OR s.a->'actors' ? $2::text OR $4 AND s.a->'owners' ? $3::text END)
         AND NOT EXISTS (
           WITH refs AS MATERIALIZED (
             SELECT split_part(x,':',1) AS kind,split_part(x,':',2)::uuid AS id FROM unnest(e.subjects) x
             WHERE split_part(x,':',1)<>ALL('{{{UNSTORED}}}')
           ) SELECT FROM refs x WHERE {}=2)",
        crate::access::standing_sql("x.kind", "x.id")
    )
}
/// Subjects that name no record of their own, or one that only its audience can judge.
const UNSTORED: &str = "secret,file,api_token,removed_login";

/// Those of the given entries this viewer may know about.
pub(crate) async fn readable(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<std::collections::HashSet<Id>, ErrorCode> {
    let rows = sqlx::query(&format!(
        "SELECT id FROM ({} AND e.id=ANY($5)) found",
        readable_sql()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(rows.iter().map(|r| r.get("id")).collect())
}

/// One entry, if this viewer may read it now.
pub(crate) async fn entry(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Event, ErrorCode> {
    let row = sqlx::query(&format!("{} AND e.id=$5", readable_sql()))
        .bind(viewer.workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    shown(tx, viewer, &row).await
}

pub async fn event_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: EventListInput,
) -> Result<EventListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    // Entries of an archived object stay readable by its id. Every row checks access itself.
    let subject = match &input.subject {
        None => None,
        Some(object @ Ref::Object { .. }) => Some(object.to_string()),
        Some(alias) => {
            let (kind, id) = resolve(tx, &viewer, alias).await?;
            Some(object(&kind, id).to_string())
        }
    };
    let cursors = Cursor::new(call.auth, &("event.list", &subject))?;
    let position: Option<(i64, Id)> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(&format!(
        "{} AND ($5::text IS NULL OR e.subjects @> ARRAY[$5])
         AND (e.sync_seq,e.id)<(coalesce($6,9223372036854775807),$7)
         ORDER BY e.sync_seq DESC,e.id DESC LIMIT $8",
        readable_sql()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(subject)
    .bind(position.map(|p| p.0))
    .bind(position.map(|p| p.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut items = vec![];
    for row in rows.iter().take(limit as usize) {
        items.push(shown(tx, &viewer, row).await?);
    }
    Ok(List {
        cursor: match items.last() {
            Some(e) if rows.len() as i64 > limit => Some(cursors.write(&(e.seq.get(), e.id))?),
            _ => None,
        },
        items,
        // Only count the visible page and its lookahead.
        total_count: rows.len() as u32,
    })
}

/// The record with the audited fields set back. Unrelated later edits survive, a conflicting one
/// stops the undo.
pub(crate) fn reverted(
    mut current: serde_json::Value,
    changes: &[Change],
) -> Result<serde_json::Value, ErrorCode> {
    let fields = current.as_object_mut().ok_or(Unavailable)?;
    for change in changes {
        let held = fields.get(&change.field).filter(|v| !v.is_null());
        if held != change.after.as_ref().filter(|v| !v.is_null()) {
            return Err(StaleRevision);
        }
        match &change.before {
            Some(v) => fields.insert(change.field.clone(), v.clone()),
            None => fields.remove(&change.field),
        };
    }
    Ok(current)
}

/// Tombstone a record created by the event being undone.
pub(crate) async fn archive(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    kind: &str,
    id: Id,
    audience: Audience,
    last: &serde_json::Value,
) -> Result<(), ErrorCode> {
    let table = match kind {
        "issue" => "issues",
        "comment" => "comments",
        "page" => "pages",
        _ => return Err(InvalidTransition),
    };
    let around = Around::read(tx, call.auth.workspace, vec![id], true).await?;
    let rev: i64 = sqlx::query_scalar(&format!(
        "UPDATE {table} SET archived_at=now(),updated_at=now(),rev=rev+1 WHERE workspace_id=$1 AND id=$2 RETURNING rev"
    ))
    .bind(call.auth.workspace)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    index::forget(tx, call.auth.workspace, kind, id).await?;
    if cited(tx, call.auth.workspace, kind, id).await? {
        bump_epoch(tx, call.auth.workspace).await?;
    }
    removed(tx, call, kind, id, Rev::new(rev)?, audience, last).await?;
    around.stage(tx, call.auth, false).await
}
async fn removed(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    kind: &str,
    id: Id,
    rev: Rev,
    audience: Audience,
    last: &serde_json::Value,
) -> Result<(), ErrorCode> {
    let subject = object(kind, id);
    let changes = crate::sync::diff(&subject, Some(last), None);
    let mut frame = Frame::default();
    frame.event(
        "event.undo",
        vec![subject],
        changes,
        false,
        audience.clone(),
    );
    frame.remove(kind, id, rev, audience);
    frame.stage(tx, call.auth).await
}

pub async fn event_undo(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: EventUndoInput,
) -> Result<EventUndoOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let row = sqlx::query(&format!("{} AND e.id=$5", readable_sql()))
        .bind(viewer.workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(input.event_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    let original = event(&row)?;
    // Security effects, spent credentials and provider state never carry the flag, and an event
    // can only be taken back once.
    if !original.undoable {
        return Err(InvalidTransition);
    }
    if !viewer.human && original.actor != viewer.actor {
        return Err(Forbidden);
    }
    let Some(Change {
        subject: Ref::Object { kind, id },
        ..
    }) = original.changes.first()
    else {
        // A save that changed nothing has nothing to take back.
        return Err(InvalidTransition);
    };
    let (kind, id, changes) = (kind.as_str(), *id, &original.changes[..]);
    if changes.iter().any(|c| c.subject != object(kind, id)) {
        return Err(InvalidTransition);
    }
    // Between one archiving and the next a record looks the same, and a place says nothing about who
    // chose it. So these two ask what happened since.
    let put_away = |v: &Option<serde_json::Value>| *v == Some(true.into());
    let shelves = |c: &Change| c.field == "archived" && (put_away(&c.before) || put_away(&c.after));
    if changes.iter().any(shelves)
        && (later(tx, viewer.workspace, &original, None).await?
            || kind == "issue" && adopted(tx, viewer.workspace, id, original.seq).await?)
        || changes.iter().any(|c| c.field == "after")
            && later(tx, viewer.workspace, &original, Some("after")).await?
    {
        return Err(StaleRevision);
    }
    recall(tx, viewer.workspace, original.id).await?;
    sqlx::query("SELECT set_config('zack.undo',$1,true)")
        .bind(original.id.to_string())
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let created = |field: &str| {
        changes
            .iter()
            .any(|c| c.field == field && c.before.is_none())
    };
    match kind {
        "issue" if created("title") => {
            crate::issues::withdraw(tx, call, &viewer, id).await?;
        }
        "issue" => {
            let moved = changes.iter().any(|c| c.field == "after");
            let to = moved.then(|| row.get("came_from"));
            crate::issues::restore(tx, call, &viewer, id, changes, to).await?;
        }
        "issue_relation" => {
            let Some(Ref::Object { id: source, .. }) = original.subjects.first() else {
                return Err(Unavailable);
            };
            crate::issues::unrelate(tx, call, &viewer, *source, &changes[0]).await?;
        }
        "comment" => {
            let comment = crate::issues::comments(tx, &viewer, &[id])
                .await?
                .pop()
                .ok_or(StaleRevision)?;
            if !viewer.human && comment.author != viewer.actor {
                return Err(Forbidden);
            }
            if comment.rev != Rev::from(1) {
                return Err(StaleRevision);
            }
            let audience = crate::issues::lock(tx, &viewer, comment.issue)
                .await?
                .audience();
            archive(tx, call, kind, id, audience, &json(&comment)?).await?;
        }
        "page" => undo_page(tx, call, &viewer, id, changes, created("version")).await?,
        "contact_note" => undo_save(tx, call, &viewer, kind, id, changes, created("text")).await?,
        _ => undo_save(tx, call, &viewer, kind, id, changes, created("name")).await?,
    }
    let row = sqlx::query(
        "SELECT *,false AS open FROM audit_events WHERE workspace_id=$1 AND inverse_of=$2",
    )
    .bind(viewer.workspace)
    .bind(original.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    shown(tx, &viewer, &row).await
}

/// Whether anything happened to the record since this event, or to one field of it. What was taken
/// back again does not count, and neither does taking it back.
async fn later(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: &Event,
    field: Option<&str>,
) -> Result<bool, ErrorCode> {
    let subject = event.changes.first().map(|c| c.subject.to_string());
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects @> ARRAY[$2] AND e.sync_seq>$3
           AND ($4::text IS NULL OR e.safe_changes @> jsonb_build_array(jsonb_build_object('field',$4)))
           AND NOT EXISTS(SELECT FROM audit_events u WHERE u.workspace_id=$1 AND u.inverse_of=e.id)
           AND NOT EXISTS(SELECT FROM audit_events o WHERE o.workspace_id=$1 AND o.id=e.inverse_of AND o.sync_seq>$3))",
    )
    .bind(workspace)
    .bind(subject)
    .bind(event.seq.get())
    .bind(field)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Whether an issue came under this one since, or came back under it. It says so in its own history
/// only, and it would be left with a parent that nobody can open.
async fn adopted(
    tx: &mut Tx<'_>,
    workspace: Id,
    parent: Id,
    since: Seq,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.parent_id=$2 AND i.archived_at IS NULL
           AND EXISTS(SELECT FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||i.id] AND e.sync_seq>$3
             AND (e.safe_changes @> jsonb_build_array(jsonb_build_object('field','parent','after',$2))
               OR e.safe_changes @> '[{\"field\":\"archived\",\"before\":true}]')))",
    )
    .bind(workspace)
    .bind(parent)
    .bind(since.get())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// A message that left, or may be leaving right now. An edit of one that is already there is none.
const OUT: &str = "(status IN ('claimed','sent','parked') OR provider_receipt IS NOT NULL OR COALESCE(claim_until>clock_timestamp(),false))
     AND template_args->>'event' IS DISTINCT FROM 'edit'";
/// What the message was about that keeps this event from being undone, and the operation that
/// caused it. For whoever just got the refusal, so they were allowed to read the event.
pub async fn told(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
) -> Result<Option<(Option<String>, String)>, ErrorCode> {
    sqlx::query_as(&format!(
        "SELECT o.template_args->>'event',e.op FROM notification_outbox o
         JOIN audit_events e ON e.workspace_id=o.workspace_id AND e.id=o.event_id
         WHERE o.workspace_id=$1 AND o.event_id=$2 AND o.id IN (SELECT id FROM notification_outbox
           WHERE workspace_id=$1 AND event_id=$2 AND {OUT}) ORDER BY o.id LIMIT 1"
    ))
    .bind(workspace)
    .bind(event)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// Take back what the event would still tell the outside. A message that left, or may be leaving
/// right now, cannot be undone, and then neither can its cause.
async fn recall(tx: &mut Tx<'_>, workspace: Id, event: Id) -> Result<(), ErrorCode> {
    let gone: Vec<bool> = sqlx::query_scalar(&format!(
        "SELECT {OUT} FROM notification_outbox WHERE workspace_id=$1 AND event_id=$2 ORDER BY id FOR UPDATE"
    ))
    .bind(workspace)
    .bind(event)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if gone.contains(&true) {
        return Err(InvalidTransition);
    }
    sqlx::query(
        "UPDATE notification_outbox SET status='canceled' WHERE workspace_id=$1 AND event_id=$2 AND status IN ('pending','failed')",
    )
    .bind(workspace)
    .bind(event)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

async fn undo_page(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
    changes: &[Change],
    created: bool,
) -> Result<(), ErrorCode> {
    let current = crate::sync::page_fields(tx, viewer.workspace, id)
        .await?
        .ok_or(StaleRevision)?;
    // The version is one of the changes, so any later text edit already conflicts here.
    let old = reverted(current.clone(), changes)?;
    if !viewer.human {
        return Err(Forbidden);
    }
    if created {
        let used: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM memory_facts WHERE workspace_id=$1 AND page_id=$2)
                 OR EXISTS(SELECT FROM memory_edges e JOIN memory_entities m ON m.workspace_id=e.workspace_id AND m.id IN (e.from_id,e.to_id)
                    WHERE e.workspace_id=$1 AND e.archived_at IS NULL AND m.kind='page' AND m.object_id=$2 AND e.source_ref<>'page:'||$2)",
        )
        .bind(viewer.workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if used {
            return Err(StaleRevision);
        }
        let audience = crate::sync::page_audience(tx, viewer.workspace, id).await?;
        return archive(tx, call, "page", id, audience, &current).await;
    }
    let version: Rev = unjson(old["version"].clone())?;
    let markdown: String = sqlx::query_scalar(
        "SELECT markdown FROM page_versions WHERE workspace_id=$1 AND page_id=$2 AND rev=$3",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(version.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(StaleRevision)?;
    let input = Input::PageSave(Box::new(PageSaveInput {
        id,
        expected: unjson(current["version"].clone())?,
        slug: unjson(old["slug"].clone())?,
        title: unjson(old["title"].clone())?,
        markdown,
        project: old
            .get("project")
            .cloned()
            .map(unjson)
            .transpose()?
            .flatten(),
        purpose: unjson(old["purpose"].clone())?,
        scope: unjson(old["scope"].clone())?,
        evidence: None,
    }));
    let seen = before(tx, call.auth, &input).await?;
    let Input::PageSave(input) = input else {
        return Err(Unavailable);
    };
    let saved = zack_memory::pages::save(tx, call.auth, *input).await?;
    if matches!(saved, PageOrProposal::Proposal { .. }) {
        return Err(Forbidden);
    }
    after(tx, call.auth, seen, &Output::Public(json(&saved)?)).await
}

/// Projects, milestones, cycles, labels, views, contacts and their notes share one shape: a full save under a revision.
async fn undo_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
    changes: &[Change],
    created: bool,
) -> Result<(), ErrorCode> {
    use crate::{contacts, projects};
    let workspace = viewer.workspace;
    let (table, current, audience) = match kind {
        "project" => (
            "projects",
            projects::projects(tx, workspace, &[id])
                .await?
                .pop()
                .map(|v| json(&v).map(projects::told)),
            Audience::workspace(),
        ),
        "milestone" => (
            "milestones",
            projects::milestones(tx, workspace, &[id], &[])
                .await?
                .pop()
                .map(|v| json(&v)),
            Audience::workspace(),
        ),
        "cycle" => (
            "cycles",
            projects::cycles(tx, workspace, &[id], &[])
                .await?
                .pop()
                .map(|v| json(&v)),
            Audience::workspace(),
        ),
        "label" => (
            "labels",
            projects::labels(tx, workspace, &[id])
                .await?
                .pop()
                .map(|v| json(&v)),
            Audience::workspace(),
        ),
        "saved_view" => {
            let view = projects::seen_views(tx, viewer, &[id], false).await?.pop();
            let audience = match &view {
                Some(v) if v.visibility == Scope::Private => {
                    Audience::private(viewer.owner, v.owner)
                }
                _ => Audience::workspace(),
            };
            if view
                .as_ref()
                .is_some_and(|v| v.owner != viewer.actor && !viewer.reads_private_of(v.owner))
                && created
            {
                return Err(Forbidden);
            }
            ("saved_views", view.map(|v| json(&v)), audience)
        }
        "contact" => {
            let contact = contacts::contacts(tx, viewer, &[id]).await?.pop();
            let audience = contacts::audience(tx, workspace, id).await?;
            ("contacts", contact.map(|v| json(&v)), audience)
        }
        "contact_note" => {
            let note = contacts::notes(tx, viewer, &[id]).await?.pop();
            let audience = match &note {
                Some(n) => contacts::audience(tx, workspace, n.contact).await?,
                None => Audience::default(),
            };
            ("contact_notes", note.map(|v| json(&v)), audience)
        }
        _ => return Err(InvalidTransition),
    };
    // Taking the archiving back has to find what was archived.
    let shelved = changes.iter().any(|c| c.field == "archived");
    let current = match current {
        None if shelved => projects::shelved(tx, viewer, kind, id).await?,
        other => other.transpose()?,
    }
    .ok_or(StaleRevision)?;
    let mut value = reverted(current.clone(), changes)?;
    let rev = current["rev"].clone();
    if created {
        if unjson::<Rev>(rev.clone())? != Rev::from(1) {
            return Err(StaleRevision);
        }
        // Somebody may have quoted a contact or a note, so these are archived, by the same rules as
        // any other save. The rest holds no text of its own: without a row, nothing about it is shown.
        if matches!(kind, "contact" | "contact_note") {
            let taken = serde_json::json!({"id":id,"expected":rev,"archived":true});
            if kind == "contact" {
                contacts::contact_save(tx, call, unjson(taken)?).await?;
            } else {
                contacts::note_save(tx, call, unjson(taken)?).await?;
            }
            return Ok(());
        }
        let bound: bool = sqlx::query_scalar(
            "SELECT $2='project' AND EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND config->>'project'=$3)",
        )
        .bind(workspace)
        .bind(kind)
        .bind(id.to_string())
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if bound {
            return Err(StaleRevision);
        }
        let around = Around::read(tx, workspace, vec![id], true).await?;
        // Anything that refers to the record keeps it: the foreign key says so.
        let done = sqlx::query(&format!(
            "DELETE FROM {table} WHERE workspace_id=$1 AND id=$2"
        ))
        .bind(workspace)
        .bind(id)
        .execute(&mut **tx)
        .await;
        if let Err(e) = done {
            return Err(match db(e) {
                InvalidInput => StaleRevision,
                other => other,
            });
        }
        if kind == "project" {
            index::forget(tx, workspace, kind, id).await?;
        }
        removed(tx, call, kind, id, Rev::from(2), audience, &current).await?;
        return around.stage(tx, call.auth, false).await;
    }
    let fields = value.as_object_mut().ok_or(Unavailable)?;
    fields.remove("rev");
    // Who made a record is no part of a save. The owner of a contact is.
    let made_by: &[&str] = match kind {
        "contact" => &["creator"],
        "contact_note" => &["author"],
        _ => &["owner"],
    };
    for field in made_by {
        fields.remove(*field);
    }
    // These two keep what a save leaves out, so a value that was not there before is cleared.
    if matches!(kind, "contact" | "contact_note") {
        for (field, _) in current.as_object().into_iter().flatten() {
            if field != "rev" && !made_by.contains(&field.as_str()) {
                fields.entry(field).or_insert(serde_json::Value::Null);
            }
        }
    }
    fields.insert("expected".into(), rev);
    // Without the flag a record is there. The save wants to hear it.
    if shelved && !fields.contains_key("archived") {
        fields.insert("archived".into(), false.into());
    }
    match kind {
        "project" => drop(
            projects::project_save(tx, call, unjson(value)?)
                .await?
                .done()?,
        ),
        "milestone" => drop(projects::milestone_save(tx, call, unjson(value)?).await?),
        "cycle" => drop(projects::cycle_save(tx, call, unjson(value)?).await?),
        "label" => drop(
            projects::label_save(tx, call, unjson(value)?)
                .await?
                .done()?,
        ),
        "contact" => drop(contacts::contact_save(tx, call, unjson(value)?).await?),
        "contact_note" => drop(contacts::note_save(tx, call, unjson(value)?).await?),
        _ => drop(projects::view_save(tx, call, unjson(value)?).await?),
    }
    Ok(())
}
