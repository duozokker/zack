//! The companies behind the people.
use super::deals::keeper;
use super::hand::{by_hand, line, list};
use super::links::{Whose, circle, fits, labelled, loosen, next_tasks, settle, unnamed};
use super::notes;
use super::query::{Query, Setup};
use super::setup::own_fields;
use crate::access::{
    Cursor, Get, Viewer, cited, db, json, object, page_size, refuse, rows_by_id, visible, wire,
    wrong,
};
use crate::contacts::{maybe, some, values};
use crate::projects::guard;
use crate::sync::{Audience, Frame, bump_epoch, diff};
use crate::{Call, Tx, company_visible, contact_visible, deal_visible};
use sqlx::{Row, postgres::PgRow};
use std::collections::HashMap;
use zack_proto::{ErrorCode::*, *};

fn company(row: &PgRow) -> Result<Company, ErrorCode> {
    Ok(Company {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        domain: row.get("domain"),
        domains: some(row.get("domains")),
        phone: row.get("phone"),
        website: row.get("website"),
        linkedin: row.get("linkedin"),
        industry: row.get("industry"),
        size: row.get::<Option<i32>, _>("size").map(|n| n as u32),
        address: row.get("address"),
        zip: row.get("zip"),
        city: row.get("city"),
        country: row.get("country"),
        about: row.get("about"),
        parent: row.get("parent_id"),
        owner: row.get("owner_id"),
        lifecycle: maybe(row, "lifecycle")?,
        lead: maybe(row, "lead")?,
        labels: some(row.get("labels")),
        fields: values(row)?,
        source: row.get("source"),
        last: row.get("last_at"),
        contacted: row.get("contacted_at"),
        scope: row.code("scope")?,
        creator: row.get("creator_id"),
        created: row.get("created_at"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}

/// Those of the companies that this viewer sees, archived ones as well.
pub(crate) async fn companies(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Company>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT c.* FROM companies c WHERE c.workspace_id=$1 AND c.id=ANY($5) AND ",
        company_visible!(),
        " ORDER BY c.id"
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
    .map(company)
    .collect()
}
/// Whoever they belong to, for the frame of the running commit.
pub(crate) async fn stored(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Company>, ErrorCode> {
    let sql = "SELECT * FROM companies WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(company).collect()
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

/// Their companies, with how many people belong to each and what its deals are worth.
pub async fn company_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CompanyListInput,
) -> Result<CompanyListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let asked = (input.id, &input.text, input.owner, input.quiet_days);
    let view = (&input.rules, &input.sort, input.archived);
    let cursors = Cursor::new(call.auth, &("company.list", asked, view))?;
    let after = cursors.read(input.cursor.as_deref())?;
    let setup = Setup::load(tx, &viewer).await?;
    let (rules, sort) = (input.rules.as_ref(), input.sort.as_deref());
    let text = input.text.as_deref();
    let mut q = Query::new(CrmKind::Company, rules, sort, text, &viewer, &setup)?;
    if let Some(id) = input.id {
        let id = q.bind(id);
        q.and(format!("c.id={id}"));
    }
    if let Some(owner) = input.owner {
        let owner = q.bind(keeper(tx, viewer.workspace, owner).await?);
        q.and(format!("c.owner_id={owner}"));
    }
    if let Some(days) = input.quiet_days {
        q.quiet(days);
    }
    // Naming a company finds it either way. A plain list shows active ones.
    match input.archived.or(input.id.is_none().then_some(false)) {
        Some(true) => q.and("c.archived_at IS NOT NULL"),
        Some(false) => q.and("c.archived_at IS NULL"),
        None => {}
    }
    let page = q.page(tx, "c.*", limit, after).await?;
    let cursor = page
        .next
        .as_ref()
        .map(|next| cursors.write(next))
        .transpose()?;
    let ids: Vec<Id> = page.ids().collect();
    let mut people = people(tx, &viewer, &ids).await?;
    let mut tasks = next_tasks(tx, &viewer, "company", &ids).await?;
    let mut worth = worth(tx, &viewer, &ids).await?;
    let mut items = Vec::with_capacity(page.rows.len());
    for row in &page.rows {
        let company = company(row)?;
        let mut money = |state| worth.remove(&(company.id, state)).unwrap_or_default();
        items.push(CompanyDetail {
            contacts: people.remove(&company.id).unwrap_or_default(),
            open: money(StageKind::Open),
            won: money(StageKind::Won),
            next_task: tasks.remove(&company.id),
            company,
        });
    }
    Ok(List {
        items,
        cursor,
        total_count: page.total,
    })
}
/// How many people belong to each company, of those that this viewer sees.
async fn people(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<HashMap<Id, u32>, ErrorCode> {
    let rows: Vec<(Id, i64)> = sqlx::query_as(concat!(
        "SELECT o.id,count(*) FROM contacts k CROSS JOIN LATERAL unnest(k.companies) o(id)
         WHERE k.workspace_id=$1 AND k.companies<>'{}' AND k.companies && $5 AND k.archived_at IS NULL AND ",
        contact_visible!(),
        " AND o.id=ANY($5) GROUP BY o.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let count = |(id, n): (Id, i64)| Ok((id, n.try_into().map_err(|_| Unavailable)?));
    rows.into_iter().map(count).collect()
}
/// What the open and the won deals of each company are worth, for each currency on its own and only
/// of deals that this viewer sees.
async fn worth(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<HashMap<(Id, StageKind), Vec<Money>>, ErrorCode> {
    let rows = sqlx::query(concat!(
        "SELECT o.id,d.state,d.currency,sum(d.cents)::bigint AS cents FROM deals d CROSS JOIN LATERAL unnest(d.companies) o(id)
         WHERE d.workspace_id=$1 AND d.companies<>'{}' AND d.companies && $5 AND d.archived_at IS NULL
           AND d.state IN ('open','won') AND d.cents IS NOT NULL AND ",
        deal_visible!(),
        " AND o.id=ANY($5) GROUP BY o.id,d.state,d.currency ORDER BY cents DESC,d.currency"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut worth: HashMap<_, Vec<Money>> = HashMap::new();
    for row in &rows {
        let of = (row.get("id"), row.code("state")?);
        worth.entry(of).or_default().push(Money {
            currency: row.get("currency"),
            cents: row.get("cents"),
        });
    }
    Ok(worth)
}

/// A company that nobody has said anything about yet.
fn blank(id: Id, creator: Id) -> Company {
    Company {
        id,
        rev: Rev::ZERO,
        name: String::new(),
        domain: None,
        domains: None,
        phone: None,
        website: None,
        linkedin: None,
        industry: None,
        size: None,
        address: None,
        zip: None,
        city: None,
        country: None,
        about: None,
        parent: None,
        owner: None,
        lifecycle: None,
        lead: None,
        labels: None,
        fields: None,
        source: None,
        last: None,
        contacted: None,
        scope: Scope::Workspace,
        creator,
        created: Time::default(),
        archived: false,
    }
}
fn whose(company: &Company) -> Whose {
    Whose {
        scope: company.scope,
        creator: company.creator,
        owner: company.owner,
    }
}
/// Every domain of a company.
fn domains(company: &Company) -> Vec<String> {
    let others = company.domains.iter().flatten();
    company.domain.iter().chain(others).cloned().collect()
}

pub async fn company_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CompanySaveInput,
) -> Result<CompanySaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = viewer.workspace;
    let before = stored(tx, workspace, &[input.id]).await?.pop();
    let old = before.as_ref();
    // Somebody else's private company looks missing, whatever revision was expected.
    if old.is_some() && !visible(tx, &viewer, "company", input.id).await? {
        return Err(NotFound);
    }
    guard(input.expected, old.map(|c| c.rev))?;
    let start = blank(input.id, viewer.actor);
    let mut c = old.unwrap_or(&start).clone();
    if let Some(name) = input.name.and_then(Short::filled) {
        c.name = name;
    }
    if c.name.is_empty() {
        return Err(wrong("name"));
    }
    if let Some(new) = input.domain {
        c.domain = match new.and_then(Short::filled) {
            Some(text) => Some(same::domain(&text).ok_or_else(|| wrong("domain"))?),
            None => None,
        };
    }
    if let Some(all) = input.domains {
        let all = all.into_iter().filter_map(Short::filled);
        let all: Option<Vec<String>> = all.map(|d| same::domain(&d)).collect();
        list(&mut c.domains, Some(all.ok_or_else(|| wrong("domains"))?));
    }
    // The main one is not a further one as well.
    if let Some(all) = c.domains.take() {
        let main = c.domain.as_ref();
        c.domains = some(all.into_iter().filter(|d| Some(d) != main).collect());
    }
    line(&mut c.phone, input.phone);
    line(&mut c.website, input.website);
    line(&mut c.linkedin, input.linkedin);
    line(&mut c.industry, input.industry);
    line(&mut c.address, input.address);
    line(&mut c.zip, input.zip);
    line(&mut c.city, input.city);
    line(&mut c.country, input.country);
    line(&mut c.about, input.about);
    c.size = input.size.unwrap_or(c.size);
    if c.size.is_some_and(|n| i32::try_from(n).is_err()) {
        return Err(wrong("size"));
    }
    c.parent = input.parent.unwrap_or(c.parent);
    if let Some(owner) = input.owner {
        // What an agent looks after belongs to its person.
        c.owner = match owner {
            Some(owner) => Some(keeper(tx, workspace, owner).await?),
            None => None,
        };
    }
    c.lifecycle = input.lifecycle.unwrap_or(c.lifecycle);
    c.lead = input.lead.unwrap_or(c.lead);
    list(&mut c.labels, input.labels);
    let new = old.is_none() && viewer.human;
    let (patch, of) = (input.fields.as_ref(), CrmKind::Company);
    let fields = own_fields(tx, workspace, of, patch, c.fields.as_ref(), new).await?;
    c.fields = (!fields.is_empty()).then_some(fields);
    c.scope = input.scope.unwrap_or(c.scope);
    c.archived = input.archived.unwrap_or(c.archived);

    let turned = settle(tx, &viewer, old.map(whose), whose(&c)).await?;
    let back = old.is_some_and(|o| o.archived && !c.archived);
    if turned && old.is_some() && c.scope == Scope::Private {
        unnamed(tx, workspace, "company", c.id).await?;
    }
    labelled(
        tx,
        workspace,
        old.and_then(|o| o.labels.as_ref()),
        &c.labels,
    )
    .await?;
    let parent_moved = old.and_then(|o| o.parent) != c.parent;
    if let Some(parent) = c.parent.filter(|_| parent_moved || turned || back) {
        let about = About {
            companies: Some(vec![parent]),
            ..About::default()
        };
        fits(tx, &viewer, Some(c.scope), &about, "parent").await?;
        if parent_moved && above(tx, workspace, parent, c.id).await? {
            return Err(wrong("parent"));
        }
    }
    let known = old.map(domains).unwrap_or_default();
    let mut new = domains(&c);
    new.retain(|d| turned || back || !known.contains(d));
    if !c.archived {
        if let Some(other) = with_domain(tx, &viewer, &new, None, c.id).await? {
            return Err(there(&other, "domain"));
        }
        // People see it while they type. An agent hears it here, and a domain tells them apart.
        if old.is_none()
            && !viewer.human
            && c.domain.is_none()
            && let Some(other) = with_name(tx, &viewer, &c.name).await?
        {
            return Err(there(&other, "name"));
        }
    }
    let told = input.told == Some(true);
    let who = ("company", c.id);
    let by_hand = by_hand(
        tx,
        &viewer,
        who,
        (&json(old.unwrap_or(&start))?, &c),
        told,
        &[],
    )
    .await?;
    write(tx, call, &viewer, before, c, by_hand).await
}
fn there(other: &Company, same: &str) -> ErrorCode {
    refuse(
        InvalidTransition,
        format!(
            "The company {} with this {same} is there already: {}.",
            other.name,
            object("company", other.id)
        ),
        if same == "domain" {
            "Change that one instead."
        } else {
            "Change that one instead. If this is another one, give it its domain."
        },
    )
}
/// Whether a company is somewhere above `from`, or is it.
async fn above(tx: &mut Tx<'_>, workspace: Id, from: Id, id: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "WITH RECURSIVE up(id) AS (SELECT $2::uuid UNION SELECT c.parent_id FROM companies c JOIN up ON c.id=up.id
           WHERE c.workspace_id=$1 AND c.parent_id IS NOT NULL)
         SELECT EXISTS(SELECT FROM up WHERE id=$3)",
    )
    .bind(workspace)
    .bind(from)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// The company with one of these domains, a shared one first. One that is hidden from the viewer is
/// not found, so nobody learns of it. With a scope only one that a record like this may name.
pub(crate) async fn with_domain(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    domains: &[String],
    scope: Option<Scope>,
    except: Id,
) -> Result<Option<Company>, ErrorCode> {
    if domains.is_empty() {
        return Ok(None);
    }
    sqlx::query(concat!(
        "SELECT c.* FROM companies c WHERE c.workspace_id=$1 AND c.archived_at IS NULL AND c.id<>$6
           AND (c.domain=ANY($5) OR c.domains && $5) AND (c.scope='workspace' OR $7) AND ",
        company_visible!(),
        " ORDER BY c.scope='private',c.created_at,c.id LIMIT 1"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(domains)
    .bind(except)
    .bind(scope != Some(Scope::Workspace))
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .as_ref()
    .map(company)
    .transpose()
}
/// The company with this name, whatever its legal form.
async fn with_name(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    name: &str,
) -> Result<Option<Company>, ErrorCode> {
    let core = same::core(name);
    let first: String = name
        .split_whitespace()
        .find(|w| !w.eq_ignore_ascii_case("the"))
        .unwrap_or_default()
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .collect();
    let found = sqlx::query(concat!(
        "SELECT c.* FROM companies c WHERE c.workspace_id=$1 AND c.archived_at IS NULL AND strpos(lower(c.name),lower($5))>0 AND ",
        company_visible!(),
        " ORDER BY c.scope='private',c.created_at,c.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(first)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let same = |r: &&PgRow| same::core(r.get("name")) == core;
    found.iter().find(same).map(company).transpose()
}

/// The company that this mail address speaks of, made if it is missing. `named` is what somebody
/// wrote as the company. None for the address of a mail provider and when the team wants none.
pub(crate) async fn by_mail(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    (address, named): (&str, Option<&str>),
    scope: Scope,
) -> Result<Option<Company>, ErrorCode> {
    let Some(domain) = same::mail_domain(address) else {
        return Ok(None);
    };
    let off: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM crm_settings WHERE workspace_id=$1 AND NOT company_by_mail)",
    )
    .bind(viewer.workspace)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if off {
        return Ok(None);
    }
    let domains = [domain.clone()];
    let found = with_domain(tx, viewer, &domains, Some(scope), Id::nil()).await?;
    if found.is_some() {
        return Ok(found);
    }
    // Their own private one with this domain stays the only one that they see. A shared contact
    // cannot point at it.
    if with_domain(tx, viewer, &domains, None, Id::nil())
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let mut new = blank(Id::new_v4(), viewer.actor);
    new.name = named.map_or_else(|| same::name_of(&domain), str::to_owned);
    new.domain = Some(domain);
    new.scope = scope;
    // Nobody wrote it, so anybody may correct it.
    write(tx, call, viewer, None, new, vec![]).await.map(Some)
}

/// Stores the company as it is given. Whoever calls has checked it.
pub(crate) async fn write(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    before: Option<Company>,
    c: Company,
    by_hand: Vec<String>,
) -> Result<Company, ErrorCode> {
    let workspace = viewer.workspace;
    let row = sqlx::query(
        "INSERT INTO companies(workspace_id,id,creator_id,owner_id,parent_id,scope,name,domain,domains,phone,website,linkedin,industry,size,
           address,zip,city,country,about,lifecycle,lead,labels,fields,by_hand,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,CASE WHEN $25 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET owner_id=excluded.owner_id,parent_id=excluded.parent_id,scope=excluded.scope,
           name=excluded.name,domain=excluded.domain,domains=excluded.domains,phone=excluded.phone,website=excluded.website,
           linkedin=excluded.linkedin,industry=excluded.industry,size=excluded.size,address=excluded.address,zip=excluded.zip,
           city=excluded.city,country=excluded.country,about=excluded.about,lifecycle=excluded.lifecycle,lead=excluded.lead,
           labels=excluded.labels,fields=excluded.fields,by_hand=excluded.by_hand,
           archived_at=CASE WHEN $25 THEN COALESCE(companies.archived_at,now()) END,
           rev=companies.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(c.id)
    .bind(c.creator)
    .bind(c.owner)
    .bind(c.parent)
    .bind(wire(&c.scope))
    .bind(&c.name)
    .bind(&c.domain)
    .bind(c.domains.unwrap_or_default())
    .bind(&c.phone)
    .bind(&c.website)
    .bind(&c.linkedin)
    .bind(&c.industry)
    .bind(c.size.map(|n| n as i32))
    .bind(&c.address)
    .bind(&c.zip)
    .bind(&c.city)
    .bind(&c.country)
    .bind(&c.about)
    .bind(c.lifecycle.as_ref().map(wire))
    .bind(c.lead.as_ref().map(wire))
    .bind(c.labels.unwrap_or_default())
    .bind(json(&c.fields.unwrap_or_default())?)
    .bind(by_hand)
    .bind(c.archived)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = company(&row)?;
    let old = before.as_ref();
    if old.is_some_and(|b| b.scope != saved.scope)
        || old.is_some_and(|b| b.archived != saved.archived)
            && cited(tx, workspace, "company", saved.id).await?
    {
        bump_epoch(tx, workspace).await?;
    }
    // The stricter of both audiences keeps what was private out of the shared history.
    let strict = old.filter(|b| b.scope == Scope::Private).unwrap_or(&saved);
    let audience = circle(tx, workspace, strict.scope, strict.creator).await?;
    let subject = object("company", saved.id);
    let changes = diff(
        &subject,
        old.map(json).transpose()?.as_ref(),
        Some(&json(&saved)?),
    );
    let mut frame = Frame::default();
    frame.event(
        "company.save",
        vec![subject],
        changes,
        true,
        audience.clone(),
    );
    frame.upsert("company", saved.id, saved.rev);
    if old.is_some_and(|b| b.scope != saved.scope) {
        notes::turned(tx, workspace, &mut frame, "company", saved.id).await?;
        if saved.scope == Scope::Private {
            loosen(tx, workspace, &mut frame, "company", saved.id, &audience).await?;
        }
    }
    let renamed = old.is_some_and(|b| b.name != saved.name);
    let people = match renamed {
        true => rename(tx, workspace, &saved, &mut frame).await?,
        false => vec![],
    };
    frame.stage(tx, call.auth).await?;
    // Beyond that a search still finds them through their company.
    for id in people.into_iter().take(200) {
        crate::contacts::indexed(tx, call, id).await?;
    }
    Ok(saved)
}
/// Its people carry the name of their main company for programs that know no companies.
async fn rename(
    tx: &mut Tx<'_>,
    workspace: Id,
    company: &Company,
    frame: &mut Frame,
) -> Result<Vec<Id>, ErrorCode> {
    let people = sqlx::query(
        "UPDATE contacts SET company=left($3,160) WHERE workspace_id=$1 AND companies<>'{}' AND companies @> ARRAY[$2::uuid]
           AND companies[1]=$2 AND company IS DISTINCT FROM left($3,160) RETURNING id,rev,scope,creator_id",
    )
    .bind(workspace)
    .bind(company.id)
    .bind(&company.name)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut ids = Vec::with_capacity(people.len());
    for row in &people {
        let audience = circle(tx, workspace, row.code("scope")?, row.get("creator_id")).await?;
        frame.follow("contact", row.get("id"), row.rev_of("rev")?, audience);
        ids.push(row.get("id"));
    }
    Ok(ids)
}
