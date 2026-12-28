//! Who a project talks to: contacts and the timeline of what was said.
//!
//! The next step of a contact is an ordinary issue. It has the assignee, the due date and the
//! places every other issue has, so nothing here reminds anybody of anything.

use crate::access::{
    Cursor, Get, Viewer, accountable, cited, concealed, db, json, object, page_size, person,
    standing_sql, total, visible, wire,
};
use crate::backlinks::refresh;
use crate::projects::{guard, projects, quiet};
use crate::sync::{Audience, Frame, bump_epoch, diff};
use crate::{Call, Tx, contact_visible};
use sqlx::{Row, postgres::PgRow};
use std::collections::HashMap;
use zack_proto::{ErrorCode::*, *};

fn contact(row: &PgRow) -> Result<Contact, ErrorCode> {
    Ok(Contact {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        project: row.get("project_id"),
        name: row.get("name"),
        company: row.get("company"),
        email: row.get("email"),
        phone: row.get("phone"),
        stage: row.code("stage")?,
        owner: row.get("owner_id"),
        next: row.get("next_id"),
        scope: row.code("scope")?,
        creator: row.get("creator_id"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}
/// Whether the next step is an issue that this viewer cannot open. Alias `k`, with the binds of
/// `contact_visible`.
fn next_hidden() -> String {
    format!(
        "(k.next_id IS NOT NULL AND {}>0) AS next_hidden",
        standing_sql("'issue'", "k.next_id")
    )
}
/// The contact as somebody reads it. An issue can become private after a shared contact named it.
fn shown(row: &PgRow) -> Result<Contact, ErrorCode> {
    let mut contact = contact(row)?;
    if row.get("next_hidden") {
        contact.next = None;
    }
    Ok(contact)
}
fn note(row: &PgRow) -> Result<ContactNote, ErrorCode> {
    Ok(ContactNote {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        contact: row.get("contact_id"),
        kind: row.code("kind")?,
        at: row.get("at"),
        text: row.get("text"),
        attendees: row.get("attendees"),
        author: row.get("author_id"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}

pub(crate) async fn contacts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Contact>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT k.*,{} FROM contacts k WHERE k.workspace_id=$1 AND k.id=ANY($5) AND {} ORDER BY k.id",
        next_hidden(),
        contact_visible!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(shown)
    .collect()
}
/// Removed ones as well, for the history. Readers get them from nowhere else.
pub(crate) async fn notes(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<ContactNote>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT n.* FROM contact_notes n JOIN contacts k ON k.workspace_id=n.workspace_id AND k.id=n.contact_id
         WHERE n.workspace_id=$1 AND n.id=ANY($5) AND ",
        contact_visible!(),
        " ORDER BY n.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(note)
    .collect()
}
/// Whoever they belong to, for the frame of the running commit.
pub(crate) async fn stored(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Contact>, ErrorCode> {
    sqlx::query("SELECT * FROM contacts WHERE workspace_id=$1 AND id=ANY($2)")
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?
        .iter()
        .map(contact)
        .collect()
}
pub(crate) async fn stored_notes(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<ContactNote>, ErrorCode> {
    sqlx::query("SELECT * FROM contact_notes WHERE workspace_id=$1 AND id=ANY($2)")
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?
        .iter()
        .map(note)
        .collect()
}

/// Everybody, or the human behind whoever created a private contact.
async fn circle(tx: &mut Tx<'_>, workspace: Id, contact: &Contact) -> Result<Audience, ErrorCode> {
    Ok(match contact.scope {
        Scope::Workspace => Audience::workspace(),
        Scope::Private => {
            let owner = accountable(tx, workspace, contact.creator).await?;
            Audience::private(owner, owner)
        }
    })
}
pub(crate) async fn audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
) -> Result<Audience, ErrorCode> {
    match stored(tx, workspace, &[id]).await?.pop() {
        Some(contact) => circle(tx, workspace, &contact).await,
        None => Ok(Audience::default()),
    }
}
/// The search document and the links of a contact, which cover its whole timeline.
pub(crate) async fn indexed(tx: &mut Tx<'_>, call: Call<'_>, id: Id) -> Result<(), ErrorCode> {
    refresh(tx, call.auth.into(), EntityKind::Contact, id).await
}

pub async fn contact_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ContactListInput,
) -> Result<ContactListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let query = (input.project, input.id, input.stage, input.archived);
    let cursors = Cursor::new(call.auth, &("contact.list", query))?;
    // With one contact the cursor stands in its timeline, otherwise in the list.
    let (mut after, mut older) = (None::<(String, Id)>, None::<(Time, Id)>);
    if input.id.is_some() {
        older = cursors.read(input.cursor.as_deref())?;
    } else {
        after = cursors.read(input.cursor.as_deref())?;
    }
    // Naming a contact finds it either way. A plain list shows active ones.
    let archived = input.archived.or(input.id.is_none().then_some(false));
    let rows = sqlx::query(&format!(
        "WITH found AS (SELECT k.*,{},lower(k.name) AS place,count(*) OVER () AS total FROM contacts k WHERE k.workspace_id=$1 AND {}
           AND ($5::uuid IS NULL OR k.project_id=$5) AND ($6::uuid IS NULL OR k.id=$6) AND ($7::text IS NULL OR k.stage=$7)
           AND ($8::boolean IS NULL OR (k.archived_at IS NOT NULL)=$8))
         SELECT * FROM found WHERE $9::text IS NULL OR (place,id)>($9,$10::uuid) ORDER BY place,id LIMIT $11",
        next_hidden(),
        contact_visible!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(input.project)
    .bind(input.id)
    .bind(input.stage.as_ref().map(wire))
    .bind(archived)
    .bind(after.as_ref().map(|a| &a.0))
    .bind(after.as_ref().map(|a| a.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = total(&rows)?;
    let page = &rows[..rows.len().min(limit as usize)];
    let ids: Vec<Id> = page.iter().map(|r| r.get("id")).collect();
    let mut said = timeline(tx, &viewer, &ids, older, input.id.map(|_| limit)).await?;
    let mut cursor = match page.last() {
        Some(last) if rows.len() > page.len() => {
            Some(cursors.write(&(last.get::<String, _>("place"), last.get::<Id, _>("id")))?)
        }
        _ => None,
    };
    let mut items = Vec::with_capacity(page.len());
    for row in page {
        let contact = shown(row)?;
        let (mut notes, count) = said.remove(&contact.id).unwrap_or_default();
        if input.id.is_some() && notes.len() as i64 > limit {
            notes.truncate(limit as usize);
            cursor = notes
                .last()
                .map(|n| cursors.write(&(n.at, n.id)))
                .transpose()?;
        }
        items.push(ContactDetail {
            contact,
            notes: List {
                items: notes,
                cursor: None,
                total_count: count,
            },
        });
    }
    Ok(List {
        items,
        cursor,
        total_count,
    })
}

/// The last note of each contact, or a page of one timeline and one more. With how many there are.
async fn timeline(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    older: Option<(Time, Id)>,
    page: Option<i64>,
) -> Result<HashMap<Id, (Vec<ContactNote>, u32)>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT * FROM (SELECT c.*,row_number() OVER (PARTITION BY contact_id ORDER BY at DESC,id DESC) AS place
             FROM (SELECT n.*,count(*) OVER (PARTITION BY contact_id) AS total FROM contact_notes n
                 WHERE workspace_id=$1 AND contact_id=ANY($2) AND archived_at IS NULL) c
             WHERE $3::timestamptz IS NULL OR (at,id)<($3,$4::uuid)) t
         WHERE place<=$5 ORDER BY contact_id,place",
    )
    .bind(viewer.workspace)
    .bind(ids)
    .bind(older.map(|o| o.0))
    .bind(older.map(|o| o.1))
    .bind(page.map_or(1, |n| n + 1))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut said: HashMap<Id, (Vec<ContactNote>, u32)> = HashMap::new();
    for row in &rows {
        let note = note(row)?;
        let entry = said.entry(note.contact).or_default();
        entry.1 = total(std::slice::from_ref(row))?;
        entry.0.push(note);
    }
    Ok(said)
}

/// An empty field is no field.
fn filled(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

pub async fn contact_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ContactSaveInput,
) -> Result<ContactSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = viewer.workspace;
    let before = stored(tx, workspace, &[input.id]).await?.pop();
    let old = before.as_ref();
    // Somebody else's private contact looks missing, whatever revision was expected.
    if before.is_some() && !visible(tx, &viewer, "contact", input.id).await? {
        return Err(NotFound);
    }
    guard(input.expected, old.map(|c| c.rev))?;
    // What the save leaves out stays as it is.
    let project = input.project.or(old.map(|c| c.project));
    let project = project.ok_or(InvalidInput)?;
    let name = input.name.or(old.map(|c| c.name.clone()));
    let name = name.ok_or(InvalidInput)?;
    let stage = input.stage.or(old.map(|c| c.stage)).unwrap_or(Stage::Lead);
    let scope = input.scope.or(old.map(|c| c.scope));
    let scope = scope.unwrap_or(Scope::Workspace);
    let archived = input.archived.or(old.map(|c| c.archived));
    let owner = input.owner.unwrap_or(old.and_then(|c| c.owner));
    let kept = |field: fn(&Contact) -> &Option<String>| old.and_then(|c| field(c).clone());
    let company = input.company.unwrap_or_else(|| kept(|c| &c.company));
    let email = input.email.unwrap_or_else(|| kept(|c| &c.email));
    let phone = input.phone.unwrap_or_else(|| kept(|c| &c.phone));
    if let Some(old) = old {
        // An agent works on the contacts of its own human and on those nobody looks after. On all
        // others it can leave a note.
        if let (false, Some(owner)) = (viewer.human, old.owner)
            && accountable(tx, workspace, owner).await? != viewer.owner
        {
            return Err(Forbidden);
        }
        // Any person may edit a shared contact. Only whose it is takes it private or publishes it.
        if old.scope != scope {
            let owner = accountable(tx, workspace, old.creator).await?;
            if old.creator != viewer.actor && !viewer.reads_private_of(owner) {
                return Err(Forbidden);
            }
        }
    }
    // An agent that reads nothing private would lock itself out of what it wrote.
    let turned = old.is_none_or(|c| c.scope != scope);
    if turned && scope == Scope::Private && !viewer.delegated {
        return Err(Forbidden);
    }
    let moved = old.is_none_or(|c| c.project != project);
    let place = projects(tx, workspace, &[project]).await?.pop();
    // What is there stays editable. Nothing new comes into an archived project. One that only went
    // quiet comes back with it.
    if place.ok_or(NotFound)?.archived && moved && !quiet(tx, workspace, project).await? {
        return Err(InvalidInput);
    }
    if let Some(owner) = owner {
        let given = old.and_then(|c| c.owner) != Some(owner);
        if given {
            person(tx, workspace, owner)
                .await
                .map_err(|_| InvalidInput)?;
        }
        // Nobody looks after a contact that is hidden from them.
        if scope == Scope::Private && (given || turned) {
            let creator = old.map_or(viewer.actor, |c| c.creator);
            if accountable(tx, workspace, owner).await?
                != accountable(tx, workspace, creator).await?
            {
                return Err(InvalidTransition);
            }
        }
    }
    let held = old.and_then(|c| c.next);
    let hidden = match held {
        Some(next) => concealed(tx, &viewer, &object("issue", next)).await?,
        None => false,
    };
    // Whoever may not know the next step reads none, so their null does not clear it.
    let next = input.next.unwrap_or(held).or(held.filter(|_| hidden));
    if let Some(next) = next {
        let new = held != Some(next);
        if new && !visible(tx, &viewer, "issue", next).await? {
            return Err(InvalidInput);
        }
        let (place, private, live): (Option<Id>, bool, bool) = sqlx::query_as(
            "SELECT project_id,scope='private',archived_at IS NULL FROM issues WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(next)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(InvalidInput)?;
        // A step that was deleted since stands in nobody's way. Any other belongs to the project,
        // and what everybody sees cannot point at what only some may know.
        let elsewhere = (new || moved) && place != Some(project);
        let secret = (new || turned) && private && scope == Scope::Workspace;
        if live && (elsewhere || secret) {
            return Err(InvalidInput);
        }
    }
    let row = sqlx::query(
        "INSERT INTO contacts(workspace_id,id,project_id,creator_id,name,company,email,phone,stage,owner_id,next_id,scope,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,CASE WHEN $13 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,company=excluded.company,
           email=excluded.email,phone=excluded.phone,stage=excluded.stage,owner_id=excluded.owner_id,next_id=excluded.next_id,
           scope=excluded.scope,archived_at=CASE WHEN $13 THEN COALESCE(contacts.archived_at,now()) END,
           rev=contacts.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(project)
    .bind(viewer.actor)
    .bind(name.trim())
    .bind(filled(company))
    .bind(filled(email))
    .bind(filled(phone))
    .bind(wire(&stage))
    .bind(owner)
    .bind(next)
    .bind(wire(&scope))
    .bind(archived.unwrap_or(false))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let mut saved = contact(&row)?;
    let fate = before
        .as_ref()
        .is_some_and(|b| b.archived != saved.archived);
    if before.as_ref().is_some_and(|b| b.scope != saved.scope)
        || fate && cited(tx, workspace, "contact", saved.id).await?
    {
        bump_epoch(tx, workspace).await?;
    }
    // The stricter of both audiences keeps what was private out of the shared history.
    let strict = match &before {
        Some(b) if b.scope == Scope::Private => b,
        _ => &saved,
    };
    let audience = circle(tx, workspace, strict).await?;
    let subject = object("contact", saved.id);
    let old = before.as_ref().map(json).transpose()?;
    let changes = diff(&subject, old.as_ref(), Some(&json(&saved)?));
    let mut frame = Frame::default();
    frame.event("contact.save", vec![subject], changes, true, audience);
    frame.upsert("contact", saved.id, saved.rev);
    frame.stage(tx, call.auth).await?;
    indexed(tx, call, saved.id).await?;
    if hidden && saved.next == held {
        saved.next = None;
    }
    Ok(saved)
}

/// Whether this viewer wrote the note. People speak for their agents and agents for their human.
async fn wrote(tx: &mut Tx<'_>, viewer: &Viewer, note: &ContactNote) -> Result<bool, ErrorCode> {
    Ok(accountable(tx, viewer.workspace, note.author).await? == viewer.owner)
}
/// Whether this viewer took the note away.
async fn removed(tx: &mut Tx<'_>, viewer: &Viewer, note: &ContactNote) -> Result<bool, ErrorCode> {
    let by: Option<Id> = sqlx::query_scalar(
        "SELECT actor_id FROM audit_events WHERE workspace_id=$1 AND subjects @> ARRAY[$2]
           AND safe_changes @> '[{\"field\":\"archived\",\"after\":true}]' ORDER BY sync_seq DESC LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(object("contact_note", note.id).to_string())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    match by {
        Some(by) => Ok(accountable(tx, viewer.workspace, by).await? == viewer.owner),
        None => Ok(false),
    }
}
/// A note is taken away by whoever wrote it, or by the person who looks after the contact: its
/// owner, and without one whoever added it.
async fn may_remove(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    note: &ContactNote,
) -> Result<bool, ErrorCode> {
    if wrote(tx, viewer, note).await? {
        return Ok(true);
    }
    let on = stored(tx, viewer.workspace, &[note.contact]).await?.pop();
    let on = on.ok_or(NotFound)?;
    let keeper = accountable(tx, viewer.workspace, on.owner.unwrap_or(on.creator)).await?;
    Ok(viewer.human && keeper == viewer.owner)
}

pub async fn note_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: NoteSaveInput,
) -> Result<NoteSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = viewer.workspace;
    let held = !stored_notes(tx, workspace, &[input.id]).await?.is_empty();
    let before = notes(tx, &viewer, &[input.id]).await?.pop();
    if held && before.is_none() {
        return Err(NotFound);
    }
    let old = before.as_ref();
    // What the save leaves out stays as it is.
    let on = input.contact.or(old.map(|n| n.contact));
    let on = on.ok_or(InvalidInput)?;
    let on = contacts(tx, &viewer, &[on]).await?.pop().ok_or(NotFound)?;
    guard(input.expected, old.map(|n| n.rev))?;
    let text = input.text.or(old.map(|n| n.text.clone()));
    let text = text.ok_or(InvalidInput)?;
    let kind = input.kind.or(old.map(|n| n.kind));
    let kind = kind.unwrap_or(NoteKind::Note);
    let archived = input.archived.or(old.map(|n| n.archived));
    let attendees: Vec<String> = match input.attendees {
        None => old.map(|n| n.attendees.clone()).unwrap_or_default(),
        Some(all) => {
            let all = all.unwrap_or_default();
            all.iter().map(|a| a.trim().to_owned()).collect()
        }
    };
    if let Some(old) = old {
        // A note stays where it was written.
        if old.contact != on.id {
            return Err(InvalidInput);
        }
        let same = old.kind == kind
            && old.text == text
            && old.attendees == attendees
            && input.at.is_none_or(|at| at == old.at);
        // The name of the author stays on it, so nobody else changes what it says, and nobody else
        // brings back what the author took away. Whoever took a note away can bring it back.
        let allowed = if same && old.archived && archived != Some(true) {
            wrote(tx, &viewer, old).await? || removed(tx, &viewer, old).await?
        } else if same {
            may_remove(tx, &viewer, old).await?
        } else {
            wrote(tx, &viewer, old).await?
        };
        if !allowed {
            return Err(Forbidden);
        }
        // A removed note comes back as it was. Its history may be older than the audience of today.
        if old.archived && !same {
            return Err(InvalidTransition);
        }
    }
    let row = sqlx::query(
        "INSERT INTO contact_notes(workspace_id,id,contact_id,author_id,kind,at,text,attendees,archived_at)
         VALUES($1,$2,$3,$4,$5,COALESCE($6,now()),$7,$8,CASE WHEN $9 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET kind=excluded.kind,at=COALESCE($6,contact_notes.at),text=excluded.text,
           attendees=excluded.attendees,archived_at=CASE WHEN $9 THEN COALESCE(contact_notes.archived_at,now()) END,
           rev=contact_notes.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(on.id)
    .bind(viewer.actor)
    .bind(wire(&kind))
    .bind(input.at)
    .bind(&text)
    .bind(&attendees)
    .bind(archived.unwrap_or(false))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = note(&row)?;
    let subject = object("contact_note", saved.id);
    let old = before.as_ref().map(json).transpose()?;
    let changes = diff(&subject, old.as_ref(), Some(&json(&saved)?));
    let audience = circle(tx, workspace, &on).await?;
    if before
        .as_ref()
        .is_some_and(|b| b.archived != saved.archived)
        && cited(tx, workspace, "contact_note", saved.id).await?
    {
        bump_epoch(tx, workspace).await?;
    }
    let mut frame = Frame::default();
    frame.event(
        "note.save",
        vec![subject, object("contact", on.id)],
        changes,
        true,
        audience.clone(),
    );
    // Replicas drop a removed note, and nobody gets one that was gone before.
    if !saved.archived {
        frame.upsert("contact_note", saved.id, saved.rev);
    } else if before.is_some_and(|b| !b.archived) {
        frame.remove("contact_note", saved.id, saved.rev, audience);
    }
    frame.stage(tx, call.auth).await?;
    indexed(tx, call, on.id).await?;
    Ok(saved)
}
