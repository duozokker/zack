//! Deals and their way through a pipeline.
//!
//! A deal is in one stage. `state` says what that stage is, so that nobody has to read the pipeline
//! to count what was won. Every move is a line in `deal_moves`, and what the stage does by itself
//! happens in the same commit.
use super::hand::{by_hand, put_back};
use super::query::{Query, Setup};
use super::{links, setup};
use crate::access::{
    Cursor, Get, Viewer, accountable, cited, db, json, now, object, page_size, person, refuse,
    rows_by_id, unjson, visible, wire, wrong,
};
use crate::contacts::{maybe, some, values};
use crate::projects::{guard, labels, projects};
use crate::sync::{Audience, Frame, bump_epoch, diff};
use crate::{Call, Tx, deal_visible, human_of};
use chrono::{Datelike, Days, Months};
use sha2::{Digest, Sha256};
use sqlx::{Row, postgres::PgRow};
use std::collections::BTreeSet;
use zack_proto::{ErrorCode::*, crm_fields, rules, *};

/// These have a rule of their own, or every deal has them anyway.
const FIXED: &[&str] = &["name", "stage", "pipeline", "currency", "scope"];

/// Whether a stage can ask for this field of every deal.
pub(crate) fn needed(name: &str) -> bool {
    let field = crm_fields::find(CrmKind::Deal, name, &[]);
    !FIXED.contains(&name) && field.is_some_and(|f| f.edits())
}
/// What a stage can set by itself. Never the stage: nothing happens in a chain.
fn sets(name: &str) -> bool {
    let field = crm_fields::find(CrmKind::Deal, name, &[]);
    needed(name) && !field.is_some_and(|f| matches!(f.holds(), crm_fields::Holds::Many(_)))
}
/// Whether a stage can put this value there.
pub(crate) fn settable(field: &str, value: &FieldValue) -> bool {
    let blank = serde_json::json!({"id":Id::nil(),"expected":"0"});
    sets(field)
        && unjson(blank)
            .and_then(|blank| set(&blank, field, value))
            .and_then(|set| Input::DealSave(Box::new(set)).validate())
            .is_ok()
}
/// The save with this value in it, as if it had been sent.
fn set(input: &DealSaveInput, field: &str, value: &FieldValue) -> Result<DealSaveInput, ErrorCode> {
    let mut all = json(input)?;
    all[field] = match value {
        // A number of the settings is never a float, and the types of a deal are whole.
        FieldValue::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
        value => json(value)?,
    };
    serde_json::from_value(all).map_err(|_| InvalidInput)
}

// ---- Reading ----

fn deal(row: &PgRow) -> Result<Deal, ErrorCode> {
    Ok(Deal {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        cents: row.get("cents"),
        currency: row.get("currency"),
        pipeline: row.get("pipeline_id"),
        stage: row.get("stage_id"),
        close_on: row.get("close_on"),
        owner: row.get("owner_id"),
        companies: some(row.get("companies")),
        contacts: some(row.get("contacts")),
        priority: maybe(row, "priority")?,
        kind: maybe(row, "kind")?,
        probability: row.get::<Option<i16>, _>("probability").map(|p| p as u8),
        next: row.get("next"),
        about: row.get("about"),
        reason: row.get("reason"),
        project: row.get("project_id"),
        labels: some(row.get("labels")),
        fields: values(row)?,
        source: row.get("source"),
        position: row.get("position"),
        stage_since: row.get("stage_since"),
        closed: row.get("closed_at"),
        last: row.get("last_at"),
        contacted: row.get("contacted_at"),
        scope: row.code("scope")?,
        creator: row.get("creator_id"),
        created: row.get("created_at"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
        kept: None,
    })
}
/// Those of the deals that this viewer sees, archived ones as well.
pub(crate) async fn deals(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Deal>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT d.* FROM deals d WHERE d.workspace_id=$1 AND d.id=ANY($5) AND ",
        deal_visible!(),
        " ORDER BY d.id"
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
    .map(deal)
    .collect()
}
/// Whoever they belong to, for the frame of the running commit.
pub(crate) async fn stored(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Deal>, ErrorCode> {
    let sql = "SELECT * FROM deals WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(deal).collect()
}
pub(crate) async fn audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
) -> Result<Audience, ErrorCode> {
    match stored(tx, workspace, &[id]).await?.pop() {
        Some(d) => links::circle(tx, workspace, d.scope, d.creator).await,
        None => Ok(Audience::default()),
    }
}

/// The stage `s` of deal `d`, and how likely the deal is there: its own percentage, or the one of
/// the stage. `rules::probability` says the same.
#[macro_export]
macro_rules! deal_stage {
    () => {
        "JOIN crm_pipelines p ON p.workspace_id=d.workspace_id AND p.id=d.pipeline_id
         CROSS JOIN LATERAL (SELECT (x->>'probability')::int AS probability
           FROM jsonb_array_elements(p.stages) x WHERE (x->>'id')::uuid=d.stage_id) s"
    };
}
/// Whole cents of what deal `d` is worth, times how likely it is, for this SQL of its percentage as
/// a whole number. Exact and rounded once for each deal, like `rules::weighted`.
#[macro_export]
macro_rules! deal_weighted {
    ($percent:literal) => {
        concat!("round(d.cents*", $percent, "/100.0)")
    };
}

pub async fn deal_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: DealListInput,
) -> Result<DealListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let mut asked = json(&input)?;
    if let Some(asked) = asked.as_object_mut() {
        asked.retain(|name, _| name != "cursor" && name != "limit");
    }
    let cursors = Cursor::new(call.auth, &("deal.list", asked))?;
    let after = cursors.read(input.cursor.as_deref())?;
    let setup = Setup::load(tx, &viewer).await?;
    let (rules, sort) = (input.rules.as_ref(), input.sort.as_deref());
    let text = input.text.as_deref();
    let mut q = Query::new(CrmKind::Deal, rules, sort, text, &viewer, &setup)?;
    // What an agent looks after belongs to its person.
    let owner = match input.owner {
        Some(owner) => Some(keeper(tx, viewer.workspace, owner).await?),
        None => None,
    };
    for (column, id) in [
        ("d.id", input.id),
        ("d.pipeline_id", input.pipeline),
        ("d.stage_id", input.stage),
        ("d.owner_id", owner),
    ] {
        if let Some(id) = id {
            let id = q.bind(id);
            q.and(format!("{column}={id}"));
        }
    }
    for (column, id) in [
        ("d.companies", input.company),
        ("d.contacts", input.contact),
    ] {
        if let Some(id) = id {
            let id = q.bind(id);
            q.and(format!("{column} @> ARRAY[{id}::uuid]"));
        }
    }
    if let Some(state) = &input.state {
        let state = q.bind(wire(state));
        q.and(format!("d.state={state}"));
    }
    if let Some(days) = input.quiet_days {
        q.quiet(days);
    }
    // Naming a deal finds it either way.
    match input.archived.or(input.id.is_none().then_some(false)) {
        Some(true) => q.and("d.archived_at IS NOT NULL"),
        Some(false) => q.and("d.archived_at IS NULL"),
        None => {}
    }
    // One stage stands as on the board.
    if input.stage.is_some() && sort.is_none_or(<[_]>::is_empty) {
        q.by("d.position", "float8");
    }
    let weighted = q.field("weighted")?;
    let columns = format!(
        "d.stage_id,d.currency,count(*) AS count,COALESCE(sum(d.cents),0)::bigint AS cents,
         COALESCE(sum(({weighted})::bigint),0)::bigint AS weighted"
    );
    let mut sums = Vec::new();
    for row in q.all(tx, &columns, "GROUP BY 1,2 ORDER BY 2").await? {
        sums.push(DealSum {
            stage: row.get("stage_id"),
            currency: row.get("currency"),
            count: count(row.get("count"))?,
            cents: row.get("cents"),
            weighted: row.get("weighted"),
        });
    }
    let order: Vec<Id> = rules::stages(&setup.pipelines).map(|s| s.id).collect();
    sums.sort_by_key(|sum| order.iter().position(|s| *s == sum.stage));
    let page = q.page(tx, "d.*", limit, after).await?;
    Ok(DealListOutput {
        items: page.rows.iter().map(deal).collect::<Result<_, _>>()?,
        cursor: page.next.map(|p| cursors.write(&p)).transpose()?,
        total_count: sums.iter().map(|s| s.count).sum(),
        sums,
    })
}
pub(crate) fn count(n: i64) -> Result<u32, ErrorCode> {
    n.try_into().map_err(|_| Unavailable)
}

// ---- Saving ----

fn last_of_month(day: Date) -> Option<Date> {
    let first = day.with_day(1)?.checked_add_months(Months::new(1))?;
    first.pred_opt()
}
fn state_of(pipelines: &[Pipeline], deal: &Deal) -> StageKind {
    // A deal always has its stage: `setup` lets none go that is in use.
    rules::stage(deal, pipelines).map_or(StageKind::Open, |s| s.kind)
}

/// Where the deal goes. A stage says its pipeline, a pipeline alone means its first open stage, and
/// a new deal starts in the first pipeline.
fn place<'a>(
    all: &'a [Pipeline],
    input: &DealSaveInput,
    old: Option<&Deal>,
) -> Result<(&'a Pipeline, &'a DealStage), ErrorCode> {
    let pipeline = |id: Id| all.iter().find(|p| p.id == id);
    let begin = |p: &'a Pipeline| {
        let first = p.stages.iter().find(|s| s.kind == StageKind::Open);
        first.map(|s| (p, s)).ok_or(Unavailable)
    };
    if let Some(stage) = input.stage {
        let mut each = all
            .iter()
            .flat_map(|p| p.stages.iter().map(move |s| (p, s)));
        let found = each.find(|(_, s)| s.id == stage);
        return found
            .filter(|(p, _)| input.pipeline.is_none_or(|id| id == p.id))
            .ok_or_else(|| wrong("stage"));
    }
    match (input.pipeline, old) {
        (Some(id), old) if old.is_none_or(|o| o.pipeline != id) => {
            begin(pipeline(id).ok_or_else(|| wrong("pipeline"))?)
        }
        (_, Some(old)) => {
            let p = pipeline(old.pipeline).ok_or(Unavailable)?;
            let s = p.stages.iter().find(|s| s.id == old.stage);
            Ok((p, s.ok_or(Unavailable)?))
        }
        (_, None) => begin(all.iter().find(|p| !p.archived).ok_or(Unavailable)?),
    }
}

/// The person behind this member. Whoever nobody knows stays as they are and is refused later.
pub(crate) async fn keeper(tx: &mut Tx<'_>, workspace: Id, member: Id) -> Result<Id, ErrorCode> {
    match accountable(tx, workspace, member).await {
        Err(NotFound) => Ok(member),
        found => found,
    }
}

/// The clocks of a deal when a save is taken back.
struct Past {
    closed: Option<Time>,
    since: Time,
}

pub async fn deal_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: DealSaveInput,
) -> Result<DealSaveOutput, ErrorCode> {
    save(tx, call, input, None).await
}

/// Takes one save back. The stage, the closing and the reason come back as they were, with a line
/// about the way back. Nothing that a stage does happens again, and what it did for this move goes
/// as well. The answer is what of it stays.
pub(crate) async fn undo(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
    original: &Event,
) -> Result<Vec<Ref>, ErrorCode> {
    let changes = &original.changes[..];
    let held = deals(tx, viewer, &[id]).await?.pop();
    let held = held.ok_or(StaleRevision)?;
    let current = json(&held)?;
    if changes
        .iter()
        .any(|c| c.field == "name" && c.before.is_none())
    {
        if held.rev != Rev::from(1) {
            return Err(StaleRevision);
        }
        let gone = serde_json::json!({"id":id,"expected":held.rev,"archived":true});
        let past = Past {
            closed: held.closed,
            since: held.stage_since,
        };
        save(tx, call, unjson(gone)?, Some(past)).await?;
        return unact(tx, call, viewer, original).await;
    }
    // Others change these beside a save: the place on the board, and what happened since.
    let beside = ["position", "stage_since", "last", "contacted"];
    let own = changes.iter().filter(|c| !beside.contains(&&*c.field));
    let own: Vec<Change> = own.cloned().collect();
    let old = crate::audit::reverted(current.clone(), &own)?;
    let mut back = put_back(&current, &old, &own);
    let was = |field: &str| changes.iter().find(|c| c.field == field);
    if let Some(place) = was("position")
        && place.after.as_ref() == Some(&current["position"])
    {
        back["position"] = place.before.clone().ok_or(Unavailable)?;
    }
    let since = was("stage_since").and_then(|c| c.before.clone());
    let past = Past {
        closed: old.get("closed").cloned().map(unjson).transpose()?,
        since: match since.filter(|_| was("stage").is_some()) {
            Some(since) => unjson(since)?,
            None => held.stage_since,
        },
    };
    save(tx, call, unjson(back)?, Some(past)).await?;
    unact(tx, call, viewer, original).await
}

async fn save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: DealSaveInput,
    past: Option<Past>,
) -> Result<Deal, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = viewer.workspace;
    let before = stored(tx, workspace, &[input.id]).await?.pop();
    // Somebody else's private deal looks missing, whatever revision was expected.
    if before.is_some() && !visible(tx, &viewer, "deal", input.id).await? {
        return Err(NotFound);
    }
    let old = before.as_ref();
    guard(input.expected, old.map(|d| d.rev))?;
    setup::first_use(tx, workspace).await?;
    let known = Setup::load(tx, &viewer).await?;
    let all = &known.pipelines;
    let (pipeline, stage) = place(all, &input, old)?;
    let moved = old.is_none_or(|d| d.stage != stage.id);
    let enters = moved && past.is_none();
    if enters && pipeline.archived {
        return Err(refuse(
            InvalidTransition,
            format!("The pipeline {} is archived.", pipeline.name),
            "Bring it back first, or name a stage of another one.",
        ));
    }
    // What was sent is somebody's word. Everything else follows from it.
    let sent = named(&json(&input)?);
    let mut input = input;
    if let Some(owner) = input.owner.flatten() {
        input.owner = Some(Some(keeper(tx, workspace, owner).await?));
    }
    let start = old.map(json).transpose()?.unwrap_or_default();
    let theirs: Vec<String> = match old {
        Some(_) => {
            sqlx::query_scalar("SELECT unnest(by_hand) FROM deals WHERE workspace_id=$1 AND id=$2")
                .bind(workspace)
                .bind(input.id)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?
        }
        None => vec![],
    };
    let (mut set_here, mut kept) = (vec![], vec![]);
    for action in stage.on_enter.iter().flatten().filter(|_| enters) {
        if let StageAction::Set { field, value } = action
            && !sent.contains(&**field)
        {
            let own = field.strip_prefix("fields.");
            let person = own.map_or(&**field == "owner", |key| {
                let mut all = known.fields.iter();
                all.any(|f| f.of == CrmKind::Deal && f.key == key && f.r#type == FieldType::Person)
            });
            if person && !there(tx, workspace, value).await? {
                continue;
            }
            // A stage fills blanks and changes what nobody wrote by hand.
            let held = match own {
                Some(key) => start.get("fields").and_then(|f| f.get(key)),
                None => start.get(&**field),
            };
            let word = held.filter(|v| !v.is_null() && theirs.iter().any(|t| *t == **field));
            if let Some(word) = word {
                if !alike(word, &json(value)?) {
                    kept.push(field.to_string());
                }
                continue;
            }
            set_here.push(field.to_string());
            input = match field.strip_prefix("fields.") {
                Some(key) => {
                    let all = input.fields.get_or_insert_default();
                    all.insert(key.to_owned(), Some(value.clone()));
                    input
                }
                None => set(&input, field, value)?,
            };
        }
    }
    let scope = input.scope.or(old.map(|d| d.scope));
    let scope = scope.unwrap_or(Scope::Workspace);
    let turned = old.is_none_or(|d| d.scope != scope);
    allowed(tx, &viewer, old, scope).await?;

    let state = stage.kind;
    let was = old.map(|d| state_of(all, d));
    let open = state == StageKind::Open;
    let same = was == Some(state);
    let time = now(tx).await?;
    let today = crate::time::day_in(tx, time, &known.zone).await?;
    let text = |new: Option<Option<String>>, old: Option<&Option<String>>| match new {
        Some(new) => new,
        None => old.cloned().flatten(),
    };
    let close_on = match input.close_on {
        Some(day) => day,
        None if old.is_none() => last_of_month(today),
        None => old.and_then(|d| d.close_on),
    };
    let reason = input.reason.map(|r| r.and_then(Short::filled));
    if open && past.is_none() && matches!(reason, Some(Some(_))) {
        return Err(refuse(
            InvalidInput,
            "This deal is open, so there is no reason why it was won or lost.".into(),
            "Send reason together with a stage that is won or lost.",
        ));
    }
    // The day changes when a deal closes and when somebody sends another one. For whoever edits it
    // somewhere else it may still be yesterday.
    let settled = same && close_on.is_some() && old.is_some_and(|d| d.close_on == close_on);
    // Ported from `applyStatusTransition` in `src/features/deals/statusTransition.ts` of warpdrive
    // (MIT, 0040c18f): the first closing stays, and reopening clears it and the reason.
    let closed = match (&past, old) {
        _ if open => None,
        (Some(past), _) => past.closed.or(Some(time)),
        (None, Some(old)) if same => old.closed,
        _ => Some(time),
    };
    let reason = match reason {
        _ if open => None,
        Some(new) => new,
        None if same => old.and_then(|d| d.reason.clone()),
        None => None,
    };
    let fresh = old.is_none() && viewer.human;
    let own = input.fields.as_ref();
    let held = old.and_then(|d| d.fields.as_ref());
    let own = setup::own_fields(tx, workspace, CrmKind::Deal, own, held, fresh).await?;
    let currency = match input.currency.map(|c| c.to_string()) {
        Some(new) => new,
        None => match old {
            Some(old) => old.currency.clone(),
            None => {
                setup::settings(tx, workspace)
                    .await?
                    .ok_or(Unavailable)?
                    .currency
            }
        },
    };
    // Whose private deal it is. Nobody else learns from the places of the others that it is there.
    let creator = old.map_or(viewer.actor, |d| d.creator);
    let alone = match scope {
        Scope::Private => Some(accountable(tx, workspace, creator).await?),
        Scope::Workspace => None,
    };
    let position = match input.position {
        Some(position) => position,
        None if moved => top(tx, workspace, stage.id, input.id, alone).await?,
        None => old.map_or(0.0, |d| d.position),
    };
    let name = input.name.map(|n| n.to_string());
    let deal = Deal {
        id: input.id,
        rev: old.map_or(Rev::from(1), |d| d.rev),
        name: name
            .or(old.map(|d| d.name.clone()))
            .ok_or_else(|| wrong("name"))?,
        cents: input.cents.unwrap_or(old.and_then(|d| d.cents)),
        currency,
        pipeline: pipeline.id,
        stage: stage.id,
        // A closed deal closed today or earlier.
        close_on: match close_on {
            _ if open || past.is_some() || settled => close_on,
            Some(day) if day <= today => Some(day),
            _ => Some(today),
        },
        owner: match input.owner {
            Some(owner) => owner,
            None => old.map_or(Some(viewer.owner), |d| d.owner),
        },
        companies: input.companies.or(old.and_then(|d| d.companies.clone())),
        contacts: input.contacts.or(old.and_then(|d| d.contacts.clone())),
        priority: input
            .priority
            .unwrap_or(old.and_then(|d| d.priority))
            .filter(|p| *p != Priority::None),
        kind: input.kind.unwrap_or(old.and_then(|d| d.kind)),
        // What is closed is as sure as its stage.
        probability: input
            .probability
            .unwrap_or(old.and_then(|d| d.probability))
            .filter(|_| open),
        next: text(
            input.next.map(|n| n.and_then(Short::filled)),
            old.map(|d| &d.next),
        ),
        about: text(
            input.about.map(|n| n.and_then(Short::filled)),
            old.map(|d| &d.about),
        ),
        reason,
        project: input.project.unwrap_or(old.and_then(|d| d.project)),
        labels: input.labels.or(old.and_then(|d| d.labels.clone())),
        fields: (!own.is_empty()).then_some(own),
        source: old.and_then(|d| d.source.clone()),
        position,
        stage_since: match (&past, old) {
            (Some(past), _) => past.since,
            (None, Some(old)) if !moved => old.stage_since,
            _ => time,
        },
        closed,
        last: old.and_then(|d| d.last),
        contacted: old.and_then(|d| d.contacted),
        scope,
        creator,
        created: old.map_or(time, |d| d.created),
        archived: input.archived.unwrap_or(old.is_some_and(|d| d.archived)),
        kept: None,
    };
    check(tx, &viewer, old, &deal).await?;
    if enters {
        complete(&viewer, &known, stage, &deal)?;
    }
    let mut derived = named(&start);
    derived.extend(named(&json(&deal)?));
    // What was there before is nobody's new word.
    derived.retain(|name| past.is_some() || !sent.contains(name));
    let derived: Vec<&str> = derived.iter().map(String::as_str).collect();
    let told = input.told == Some(true);
    let versions = (&start, &deal);
    let mut hand = by_hand(tx, &viewer, ("deal", deal.id), versions, told, &derived).await?;
    hand.retain(|name| !set_here.contains(name));

    let mut frame = Frame::default();
    let row = write(tx, workspace, &deal, state, &hand).await?;
    let mut saved = self::deal(&row)?;
    if moved {
        let acts = enters && stage.on_enter.as_ref().is_some_and(|all| !all.is_empty());
        sqlx::query(
            "INSERT INTO deal_moves(workspace_id,deal_id,from_pipeline,from_stage,pipeline_id,stage_id,state,at,actor_id,acted)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(workspace)
        .bind(saved.id)
        .bind(old.map(|d| d.pipeline))
        .bind(old.map(|d| d.stage))
        .bind(saved.pipeline)
        .bind(saved.stage)
        .bind(wire(&state))
        .bind(time)
        .bind(viewer.actor)
        .bind(acts)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    let placed = turned || old.is_none_or(|d| d.position != saved.position);
    if placed && crowded(tx, workspace, &saved, alone).await? {
        renumber(tx, workspace, &saved, alone, &mut frame).await?;
        saved = stored(tx, workspace, &[saved.id])
            .await?
            .pop()
            .ok_or(Unavailable)?;
    }
    let fate = old.is_some_and(|b| b.archived != saved.archived);
    if old.is_some() && turned || fate && cited(tx, workspace, "deal", saved.id).await? {
        bump_epoch(tx, workspace).await?;
    }
    // The stricter of both audiences keeps what was private out of the shared history.
    let strict = old.filter(|b| b.scope == Scope::Private).unwrap_or(&saved);
    let audience = links::circle(tx, workspace, strict.scope, strict.creator).await?;
    let subject = object("deal", saved.id);
    let start = old.map(json).transpose()?;
    let changes = diff(&subject, start.as_ref(), Some(&json(&saved)?));
    let event = frame.event("deal.save", vec![subject], changes, true, audience.clone());
    frame.upsert("deal", saved.id, saved.rev);
    let linked = old.is_none_or(|d| d.companies != saved.companies || d.contacts != saved.contacts);
    if past.is_none() && !saved.archived && (moved || linked) {
        lift(tx, workspace, &saved, state, &mut frame).await?;
    }
    if old.is_some() && turned {
        super::notes::turned(tx, workspace, &mut frame, "deal", saved.id).await?;
        if saved.scope == Scope::Private {
            links::loosen(tx, workspace, &mut frame, "deal", saved.id, &audience).await?;
        }
    }
    frame.stage(tx, call.auth).await?;
    if old.is_some() && turned && saved.scope == Scope::Private {
        untell(tx, workspace, saved.id).await?;
    }
    if enters {
        act(tx, call, &viewer, stage, &saved, today, event).await?;
    }
    saved.kept = (!kept.is_empty()).then_some(kept);
    Ok(saved)
}
/// Whether the person that a stage names is still here. Without them the deal goes on as it is.
async fn there(tx: &mut Tx<'_>, workspace: Id, value: &FieldValue) -> Result<bool, ErrorCode> {
    let FieldValue::Text(id) = value else {
        return Ok(true);
    };
    match person(tx, workspace, id.parse().map_err(|_| InvalidInput)?).await {
        Ok(_) => Ok(true),
        Err(NotFound) => Ok(false),
        Err(e) => Err(e),
    }
}
/// Whether two values are the same, whatever way a number is written.
fn alike(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    a == b || a.as_f64().is_some_and(|n| b.as_f64() == Some(n))
}
/// The names of the fields that are there, own ones as `fields.key`.
fn named(value: &serde_json::Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (name, value) in value.as_object().into_iter().flatten() {
        match value.as_object().filter(|_| name == "fields") {
            Some(own) => names.extend(own.keys().map(|key| format!("fields.{key}"))),
            None => drop(names.insert(name.clone())),
        }
    }
    names
}

/// Who may write this deal, and who decides for whom it is. The same rules as for a contact.
async fn allowed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: Option<&Deal>,
    scope: Scope,
) -> Result<(), ErrorCode> {
    let workspace = viewer.workspace;
    if let Some(owner) = old.and_then(|d| d.owner).filter(|_| !viewer.human)
        && accountable(tx, workspace, owner).await? != viewer.owner
    {
        return Err(refuse(
            Forbidden,
            "An agent changes only deals of its own person and ones without an owner.".into(),
            "Leave a note on the deal with note.save.",
        ));
    }
    if let Some(old) = old.filter(|d| d.scope != scope) {
        let owner = accountable(tx, workspace, old.creator).await?;
        if !viewer.decides_audience(owner) {
            return Err(refuse(
                Forbidden,
                "Only whoever added a deal decides who sees it.".into(),
                "Ask them to change it.",
            ));
        }
    }
    // An agent that reads nothing private would lock itself out of what it wrote.
    let hides = scope == Scope::Private && old.is_none_or(|d| d.scope != scope);
    if hides && !viewer.delegated {
        return Err(Forbidden);
    }
    Ok(())
}
/// Everything a deal names is there, and nobody learns of something private through it.
async fn check(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: Option<&Deal>,
    new: &Deal,
) -> Result<(), ErrorCode> {
    let workspace = viewer.workspace;
    if new
        .cents
        .is_some_and(|c| !(-setup::MOST..=setup::MOST).contains(&c))
    {
        return Err(wrong("cents"));
    }
    if let Some(project) = new
        .project
        .filter(|p| old.and_then(|d| d.project) != Some(*p))
        && projects(tx, workspace, &[project]).await?.is_empty()
    {
        return Err(wrong("project"));
    }
    let known = old.and_then(|d| d.labels.as_deref()).unwrap_or_default();
    let added = new.labels.iter().flatten().filter(|l| !known.contains(l));
    let added: Vec<Id> = added.copied().collect();
    if !added.is_empty() && labels(tx, workspace, &added).await?.len() != added.len() {
        return Err(wrong("labels"));
    }
    let private = new.scope == Scope::Private;
    let turned = old.is_none_or(|d| d.scope != new.scope);
    if let Some(owner) = new.owner {
        let given = old.and_then(|d| d.owner) != Some(owner);
        if given && person(tx, workspace, owner).await.is_err() {
            return Err(wrong("owner"));
        }
        // Nobody looks after a deal that is hidden from them.
        if private
            && (given || turned)
            && accountable(tx, workspace, owner).await?
                != accountable(tx, workspace, new.creator).await?
        {
            return Err(refuse(
                InvalidTransition,
                "A private deal can only belong to the person who added it.".into(),
                "Make them the owner first, or keep the deal shared.",
            ));
        }
    }
    // What was named before is only asked again when more people get to see it.
    let again = old.is_none_or(|d| d.archived && !new.archived) || turned && !private;
    let fresh = |now: &Option<Vec<Id>>, before: Option<&Option<Vec<Id>>>| {
        let before = before.and_then(|b| b.as_deref()).unwrap_or_default();
        let now = now.iter().flatten().copied();
        some(now.filter(|id| again || !before.contains(id)).collect())
    };
    let contacts = About {
        contacts: fresh(&new.contacts, old.map(|d| &d.contacts)),
        ..About::default()
    };
    links::fits(tx, viewer, Some(new.scope), &contacts, "contacts").await?;
    let companies = About {
        companies: fresh(&new.companies, old.map(|d| &d.companies)),
        ..About::default()
    };
    links::fits(tx, viewer, Some(new.scope), &companies, "companies").await?;
    if old.is_some() && turned && private {
        links::unnamed(tx, workspace, "deal", new.id).await?;
    }
    Ok(())
}
/// A stage can ask for fields. All that are missing are named at once.
fn complete(
    viewer: &Viewer,
    known: &Setup,
    stage: &DealStage,
    deal: &Deal,
) -> Result<(), ErrorCode> {
    let needs = stage.needs.iter().flatten().map(|n| &**n);
    let seen = rules::Seen {
        me: viewer.owner,
        now: known.now,
        zone: &chrono::Utc,
        fields: &known.fields,
        pipelines: &known.pipelines,
        others: &(),
    };
    let mut missing = rules::missing(needs, deal.into(), &seen);
    // Of these two the record always has a value in a rule: none of its own is what is missing here.
    let asks = |name: &str| stage.needs.iter().flatten().any(|n| &**n == name);
    if asks("probability") && deal.probability.is_none() && stage.kind == StageKind::Open {
        missing.push("probability");
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(refuse(
        InvalidInput,
        format!("The stage {} needs {}.", &*stage.name, missing.join(", ")),
        "Ask for what you do not know, and send it in the same save.",
    ))
}
async fn write(
    tx: &mut Tx<'_>,
    workspace: Id,
    deal: &Deal,
    state: StageKind,
    hand: &[String],
) -> Result<PgRow, ErrorCode> {
    let list = |ids: &Option<Vec<Id>>| ids.clone().unwrap_or_default();
    sqlx::query(
        "INSERT INTO deals AS d(workspace_id,id,creator_id,name,cents,currency,pipeline_id,stage_id,state,close_on,owner_id,
           companies,contacts,priority,kind,probability,next,about,reason,project_id,labels,fields,position,stage_since,
           closed_at,scope,archived_at,by_hand)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,
           CASE WHEN $27 THEN now() END,$28)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,cents=excluded.cents,currency=excluded.currency,
           pipeline_id=excluded.pipeline_id,stage_id=excluded.stage_id,state=excluded.state,close_on=excluded.close_on,
           owner_id=excluded.owner_id,companies=excluded.companies,contacts=excluded.contacts,priority=excluded.priority,
           kind=excluded.kind,probability=excluded.probability,next=excluded.next,about=excluded.about,reason=excluded.reason,
           project_id=excluded.project_id,labels=excluded.labels,fields=excluded.fields,position=excluded.position,
           stage_since=excluded.stage_since,closed_at=excluded.closed_at,scope=excluded.scope,by_hand=excluded.by_hand,
           archived_at=CASE WHEN $27 THEN COALESCE(d.archived_at,now()) END,rev=d.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(deal.id)
    .bind(deal.creator)
    .bind(&deal.name)
    .bind(deal.cents)
    .bind(&deal.currency)
    .bind(deal.pipeline)
    .bind(deal.stage)
    .bind(wire(&state))
    .bind(deal.close_on)
    .bind(deal.owner)
    .bind(list(&deal.companies))
    .bind(list(&deal.contacts))
    .bind(deal.priority.as_ref().map(wire))
    .bind(deal.kind.as_ref().map(wire))
    .bind(deal.probability.map(i16::from))
    .bind(&deal.next)
    .bind(&deal.about)
    .bind(&deal.reason)
    .bind(deal.project)
    .bind(list(&deal.labels))
    .bind(json(&deal.fields.clone().unwrap_or_default())?)
    .bind(deal.position)
    .bind(deal.stage_since)
    .bind(deal.closed)
    .bind(wire(&deal.scope))
    .bind(deal.archived)
    .bind(hand)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

// ---- The order on the board ----

// Ported from `backend/common/kanban.py` of Django-CRM (MIT, 79119dac): cards stand a stride apart,
// and a column gets new numbers before two of them are too close to put a third one between.
const STRIDE: f64 = 1000.0;
const CLOSE: f64 = 0.00001;

/// Row filter for deal alias `d`: the shared ones, and with a person in `$3` their private ones too.
/// A shared deal stands among shared ones only, or its place would tell of others.
macro_rules! beside {
    () => {
        concat!(
            "d.workspace_id=$1 AND d.stage_id=$2 AND (d.scope='workspace' OR $3::uuid=",
            human_of!("d.workspace_id", "d.creator_id"),
            ")"
        )
    };
}

/// The place above all others of a stage.
async fn top(
    tx: &mut Tx<'_>,
    workspace: Id,
    stage: Id,
    but: Id,
    alone: Option<Id>,
) -> Result<f64, ErrorCode> {
    let first: Option<f64> = sqlx::query_scalar(concat!(
        "SELECT min(d.position) FROM deals d WHERE d.id<>$4 AND ",
        beside!()
    ))
    .bind(workspace)
    .bind(stage)
    .bind(alone)
    .bind(but)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(first.map_or(0.0, |p| p - STRIDE))
}
/// Whether another deal of the stage is too close to put one between.
async fn crowded(
    tx: &mut Tx<'_>,
    workspace: Id,
    deal: &Deal,
    alone: Option<Id>,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM deals d WHERE d.id<>$4 AND abs(d.position-$5)<$6 AND ",
        beside!(),
        ")"
    ))
    .bind(workspace)
    .bind(deal.stage)
    .bind(alone)
    .bind(deal.id)
    .bind(deal.position)
    .bind(CLOSE)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// The id, the new revision, whether it is private, and who made it.
pub(crate) type Follows = (Id, i64, bool, Id);
/// Records that changed only with something else. Each is news for those who see it.
pub(crate) async fn follow(
    tx: &mut Tx<'_>,
    workspace: Id,
    kind: &str,
    rows: Vec<Follows>,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    for (id, rev, private, creator) in rows {
        let scope = match private {
            true => Scope::Private,
            false => Scope::Workspace,
        };
        let audience = links::circle(tx, workspace, scope, creator).await?;
        frame.follow(kind, id, Rev::new(rev)?, audience);
    }
    Ok(())
}
/// New places around `saved`, the deal of the running save, which has its new revision already.
///
/// For a shared deal all shared ones of the stage get new numbers, and private ones keep their
/// neighbours. For a private one only those private ones move that stand with it between two shared
/// ones, because everybody would see the others move.
async fn renumber(
    tx: &mut Tx<'_>,
    workspace: Id,
    saved: &Deal,
    alone: Option<Id>,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    let all: Vec<(Id, f64, bool)> = sqlx::query_as(concat!(
        "SELECT d.id,d.position,d.scope='private' FROM deals d WHERE ($3::uuid IS NULL AND d.workspace_id=$1 AND d.stage_id=$2 OR ",
        beside!(),
        ") ORDER BY d.position,d.id"
    ))
    .bind(workspace)
    .bind(saved.stage)
    .bind(alone)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let places = match alone {
        None => spread(&all),
        Some(_) => squeezed(&all, saved.id),
    };
    let (ids, places): (Vec<Id>, Vec<f64>) = places.into_iter().unzip();
    let mut rows: Vec<Follows> = sqlx::query_as(
        "UPDATE deals d SET position=n.place,updated_at=now(),rev=CASE WHEN d.id=$4 THEN rev ELSE rev+1 END
         FROM unnest($2::uuid[],$3::float8[]) n(id,place) WHERE d.workspace_id=$1 AND d.id=n.id AND d.position<>n.place
         RETURNING d.id,d.rev,d.scope='private',d.creator_id",
    )
    .bind(workspace)
    .bind(ids)
    .bind(places)
    .bind(saved.id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    rows.retain(|row| row.0 != saved.id);
    follow(tx, workspace, "deal", rows, frame).await
}
/// The shared ones a stride apart, and each private one where it was between its neighbours. `all` is
/// in its order, with whether each is private.
fn spread(all: &[(Id, f64, bool)]) -> Vec<(Id, f64)> {
    let shared: Vec<f64> = all.iter().filter(|d| !d.2).map(|d| d.1).collect();
    let place = |n: usize| STRIDE * (n + 1) as f64;
    let mut before = 0;
    let each = all.iter().map(|&(id, at, private)| {
        let to = match (private, before) {
            (false, n) => {
                before += 1;
                place(n)
            }
            (true, 0) => match shared.first() {
                Some(next) => place(0) - (next - at),
                None => at,
            },
            (true, n) => match shared.get(n) {
                Some(next) if *next > shared[n - 1] => {
                    let part = (at - shared[n - 1]) / (next - shared[n - 1]);
                    place(n - 1) + STRIDE * part
                }
                Some(_) => place(n - 1),
                None => place(n - 1) + (at - shared[n - 1]),
            },
        };
        (id, to)
    });
    each.collect()
}
/// The private ones around `id`, evenly between the shared ones on both sides.
fn squeezed(all: &[(Id, f64, bool)], id: Id) -> Vec<(Id, f64)> {
    let Some(here) = all.iter().position(|d| d.0 == id) else {
        return vec![];
    };
    let from = all[..here].iter().rposition(|d| !d.2).map_or(0, |n| n + 1);
    let to = all[here..].iter().position(|d| !d.2);
    let to = to.map_or(all.len(), |n| here + n);
    let run = &all[from..to];
    let above = from.checked_sub(1).map(|n| all[n].1);
    let under = all.get(to).map(|d| d.1);
    let (first, step) = match (above, under) {
        (Some(a), Some(b)) => {
            let step = (b - a) / (run.len() + 1) as f64;
            (a + step, step)
        }
        (Some(a), None) => (a + STRIDE, STRIDE),
        (None, Some(b)) => (b - STRIDE * run.len() as f64, STRIDE),
        (None, None) => (STRIDE, STRIDE),
    };
    let each = run.iter().enumerate();
    each.map(|(n, d)| (d.0, first + step * n as f64)).collect()
}

/// Whoever has a deal is an opportunity, and a customer once one is won. It only goes forward, and
/// `other` is somebody's decision. A private deal changes nothing that others see.
async fn lift(
    tx: &mut Tx<'_>,
    workspace: Id,
    deal: &Deal,
    state: StageKind,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    let to = match state {
        StageKind::Won => Lifecycle::Customer,
        _ => Lifecycle::Opportunity,
    };
    for (kind, table, ids) in [
        ("contact", "contacts", &deal.contacts),
        ("company", "companies", &deal.companies),
    ] {
        let Some(ids) = ids else { continue };
        let rows: Vec<Follows> = sqlx::query_as(&format!(
            "WITH way AS (SELECT '{{subscriber,lead,marketing_lead,sales_lead,opportunity,customer,evangelist,other}}'::text[] AS steps)
             UPDATE {table} t SET lifecycle=$3,rev=rev+1,updated_at=now() FROM way WHERE t.workspace_id=$1 AND t.id=ANY($2)
               AND COALESCE(array_position(steps,t.lifecycle),0)<array_position(steps,$3) AND ($4 OR t.scope='private')
             RETURNING t.id,t.rev,t.scope='private',t.creator_id"
        ))
        .bind(workspace)
        .bind(ids)
        .bind(wire(&to))
        .bind(deal.scope == Scope::Workspace)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        follow(tx, workspace, kind, rows, frame).await?;
    }
    Ok(())
}

// ---- What a stage does by itself ----

/// The id of what action `n` of a stage makes for the move of this event. So an undo finds exactly
/// that, whatever else was in the same commit.
fn made(event: Id, n: usize) -> Id {
    let digest = Sha256::digest(format!("{event}/{n}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}
/// Takes back what the stage did for this move, and says what of it stays.
async fn unact(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    original: &Event,
) -> Result<Vec<Ref>, ErrorCode> {
    // As many as one stage has.
    let ids: Vec<Id> = (0..10).map(|n| made(original.id, n)).collect();
    crate::audit::take_back(tx, call, viewer, &ids, original.seq).await
}
/// The news of every stage named the deal. Those who read them may not know it any more.
async fn untell(tx: &mut Tx<'_>, workspace: Id, deal: Id) -> Result<(), ErrorCode> {
    let moves: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM audit_events WHERE workspace_id=$1 AND subjects[1]=$2 AND op='deal.save'",
    )
    .bind(workspace)
    .bind(object("deal", deal).to_string())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let news = moves
        .iter()
        .flat_map(|event| (0..10).map(|n| made(*event, n)));
    crate::requests::hide_told(tx, workspace, &news.collect::<Vec<_>>()).await
}
/// Tasks and news for a deal that just came to a stage. `Set` was part of the save. An admin wrote
/// down that this happens, so nobody is asked, also when an agent moves the deal.
async fn act(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    stage: &DealStage,
    deal: &Deal,
    today: Date,
    event: Id,
) -> Result<(), ErrorCode> {
    let workspace = viewer.workspace;
    let keeper = accountable(tx, workspace, deal.creator).await?;
    for (n, action) in stage.on_enter.iter().flatten().enumerate() {
        match action {
            StageAction::Task {
                title,
                days,
                to,
                task,
            } => {
                let mut assignee = None;
                for who in [*to, deal.owner].into_iter().flatten() {
                    if assignee.is_none() && sees(tx, workspace, deal, keeper, who).await? {
                        assignee = Some(who);
                    }
                }
                // A project that was closed takes no new work.
                let mut project = None;
                if let Some(id) = deal.project {
                    let found = projects(tx, workspace, &[id]).await?.pop();
                    project = found.filter(|p| !p.archived).map(|p| p.id);
                }
                let fields = serde_json::json!({
                    "title": title, "assignee": assignee, "project": project, "scope": deal.scope,
                    "due_on": today.checked_add_days(Days::new((*days).into())),
                    "task": task.unwrap_or(TaskKind::Todo),
                    "about": {"deals": [deal.id], "companies": deal.companies, "contacts": deal.contacts},
                });
                let id = made(event, n);
                crate::issues::by_itself(tx, call, viewer, id, unjson(filled(fields))?).await?;
            }
            StageAction::Tell { who } => {
                if *who == viewer.actor
                    || !person(tx, workspace, *who).await.is_ok_and(|p| p.human)
                    || !sees(tx, workspace, deal, keeper, *who).await?
                {
                    continue;
                }
                // Two names and an arrow, because the server does not know who reads which language.
                let news = serde_json::json!({
                    "id": made(event, n), "to": who, "notice": true,
                    "question": format!("{} \u{2192} {}", deal.name, &*stage.name),
                    "deadline": now(tx).await? + chrono::Duration::days(30),
                });
                crate::requests::request_ask(tx, call, unjson(news)?).await?;
            }
            StageAction::Set { .. } => {}
        }
    }
    Ok(())
}
/// Without what is null, which an input does not take.
fn filled(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(all) = value.as_object_mut() {
        all.retain(|_, v| !v.is_null());
        for v in all.values_mut() {
            *v = filled(v.take());
        }
    }
    value
}
/// Whether this member is still there and may know the deal. `keeper` is the person of a private one.
async fn sees(
    tx: &mut Tx<'_>,
    workspace: Id,
    deal: &Deal,
    keeper: Id,
    who: Id,
) -> Result<bool, ErrorCode> {
    match person(tx, workspace, who).await {
        Ok(who) => Ok(deal.scope == Scope::Workspace || who.owner == keeper),
        Err(NotFound) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The cases of `backend/common/tests/test_kanban_ordering.py` of Django-CRM do not know private cards.
    #[test]
    fn private_deals_keep_their_neighbours() {
        let id = |n: u128| Id::from_u128(n);
        let to = |all: Vec<(Id, f64)>| all.iter().map(|d| d.1).collect::<Vec<_>>();
        let (s, p) = (false, true);
        let all = |of: &[(f64, bool)]| -> Vec<(Id, f64, bool)> {
            let each = of.iter().enumerate();
            each.map(|(n, d)| (id(n as u128), d.0, d.1)).collect()
        };
        let some = all(&[
            (-9.0, p),
            (-1.0, s),
            (-0.5, p),
            (0.0, s),
            (0.0, p),
            (0.0, s),
            (4.0, p),
        ]);
        let new = to(spread(&some));
        assert_eq!(new, [992.0, 1000.0, 1500.0, 2000.0, 2000.0, 3000.0, 3004.0]);
        assert_eq!(to(spread(&all(&[(1.0, p), (1.0, p)]))), [1.0, 1.0]);
        // Only those between the same two shared ones move.
        let some = all(&[
            (0.0, p),
            (0.0, p),
            (8.0, s),
            (9.0, p),
            (9.0, p),
            (9.0, p),
            (10.0, s),
            (11.0, p),
        ]);
        assert_eq!(
            squeezed(&some, id(4)),
            [(id(3), 8.5), (id(4), 9.0), (id(5), 9.5)]
        );
        assert_eq!(squeezed(&some, id(1)), [(id(0), -1992.0), (id(1), -992.0)]);
        assert_eq!(squeezed(&some, id(7)), [(id(7), 1010.0)]);
        assert_eq!(
            to(squeezed(&all(&[(5.0, p), (5.0, p)]), id(0))),
            [1000.0, 2000.0]
        );
    }
}
