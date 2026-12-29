//! What happened in the workspace, for those who may know, and taking it back.

use crate::access::{
    Cursor, Get, Viewer, cited, concealed, db, json, object, page_size, resolve, unjson,
};
use crate::backlinks::Around;
use crate::sync::{Audience, Frame, after, before, bump_epoch};
use crate::{Call, Output, Tx, index};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode::*, *};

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
        left: None,
    })
}

/// The entry as this viewer may read it. A quoted source has its own rights, and they may have
/// narrowed since, so evidence is checked again apart from the record that cites it.
async fn shown(tx: &mut Tx<'_>, viewer: &Viewer, row: &PgRow) -> Result<Event, ErrorCode> {
    let mut entry = event(row)?;
    let mut kept = Vec::with_capacity(entry.changes.len());
    let all = std::mem::take(&mut entry.changes);
    let unnamed = employer_hidden(tx, viewer, row, &all).await?;
    for change in all.clone() {
        let mut open = true;
        // The next step of a contact is an issue, and an issue has its own rights as well.
        if change.field == "next"
            && matches!(&change.subject, Ref::Object { kind, .. } if kind == "contact")
        {
            for next in [&change.before, &change.after].into_iter().flatten() {
                let next = object("issue", unjson(next.clone())?);
                open &= !concealed(tx, viewer, &next).await?;
            }
        }
        if let Ref::Object { kind, id } = &change.subject
            && matches!(&**kind, "time_entry" | "time_project")
        {
            open &= crate::time::readable_change(tx, viewer, *id, &all, &change.field).await?;
        }
        if let Ref::Object { kind, .. } = &change.subject
            && matches!(
                change.field.as_str(),
                "contact" | "about" | "contacts" | "companies" | "parent" | "rules"
            )
        {
            for value in [&change.before, &change.after].into_iter().flatten() {
                let row = serde_json::json!({(change.field.clone()):value});
                let links = crate::sync::customer_links(kind, &row);
                open &= !crate::access::standings(tx, viewer, &links)
                    .await?
                    .contains(&crate::access::Standing::Hidden);
            }
        }
        if change.field == "company" {
            open &= !unnamed;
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

/// Whether the text `company` of a contact came from a company that is hidden now. An entry can carry
/// the name without the link: the main company was renamed, or somebody typed over it. Then the links
/// of that time count, from the last entry that changed them.
async fn employer_hidden(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    row: &PgRow,
    changes: &[Change],
) -> Result<bool, ErrorCode> {
    let contact = changes.iter().find_map(|c| match &c.subject {
        Ref::Object { kind, id } if kind == "contact" && c.field == "company" => Some(*id),
        _ => None,
    });
    let Some(contact) = contact else {
        return Ok(false);
    };
    let mut lists: Vec<serde_json::Value> = changes
        .iter()
        .filter(|c| c.field == "companies")
        .flat_map(|c| [&c.before, &c.after])
        .flatten()
        .cloned()
        .collect();
    if !changes.iter().any(|c| c.field == "companies") {
        let of = |side: &str, next: &str, order: &str| {
            format!(
                "(SELECT COALESCE((SELECT c->'{side}' FROM jsonb_array_elements(e.safe_changes) c WHERE c->>'field'='companies' LIMIT 1),'[]')
                  FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects[1]=$2 AND (e.sync_seq,e.id){next}($3,$4)
                    AND e.safe_changes @> '[{{\"field\":\"companies\"}}]' ORDER BY e.sync_seq {order},e.id {order} LIMIT 1)"
            )
        };
        let then: Option<serde_json::Value> = sqlx::query_scalar(&format!(
            "SELECT COALESCE({},{},(SELECT to_jsonb(companies) FROM contacts WHERE workspace_id=$1 AND id=$5))",
            of("after", "<", "DESC"),
            of("before", ">", "ASC")
        ))
        .bind(viewer.workspace)
        .bind(object("contact", contact).to_string())
        .bind(row.get::<i64, _>("sync_seq"))
        .bind(row.get::<Id, _>("id"))
        .bind(contact)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        lists.extend(then);
    }
    let mut links = vec![];
    for list in lists {
        links.extend(crate::sync::customer_links(
            "contact",
            &serde_json::json!({ "companies": list }),
        ));
    }
    let found = crate::access::standings(tx, viewer, &links).await?;
    Ok(found.contains(&crate::access::Standing::Hidden))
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
    let withdrawn = if kind == "issue" {
        ",withdrawn=true"
    } else {
        ""
    };
    let around = Around::read(tx, call.auth.workspace, vec![id], true).await?;
    let rev: i64 = sqlx::query_scalar(&format!(
        "UPDATE {table} SET archived_at=now(),updated_at=now(),rev=rev+1{withdrawn} WHERE workspace_id=$1 AND id=$2 RETURNING rev"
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
    recall(tx, viewer.workspace, original.id).await?;
    sqlx::query("SELECT set_config('zack.undo',$1,true)")
        .bind(original.id.to_string())
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let mut left = vec![];
    if original.op == "crm.merge" {
        crate::crm::merge::undo(tx, call, &original).await?;
    } else {
        undo_one(tx, call, &viewer, &original, &mut left).await?;
    }
    let row = sqlx::query(
        "SELECT *,false AS open FROM audit_events WHERE workspace_id=$1 AND inverse_of=$2",
    )
    .bind(viewer.workspace)
    .bind(original.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let mut undone = shown(tx, &viewer, &row).await?;
    undone.left = (!left.is_empty()).then_some(left);
    Ok(undone)
}
/// Takes back the tasks and the news with these ids that came in the commit `seq`. One that somebody
/// touched, or that was sent out, stays as it is and is in the answer.
pub(crate) async fn take_back(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    ids: &[Id],
    seq: Seq,
) -> Result<Vec<Ref>, ErrorCode> {
    let subjects: Vec<String> = ids
        .iter()
        .flat_map(|id| ["issue", "request"].map(|kind| object(kind, *id).to_string()))
        .collect();
    let made: Vec<(Id, String)> = sqlx::query_as(
        "SELECT id,subjects[1] FROM audit_events WHERE workspace_id=$1 AND subjects[1]=ANY($2) AND sync_seq=$3
           AND op IN ('issue.create','request.ask') ORDER BY created_at,id",
    )
    .bind(viewer.workspace)
    .bind(subjects)
    .bind(seq.get())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut left = vec![];
    for (event, subject) in made {
        let subject: Ref = subject.parse()?;
        sqlx::query("SAVEPOINT made")
            .execute(&mut **tx)
            .await
            .map_err(db)?;
        match take_one(tx, call, viewer, event, &subject).await {
            Ok(true) => {}
            Ok(false) | Err(Forbidden | InvalidTransition | StaleRevision) => {
                sqlx::query("ROLLBACK TO SAVEPOINT made")
                    .execute(&mut **tx)
                    .await
                    .map_err(db)?;
                left.push(subject);
            }
            Err(e) => return Err(e),
        }
    }
    // Whatever comes next takes back none of these.
    sqlx::query("SELECT set_config('zack.undo','',true)")
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(left)
}
async fn take_one(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    event: Id,
    subject: &Ref,
) -> Result<bool, ErrorCode> {
    let Ref::Object { kind, id } = subject else {
        return Err(Unavailable);
    };
    recall(tx, viewer.workspace, event).await?;
    sqlx::query("SELECT set_config('zack.undo',$1,true)")
        .bind(event.to_string())
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    if kind == "request" {
        return crate::requests::untell(tx, viewer.workspace, *id).await;
    }
    let gone: bool = sqlx::query_scalar(
        "SELECT archived_at IS NOT NULL FROM issues WHERE workspace_id=$1 AND id=$2",
    )
    .bind(viewer.workspace)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if !gone {
        crate::issues::withdraw(tx, call, viewer, *id).await?;
    }
    Ok(true)
}

async fn undo_one(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    original: &Event,
    left: &mut Vec<Ref>,
) -> Result<(), ErrorCode> {
    let (kind, id, changes) = match original.changes.first() {
        Some(Change {
            subject: Ref::Object { kind, id },
            ..
        }) => (kind.as_str(), *id, &original.changes[..]),
        // An import says how much it wrote, and nothing about every single entry.
        None if original.op == "time.save" => ("time_entry", original.id, &[][..]),
        // A save that changed nothing has nothing to take back.
        _ => return Err(InvalidTransition),
    };
    if changes.iter().any(|c| c.subject != object(kind, id)) {
        return Err(InvalidTransition);
    }
    let created = |field: &str| {
        changes
            .iter()
            .any(|c| c.field == field && c.before.is_none())
    };
    match kind {
        "issue" if created("title") => {
            crate::issues::withdraw(tx, call, viewer, id).await?;
        }
        "issue" => crate::issues::restore(tx, call, viewer, id, changes).await?,
        "issue_relation" => {
            let Some(Ref::Object { id: source, .. }) = original.subjects.first() else {
                return Err(Unavailable);
            };
            crate::issues::unrelate(tx, call, viewer, *source, &changes[0]).await?;
        }
        "comment" => {
            let comment = crate::issues::comments(tx, viewer, &[id])
                .await?
                .pop()
                .ok_or(StaleRevision)?;
            if !viewer.human && comment.author != viewer.actor {
                return Err(Forbidden);
            }
            if comment.rev != Rev::from(1) {
                return Err(StaleRevision);
            }
            let audience = crate::issues::lock(tx, viewer, comment.issue)
                .await?
                .audience();
            archive(tx, call, kind, id, audience, &json(&comment)?).await?;
            // The cards that go with it are events of their own. Only one takes back the original.
            sqlx::query("SELECT set_config('zack.undo','',true)")
                .execute(&mut **tx)
                .await
                .map_err(db)?;
            crate::requests::unmention(tx, call, id).await?;
        }
        "page" => undo_page(tx, call, viewer, id, changes, created("version")).await?,
        "deal" => *left = crate::crm::deals::undo(tx, call, viewer, id, original).await?,
        "contact_note" | "contact" | "company" | "crm_view" | "crm_field" | "crm_pipeline"
        | "crm_settings" => {
            undo_customer(tx, call, viewer, kind, id, changes).await?;
        }
        "time_entry" => crate::time::undo(tx, call, viewer, original).await?,
        "time_project" => undo_worth(tx, call, viewer, id, changes).await?,
        _ => undo_save(tx, call, viewer, kind, id, changes, created("name")).await?,
    }
    Ok(())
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
        archived: None,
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

/// Replay only the changed fields through the normal permission and transition checks.
/// A creation is archived, because other records and quotes may already refer to it.
async fn undo_customer(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
    changes: &[Change],
) -> Result<(), ErrorCode> {
    use crate::{contacts, crm, sync};
    let row = sync::rows(tx, viewer, kind, &[id])
        .await?
        .pop()
        .ok_or(StaleRevision)?;
    let now = crm::hand::forgiving(json(&row.data)?, changes);
    let old = reverted(now.clone(), changes)?;
    let key = if kind == "contact_note" {
        "text"
    } else {
        "name"
    };
    let created = changes.iter().any(|c| c.field == key && c.before.is_none());
    let mut save = if created {
        if row.rev != Rev::from(1) {
            return Err(StaleRevision);
        }
        serde_json::json!({"id":id,"expected":row.rev,"archived":true})
    } else {
        crm::hand::put_back(&now, &old, changes)
    };
    match kind {
        "contact" => {
            contacts::contact_save(tx, call, unjson(save)?).await?;
        }
        "contact_note" => {
            contacts::note_save(tx, call, unjson(save)?).await?;
        }
        "company" => {
            crm::companies::company_save(tx, call, unjson(save)?).await?;
        }
        _ => {
            let part = kind.strip_prefix("crm_").ok_or(InvalidTransition)?;
            if part == "settings" {
                // An address that was replaced, perhaps because it got around, does not come back.
                if changes.iter().any(|c| c.field == "mail") {
                    return Err(InvalidTransition);
                }
                save.as_object_mut().ok_or(Unavailable)?.remove("id");
            }
            if part == "field" && save.get("required").is_some_and(serde_json::Value::is_null) {
                save["required"] = false.into();
            }
            if part == "pipeline" && save.get("goals").is_some_and(serde_json::Value::is_null) {
                save["goals"] = serde_json::json!([]);
            }
            crm::setup::crm_save(tx, call, unjson(serde_json::json!({(part):save}))?).await?;
        }
    }
    Ok(())
}

/// Projects, milestones, cycles, labels and views share a full save under a revision.
async fn undo_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
    changes: &[Change],
    created: bool,
) -> Result<(), ErrorCode> {
    use crate::projects;
    let workspace = viewer.workspace;
    let (table, current, audience) = match kind {
        "project" => (
            "projects",
            projects::projects(tx, workspace, &[id])
                .await?
                .pop()
                .map(|v| json(&v)),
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
            let view = projects::views(tx, viewer, &[id]).await?.pop();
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
        _ => return Err(InvalidTransition),
    };
    // Taking the closing back has to find what was closed.
    let closed = changes.iter().any(|c| c.field == "archived");
    let current = match (current, kind) {
        (None, "milestone") if closed => projects::named_milestone(tx, workspace, id, true)
            .await?
            .map(|m| json(&m)),
        (None, "cycle") if closed => projects::named_cycle(tx, workspace, id, true)
            .await?
            .map(|c| json(&c)),
        (other, _) => other,
    };
    let current = current.ok_or(StaleRevision)??;
    let mut value = reverted(current.clone(), changes)?;
    let rev = current["rev"].clone();
    if created {
        if unjson::<Rev>(rev.clone())? != Rev::from(1) {
            return Err(StaleRevision);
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
    // Who made a record is no part of a save.
    fields.remove("owner");
    fields.insert("expected".into(), rev);
    // A save keeps the color it does not name, and without the flag a record is there.
    if kind == "project" {
        fields.entry("color").or_insert(serde_json::Value::Null);
    }
    if kind == "saved_view" {
        for field in ["icon", "display"] {
            fields.entry(field).or_insert(serde_json::Value::Null);
        }
        fields.entry("archived").or_insert(false.into());
    }
    if closed && matches!(kind, "milestone" | "cycle") {
        fields.entry("archived").or_insert(false.into());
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
        _ => drop(projects::view_save(tx, call, unjson(value)?).await?),
    }
    Ok(())
}

async fn undo_worth(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
    changes: &[Change],
) -> Result<(), ErrorCode> {
    let now = crate::time::worths(tx, viewer.workspace, &[id]).await?;
    let now = json(now.first().ok_or(StaleRevision)?)?;
    reverted(now.clone(), changes)?;
    let mut project = serde_json::json!({"id":id,"expected":now["rev"]});
    for change in changes {
        project[&change.field] = change.before.clone().unwrap_or_default();
    }
    let input = unjson(serde_json::json!({ "project": project }))?;
    crate::time::time_save(tx, call, input).await.map(drop)
}
