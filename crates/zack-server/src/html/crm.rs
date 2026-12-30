//! The customers on the way. A customer is a firm with its people, or a person without a firm; its
//! stage is its deal, which has no page and no word of its own. One list with a search, one page for
//! each, and what comes next is an ordinary issue. Every write is an operation; what no operation
//! reads in one go is read here behind the same conditions.
use super::{
    home::*,
    phone::{back_in, shell_with, too_long},
    *,
};
use axum::extract::Query;
use chrono::{NaiveDate, NaiveDateTime};
use serde::de::DeserializeOwned;
use serde_json::{Map, json};
use sqlx::postgres::PgRow;
use zack_core::{
    crm::{deals::moves, query::Setup},
    issue_live, names_no_firm,
};
use zack_proto::{
    CompanyDetail, ContactDetail, ContactNote, CrmSetupOutput, Deal, DealListOutput, DealStage,
    Direction, List, NoteKind, StageKind, parts::Part,
};

pub(super) const CSS: &str = include_str!("crm.css");
/// For a customer's name beside an issue. It travels with the first name a page shows, so the pages
/// without one stay as small as they were.
pub(super) const NAME_CSS: &str = include_str!("crm_name.css");
const HOME: &str = "/crm";
/// Customers under one stage of the list, and on the page that has one stage alone.
const PER: u32 = 10;
const PAGE: u32 = 30;
/// Entries of a history before "older".
const PAST: u32 = 8;
const TEXT: usize = 4_000;
const TITLE: usize = 180;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(HOME, routing::get(list))
        .route("/crm/{kind}/{id}", routing::get(show).post(press))
}

/// Whether this team has its customers in Zack.
async fn on(app: &App, caller: &Caller) -> bool {
    let off = api::hidden(app, caller).await;
    off.is_ok_and(|off| !off.contains(&Part::Contacts))
}
/// The one way to the customers, a line of the start page.
pub(super) async fn entry(app: &App, caller: &Caller) -> String {
    if !on(app, caller).await {
        return String::new();
    }
    format!(
        "<div class=\"card you\"><a href=\"{HOME}\">{}</a></div>",
        t!("crm_phone.customers")
    )
}
fn switched_off() -> Response {
    let body = format!(
        "<h1>{}</h1><p>{}</p>{BACK}",
        t!("crm_phone.switched_off"),
        t!("crm_phone.switched_off_next")
    );
    page(403, t!("crm_phone.switched_off"), &body)
}

// The customer of an issue

/// The customer an issue is about, for a grey name beside it.
pub(super) struct Named {
    pub id: Id,
    pub number: i64,
    pub href: String,
    pub name: String,
}
/// The style of those names, once on a page.
pub(super) fn name_style(done: &mut bool) -> String {
    match std::mem::replace(done, true) {
        true => String::new(),
        false => format!("<style>{NAME_CSS}</style>"),
    }
}
/// The name beside a row of this issue, and the way to its page.
pub(super) fn beside(
    all: &[Named],
    id: Option<Id>,
    number: Option<i64>,
) -> Option<(String, String)> {
    let found = all
        .iter()
        .find(|c| Some(c.id) == id || Some(c.number) == number)?;
    Some((found.href.clone(), found.name.clone()))
}
/// The customers of the issues with these ids or numbers, only what this person may open. A team
/// that switched the customers off reads no name.
pub(super) async fn of_issues(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    numbers: &[i64],
) -> Result<Vec<Named>, ErrorCode> {
    let off = zack_core::parts::off(tx, viewer.workspace).await?;
    if off.contains(&Part::Contacts) || ids.is_empty() && numbers.is_empty() {
        return Ok(vec![]);
    }
    // What it names itself first: the firm, then a person, then what a deal belongs to.
    let rows = sqlx::query(&format!(
        "SELECT i.id,i.number,c.firm,c.person,c.name FROM issues i CROSS JOIN LATERAL (
           SELECT x.firm,x.person,x.name FROM (
             SELECT 1 AS way,f.id AS firm,NULL::uuid AS person,f.name FROM companies f
               WHERE f.workspace_id=$1 AND f.id=ANY(i.about_companies) AND f.archived_at IS NULL AND {firm}
             UNION ALL
             SELECT 2,f.id,k.id,coalesce(f.name,k.name) FROM contacts k
               LEFT JOIN companies f ON f.workspace_id=$1 AND f.id=k.companies[1] AND f.archived_at IS NULL AND {firm}
               WHERE k.workspace_id=$1 AND k.id=ANY(i.about_contacts) AND k.archived_at IS NULL AND {person}
             UNION ALL
             SELECT 3,f.id,k.id,coalesce(f.name,k.name) FROM deals d
               LEFT JOIN companies f ON f.workspace_id=$1 AND f.id=d.companies[1] AND f.archived_at IS NULL AND {firm}
               LEFT JOIN contacts k ON k.workspace_id=$1 AND k.id=d.contacts[1] AND k.archived_at IS NULL AND {person}
               WHERE d.workspace_id=$1 AND d.id=ANY(i.about_deals) AND d.archived_at IS NULL AND {deal}
                 AND coalesce(f.id,k.id) IS NOT NULL
           ) x ORDER BY x.way,x.name LIMIT 1
         ) c
         WHERE i.workspace_id=$1 AND (i.id=ANY($5) OR i.number=ANY($6)) AND {issue}",
        firm = open_sql("'company'", "f.id"),
        person = open_sql("'contact'", "k.id"),
        deal = open_sql("'deal'", "d.id"),
        issue = open_sql("'issue'", "i.id"),
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .bind(numbers)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let named = |r: &PgRow| Named {
        id: r.get("id"),
        number: r.get("number"),
        href: place(r.get("firm"), r.get("person")).unwrap_or_default(),
        name: r.get("name"),
    };
    Ok(rows.iter().map(named).collect())
}
/// Where the page of a customer is: that of the firm, or of the person who has none.
pub(super) fn place(firm: Option<Id>, person: Option<Id>) -> Option<String> {
    let firm = firm.map(|id| path(Of::Company, id));
    firm.or_else(|| person.map(|id| path(Of::Contact, id)))
}

// Reading and writing through the operations

/// An operation as a browser would send it, with what it answers.
async fn call<T: DeserializeOwned>(
    app: &App,
    caller: &Caller,
    name: &str,
    input: Value,
) -> Result<T, ErrorCode> {
    let value = fetch(app, caller, decode(name, &input)?).await?;
    serde_json::from_value(value).map_err(|_| ErrorCode::Unavailable)
}
fn decode(name: &str, input: &Value) -> Result<Input, ErrorCode> {
    let op = operation(name).ok_or(ErrorCode::Unavailable)?;
    let bytes = serde_json::to_vec(input).map_err(|_| ErrorCode::Unavailable)?;
    op.parse(&bytes, false)
}
/// A write of a form. The same form is the same write, `part` tells the ones of one form apart.
async fn save(
    app: &App,
    caller: &Caller,
    form: &Typed,
    part: &str,
    name: &str,
    input: Value,
) -> Result<(), ErrorCode> {
    let op = operation(name).ok_or(ErrorCode::Unavailable)?;
    let input = decode(name, &input)?;
    let key = format!("page:{}:{part}", hex::encode(sha256(form.csrf.as_bytes())));
    let deadline = Deadline::now() + DEADLINE;
    let source = api::Source::Rest(None);
    let reply = api::run(app, caller, op, input, Some(key), deadline, source).await?;
    match reply.staged() {
        true => Err(ErrorCode::Forbidden),
        false => Ok(()),
    }
}
/// The id of what this form creates.
fn born(form: &Typed, part: &str) -> Id {
    let digest = sha256(format!("{part} {}", form.csrf).as_bytes());
    uuid::Builder::from_random_bytes(digest[..16].try_into().expect("32 bytes")).into_uuid()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Contact,
    Company,
}
impl Of {
    /// In paths and in the input of an operation.
    fn name(self) -> &'static str {
        match self {
            Self::Contact => "contact",
            Self::Company => "company",
        }
    }
    /// What an issue or a deal calls the list of them.
    fn many(self) -> &'static str {
        match self {
            Self::Contact => "contacts",
            Self::Company => "companies",
        }
    }
}
fn path(of: Of, id: Id) -> String {
    format!("{HOME}/{}/{id}", of.name())
}
fn named(kind: &str, id: &str) -> Result<(Of, Id), ErrorCode> {
    let of = [Of::Contact, Of::Company]
        .into_iter()
        .find(|of| of.name() == kind)
        .ok_or(ErrorCode::NotFound)?;
    Ok((of, id.parse().map_err(|_| ErrorCode::NotFound)?))
}

/// When it is for this person: their day, and moments on their clock.
struct Clock {
    zone: String,
    today: NaiveDate,
}
impl Clock {
    async fn load(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Self, ErrorCode> {
        let setup = Setup::load(tx, viewer).await?;
        let today = sqlx::query_scalar("SELECT ($1::timestamptz AT TIME ZONE $2)::date")
            .bind(setup.now)
            .bind(&setup.zone)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
        Ok(Self {
            zone: setup.zone,
            today,
        })
    }
    async fn local(
        &self,
        tx: &mut Tx<'_>,
        moments: &[Time],
    ) -> Result<Vec<NaiveDateTime>, ErrorCode> {
        sqlx::query_scalar(
            "SELECT at AT TIME ZONE $2 FROM unnest($1::timestamptz[]) WITH ORDINALITY o(at,place)
             ORDER BY place",
        )
        .bind(moments)
        .bind(&self.zone)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)
    }
    /// "Today", "Tomorrow", "Dec 29" or, in another year, "Dec 29 2025".
    fn day(&self, day: NaiveDate) -> String {
        match (day - self.today).num_days() {
            0 => t!("contacts.today").into(),
            1 => t!("lists.tomorrow").into(),
            -1 => t!("contacts.yesterday").into(),
            _ => {
                let shape = if day.format("%Y").to_string() == self.today.format("%Y").to_string() {
                    "%b %-d"
                } else {
                    "%b %-d %Y"
                };
                let english = day.format(shape).to_string();
                zack_i18n::worded(&english).into_owned()
            }
        }
    }
    /// The day something is due, red once it is over.
    fn due(&self, day: Option<NaiveDate>) -> String {
        day.map_or(String::new(), |day| {
            let late = if day < self.today { " late" } else { "" };
            format!("<span class=\"day{late}\">{}</span>", self.day(day))
        })
    }
}
/// What a phone dials: the digits and the plus of a number as somebody wrote it.
fn dial(phone: &str) -> Option<String> {
    let keep = |c: &char| c.is_ascii_digit() || matches!(c, '+' | '*' | '#');
    let number: String = phone.chars().filter(keep).take(40).collect();
    number.bytes().any(|b| b.is_ascii_digit()).then_some(number)
}
/// The link that writes to an address. Whatever is no address gets none.
fn mailto(address: &str) -> Option<String> {
    let address = address.trim();
    if !address.contains('@') || address.len() > 254 {
        return None;
    }
    Some(format!("mailto:{}", encode(address, b"._+-@")))
}
/// What an address can carry of a text.
fn encode(text: &str, as_is: &[u8]) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b.is_ascii_alphanumeric() || as_is.contains(&b) {
            true => out.push(b.into()),
            false => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}
fn dotted(parts: impl IntoIterator<Item = String>) -> String {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    parts.join(" · ")
}

// The list

/// A row to be: a customer, and the deal if it is for one.
struct Who {
    firm: Option<Id>,
    person: Option<Id>,
    deal: Option<Id>,
}
impl Who {
    fn of_deal(deal: &Deal) -> Self {
        let first = |ids: &Option<Vec<Id>>| ids.as_ref().and_then(|ids| ids.first().copied());
        Self {
            firm: first(&deal.companies),
            person: first(&deal.contacts),
            deal: Some(deal.id),
        }
    }
}
/// A row of the list with everything it says.
struct Line {
    href: Option<String>,
    name: String,
    /// The main person, or for a second open deal of a firm its name.
    beside: String,
    stage: Option<Id>,
    /// The next open issue, its day, and how many more there are.
    step: Option<(String, Option<NaiveDate>, i64)>,
}
/// Reads the rows of the list in one go. Without a deal a row takes the open one of its customer,
/// or else the last one.
async fn lines(tx: &mut Tx<'_>, viewer: &Viewer, keys: &[Who]) -> Result<Vec<Line>, ErrorCode> {
    let firms: Vec<Option<Id>> = keys.iter().map(|k| k.firm).collect();
    let people: Vec<Option<Id>> = keys.iter().map(|k| k.person).collect();
    let deals: Vec<Option<Id>> = keys.iter().map(|k| k.deal).collect();
    let rows = sqlx::query(&format!(
        "SELECT f.id AS firm,f.name AS firm_name,p.id AS person,p.name AS person_name,
                d.name AS deal,d.stage_id AS stage,n.title,n.due_on,n.open,
                coalesce(d.state='open' AND EXISTS(SELECT FROM deals o
                  WHERE o.workspace_id=$1 AND o.state='open' AND o.companies @> ARRAY[c.firm]
                    AND o.archived_at IS NULL AND (o.created_at,o.id)<(d.created_at,d.id) AND {other}),
                  false) AS second
         FROM unnest($5::uuid[],$6::uuid[],$7::uuid[]) WITH ORDINALITY r(firm,person,deal,place)
         LEFT JOIN LATERAL (SELECT d.* FROM deals d
           WHERE d.workspace_id=$1 AND d.archived_at IS NULL AND {deal} AND (d.id=r.deal OR r.deal IS NULL
             AND (d.companies @> ARRAY[r.firm] OR r.firm IS NULL AND d.contacts @> ARRAY[r.person]))
           ORDER BY d.state<>'open',d.created_at,d.id LIMIT 1) d ON true
         CROSS JOIN LATERAL (SELECT coalesce(r.firm,(SELECT m.companies[1] FROM contacts m
             WHERE m.workspace_id=$1 AND m.id=coalesce(r.person,d.contacts[1]))) AS firm,
           coalesce(r.person,d.contacts[1]) AS person) c
         LEFT JOIN companies f ON f.workspace_id=$1 AND f.id=c.firm AND f.archived_at IS NULL AND {firm}
         LEFT JOIN LATERAL (SELECT k.id,k.name FROM contacts k
           WHERE k.workspace_id=$1 AND k.archived_at IS NULL AND {person}
             AND (k.id=c.person OR c.person IS NULL AND k.companies @> ARRAY[c.firm])
           ORDER BY lower(k.name),k.id LIMIT 1) p ON true
         LEFT JOIN LATERAL (SELECT i.title,i.due_on,count(*) OVER () AS open FROM issues i
           WHERE i.workspace_id=$1 AND i.status NOT IN ('done','canceled') AND {live} AND {issue}
             AND (i.about_deals<>'{{}}' AND i.about_deals @> ARRAY[d.id]
               OR i.about_companies<>'{{}}' AND i.about_deals='{{}}' AND i.about_companies @> ARRAY[c.firm]
               OR i.about_contacts<>'{{}}' AND i.about_deals='{{}}' AND i.about_companies='{{}}'
                 AND i.about_contacts && ARRAY(SELECT w.id FROM contacts w WHERE w.workspace_id=$1
                   AND (w.id=c.person OR w.companies @> ARRAY[c.firm])))
           ORDER BY i.due_on NULLS LAST,i.number LIMIT 1) n ON true
         ORDER BY r.place",
        other = open_sql("'deal'", "o.id"),
        deal = open_sql("'deal'", "d.id"),
        firm = open_sql("'company'", "f.id"),
        person = open_sql("'contact'", "k.id"),
        issue = open_sql("'issue'", "i.id"),
        live = issue_live!(),
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(firms)
    .bind(people)
    .bind(deals)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let line = |r: &PgRow| {
        let firm: Option<Id> = r.get("firm");
        let person: Option<Id> = r.get("person");
        let firm_name: Option<String> = r.get("firm_name");
        let person_name: Option<String> = r.get("person_name");
        let deal: Option<String> = r.get("deal");
        let beside = match (&firm_name, r.get::<bool, _>("second")) {
            (Some(_), true) => deal.clone(),
            (Some(_), false) => person_name.clone(),
            (None, _) => None,
        };
        let step: Option<String> = r.get("title");
        let open: Option<i64> = r.get("open");
        Line {
            href: place(firm, person),
            name: firm_name.or(person_name).or(deal).unwrap_or_default(),
            beside: beside.unwrap_or_default(),
            stage: r.get("stage"),
            step: step.map(|title| (title, r.get("due_on"), open.unwrap_or(1) - 1)),
        }
    };
    Ok(rows.iter().map(line).collect())
}
/// Late first, then today and later, then a step without a day, then none.
fn urgency(line: &Line) -> (bool, bool, Option<NaiveDate>) {
    let day = line.step.as_ref().and_then(|(_, day, _)| *day);
    (line.step.is_none(), day.is_none(), day)
}
/// The row of a customer. `stage` is its name where the list is not grouped by stage.
fn row(line: &Line, clock: &Clock, stage: &str) -> String {
    let beside = match line.beside.is_empty() {
        true => String::new(),
        false => format!(" <span>{}</span>", cut(&line.beside, 60)),
    };
    let step = match &line.step {
        Some((title, day, more)) => {
            let more = match more {
                0 => String::new(),
                n => format!("<span class=\"day\">+{n}</span>"),
            };
            format!("<i>{}</i>{more}{}", cut(title, 90), clock.due(*day))
        }
        None => format!("<i class=\"none\">{}</i>", t!("crm_phone.no_step")),
    };
    let stage = match stage.is_empty() {
        true => String::new(),
        false => format!("<em>{}</em>", cut(stage, 40)),
    };
    let inside = format!(
        "<span class=\"c-who\">{stage}<b>{}</b>{beside}</span><span class=\"c-step\">{step}</span>",
        cut(&line.name, 100)
    );
    match &line.href {
        Some(href) => format!("<li><a href=\"{href}\">{inside}</a></li>"),
        None => format!("<li><div>{inside}</div></li>"),
    }
}
/// A group of the list: its name and count, its rows and the way to the rest.
struct Group {
    title: String,
    count: Option<u32>,
    keys: Vec<Who>,
    more: Option<String>,
}
fn further(href: String, cursor: Option<String>) -> Option<String> {
    cursor.map(|cursor| format!("{href}&amp;from={}", encode(&cursor, b"-._~")))
}
/// The open deals of one stage, those with the next step due first.
async fn stage_group(
    app: &App,
    caller: &Caller,
    stage: &DealStage,
    limit: u32,
    from: &str,
) -> Result<Group, ErrorCode> {
    let mut input = json!({"state":"open","stage":stage.id,"limit":limit,
                           "sort":[{"field":"next_task"}]});
    if !from.is_empty() {
        input["cursor"] = from.into();
    }
    let found: DealListOutput = call(app, caller, "deal.list", input).await?;
    Ok(Group {
        title: stage.name.to_string(),
        count: Some(found.total_count),
        keys: found.items.iter().map(Who::of_deal).collect(),
        more: further(format!("{HOME}?stage={}", stage.id), found.cursor),
    })
}
/// Won, lost and those without a stage, one of them or the start of all three.
async fn rest_groups(
    app: &App,
    caller: &Caller,
    rest: &str,
    from: &str,
) -> Result<Vec<Group>, ErrorCode> {
    let alone = rest != "all";
    let limit = if alone { PAGE } else { PER };
    let mut groups = vec![];
    for (state, title) in [
        ("won", t!("crm_rules.state_won")),
        ("lost", t!("crm_rules.state_lost")),
    ] {
        if alone && rest != state {
            continue;
        }
        let mut input = json!({"state":state,"limit":limit});
        if alone && !from.is_empty() {
            input["cursor"] = from.into();
        }
        let found: DealListOutput = call(app, caller, "deal.list", input).await?;
        groups.push(Group {
            title: title.into(),
            count: Some(found.total_count),
            keys: found.items.iter().map(Who::of_deal).collect(),
            more: further(format!("{HOME}?rest={state}"), found.cursor),
        });
    }
    if !alone || rest == "none" {
        let skip: i64 = match alone {
            true => from.parse().unwrap_or_default(),
            false => 0,
        };
        let skip = skip.clamp(0, 1_000_000);
        let mut keys = without_stage(app, caller, skip, limit).await?;
        let more = keys.len() > limit as usize;
        keys.truncate(limit as usize);
        groups.push(Group {
            title: t!("crm_phone.no_stage").into(),
            count: None,
            keys,
            more: more.then(|| format!("{HOME}?rest=none&amp;from={}", skip + i64::from(limit))),
        });
    }
    Ok(groups)
}
/// Firms, and people without one, that have no deal this person can see. No operation lists them.
/// Reads one more than `limit`, which says that there are more.
async fn without_stage(
    app: &App,
    caller: &Caller,
    skip: i64,
    limit: u32,
) -> Result<Vec<Who>, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let rows = sqlx::query(&format!(
        "SELECT x.firm,x.person FROM (
           SELECT f.id AS firm,NULL::uuid AS person,f.name FROM companies f
             WHERE f.workspace_id=$1 AND f.archived_at IS NULL AND {firm}
               AND NOT EXISTS(SELECT FROM deals d WHERE d.workspace_id=$1 AND d.archived_at IS NULL
                 AND d.companies @> ARRAY[f.id] AND {deal})
           UNION ALL
           SELECT NULL,k.id,k.name FROM contacts k
             WHERE k.workspace_id=$1 AND k.archived_at IS NULL AND coalesce(cardinality(k.companies),0)=0
               AND {person}
               AND NOT EXISTS(SELECT FROM deals d WHERE d.workspace_id=$1 AND d.archived_at IS NULL
                 AND d.contacts @> ARRAY[k.id] AND {deal})
         ) x ORDER BY lower(x.name),x.firm,x.person OFFSET $5 LIMIT $6",
        firm = open_sql("'company'", "f.id"),
        person = open_sql("'contact'", "k.id"),
        deal = open_sql("'deal'", "d.id"),
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(skip)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let key = |r: &PgRow| Who {
        firm: r.get("firm"),
        person: r.get("person"),
        deal: None,
    };
    Ok(rows.iter().map(key).collect())
}
/// The customers a search means: by the name of a firm, of a person or of a deal.
async fn hits(app: &App, caller: &Caller, q: &str) -> Result<Vec<Who>, ErrorCode> {
    let input = json!({"text":q,"limit":20});
    let firms: List<CompanyDetail> = call(app, caller, "company.list", input.clone()).await?;
    let people: List<ContactDetail> = call(app, caller, "contact.list", input.clone()).await?;
    let deals: DealListOutput = call(app, caller, "deal.list", input).await?;
    let firms = firms.items.iter().map(|f| Who {
        firm: Some(f.company.id),
        person: None,
        deal: None,
    });
    let people = people.items.iter().map(|p| Who {
        firm: p
            .contact
            .companies
            .as_ref()
            .and_then(|c| c.first().copied()),
        person: Some(p.contact.id),
        deal: None,
    });
    let deals = deals.items.iter().map(Who::of_deal);
    // Each customer once, however it was found.
    let mut seen = vec![];
    Ok(firms
        .chain(people)
        .chain(deals)
        .filter(|key| {
            let who = key.firm.or(key.person);
            let new = who.is_some() && !seen.contains(&who);
            seen.push(who);
            new
        })
        .map(|key| Who { deal: None, ..key })
        .collect())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Look {
    q: String,
    /// One stage alone.
    stage: Option<Id>,
    /// What the list folds away: `all`, `won`, `lost` or `none`.
    rest: String,
    from: String,
}
async fn list(State(app): AppRef, Query(look): Query<Look>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front(HOME).show(&app, &parts, 200, None));
        };
        if !on(&app, &caller).await {
            return Ok(switched_off());
        }
        list_page(&app, &caller, &look).await
    };
    run.await.unwrap_or_else(failed)
}
async fn list_page(app: &App, caller: &Caller, look: &Look) -> Result<Response, ErrorCode> {
    let q: String = look.q.trim().chars().take(200).collect();
    let setup: CrmSetupOutput = call(app, caller, "crm.setup", json!({"of":"deal"})).await?;
    let stages: Vec<&DealStage> = setup
        .pipelines
        .iter()
        .filter(|p| !p.archived)
        .flat_map(|p| &p.stages)
        .collect();
    let rest = ["all", "won", "lost", "none"]
        .into_iter()
        .find(|r| *r == look.rest);
    let only = look.stage.and_then(|id| stages.iter().find(|s| s.id == id));
    let mut back = true;
    let groups = if !q.is_empty() {
        vec![Group {
            title: String::new(),
            count: None,
            keys: hits(app, caller, &q).await?,
            more: None,
        }]
    } else if let Some(rest) = rest {
        rest_groups(app, caller, rest, &look.from).await?
    } else if let Some(stage) = only {
        vec![stage_group(app, caller, stage, PAGE, &look.from).await?]
    } else {
        back = false;
        let mut groups = vec![];
        for stage in stages.iter().filter(|s| s.kind == StageKind::Open) {
            groups.push(stage_group(app, caller, stage, PER, "").await?);
        }
        groups
    };

    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let clock = Clock::load(&mut tx, &viewer).await?;
    let mut out = Bounded::new(36_000);
    let mut any = false;
    for group in &groups {
        if group.keys.is_empty() {
            continue;
        }
        any = true;
        let mut found = lines(&mut tx, &viewer, &group.keys).await?;
        found.sort_by_key(urgency);
        let mut rows = String::new();
        for line in &found {
            let stage = stages.iter().find(|s| Some(s.id) == line.stage);
            let said = match (group.title.is_empty(), stage) {
                (true, Some(stage)) => stage.name.to_string(),
                (true, None) => t!("crm_phone.no_stage").into(),
                _ => String::new(),
            };
            rows += &row(line, &clock, &said);
        }
        let title = match group.title.is_empty() {
            true => String::new(),
            false => {
                let count = group
                    .count
                    .map_or(String::new(), |n| format!(" <span>{n}</span>"));
                format!("<h2>{}{count}</h2>", cut(&group.title, 60))
            }
        };
        let more = group.more.as_ref().map_or(String::new(), |href| {
            format!(
                "<p class=\"more\"><a href=\"{href}\">{}</a></p>",
                t!("home.show_more")
            )
        });
        if !out.push(&format!("{title}<ul class=\"c-list\">{rows}</ul>{more}")) {
            break;
        }
    }
    drop(tx);
    let mut found = out.html;
    if !any {
        found = match q.is_empty() {
            true => format!("<p>{}</p>", t!("crm_phone.nothing_yet")),
            false => format!("<p>{}</p>", t!("phone.nothing_found")),
        };
    }
    let fold = match back {
        true => String::new(),
        false => format!(
            "<p class=\"fold\"><a href=\"{HOME}?rest=all\">{}</a></p>",
            t!("crm_phone.rest")
        ),
    };
    let way = match back {
        true => way_back(),
        false => String::new(),
    };
    let search = t!("crm_phone.search");
    let main = format!(
        "{way}<form class=\"find\" action=\"{HOME}\" role=\"search\"><input class=\"t\" type=\"search\" name=\"q\" value=\"{}\" placeholder=\"{search}\" aria-label=\"{search}\" enterkeyhint=\"search\"></form><section class=\"card crm\">{found}{fold}</section>",
        tagless(&q),
    );
    let head = format!("<style>{CSS}</style>");
    let title = t!("crm_phone.customers");
    Ok(shell_with(200, title, HOME, 0, &head, &main))
}
fn way_back() -> String {
    format!(
        "<div class=\"bar\"><p><a href=\"{HOME}\">‹ {}</a></p></div>",
        t!("crm_phone.customers")
    )
}

// One customer

/// What the page of a customer is drawn from.
struct Customer {
    of: Of,
    id: Id,
    name: String,
    private: bool,
    owner: Option<Id>,
    /// Of the firm itself.
    phone: Option<String>,
    /// The firm of this person.
    firm: Option<Id>,
    /// The person who is the customer.
    person: Option<ContactDetail>,
}
async fn customer(app: &App, caller: &Caller, of: Of, id: Id) -> Result<Customer, ErrorCode> {
    let input = json!({"id":id,"limit":1});
    let gone = ErrorCode::NotFound;
    match of {
        Of::Company => {
            let found: List<CompanyDetail> = call(app, caller, "company.list", input).await?;
            let firm = found.items.into_iter().next().ok_or(gone)?.company;
            Ok(Customer {
                of,
                id,
                name: firm.name,
                private: firm.scope == zack_proto::Scope::Private,
                owner: firm.owner,
                phone: firm.phone,
                firm: None,
                person: None,
            })
        }
        Of::Contact => {
            let found: List<ContactDetail> = call(app, caller, "contact.list", input).await?;
            let found = found.items.into_iter().next().ok_or(gone)?;
            let c = &found.contact;
            Ok(Customer {
                of,
                id,
                name: c.name.clone(),
                private: c.scope == zack_proto::Scope::Private,
                owner: c.owner,
                phone: None,
                firm: c.companies.as_ref().and_then(|c| c.first().copied()),
                person: Some(found),
            })
        }
    }
}
/// The deals of a customer, the open ones first and the oldest of them first.
async fn deals(
    app: &App,
    caller: &Caller,
    who: &Customer,
    setup: &CrmSetupOutput,
) -> Result<Vec<Deal>, ErrorCode> {
    let mut input = Map::new();
    input.insert(who.of.name().into(), json!(who.id));
    input.insert("limit".into(), 20.into());
    let mut found: DealListOutput = call(app, caller, "deal.list", input.into()).await?;
    found.items.sort_by_key(|d| (!is_open(setup, d), d.created));
    Ok(found.items)
}
fn stage_of(setup: &CrmSetupOutput, id: Id) -> Option<&DealStage> {
    let mut all = setup.pipelines.iter().flat_map(|p| &p.stages);
    all.find(|s| s.id == id)
}
fn is_open(setup: &CrmSetupOutput, deal: &Deal) -> bool {
    stage_of(setup, deal.stage).is_some_and(|s| s.kind == StageKind::Open)
}

/// What the forms of a page send.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Typed {
    csrf: String,
    action: String,
    by: String,
    email: String,
    challenge: Option<Id>,
    otp: String,
    magic: String,
    /// The box: a note, a call, a call nobody took or a meeting.
    kind: String,
    text: String,
    then: String,
    /// The line under the next steps.
    step: String,
    /// The stage that was tapped, for which deal, and as it was when the page was drawn.
    stage: String,
    deal: String,
    rev: String,
}
impl Typed {
    /// For the sign-in below a form that somebody filled in.
    fn login(&self) -> Form {
        Form {
            csrf: self.csrf.clone(),
            action: self.action.clone(),
            email: self.email.clone(),
            challenge: self.challenge,
            otp: self.otp.clone(),
            magic: self.magic.clone(),
            by: self.by.clone(),
            text: [&*self.text, &*self.then, &*self.step].concat(),
            ..Form::default()
        }
    }
    fn kept(&self) -> String {
        let fields = [
            ("kind", &self.kind),
            ("text", &self.text),
            ("then", &self.then),
            ("step", &self.step),
            ("by", &self.by),
        ];
        let fields = fields.into_iter().filter(|(_, v)| !v.is_empty());
        fields.fold(String::new(), |out, (name, value)| {
            out + &format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
                tagless(value)
            )
        })
    }
}
fn opening(app: &App, caller: &Caller, path: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{path}\" autocomplete=\"off\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"by\" value=\"{}\">",
        csrf(app, &holder(caller), path),
        caller.principal.actor
    )
}

/// What is in the address of a page: older entries, and whether something was just saved.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Seen {
    before: String,
    /// The oldest moment of the page before, in microseconds.
    until: Option<i64>,
    ok: String,
}
async fn show(
    State(app): AppRef,
    Path((kind, id)): Path<(String, String)>,
    Query(seen): Query<Seen>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let (of, id) = named(&kind, &id)?;
        let at = path(of, id);
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front(&at).show(&app, &parts, 200, None));
        };
        if !on(&app, &caller).await {
            return Ok(switched_off());
        }
        let who = customer(&app, &caller, of, id).await?;
        // A person of a firm has no page of their own.
        if let Some(firm) = who.firm {
            let input = json!({"id":firm,"limit":1});
            let found: List<CompanyDetail> = call(&app, &caller, "company.list", input).await?;
            if !found.items.is_empty() {
                return Ok(redirect(&path(Of::Company, firm)));
            }
        }
        let view = View {
            seen,
            ..View::default()
        };
        customer_page(&app, &caller, &who, view).await
    };
    run.await.unwrap_or_else(unread)
}

/// How a customer page is drawn.
#[derive(Default)]
struct View<'a> {
    status: Option<u16>,
    message: Option<String>,
    seen: Seen,
    /// What somebody typed, for a form that comes back.
    typed: Option<&'a Typed>,
}

/// The open issues about a customer, those due first. Of a firm's people only what names no firm.
async fn steps(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    firms: &[Id],
    people: &[Id],
    deals: &[Id],
) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT i.id,i.title,i.due_on,a.name AS who FROM issues i
         LEFT JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=i.assignee_id
         WHERE i.workspace_id=$1 AND i.status NOT IN ('done','canceled') AND {live} AND {open}
           AND (i.about_companies<>'{{}}' AND i.about_companies && $5
             OR i.about_contacts<>'{{}}' AND i.about_contacts && $6 AND ($5='{{}}' OR {no_firm})
             OR i.about_deals<>'{{}}' AND i.about_deals && $7)
         ORDER BY i.due_on NULLS LAST,i.due_time NULLS LAST,i.number LIMIT 12",
        live = issue_live!(),
        open = open_sql("'issue'", "i.id"),
        no_firm = names_no_firm!("i.about_companies", "i.about_deals")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(firms)
    .bind(people)
    .bind(deals)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
/// The stage of a customer. A tap on it shows the others, a tap on one of them moves it there.
fn stage_chip(
    open_form: &str,
    setup: &CrmSetupOutput,
    deal: Option<&Deal>,
    named: bool,
) -> Option<String> {
    let pipeline = match deal {
        Some(deal) => setup.pipelines.iter().find(|p| p.id == deal.pipeline)?,
        None => setup.pipelines.iter().find(|p| !p.archived)?,
    };
    let now = deal.map(|d| d.stage);
    let at = now.and_then(|now| stage_of(setup, now));
    let mut said = at.map_or_else(|| t!("crm_phone.no_stage").to_owned(), |s| cut(&s.name, 40));
    if let Some(deal) = deal.filter(|_| named) {
        let _ = write!(said, " · {}", cut(&deal.name, 60));
    }
    let choices: String = pipeline
        .stages
        .iter()
        // A customer without a stage starts with an open one.
        .filter(|s| deal.is_some() || s.kind == StageKind::Open)
        .map(|s| {
            let on = if Some(s.id) == now {
                " aria-current=\"true\""
            } else {
                ""
            };
            format!(
                "<button name=\"stage\" value=\"{}\"{on}>{}</button>",
                s.id,
                cut(&s.name, 40)
            )
        })
        .collect();
    let (id, rev) = deal.map_or((String::new(), String::new()), |d| {
        (d.id.to_string(), d.rev.to_string())
    });
    Some(format!(
        "<details class=\"stage\"><summary aria-label=\"{}: {said}\">{said}</summary>{open_form}<input type=\"hidden\" name=\"deal\" value=\"{id}\"><input type=\"hidden\" name=\"rev\" value=\"{rev}\"><div class=\"stages\">{choices}</div></form></details>",
        t!("crm_rules.stage")
    ))
}
/// A person with their role, and the taps that reach them.
fn person_row(name: &str, under: &str, phone: Option<&str>, mail: Option<&str>) -> String {
    let number = phone.and_then(dial);
    let shown = phone.filter(|_| number.is_some());
    let shown = shown.map_or(String::new(), |n| {
        format!("<span class=\"nr\">{}</span>", cut(n, 30))
    });
    let under = dotted([under.to_owned(), shown]);
    let under = match under.is_empty() {
        true => String::new(),
        false => format!("<small>{under}</small>"),
    };
    let mut ways = String::new();
    if let Some(number) = number {
        let _ = write!(
            ways,
            "<a class=\"act\" href=\"tel:{number}\" aria-label=\"{}\">{}</a>",
            cut(&t!("crm_phone.call_name", name = name), 90),
            t!("crm_app.call_them")
        );
    }
    if let Some(link) = mail.and_then(mailto) {
        let _ = write!(
            ways,
            "<a class=\"act\" href=\"{link}\">{}</a>",
            t!("crm_app.mail")
        );
    }
    format!(
        "<li><div class=\"m\"><b>{}</b>{under}</div>{ways}</li>",
        cut(name, 100)
    )
}
fn contact_row(found: &ContactDetail) -> String {
    let c = &found.contact;
    let phone = c.phone.as_deref().or(c.mobile.as_deref());
    let no_mail = c.no_mail == Some(true);
    let mail = c.email.as_deref().filter(|_| !no_mail);
    let role = dotted([
        c.role.as_deref().map_or(String::new(), |r| cut(r, 60)),
        match no_mail {
            true => t!("crm_rules.no_mail").into(),
            false => String::new(),
        },
    ]);
    person_row(&c.name, &role, phone, mail)
}

async fn customer_page(
    app: &App,
    caller: &Caller,
    who: &Customer,
    view: View<'_>,
) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let here = path(who.of, who.id);
    let setup: CrmSetupOutput = call(app, caller, "crm.setup", json!({"of":"deal"})).await?;
    let deals = deals(app, caller, who, &setup).await?;
    let staff: Vec<ContactDetail> = match who.of {
        Of::Company => {
            let input = json!({"company":who.id,"limit":20});
            let found: List<ContactDetail> = call(app, caller, "contact.list", input).await?;
            found.items
        }
        Of::Contact => vec![],
    };
    let mut ask = Map::new();
    ask.insert(who.of.name().into(), json!(who.id));
    ask.insert("limit".into(), PAST.into());
    if !view.seen.before.is_empty() {
        ask.insert("cursor".into(), view.seen.before.clone().into());
    }
    let notes: List<ContactNote> = call(app, caller, "note.list", ask.into()).await?;

    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let clock = Clock::load(&mut tx, &viewer).await?;
    let names: Vec<(Id, String)> = sqlx::query_as(
        "SELECT id,name FROM actors WHERE workspace_id=$1 ORDER BY kind,id LIMIT 500",
    )
    .bind(p.workspace)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let name_of = |id: Id| {
        let found = names.iter().find(|(known, _)| *known == id);
        found.map_or(String::new(), |(_, name)| cut(name, 60))
    };
    let firms: Vec<Id> = (who.of == Of::Company)
        .then_some(who.id)
        .into_iter()
        .collect();
    let people: Vec<Id> = match who.of {
        Of::Company => staff.iter().map(|s| s.contact.id).collect(),
        Of::Contact => vec![who.id],
    };
    let deal_ids: Vec<Id> = deals.iter().map(|d| d.id).collect();
    let next = steps(&mut tx, &viewer, &firms, &people, &deal_ids).await?;
    // The changes of the stage in the time that this page of entries covers.
    let oldest = notes.items.last().map(|n| n.at);
    let from = notes.cursor.as_ref().and(oldest);
    let until = view.seen.until.and_then(Time::from_timestamp_micros);
    let moved = moves(&mut tx, &viewer, &deal_ids, from, until).await?;
    let mut moments: Vec<Time> = notes.items.iter().map(|n| n.at).collect();
    moments.extend(moved.iter().map(|m| m.get::<Time, _>("at")));
    let local = clock.local(&mut tx, &moments).await?;
    drop(tx);

    // The name, the stage and who is in charge.
    let mut shown: Vec<&Deal> = deals.iter().filter(|d| is_open(&setup, d)).collect();
    if shown.is_empty() {
        shown = deals.first().into_iter().collect();
    }
    let form = opening(app, caller, &here);
    let mut chips: String = shown
        .iter()
        // With more than one, every menu says which it moves.
        .filter_map(|d| stage_chip(&form, &setup, Some(d), deals.len() > 1))
        .collect();
    if shown.is_empty() {
        chips = stage_chip(&form, &setup, None, false).unwrap_or_default();
    }
    let charge = shown.first().and_then(|d| d.owner).or(who.owner);
    if let Some(name) = charge.map(name_of).filter(|n| !n.is_empty()) {
        let _ = write!(
            chips,
            "<span class=\"charge\">{}: {name}</span>",
            t!("state.assignee_2")
        );
    }
    let head = format!(
        "<article class=\"card crm\"><h1>{}</h1><div class=\"chips\">{chips}</div></article>",
        cut(&who.name, 180)
    );

    // What comes next, and one line for one more.
    let mut list = Bounded::new(4_000);
    for issue in &next {
        let id: Id = issue.get("id");
        let title: String = issue.get("title");
        let assignee: Option<String> = issue.get("who");
        let meta = dotted([
            clock.due(issue.get("due_on")),
            assignee.map_or(String::new(), |n| cut(&n, 40)),
        ]);
        let meta = match meta.is_empty() {
            true => String::new(),
            false => format!("<small>{meta}</small>"),
        };
        list.push(&format!(
            "<li><a class=\"m\" href=\"/issues/{id}\"><b>{}</b>{meta}</a></li>",
            cut(&title, 120)
        ));
    }
    let list = match next.is_empty() {
        true => format!("<p>{}</p>", t!("crm_phone.no_step")),
        false => format!("<ul class=\"cl\">{}</ul>", list.html),
    };
    let typed = |get: fn(&Typed) -> &String| tagless(view.typed.map_or("", |t| get(t)));
    let line = t!("crm_phone.next_line");
    let add = format!(
        "{form}<div class=\"add\"><input class=\"t\" name=\"step\" value=\"{}\" placeholder=\"{line}\" aria-label=\"{line}\"><button name=\"action\" value=\"step\" aria-label=\"{}\">+</button></div></form>",
        typed(|t| &t.step),
        t!("crm_phone.add")
    );
    let ahead = format!(
        "<article class=\"card crm\"><h2>{}</h2>{list}{add}</article>",
        t!("crm_phone.next_steps")
    );

    // The people, each a tap away, and the number of the firm itself.
    let mut rows: String = staff.iter().map(contact_row).collect();
    if let Some(person) = &who.person {
        rows = contact_row(person);
    } else if let Some(phone) = &who.phone {
        rows += &person_row(&who.name, t!("crm_phone.main_line"), Some(phone), None);
    }
    let people_card = match rows.is_empty() {
        true => String::new(),
        false => format!(
            "<article class=\"card crm\"><h2>{}</h2><ul class=\"cl\">{rows}</ul></article>",
            t!("crm_phone.people")
        ),
    };

    let past = history(&notes, &moved, &local, &setup, &clock, &name_of, &here);
    let past = format!(
        "<article class=\"card crm\" id=\"history\"><h2>{}</h2>{past}</article>",
        t!("crm_phone.history")
    );
    let entry = entry_box(&form, view.typed);

    let saved = match view.seen.ok == "saved" {
        true => format!(
            "<div class=\"note ok\" role=\"status\">{}</div>",
            t!("crm_phone.saved")
        ),
        false => String::new(),
    };
    let main = format!(
        "{}{}{saved}{head}{ahead}{people_card}{past}{entry}",
        way_back(),
        note(view.message.as_deref()),
    );
    let extra = view.typed.map_or(0, |t| 6 * (t.text.len() + t.then.len()));
    let style = format!("<style>{CSS}</style>");
    Ok(shell_with(
        view.status.unwrap_or(200),
        &who.name,
        HOME,
        extra,
        &style,
        &main,
    ))
}

/// What happened, newest first: what somebody wrote down and each change of the stage.
fn history(
    notes: &List<ContactNote>,
    moved: &[PgRow],
    local: &[NaiveDateTime],
    setup: &CrmSetupOutput,
    clock: &Clock,
    name_of: &dyn Fn(Id) -> String,
    here: &str,
) -> String {
    let (noted_at, moved_at) = local.split_at(notes.items.len());
    let mut all: Vec<(NaiveDateTime, String)> = vec![];
    for (note, at) in notes.items.iter().zip(noted_at) {
        let missed = note.outcome.as_deref() == Some("no_answer");
        let kind = match note.kind {
            NoteKind::Call if missed => t!("crm_app.outcome_no_answer"),
            kind => kind_word(kind),
        };
        let way = match (note.kind, note.direction) {
            (NoteKind::Email, Some(Direction::In)) => t!("crm_app.incoming"),
            _ => "",
        };
        // A title that is only the word of its kind, in any language, says nothing twice.
        let word = |locale| zack_i18n::I18N.text_in(locale, kind_key(note.kind));
        let title = note.title.as_deref();
        let title = title.filter(|t| (0..2).all(|locale| *t != word(locale)));
        let (text, _) = fit(&note.text, 1_200);
        let mut said = title.map_or(String::new(), |t| format!("<b>{}</b>", cut(t, 140)));
        if !text.trim().is_empty() {
            let _ = write!(said, "<p class=\"said\">{text}</p>");
        }
        let meta = [
            kind.into(),
            way.into(),
            name_of(note.author),
            clock.day(at.date()),
        ];
        all.push((
            *at,
            format!("<li>{said}<small>{}</small></li>", dotted(meta)),
        ));
    }
    for (row, at) in moved.iter().zip(moved_at) {
        let stage = |name: &str| {
            let id: Option<Id> = row.get(name);
            let found = id.and_then(|id| stage_of(setup, id));
            found.map_or(String::new(), |s| cut(&s.name, 40))
        };
        let who: Option<String> = row.get("who");
        let meta = [
            format!("{} → {}", stage("from_stage"), stage("stage_id")),
            who.map_or(String::new(), |n| cut(&n, 60)),
            clock.day(at.date()),
        ];
        all.push((*at, format!("<li><small>{}</small></li>", dotted(meta))));
    }
    if all.is_empty() {
        return format!("<p>{}</p>", t!("crm_phone.nothing_yet"));
    }
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut out = Bounded::new(12_000);
    for (_, piece) in &all {
        if !out.push(piece) {
            break;
        }
    }
    // An older page begins where this one ends.
    let older = notes.cursor.as_deref().map_or(String::new(), |c| {
        let until = notes.items.last().map_or(0, |n| n.at.timestamp_micros());
        format!(
            "<p class=\"more\"><a href=\"{here}?before={}&amp;until={until}#history\">{}</a></p>",
            encode(c, b"-._~"),
            t!("crm_app.show_older")
        )
    });
    format!("<ul class=\"past\">{}</ul>{older}", out.html)
}
fn kind_key(kind: NoteKind) -> zack_i18n::Key {
    macro_rules! key {
        ($name:literal) => {
            const { zack_i18n::Key::named(zack_i18n::KEYS, $name) }
        };
    }
    match kind {
        NoteKind::Note => key!("contacts.note"),
        NoteKind::Call => key!("crm_app.call"),
        NoteKind::Email => key!("crm_app.mail"),
        NoteKind::Meeting => key!("crm_app.meeting"),
    }
}
fn kind_word(kind: NoteKind) -> &'static str {
    zack_i18n::I18N.text_in(zack_i18n::now(), kind_key(kind))
}

/// The box at the end of the page: what happened, and what comes after it.
fn entry_box(open_form: &str, typed: Option<&Typed>) -> String {
    let typed = |get: fn(&Typed) -> &String| typed.map_or("", |t| get(t));
    let chosen = match typed(|t| &t.kind) {
        kind @ ("call" | "missed" | "meeting") => kind,
        _ => "note",
    };
    let kinds: String = [
        ("note", t!("contacts.note")),
        ("call", t!("crm_app.call")),
        ("missed", t!("crm_app.outcome_no_answer")),
        ("meeting", t!("crm_app.meeting")),
    ]
    .iter()
    .map(|(value, label)| {
        let on = if *value == chosen { " checked" } else { "" };
        format!(
            "<label><input type=\"radio\" name=\"kind\" value=\"{value}\"{on}><span>{label}</span></label>"
        )
    })
    .collect();
    let what = t!("crm_phone.what");
    let then = t!("crm_phone.then");
    format!(
        "<article class=\"card crm box\">{open_form}<div class=\"kinds\" role=\"radiogroup\">{kinds}</div><textarea class=\"t\" name=\"text\" rows=\"3\" placeholder=\"{what}\" aria-label=\"{what}\">\n{}</textarea><input class=\"t\" name=\"then\" value=\"{}\" placeholder=\"{then}\" aria-label=\"{then}\"><button class=\"p\" name=\"action\" value=\"log\">{}</button></form></article>",
        tagless(typed(|t| &t.text)),
        tagless(typed(|t| &t.then)),
        t!("phone.save")
    )
}

// Writing

fn refused(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::StaleRevision | ErrorCode::IdempotencyConflict => t!("crm_phone.changed"),
        ErrorCode::InvalidTransition => t!("crm_phone.not_now"),
        ErrorCode::InvalidInput => t!("crm_phone.invalid"),
        ErrorCode::Forbidden => t!("phone.you_may_not_do_this"),
        ErrorCode::RateLimited => t!("phone.too_many_changes_wait_a"),
        _ => t!("phone.zack_could_not_save_this"),
    }
}

/// What a press could not do, for the page that comes back.
type Refusal = (u16, String);

fn refusal(code: ErrorCode) -> Result<Result<(), Refusal>, ErrorCode> {
    match code {
        ErrorCode::NotFound => Err(code),
        _ => Ok(Err((code.http_status(), refused(code).into()))),
    }
}
/// The issue a line stands for: the words, the day they name, and everybody it is about.
async fn issue_of(
    app: &App,
    caller: &Caller,
    who: &Customer,
    id: Id,
    line: &str,
) -> Result<Value, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let today = Clock::load(&mut tx, &viewer).await?.today;
    drop(tx);
    let (mut title, mut day) = (line.to_owned(), None);
    if let Some(found) = zack_proto::when::find(line, today).filter(|f| f.taken) {
        let mut rest = found.rest.trim().chars();
        let first = rest.next().into_iter().flat_map(char::to_uppercase);
        title = first.chain(rest).collect();
        day = Some(found.day);
    }
    if !title.chars().any(char::is_alphanumeric) {
        title = t!("crm_phone.follow_up", name = &who.name);
    }
    let title: String = title.chars().take(TITLE).collect();
    let mut fields = json!({
        "title": title,
        "assignee": p.actor,
        "about": about(app, caller, who).await?,
        "task": "todo",
    });
    if who.private {
        fields["scope"] = "private".into();
    }
    if let Some(day) = day {
        fields["due_on"] = json!(day);
    }
    Ok(json!({"id":id,"mode":"commit","fields":fields}))
}
/// The customer and their open deals, which the list by stage goes by.
async fn about(app: &App, caller: &Caller, who: &Customer) -> Result<Value, ErrorCode> {
    let setup: CrmSetupOutput = call(app, caller, "crm.setup", json!({"of":"deal"})).await?;
    let open: Vec<Id> = deals(app, caller, who, &setup)
        .await?
        .iter()
        // What a shared issue names, everybody has to see.
        .filter(|d| is_open(&setup, d) && (who.private || d.scope == zack_proto::Scope::Workspace))
        .map(|d| d.id)
        .collect();
    let mut about = json!({who.of.many():[who.id]});
    if !open.is_empty() {
        about["deals"] = json!(open);
    }
    Ok(about)
}
/// Writes down what the box holds: what happened, and the issue that comes after it.
async fn log(
    app: &App,
    caller: &Caller,
    who: &Customer,
    form: &Typed,
) -> Result<Result<(), Refusal>, ErrorCode> {
    let text = form.text.replace("\r\n", "\n");
    let text = text.trim();
    let then = form.then.trim();
    if let Some(words) = too_long(text, TEXT).or_else(|| too_long(then, TITLE)) {
        return Ok(Err((413, words)));
    }
    let (kind, outcome, word) = match &*form.kind {
        "call" => ("call", "connected", NoteKind::Call),
        "missed" => ("call", "no_answer", NoteKind::Call),
        "meeting" => ("meeting", "", NoteKind::Meeting),
        _ => ("note", "", NoteKind::Note),
    };
    // A call or a meeting happened, with words or without.
    let said = !text.is_empty() || kind != "note";
    if !said && then.is_empty() {
        return Ok(Err((400, t!("crm_phone.nothing_to_save").into())));
    }
    if said {
        let mut note = json!({"id":born(form,"note"),"expected":Rev::ZERO,"kind":kind});
        match who.of {
            Of::Contact => note["contact"] = json!(who.id),
            Of::Company => note["about"] = about(app, caller, who).await?,
        }
        match text.is_empty() {
            false => note["text"] = text.into(),
            true => note["title"] = kind_word(word).into(),
        }
        if !outcome.is_empty() {
            note["outcome"] = outcome.into();
        }
        if kind == "call" {
            note["direction"] = "out".into();
        }
        if let Err(code) = save(app, caller, form, "note", "note.save", note).await {
            return refusal(code);
        }
    }
    if then.is_empty() {
        return Ok(Ok(()));
    }
    let issue = issue_of(app, caller, who, born(form, "then"), then).await?;
    match save(app, caller, form, "then", "issue.create", issue).await {
        Ok(()) => Ok(Ok(())),
        Err(code) if said => Ok(Err((
            code.http_status(),
            t!("crm_phone.half_saved", why = refused(code)),
        ))),
        Err(code) => refusal(code),
    }
}
/// The one line under the next steps.
async fn add_step(
    app: &App,
    caller: &Caller,
    who: &Customer,
    form: &Typed,
) -> Result<Result<(), Refusal>, ErrorCode> {
    let line = form.step.trim();
    if let Some(words) = too_long(line, TITLE) {
        return Ok(Err((413, words)));
    }
    if line.is_empty() {
        return Ok(Err((400, t!("crm_phone.nothing_to_save").into())));
    }
    let issue = issue_of(app, caller, who, born(form, "step"), line).await?;
    match save(app, caller, form, "step", "issue.create", issue).await {
        Ok(()) => Ok(Ok(())),
        Err(code) => refusal(code),
    }
}
/// Moves the customer to the stage that was tapped. One without a stage gets its deal now.
async fn move_to(
    app: &App,
    caller: &Caller,
    who: &Customer,
    form: &Typed,
) -> Result<Result<(), Refusal>, ErrorCode> {
    let stage: Id = form.stage.parse().map_err(|_| ErrorCode::InvalidInput)?;
    let setup: CrmSetupOutput = call(app, caller, "crm.setup", json!({"of":"deal"})).await?;
    let pipeline = setup
        .pipelines
        .iter()
        .find(|p| p.stages.iter().any(|s| s.id == stage))
        .ok_or(ErrorCode::InvalidInput)?;
    let input = if form.deal.is_empty() {
        let name: String = who.name.chars().take(TITLE).collect();
        let mut input = json!({"id":born(form,"stage"),"expected":Rev::ZERO,"name":name,
                               "pipeline":pipeline.id,"stage":stage,who.of.many():[who.id]});
        if who.private {
            input["scope"] = "private".into();
        }
        input
    } else {
        let id: Id = form.deal.parse().map_err(|_| ErrorCode::InvalidInput)?;
        // Only a deal of this customer is moved from its page.
        let known = deals(app, caller, who, &setup).await?;
        let deal = known
            .iter()
            .find(|d| d.id == id)
            .ok_or(ErrorCode::NotFound)?;
        if deal.stage == stage {
            return Ok(Ok(()));
        }
        let rev: u64 = form.rev.parse().map_err(|_| ErrorCode::InvalidInput)?;
        json!({"id":id,"expected":rev.to_string(),"stage":stage})
    };
    match save(app, caller, form, "stage", "deal.save", input).await {
        Ok(()) => Ok(Ok(())),
        Err(code) => refusal(code),
    }
}

async fn press(
    State(app): AppRef,
    Path((kind, id)): Path<(String, String)>,
    request: Request,
) -> Response {
    let run = async {
        // What the address names is said only after the sign-in, so that the door for every yes is
        // asked first.
        let known = named(&kind, &id);
        let here = known.map_or_else(|_| HOME.to_owned(), |(of, id)| path(of, id));
        let (mut parts, form) = submitted_as::<Typed>(&app, request).await?;
        let again = async |caller: &Caller, status: u16, message: String| {
            let (of, id) = known?;
            let who = customer(&app, caller, of, id).await?;
            let view = View {
                status: Some(status),
                message: (!message.is_empty()).then_some(message),
                typed: Some(&form),
                ..View::default()
            };
            customer_page(&app, caller, &who, view).await
        };
        let Some(caller) = person(&app, &parts).await? else {
            let door = SignIn {
                kept: form.kept(),
                ..front(&here)
            };
            let draw =
                async |caller: &Caller, message: &str| again(caller, 200, message.to_owned()).await;
            return back_in(&app, &mut parts, &form.login(), door, draw).await;
        };
        let (of, id) = known?;
        if !on(&app, &caller).await {
            return Ok(switched_off());
        }
        // The customer first: what is hidden from somebody stays the same answer for every press.
        let who = customer(&app, &caller, of, id).await?;
        if !csrf_valid(&app, &holder(&caller), &here, &form.csrf) {
            let message = t!("phone.this_page_was_open_too").to_owned();
            return again(&caller, 403, message).await;
        }
        let done = if !form.stage.is_empty() {
            move_to(&app, &caller, &who, &form).await?
        } else if form.action == "log" {
            log(&app, &caller, &who, &form).await?
        } else if form.action == "step" {
            add_step(&app, &caller, &who, &form).await?
        } else {
            return Err(ErrorCode::InvalidInput);
        };
        match done {
            Ok(()) => Ok(redirect(&format!("{here}?ok=saved"))),
            Err((status, message)) => again(&caller, status, message).await,
        }
    };
    run.await.unwrap_or_else(unread)
}
