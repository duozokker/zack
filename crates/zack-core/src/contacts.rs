//! Who a project talks to: contacts and the timeline of what was said.
//!
//! A follow-up can stay on the contact or point to an issue with its own assignee and due date.

use crate::access::{
    Cursor, Get, Viewer, accountable, cited, concealed, db, json, now, object, page_size, refuse,
    rows_by_id, standing_sql, total, visible, wire, wrong,
};
use crate::backlinks::refresh;
use crate::crm::deals::keeper;
use crate::crm::hand::{self, line, list};
use crate::crm::links::{self, Whose, circle};
use crate::crm::query::{Query, Setup};
use crate::crm::{companies, notes, setup};
use crate::projects::{guard, projects};
use crate::sync::{Audience, Frame, bump_epoch, diff};
use crate::{Call, Tx, contact_visible, note_visible};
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
        role: row.get("role"),
        website: row.get("website"),
        next_step: row.get("next_step"),
        next_on: row.get("next_on"),
        stage: row.code("stage")?,
        owner: row.get("owner_id"),
        next: row.get("next_id"),
        scope: row.code("scope")?,
        creator: row.get("creator_id"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
        emails: some(row.get("emails")),
        mobile: row.get("mobile"),
        companies: some(row.get("companies")),
        labels: some(row.get("labels")),
        linkedin: row.get("linkedin"),
        address: row.get("address"),
        zip: row.get("zip"),
        city: row.get("city"),
        country: row.get("country"),
        lifecycle: maybe(row, "lifecycle")?,
        lead: maybe(row, "lead")?,
        no_mail: row.get::<bool, _>("no_mail").then_some(true),
        fields: values(row)?,
        source: row.get("source"),
        last: row.get("last_at"),
        contacted: row.get("contacted_at"),
        created: Some(row.get("created_at")),
    })
}
/// An empty list is left out.
pub(crate) fn some<T>(list: Vec<T>) -> Option<Vec<T>> {
    (!list.is_empty()).then_some(list)
}
/// A word of the wire in a column that can be empty.
pub(crate) fn maybe<T: serde::de::DeserializeOwned>(
    row: &PgRow,
    name: &str,
) -> Result<Option<T>, ErrorCode> {
    let word: Option<String> = row.get(name);
    word.map(|w| serde_json::from_value(w.into()).map_err(|_| Unavailable))
        .transpose()
}
/// The own fields of a contact, a company or a deal.
pub(crate) fn values(row: &PgRow) -> Result<Option<FieldValues>, ErrorCode> {
    let all: serde_json::Value = row.get("fields");
    let all: FieldValues = serde_json::from_value(all).map_err(|_| Unavailable)?;
    Ok((!all.is_empty()).then_some(all))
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
pub(crate) fn note(row: &PgRow) -> Result<ContactNote, ErrorCode> {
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
        about: Some(About {
            contacts: some(row.get("contacts")),
            companies: some(row.get("companies")),
            deals: some(row.get("deals")),
        }),
        title: row.get("title"),
        outcome: row.get("outcome"),
        direction: maybe(row, "direction")?,
        minutes: row.get::<Option<i32>, _>("minutes").map(|m| m as u32),
        from: row.get("sender"),
        to: some(row.get("receivers")),
        pinned: row.get::<bool, _>("pinned").then_some(true),
        source: row.get("source"),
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
        "SELECT n.* FROM contact_notes n WHERE n.workspace_id=$1 AND n.id=ANY($5) AND ",
        note_visible!(),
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
    let sql = "SELECT * FROM contacts WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(contact).collect()
}
pub(crate) async fn stored_notes(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<ContactNote>, ErrorCode> {
    let sql = "SELECT * FROM contact_notes WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(note).collect()
}

pub(crate) async fn audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
) -> Result<Audience, ErrorCode> {
    match stored(tx, workspace, &[id]).await?.pop() {
        Some(c) => circle(tx, workspace, c.scope, c.creator).await,
        None => Ok(Audience::default()),
    }
}
/// Whoever sees everything the note is about.
pub(crate) async fn note_audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    note: &ContactNote,
) -> Result<Audience, ErrorCode> {
    let about = note.about.clone().unwrap_or_default();
    links::audience(tx, workspace, &about).await
}
/// The search document and links of the contact itself.
pub(crate) async fn indexed(tx: &mut Tx<'_>, call: Call<'_>, id: Id) -> Result<(), ErrorCode> {
    refresh(tx, call.auth.into(), EntityKind::Contact, id).await
}

/// `crm` is whether the caller knows contacts without a project and all kinds of notes.
pub async fn contact_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ContactListInput,
    crm: bool,
) -> Result<ContactListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let asked = (input.project, input.id, input.stage, input.archived);
    let more = (&input.text, input.company, input.owner, input.quiet_days);
    let view = (&input.rules, &input.sort);
    let cursors = Cursor::new(call.auth, &("contact.list", asked, more, view))?;
    // With one contact the cursor stands in its timeline, otherwise in the list.
    let (mut after, mut older) = (None, None::<(Time, Id)>);
    if input.id.is_some() {
        older = cursors.read(input.cursor.as_deref())?;
    } else {
        after = cursors.read(input.cursor.as_deref())?;
    }
    let setup = Setup::load(tx, &viewer).await?;
    let (rules, sort) = (input.rules.as_ref(), input.sort.as_deref());
    let text = input.text.as_deref();
    let mut q = Query::new(CrmKind::Contact, rules, sort, text, &viewer, &setup)?;
    if let Some(id) = input.id {
        let id = q.bind(id);
        q.and(format!("k.id={id}"));
    }
    if let Some(project) = input.project {
        let project = q.bind(project);
        q.and(format!("k.project_id={project}"));
    }
    if let Some(stage) = &input.stage {
        let stage = q.bind(wire(stage));
        q.and(format!("k.stage={stage}"));
    }
    if let Some(company) = input.company {
        let company = q.bind(company);
        q.and(format!(
            "k.companies<>'{{}}' AND k.companies @> ARRAY[{company}::uuid]"
        ));
    }
    if let Some(owner) = input.owner {
        let owner = q.bind(keeper(tx, viewer.workspace, owner).await?);
        q.and(format!("k.owner_id={owner}"));
    }
    if let Some(days) = input.quiet_days {
        q.quiet(days);
    }
    if !crm {
        q.and("k.project_id IS NOT NULL");
    }
    // Naming a contact finds it either way. A plain list shows active ones, in active projects unless one is named.
    if let Some(archived) = input.archived.or(input.id.is_none().then_some(false)) {
        let closed = match input.project {
            Some(_) => "false",
            None => {
                "EXISTS(SELECT FROM projects o WHERE o.workspace_id=$1 AND o.id=k.project_id AND o.archived_at IS NOT NULL)"
            }
        };
        let not = if archived { "" } else { "NOT " };
        q.and(format!("{not}(k.archived_at IS NOT NULL OR {closed})"));
    }
    let columns = format!("k.*,{}", next_hidden());
    let page = q.page(tx, &columns, limit, after).await?;
    let ids: Vec<Id> = page.ids().collect();
    let mut said = timeline(tx, &viewer, &ids, older, input.id.map(|_| limit), crm).await?;
    let mut tasks = links::next_tasks(tx, &viewer, "contact", &ids).await?;
    let mut cursor = page.next.map(|next| cursors.write(&next)).transpose()?;
    let mut items = Vec::with_capacity(page.rows.len());
    for row in &page.rows {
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
            next_task: tasks.remove(&contact.id),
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
        total_count: page.total,
    })
}

/// The last note of each contact, or a page of one timeline and one more. With how many there are.
async fn timeline(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    older: Option<(Time, Id)>,
    page: Option<i64>,
    crm: bool,
) -> Result<HashMap<Id, (Vec<ContactNote>, u32)>, ErrorCode> {
    let rows = sqlx::query(concat!(
        "SELECT o.id AS about,t.* FROM unnest($5::uuid[]) o(id) CROSS JOIN LATERAL (
             SELECT * FROM (SELECT n.*,count(*) OVER () AS total FROM contact_notes n
                 WHERE n.workspace_id=$1 AND n.contacts @> ARRAY[o.id] AND n.archived_at IS NULL
                   AND ($9 OR n.kind IN ('note','meeting')) AND ",
        note_visible!(),
        ") c WHERE $6::timestamptz IS NULL OR (at,id)<($6,$7::uuid) ORDER BY at DESC,id DESC LIMIT $8) t
         ORDER BY o.id,t.at DESC,t.id DESC"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .bind(older.map(|o| o.0))
    .bind(older.map(|o| o.1))
    .bind(page.map_or(1, |n| n + 1))
    .bind(crm)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut said: HashMap<Id, (Vec<ContactNote>, u32)> = HashMap::new();
    for row in &rows {
        let entry = said.entry(row.get("about")).or_default();
        entry.1 = total(std::slice::from_ref(row))?;
        entry.0.push(note(row)?);
    }
    Ok(said)
}

/// An empty field is no field.
fn filled(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}
/// What a save leaves of a line of text: a field that is not named stays.
fn text(held: &mut Option<String>, input: Option<Option<String>>) {
    if let Some(new) = input {
        *held = filled(new);
    }
}
/// A contact that nobody has said anything about yet.
fn blank(id: Id, creator: Id) -> Contact {
    Contact {
        id,
        rev: Rev::ZERO,
        project: None,
        name: String::new(),
        company: None,
        email: None,
        phone: None,
        role: None,
        website: None,
        next_step: None,
        next_on: None,
        stage: Stage::Lead,
        owner: None,
        next: None,
        scope: Scope::Workspace,
        creator,
        archived: false,
        emails: None,
        mobile: None,
        companies: None,
        labels: None,
        linkedin: None,
        address: None,
        zip: None,
        city: None,
        country: None,
        lifecycle: None,
        lead: None,
        no_mail: None,
        fields: None,
        source: None,
        last: None,
        contacted: None,
        created: None,
    }
}
fn whose(contact: &Contact) -> Whose {
    Whose {
        scope: contact.scope,
        creator: contact.creator,
        owner: contact.owner,
    }
}
/// Every address of a contact as it is compared.
fn addresses(contact: &Contact) -> Vec<String> {
    let others = contact.emails.iter().flatten();
    let all = contact.email.iter().chain(others);
    all.map(|a| a.to_lowercase()).collect()
}
/// Another contact with one of these addresses, a shared one first. One that is hidden from the
/// viewer is not found, so nobody learns of it.
pub(crate) async fn with_address(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    addresses: &[String],
    except: Id,
) -> Result<Option<(Id, String)>, ErrorCode> {
    if addresses.is_empty() {
        return Ok(None);
    }
    sqlx::query_as(concat!(
        "SELECT k.id,k.name FROM contacts k WHERE k.workspace_id=$1 AND k.archived_at IS NULL AND k.id<>$6
           AND (k.email IS NOT NULL AND lower(k.email)=ANY($5) OR k.emails<>'{}' AND k.emails && $5) AND ",
        contact_visible!(),
        " ORDER BY k.scope='private',k.created_at,k.id LIMIT 1"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(addresses)
    .bind(except)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}

/// The company of a contact: the one that was named, or the one that the mail address speaks of.
/// Answers which fields follow from others, so that they are nobody's word.
async fn employ(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    old: Option<&Contact>,
    c: &mut Contact,
    typed: Option<Option<String>>,
    chosen: bool,
) -> Result<&'static [&'static str], ErrorCode> {
    let undoing = hand::undoing(tx).await?;
    let mut derived: &[&str] = &["company"];
    let had = old.is_some_and(|o| o.companies.is_some());
    let named = typed.is_some();
    if c.companies.is_none() {
        // What was the name of a company goes with the link to it.
        if had && !named {
            c.company = None;
        }
        text(&mut c.company, typed.clone());
        let new = old.and_then(|o| o.email.as_ref()) != c.email.as_ref();
        let address = c.email.as_deref().filter(|_| new);
        let Some(address) = address.filter(|_| !chosen && !undoing && !c.archived) else {
            return Ok(if had && !named { derived } else { &[] });
        };
        let hint = (address, c.company.as_deref());
        let Some(company) = companies::by_mail(tx, call, viewer, hint, c.scope).await? else {
            return Ok(if had && !named { derived } else { &[] });
        };
        c.companies = Some(vec![company.id]);
        derived = &["company", "companies"];
    }
    let main = c.companies.iter().flatten().next().ok_or(Unavailable)?;
    let main = companies::stored(tx, viewer.workspace, &[*main]).await?;
    // A company that is not there is refused with the other links.
    let Some(main) = main.first() else {
        return Ok(derived);
    };
    // A program that knows no companies cannot say who somebody works for by a name alone.
    if let Some(typed) = typed.filter(|_| had && !chosen && !undoing) {
        let typed = filled(typed).unwrap_or_default();
        if same::core(&typed) != same::core(&main.name) {
            return Err(refuse(
                wrong("company"),
                "This is the name of the main company.".into(),
                "Send companies with the id of another one first, or an empty list.",
            ));
        }
    }
    c.company = Some(main.name.chars().take(160).collect());
    Ok(derived)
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
    if old.is_some() && !visible(tx, &viewer, "contact", input.id).await? {
        return Err(NotFound);
    }
    guard(input.expected, old.map(|c| c.rev))?;
    // What the save leaves out stays as it is.
    let start = blank(input.id, viewer.actor);
    let mut c = old.unwrap_or(&start).clone();
    c.project = input.project.unwrap_or(c.project);
    text(&mut c.email, input.email);
    text(&mut c.phone, input.phone);
    text(&mut c.role, input.role);
    text(&mut c.website, input.website);
    text(&mut c.next_step, input.next_step);
    c.next_on = input
        .next_on
        .unwrap_or(c.next_on.filter(|_| c.next_step.is_some()));
    c.stage = input.stage.unwrap_or(c.stage);
    if let Some(owner) = input.owner {
        // What an agent looks after belongs to its person.
        c.owner = match owner {
            Some(owner) => Some(keeper(tx, workspace, owner).await?),
            None => None,
        };
    }
    c.scope = input.scope.unwrap_or(c.scope);
    c.archived = input.archived.unwrap_or(c.archived);
    if let Some(all) = input.emails {
        let all = all.into_iter().filter_map(Short::filled);
        list(&mut c.emails, Some(all.map(|a| a.to_lowercase()).collect()));
    }
    // The main one is not a further one as well.
    if let Some(all) = c.emails.take() {
        let main = c.email.as_ref().map(|m| m.to_lowercase());
        c.emails = some(
            all.into_iter()
                .filter(|a| Some(a) != main.as_ref())
                .collect(),
        );
    }
    line(&mut c.mobile, input.mobile);
    line(&mut c.linkedin, input.linkedin);
    line(&mut c.address, input.address);
    line(&mut c.zip, input.zip);
    line(&mut c.city, input.city);
    line(&mut c.country, input.country);
    c.lifecycle = input.lifecycle.unwrap_or(c.lifecycle);
    c.lead = input.lead.unwrap_or(c.lead);
    c.no_mail = input.no_mail.map_or(c.no_mail, |no| no.then_some(true));
    let chosen = input.companies.is_some();
    list(&mut c.companies, input.companies);
    list(&mut c.labels, input.labels);
    let new = old.is_none() && viewer.human;
    let (patch, of) = (input.fields.as_ref(), CrmKind::Contact);
    let fields = setup::own_fields(tx, workspace, of, patch, c.fields.as_ref(), new).await?;
    c.fields = (!fields.is_empty()).then_some(fields);
    let named = input.name.is_some();
    if let Some(name) = input.name {
        c.name = name.trim().to_owned();
    }
    if c.name.is_empty() {
        // With an address alone, the part before the @ has to do.
        let before = c.email.as_deref().and_then(|e| e.split('@').next());
        let name = before.map(str::trim).filter(|n| !n.is_empty());
        c.name = name
            .ok_or_else(|| wrong("name"))?
            .chars()
            .take(180)
            .collect();
    }

    let turned = links::settle(tx, &viewer, old.map(whose), whose(&c)).await?;
    let back = old.is_some_and(|o| o.archived && !c.archived);
    if turned && old.is_some() && c.scope == Scope::Private {
        links::unnamed(tx, workspace, "contact", c.id).await?;
    }
    links::labelled(
        tx,
        workspace,
        old.and_then(|o| o.labels.as_ref()),
        &c.labels,
    )
    .await?;
    let known = old.map(addresses).unwrap_or_default();
    let mut new = addresses(&c);
    new.retain(|a| turned || back || !known.contains(a));
    if !c.archived
        && let Some((id, name)) = with_address(tx, &viewer, &new, c.id).await?
    {
        return Err(refuse(
            InvalidTransition,
            format!(
                "{name} with this address is there already: {}.",
                object("contact", id)
            ),
            "Change that contact instead.",
        ));
    }
    let mut derived = employ(tx, call, &viewer, old, &mut c, input.company, chosen)
        .await?
        .to_vec();
    if old.is_none() && !named {
        derived.push("name");
    }
    let works = c.companies.clone();
    if works.is_some()
        && (turned || back || old.and_then(|o| o.companies.as_ref()) != works.as_ref())
    {
        let about = About {
            companies: works,
            ..About::default()
        };
        links::fits(tx, &viewer, Some(c.scope), &about, "companies").await?;
    }
    let moved = old.is_none_or(|o| o.project != c.project);
    // Historical contacts can be filed under a closed product without reopening it.
    if let Some(project) = c.project {
        projects(tx, workspace, &[project])
            .await?
            .pop()
            .ok_or(NotFound)?;
    }
    let held = old.and_then(|c| c.next);
    let hidden = match held {
        Some(next) => concealed(tx, &viewer, &object("issue", next)).await?,
        None => false,
    };
    // Whoever may not know the next step reads none, so their null does not clear it. What they
    // write instead of it does, and so does a project where it cannot be: a refusal would tell of it.
    c.next = input.next.unwrap_or(held).or(held.filter(|_| hidden));
    if hidden && c.next == held && c.next_step.is_some() {
        c.next = None;
        derived.push("next");
    }
    if c.next_step.is_some() && c.next.is_some() || c.next_step.is_none() && c.next_on.is_some() {
        return Err(InvalidInput);
    }
    if let Some(next) = c.next {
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
        let elsewhere = (new || moved) && c.project.is_some() && place != c.project;
        let secret = (new || turned) && private && c.scope == Scope::Workspace;
        if live && (elsewhere || secret) {
            if !hidden || new {
                return Err(InvalidInput);
            }
            c.next = None;
            derived.push("next");
        }
    }
    let told = input.told == Some(true);
    let first = json(old.unwrap_or(&start))?;
    let who = ("contact", c.id);
    let by_hand = hand::by_hand(tx, &viewer, who, (&first, &c), told, &derived).await?;
    let row = sqlx::query(
        "INSERT INTO contacts(workspace_id,id,project_id,creator_id,name,company,email,phone,stage,owner_id,next_id,scope,archived_at,role,website,next_step,next_on,
           emails,mobile,companies,labels,linkedin,address,zip,city,country,lifecycle,lead,no_mail,fields,by_hand)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,CASE WHEN $13 THEN now() END,$14,$15,$16,$17,
           $18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,company=excluded.company,
           email=excluded.email,phone=excluded.phone,stage=excluded.stage,owner_id=excluded.owner_id,next_id=excluded.next_id,
           role=excluded.role,website=excluded.website,next_step=excluded.next_step,next_on=excluded.next_on,
           emails=excluded.emails,mobile=excluded.mobile,companies=excluded.companies,labels=excluded.labels,linkedin=excluded.linkedin,
           address=excluded.address,zip=excluded.zip,city=excluded.city,country=excluded.country,lifecycle=excluded.lifecycle,
           lead=excluded.lead,no_mail=excluded.no_mail,fields=excluded.fields,by_hand=excluded.by_hand,
           scope=excluded.scope,archived_at=CASE WHEN $13 THEN COALESCE(contacts.archived_at,now()) END,
           rev=contacts.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(c.id)
    .bind(c.project)
    .bind(c.creator)
    .bind(&c.name)
    .bind(&c.company)
    .bind(&c.email)
    .bind(&c.phone)
    .bind(wire(&c.stage))
    .bind(c.owner)
    .bind(c.next)
    .bind(wire(&c.scope))
    .bind(c.archived)
    .bind(&c.role)
    .bind(&c.website)
    .bind(&c.next_step)
    .bind(c.next_on)
    .bind(c.emails.unwrap_or_default())
    .bind(&c.mobile)
    .bind(c.companies.unwrap_or_default())
    .bind(c.labels.unwrap_or_default())
    .bind(&c.linkedin)
    .bind(&c.address)
    .bind(&c.zip)
    .bind(&c.city)
    .bind(&c.country)
    .bind(c.lifecycle.as_ref().map(wire))
    .bind(c.lead.as_ref().map(wire))
    .bind(c.no_mail.unwrap_or(false))
    .bind(json(&c.fields.unwrap_or_default())?)
    .bind(by_hand)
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
    let audience = circle(tx, workspace, strict.scope, strict.creator).await?;
    let subject = object("contact", saved.id);
    let old = before.as_ref().map(json).transpose()?;
    let changes = diff(&subject, old.as_ref(), Some(&json(&saved)?));
    let mut frame = Frame::default();
    frame.event(
        "contact.save",
        vec![subject],
        changes,
        true,
        audience.clone(),
    );
    frame.upsert("contact", saved.id, saved.rev);
    if before.as_ref().is_some_and(|b| b.scope != saved.scope) {
        notes::turned(tx, workspace, &mut frame, "contact", saved.id).await?;
        if saved.scope == Scope::Private {
            links::loosen(tx, workspace, &mut frame, "contact", saved.id, &audience).await?;
        }
    }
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
/// A note is taken away by whoever wrote it, or by the person who looks after what it is about: the
/// owner, and without one whoever added it.
async fn may_remove(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    note: &ContactNote,
) -> Result<bool, ErrorCode> {
    let about = note.about.clone().unwrap_or_default();
    Ok(wrote(tx, viewer, note).await? || notes::looks_after(tx, viewer, &about).await?)
}
/// What a note is about after a save, each list with its own word: what is left out stays, and in a
/// new note it follows from its contacts.
async fn about(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: Option<&ContactNote>,
    contact: Option<Id>,
    input: Option<About>,
) -> Result<About, ErrorCode> {
    let given = input.unwrap_or_default();
    let mut about = old.and_then(|n| n.about.clone()).unwrap_or_default();
    let mut chosen = given.contacts.clone();
    if let Some(contact) = contact.filter(|_| old.is_none()) {
        let all = chosen.get_or_insert_default();
        if !all.contains(&contact) {
            all.insert(0, contact);
        }
    }
    list(&mut about.contacts, chosen);
    if old.is_none() {
        about.companies = given.companies;
        about.deals = given.deals;
        notes::belongs(tx, viewer, &mut about).await?;
        about.companies = about.companies.filter(|all| !all.is_empty());
        about.deals = about.deals.filter(|all| !all.is_empty());
    } else {
        list(&mut about.companies, given.companies);
        list(&mut about.deals, given.deals);
    }
    // A program that knows only contacts cannot move a note.
    if about.is_empty() || contact.is_some_and(|c| !about.contacts().contains(&c)) {
        return Err(wrong("about"));
    }
    Ok(about)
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
    let old = before.as_ref();
    let on = input.contact;
    let hidden = held && old.is_none();
    if hidden || on.is_some() && !visible(tx, &viewer, "contact", on.unwrap_or_default()).await? {
        return Err(NotFound);
    }
    guard(input.expected, old.map(|n| n.rev))?;
    let about = about(tx, &viewer, old, on, input.about).await?;
    // What the save leaves out stays as it is.
    let mut n = match old {
        Some(old) => old.clone(),
        None => ContactNote {
            id: input.id,
            rev: Rev::ZERO,
            contact: None,
            kind: NoteKind::Note,
            at: now(tx).await?,
            text: String::new(),
            attendees: vec![],
            author: viewer.actor,
            archived: false,
            about: None,
            title: None,
            outcome: None,
            direction: None,
            minutes: None,
            from: None,
            to: None,
            pinned: None,
            source: None,
        },
    };
    n.kind = input.kind.unwrap_or(n.kind);
    n.at = input.at.unwrap_or(n.at);
    n.text = input.text.unwrap_or(n.text);
    if let Some(all) = input.attendees {
        let all = all.unwrap_or_default();
        n.attendees = all.iter().map(|a| a.trim().to_owned()).collect();
    }
    line(&mut n.title, input.title);
    line(&mut n.outcome, input.outcome);
    n.direction = input.direction.unwrap_or(n.direction);
    n.minutes = input.minutes.unwrap_or(n.minutes);
    line(&mut n.from, input.from);
    if let Some(all) = input.to {
        let all = all.into_iter().flatten().filter_map(Short::filled);
        list(&mut n.to, Some(all.collect()));
    }
    if n.text.trim().is_empty() && n.title.is_none() {
        return Err(wrong("text"));
    }
    let moved = old.is_none_or(|o| o.about.as_ref() != Some(&about));
    if let Some(old) = old {
        // Whoever may remove a note also says what it is about. Everybody pins.
        let same = *old == n;
        let gone = input.archived.unwrap_or(n.archived);
        // The name of the author stays on it, so nobody else changes what it says, and nobody else
        // brings back what the author took away. Whoever took a note away can bring it back.
        let allowed = if !same {
            wrote(tx, &viewer, old).await?
        } else if old.archived && !gone {
            wrote(tx, &viewer, old).await? || removed(tx, &viewer, old).await?
        } else if gone != old.archived || moved || input.pinned.is_none() {
            may_remove(tx, &viewer, old).await?
        } else {
            true
        };
        if !allowed {
            return Err(Forbidden);
        }
        // A removed note comes back as it was. Its history may be older than the audience of today.
        if old.archived && (!same || moved) {
            return Err(InvalidTransition);
        }
    }
    n.archived = input.archived.unwrap_or(n.archived);
    n.pinned = input.pinned.map_or(n.pinned, |yes| yes.then_some(true));
    if moved || old.is_some_and(|o| o.archived && !n.archived) {
        links::fits(tx, &viewer, None, &about, "about").await?;
    }
    n.contact = about.contacts().first().copied();
    n.about = Some(about);
    let saved = write_note(tx, workspace, &n).await?;
    let audience = note_audience(tx, workspace, &saved).await?;
    let known = match old {
        Some(old) => Some(note_audience(tx, workspace, old).await?),
        None => None,
    };
    // Links to something private take a note from the others, and only its author does that.
    let turned = known.as_ref().is_some_and(|k| *k != audience);
    if turned && !wrote(tx, &viewer, &saved).await? {
        return Err(Forbidden);
    }
    let fate = old.is_some_and(|b| b.archived != saved.archived);
    if turned || fate && cited(tx, workspace, "contact_note", saved.id).await? {
        bump_epoch(tx, workspace).await?;
    }
    // The stricter of both audiences keeps what was private out of the shared history.
    let known = known.unwrap_or_else(|| audience.clone());
    let strict = if known.workspace {
        audience
    } else {
        known.clone()
    };
    let subject = object("contact_note", saved.id);
    let changes = diff(
        &subject,
        old.map(json).transpose()?.as_ref(),
        Some(&json(&saved)?),
    );
    let on = saved.about.clone().unwrap_or_default();
    let mut subjects = vec![subject];
    subjects.extend(notes::subjects(&on));
    let mut frame = Frame::default();
    frame.event("note.save", subjects, changes, true, strict);
    // Replicas drop a removed note, and nobody gets one that was gone before. What an import brought
    // is in none of them.
    if saved.source.is_some() {
    } else if !saved.archived {
        frame.upsert("contact_note", saved.id, saved.rev);
    } else if old.is_some_and(|b| !b.archived) {
        frame.remove("contact_note", saved.id, saved.rev, known);
    }
    notes::happened(tx, workspace, &mut frame, old, &saved).await?;
    frame.stage(tx, call.auth).await?;
    Ok(saved)
}
/// Stores the note as it is given. Whoever calls has checked it.
async fn write_note(
    tx: &mut Tx<'_>,
    workspace: Id,
    n: &ContactNote,
) -> Result<ContactNote, ErrorCode> {
    let about = n.about.clone().unwrap_or_default();
    let row = sqlx::query(
        "INSERT INTO contact_notes(workspace_id,id,contact_id,contacts,companies,deals,author_id,kind,at,text,attendees,archived_at,
           title,outcome,direction,minutes,sender,receivers,pinned)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,CASE WHEN $12 THEN now() END,$13,$14,$15,$16,$17,$18,$19)
         ON CONFLICT(workspace_id,id) DO UPDATE SET contact_id=excluded.contact_id,contacts=excluded.contacts,companies=excluded.companies,
           deals=excluded.deals,kind=excluded.kind,at=excluded.at,text=excluded.text,attendees=excluded.attendees,title=excluded.title,
           outcome=excluded.outcome,direction=excluded.direction,minutes=excluded.minutes,sender=excluded.sender,receivers=excluded.receivers,
           pinned=excluded.pinned,archived_at=CASE WHEN $12 THEN COALESCE(contact_notes.archived_at,now()) END,
           rev=contact_notes.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(n.id)
    .bind(n.contact)
    .bind(about.contacts())
    .bind(about.companies())
    .bind(about.deals())
    .bind(n.author)
    .bind(wire(&n.kind))
    .bind(n.at)
    .bind(&n.text)
    .bind(&n.attendees)
    .bind(n.archived)
    .bind(&n.title)
    .bind(&n.outcome)
    .bind(n.direction.as_ref().map(wire))
    .bind(n.minutes.map(|m| m as i32))
    .bind(&n.from)
    .bind(n.to.as_deref().unwrap_or_default())
    .bind(n.pinned == Some(true))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    note(&row)
}
