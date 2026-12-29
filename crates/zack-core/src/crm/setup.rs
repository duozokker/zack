//! How a team works with its customers: the settings, the pipelines, its own fields and its views.
//!
//! Settings and the first pipeline are made on first use. A pipeline is one record with its stages
//! in it, and a deal names one of them, so a stage only goes once its deals have another place.
use crate::access::{Get, Viewer, accountable, db, json, object, refuse, rows_by_id, wire, wrong};
use crate::contacts::some;
use crate::crm::links;
use crate::projects::guard;
use crate::sync::{Audience, Frame, Origin, bump_epoch, diff, hint, next_seq};
use crate::{Call, Core, Tx, company_visible, contact_visible, deal_visible, human_of};
use sqlx::{Row, postgres::PgRow};
use std::collections::{BTreeMap, BTreeSet};
use zack_proto::{ErrorCode::*, crm_fields, *};

/// The largest amount in cents. Ten thousand of them still fit into one sum.
pub(crate) const MOST: i64 = 100_000_000_000_000;

// ---- Reading ----

fn gone(row: &PgRow) -> bool {
    row.get::<Option<Time>, _>("archived_at").is_some()
}
fn pipeline(row: &PgRow) -> Result<Pipeline, ErrorCode> {
    Ok(Pipeline {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        position: row.get("position"),
        stages: row.document("stages")?.ok_or(Unavailable)?,
        goals: some(row.document("goals")?.unwrap_or_default()),
        archived: gone(row),
    })
}
fn field(row: &PgRow) -> Result<Field, ErrorCode> {
    Ok(Field {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        of: row.code("of")?,
        key: row.get("key"),
        name: row.get("name"),
        r#type: row.code("type")?,
        options: some(row.document("options")?.unwrap_or_default()),
        group: row.get("group"),
        required: row.get::<bool, _>("required").then_some(true),
        position: row.get("position"),
        archived: gone(row),
    })
}
fn view(row: &PgRow) -> Result<CrmView, ErrorCode> {
    Ok(CrmView {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        of: row.code("of")?,
        name: row.get("name"),
        layout: row.code("layout")?,
        rules: row.document("rules")?,
        columns: row.get("columns"),
        sort: row.document("sort")?,
        pipeline: row.get("pipeline_id"),
        position: row.get("position"),
        visibility: row.code("visibility")?,
        owner: row.get("owner_id"),
        archived: gone(row),
    })
}

/// Those with these ids, or all of them in the order in which they are shown. Archived ones too:
/// deals of last year still stand in their pipeline.
pub(crate) async fn pipelines(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: Option<&[Id]>,
) -> Result<Vec<Pipeline>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM crm_pipelines WHERE workspace_id=$1 AND ($2::uuid[] IS NULL OR id=ANY($2))
         ORDER BY position,created_at,id",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(pipeline)
    .collect()
}
/// The own fields with these ids, whoever asks.
pub(crate) async fn stored_fields(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Field>, ErrorCode> {
    let sql = "SELECT * FROM crm_fields WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(field).collect()
}
/// The own fields of one kind of record, or of all. Those that are off are there as well, because
/// the records still hold their values.
pub(crate) async fn fields(
    tx: &mut Tx<'_>,
    workspace: Id,
    of: Option<CrmKind>,
) -> Result<Vec<Field>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM crm_fields WHERE workspace_id=$1 AND ($2::text IS NULL OR of=$2)
         ORDER BY of,position,created_at,id",
    )
    .bind(workspace)
    .bind(of.as_ref().map(wire))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(field)
    .collect()
}
/// What this viewer may see of the views with these ids, or of all that are there.
pub(crate) async fn views(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: Option<&[Id]>,
    of: Option<CrmKind>,
) -> Result<Vec<CrmView>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM crm_views WHERE workspace_id=$1
           AND (visibility='workspace' OR owner_id=$2 OR ($4 AND owner_id=$3))
           AND CASE WHEN $5::uuid[] IS NULL THEN archived_at IS NULL ELSE id=ANY($5) END
           AND ($6::text IS NULL OR of=$6)
         ORDER BY of,position,created_at,id",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .bind(of.as_ref().map(wire))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(view)
    .collect()
}
/// Whoever they belong to, for the frame of the running commit.
pub(crate) async fn stored_views(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<CrmView>, ErrorCode> {
    let sql = "SELECT * FROM crm_views WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(view).collect()
}
/// None before the first use.
pub(crate) async fn settings(
    tx: &mut Tx<'_>,
    workspace: Id,
) -> Result<Option<CrmSettings>, ErrorCode> {
    let row = sqlx::query("SELECT * FROM crm_settings WHERE workspace_id=$1 AND id=$1")
        .bind(workspace)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
    let mail = crate::crm::mail::stored(tx, workspace).await?;
    row.map(|row| {
        Ok(CrmSettings {
            id: row.get("id"),
            rev: row.rev_of("rev")?,
            currency: row.get("currency"),
            company_by_mail: row.get("company_by_mail"),
            mail,
        })
    })
    .transpose()
}

pub async fn crm_setup(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CrmSetupInput,
) -> Result<CrmSetupOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = viewer.workspace;
    let deals = matches!(input.of, None | Some(CrmKind::Deal));
    Ok(CrmSetupOutput {
        settings: settings(tx, workspace).await?.ok_or(Unavailable)?,
        pipelines: if deals {
            pipelines(tx, workspace, None).await?
        } else {
            vec![]
        },
        fields: fields(tx, workspace, input.of).await?,
        views: views(tx, &viewer, None, input.of).await?,
    })
}

// ---- The first use ----

/// What every team starts with. The names are words of the team from then on, so they can be changed.
const FIRST: [(&str, StageKind, u8); 7] = [
    ("Appointment", StageKind::Open, 20),
    ("Qualified", StageKind::Open, 40),
    ("Presentation", StageKind::Open, 60),
    ("Decision", StageKind::Open, 80),
    ("Contract sent", StageKind::Open, 90),
    ("Won", StageKind::Won, 100),
    ("Lost", StageKind::Lost, 0),
];

/// Makes the settings and the first pipeline if they are missing. The caller holds the workspace
/// lock, so two servers do this one after the other and the second finds everything there.
pub(crate) async fn first_use(tx: &mut Tx<'_>, workspace: Id) -> Result<bool, ErrorCode> {
    let mut frame = Frame::default();
    let made = sqlx::query(
        "INSERT INTO crm_settings(workspace_id,id) VALUES($1,$1) ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let mut new = made.rows_affected() > 0;
    if new {
        frame.upsert("crm_settings", workspace, Rev::from(1));
    }
    let stages: Vec<DealStage> = FIRST
        .iter()
        .map(|(name, kind, probability)| {
            Ok(DealStage {
                id: Id::new_v4(),
                name: Short::new(name).ok_or(Unavailable)?,
                kind: *kind,
                probability: *probability,
                stale_days: None,
                needs: None,
                on_enter: None,
            })
        })
        .collect::<Result<_, ErrorCode>>()?;
    let made: Option<Id> = sqlx::query_scalar(
        "INSERT INTO crm_pipelines(workspace_id,name,stages) SELECT $1,'Sales',$2
         WHERE NOT EXISTS(SELECT FROM crm_pipelines WHERE workspace_id=$1) RETURNING id",
    )
    .bind(workspace)
    .bind(json(&stages)?)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if let Some(id) = made {
        frame.upsert("crm_pipeline", id, Rev::from(1));
        new = true;
    }
    // Nobody did this, it is only there from now on.
    let origin = Origin {
        workspace,
        actor: Id::nil(),
        connection: None,
    };
    if new {
        crate::backlinks::separate_timelines(tx, workspace, &mut frame).await?;
    }
    frame.stage_any(tx, origin).await?;
    Ok(new)
}
/// The first use through a question, which writes nothing itself. Runs before its transaction.
pub(crate) async fn begin(core: &Core, p: AuthContext) -> Result<(), ErrorCode> {
    {
        let mut tx = core.read(p).await?;
        Viewer::load(&mut tx, p).await?;
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM crm_settings WHERE workspace_id=$1) AND EXISTS(SELECT FROM crm_pipelines WHERE workspace_id=$1)",
        )
        .bind(p.workspace)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        // The question itself is refused if the team does not use this part.
        if ready
            || crate::parts::check(&mut tx, p.workspace, "crm.setup")
                .await
                .is_err()
        {
            crate::access::because(None);
            return Ok(());
        }
    }
    let (mut tx, _) = core.write(p).await?;
    if first_use(&mut tx, p.workspace).await? {
        let seq = next_seq(&mut tx, p.workspace).await?;
        let hint = hint(&mut tx, p.workspace, seq).await?;
        tx.commit().await.map_err(db)?;
        core.publish_hint(hint);
    }
    Ok(())
}

// ---- Own fields ----

/// What a patch makes of the own fields of a record.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Checked {
    pub values: FieldValues,
    /// Keys that no field ever had. They are left out: a save refuses them by name, an import says so.
    pub unknown: Vec<String>,
    /// Names of the fields that a new record of a person must have and has not.
    pub missing: Vec<String>,
    /// Members that a new value names. Whoever calls has to know that they are there.
    pub people: Vec<Id>,
}

/// The own fields of a record after a change: `values` is what it holds now, `patch` what is sent,
/// `own` the fields of its kind with those that are off. The first two come from [`fields`] and the
/// record, so an import asks once and checks thousands.
///
/// A field that is off keeps its value, and so does a record that holds an option nobody can choose
/// any more. All that is wrong is named at once.
///
/// Ported from `validate_payload` and `_coerce_value` in `backend/common/custom_fields.py` of
/// Django-CRM (MIT, 79119dac).
pub(crate) fn check_fields(
    own: &[Field],
    patch: &FieldPatch,
    values: Option<&FieldValues>,
) -> Result<Checked, ErrorCode> {
    let mut done = Checked {
        values: values.cloned().unwrap_or_default(),
        ..Checked::default()
    };
    let mut wrong = vec![];
    for (key, value) in patch {
        let Some(field) = own.iter().find(|f| f.key == *key) else {
            done.unknown.push(key.clone());
            continue;
        };
        // What is off stays as it is. A computer that was offline may not know yet that it is.
        if field.archived {
            continue;
        }
        let held = done.values.get(key);
        if value.as_ref() == held {
            continue;
        }
        match value.as_ref().map(|v| fit(field, v, held)) {
            None | Some(Ok(None)) => {
                done.values.remove(key);
            }
            Some(Ok(Some(value))) => {
                if let (FieldType::Person, FieldValue::Text(id)) = (field.r#type, &value) {
                    done.people.extend(id.parse::<Id>().ok());
                }
                done.values.insert(key.clone(), value);
            }
            Some(Err(takes)) => wrong.push(format!("fields.{key} takes {takes}")),
        }
    }
    if !wrong.is_empty() {
        return Err(refuse(
            InvalidInput,
            format!("{}.", wrong.join(", ")),
            "Read crm.setup for the type and the options of each field.",
        ));
    }
    done.missing = own
        .iter()
        .filter(|f| f.required == Some(true) && !f.archived && !done.values.contains_key(&f.key))
        .map(|f| f.name.clone())
        .collect();
    Ok(done)
}
/// The value as it is stored, nothing for an empty one, or what the field takes instead.
fn fit(
    field: &Field,
    value: &FieldValue,
    held: Option<&FieldValue>,
) -> Result<Option<FieldValue>, String> {
    use FieldType::*;
    // An option that nobody can choose any more stays where it is.
    let stays = |key: &Short<180>| matches!(held, Some(FieldValue::Many(old)) if old.contains(key));
    let mut known = field.clone();
    if let (Choices, FieldValue::Many(all)) = (field.r#type, value) {
        for key in all.iter().filter(|key| stays(key)) {
            let old = Short::new(key).map(|key| FieldOption {
                key,
                name: Short::default(),
            });
            known.options.get_or_insert_default().extend(old);
        }
    }
    let good = match (field.r#type, value) {
        // Postgres has no zero character in a text.
        (_, FieldValue::Text(t)) if t.contains('\0') => false,
        (Money, FieldValue::Number(n)) => n.abs() <= MOST as f64,
        (Mail, FieldValue::Text(t)) => t.is_empty() || mail(t),
        (Link, FieldValue::Text(t)) => link(t),
        _ => true,
    };
    if let Some(value) = good
        .then(|| crm_fields::accept(&known, value).ok())
        .flatten()
    {
        return Ok(value);
    }
    let options = || {
        let all = field.options.iter().flatten();
        let keys: Vec<&str> = all.map(|o| &*o.key).collect();
        keys.join(", ")
    };
    Err(match field.r#type {
        Text | Long | Phone => "text".into(),
        Number | Percent => "a number".into(),
        Money => "whole cents".into(),
        Date => "a day like 2026-12-29".into(),
        Moment => "a moment like 2026-12-29T14:00:00Z".into(),
        Yesno => "true or false".into(),
        Choice => format!("one of {}", options()),
        Choices => format!("a list of {}", options()),
        Mail => "a mail address".into(),
        Link => "a web address".into(),
        Person => "the id of a member".into(),
    })
}
fn mail(text: &str) -> bool {
    let whole = text.len() <= 254 && !text.contains(|c: char| c.is_whitespace() || c == ',');
    whole
        && text
            .split_once('@')
            .is_some_and(|(who, at)| !who.is_empty() && !at.is_empty() && !at.contains('@'))
}
/// An address that a browser opens as a page. Everything else that has a scheme runs or reads something.
fn link(text: &str) -> bool {
    if text.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return false;
    }
    match text.split_once(':') {
        Some((scheme, _)) => {
            let scheme = scheme.to_ascii_lowercase();
            scheme == "http" || scheme == "https" || scheme.contains(['.', '/'])
        }
        None => true,
    }
}
/// Refuses members that are not there, or not any more.
pub(crate) async fn members(
    tx: &mut Tx<'_>,
    workspace: Id,
    people: &[Id],
) -> Result<(), ErrorCode> {
    let all: BTreeSet<Id> = people.iter().copied().collect();
    if all.is_empty() {
        return Ok(());
    }
    let all: Vec<Id> = all.into_iter().collect();
    let here: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM actors WHERE workspace_id=$1 AND id=ANY($2) AND enabled AND archived_at IS NULL",
    )
    .bind(workspace)
    .bind(&all)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if here == all.len() as i64 {
        return Ok(());
    }
    Err(refuse(
        InvalidInput,
        "Somebody who is named here is not a member any more.".into(),
        "Read directory for the members.",
    ))
}
/// [`check_fields`] for one record of the running save, with everything it needs from the database.
/// `new` is whether a person makes the record right now: only they are asked for what is required.
pub(crate) async fn own_fields(
    tx: &mut Tx<'_>,
    workspace: Id,
    of: CrmKind,
    patch: Option<&FieldPatch>,
    values: Option<&FieldValues>,
    new: bool,
) -> Result<FieldValues, ErrorCode> {
    if patch.is_none() && !new {
        return Ok(values.cloned().unwrap_or_default());
    }
    let own = fields(tx, workspace, Some(of)).await?;
    let empty = FieldPatch::new();
    let done = check_fields(&own, patch.unwrap_or(&empty), values)?;
    if !done.unknown.is_empty() {
        return Err(refuse(
            InvalidInput,
            format!("There is no field {}.", done.unknown.join(", ")),
            "Read crm.setup for the keys.",
        ));
    }
    members(tx, workspace, &done.people).await?;
    if new && !done.missing.is_empty() {
        return Err(refuse(
            InvalidInput,
            format!("This is missing: {}.", done.missing.join(", ")),
            "Fill it in and save again.",
        ));
    }
    Ok(done.values)
}

// ---- Saving ----

pub async fn crm_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CrmSaveInput,
) -> Result<CrmSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let mut done = CrmSaveOutput {
        view: None,
        field: None,
        pipeline: None,
        settings: None,
    };
    if input.view.is_none() && !viewer.admin {
        return Err(refuse(
            Forbidden,
            "Fields, pipelines and the settings for customers are for admins.".into(),
            "Ask an owner or an admin of the workspace.",
        ));
    }
    first_use(tx, viewer.workspace).await?;
    if let Some(edit) = input.view {
        done.view = Some(view_save(tx, call, &viewer, edit).await?);
    } else if let Some(edit) = input.field {
        done.field = Some(field_save(tx, call, &viewer, edit).await?);
    } else if let Some(edit) = input.pipeline {
        done.pipeline = Some(pipeline_save(tx, call, &viewer, edit).await?);
    } else if let Some(edit) = input.settings {
        done.settings = Some(settings_save(tx, call, &viewer, edit).await?);
    }
    Ok(done)
}

/// One event for one record that is on every computer.
async fn record<T: serde::Serialize>(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    (kind, id): (&str, Id),
    before: Option<&T>,
    after: &T,
    audience: Audience,
    mut frame: Frame,
) -> Result<(), ErrorCode> {
    let subject = object(kind, id);
    let before = before.map(json).transpose()?;
    let after = json(after)?;
    let rev = after["rev"].as_str().ok_or(Unavailable)?.parse()?;
    let changes = diff(&subject, before.as_ref(), Some(&after));
    // A view that is gone leaves. Fields and pipelines stay with their flag: records still name them.
    if kind == "crm_view" && after["archived"] == true {
        frame.remove(kind, id, rev, audience.clone());
    } else {
        frame.upsert(kind, id, rev);
    }
    frame.event("crm.save", vec![subject], changes, true, audience);
    frame.stage(tx, call.auth).await
}

async fn settings_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    edit: CrmSettingsEdit,
) -> Result<CrmSettings, ErrorCode> {
    let workspace = viewer.workspace;
    let before = settings(tx, workspace).await?.ok_or(Unavailable)?;
    guard(edit.expected, Some(before.rev))?;
    sqlx::query(
        "UPDATE crm_settings SET currency=COALESCE($2,currency),company_by_mail=COALESCE($3,company_by_mail),
           rev=rev+1,updated_at=now() WHERE workspace_id=$1 AND id=$1",
    )
    .bind(workspace)
    .bind(edit.currency.as_deref())
    .bind(edit.company_by_mail)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if edit.new_mail == Some(true) {
        crate::crm::mail::replace(call.core, tx, workspace).await?;
    }
    let saved = settings(tx, workspace).await?.ok_or(Unavailable)?;
    record(
        tx,
        call,
        ("crm_settings", workspace),
        Some(&before),
        &saved,
        Audience::workspace(),
        Frame::default(),
    )
    .await?;
    Ok(saved)
}

/// The rules of `projects::view_save`: anybody tunes a shared view, only whose it is hides or shares it.
async fn view_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    edit: CrmViewEdit,
) -> Result<CrmView, ErrorCode> {
    let workspace = viewer.workspace;
    let held = stored_views(tx, workspace, &[edit.id]).await?.pop();
    let before = views(tx, viewer, Some(&[edit.id]), None).await?.pop();
    // Somebody else's private view looks missing, whatever revision was expected.
    if held.is_some() && before.is_none() {
        return Err(NotFound);
    }
    let old = before.as_ref();
    guard(edit.expected, old.map(|v| v.rev))?;
    if !viewer.human && edit.archived == Some(true) {
        return Err(Forbidden);
    }
    let of = old.map(|v| v.of).or(edit.of).ok_or_else(|| wrong("of"))?;
    if edit.of.is_some_and(|new| new != of) {
        return Err(wrong("of"));
    }
    let name = edit.name.map(|n| n.to_string());
    let name = name
        .or(old.map(|v| v.name.clone()))
        .ok_or_else(|| wrong("name"))?;
    let visibility = edit.visibility.or(old.map(|v| v.visibility));
    let visibility = visibility.unwrap_or(Scope::Private);
    if let Some(old) = old {
        let own = old.owner == viewer.actor || viewer.reads_private_of(old.owner);
        if !own && !viewer.human {
            return Err(Forbidden);
        }
        if old.visibility != visibility {
            let owner = accountable(tx, workspace, old.owner).await?;
            if !viewer.decides_audience(owner) {
                return Err(Forbidden);
            }
        }
    }
    let on = edit.pipeline.unwrap_or(old.and_then(|v| v.pipeline));
    if let Some(on) = on
        && (of != CrmKind::Deal || pipelines(tx, workspace, Some(&[on])).await?.is_empty())
    {
        return Err(wrong("pipeline"));
    }
    let layout = edit.layout.or(old.map(|v| v.layout));
    let own = fields(tx, workspace, Some(of)).await?;
    let can = |name: &str, what: fn(&crm_fields::Known) -> bool| {
        crm_fields::find(of, name, &own).is_some_and(|f| what(&f))
    };
    let ruled = |r: &Rules| {
        let mut all = r.any.iter().flat_map(|g| &g.all);
        all.all(|r| can(&r.field, |f| f.filters()))
    };
    if !edit
        .columns
        .iter()
        .flatten()
        .flatten()
        .all(|c| can(c, |f| f.column()))
    {
        return Err(wrong("columns"));
    }
    if !edit
        .sort
        .iter()
        .flatten()
        .flatten()
        .all(|s| can(&s.field, |f| f.sorts()))
    {
        return Err(wrong("sort"));
    }
    if !edit.rules.iter().flatten().all(ruled) {
        return Err(wrong("rules"));
    }
    let columns = match edit.columns {
        Some(new) => new.map(|all| all.iter().map(|c| c.to_string()).collect()),
        None => old.and_then(|v| v.columns.clone()),
    };
    let rules = edit.rules.unwrap_or(old.and_then(|v| v.rules.clone()));
    let sort = edit.sort.unwrap_or(old.and_then(|v| v.sort.clone()));
    let position = match edit.position.or(old.map(|v| v.position)) {
        Some(position) => position,
        None => behind(tx, viewer, of, visibility).await?,
    };
    let archived = edit.archived.unwrap_or(old.is_some_and(|v| v.archived));
    // What the rules name is for everybody who sees the view. An archived one can wait until it is back.
    let same =
        |v: &CrmView| v.visibility == visibility && v.rules == rules && (archived || !v.archived);
    if visibility == Scope::Workspace
        && !old.is_some_and(same)
        && let Some(rules) = &rules
    {
        let named = links::ruled(rules);
        links::fits(tx, viewer, Some(visibility), &named, "rules").await?;
    }
    let row = sqlx::query(
        "INSERT INTO crm_views AS v(workspace_id,id,owner_id,of,name,layout,rules,columns,sort,pipeline_id,position,visibility,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,CASE WHEN $13 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,layout=excluded.layout,rules=excluded.rules,
           columns=excluded.columns,sort=excluded.sort,pipeline_id=excluded.pipeline_id,position=excluded.position,
           visibility=excluded.visibility,archived_at=excluded.archived_at,rev=v.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(edit.id)
    .bind(viewer.actor)
    .bind(wire(&of))
    .bind(name)
    .bind(wire(&layout.unwrap_or(CrmLayout::List)))
    .bind(rules.as_ref().map(json).transpose()?)
    .bind(columns)
    .bind(sort.as_ref().map(json).transpose()?)
    .bind(on)
    .bind(position)
    .bind(wire(&visibility))
    .bind(archived)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = view(&row)?;
    if old.is_some_and(|b| b.visibility != saved.visibility) {
        bump_epoch(tx, workspace).await?;
    }
    let shared = |v: &CrmView| v.visibility == Scope::Workspace;
    let audience = if shared(&saved) && old.is_none_or(shared) {
        Audience::workspace()
    } else {
        Audience::private(viewer.owner, saved.owner)
    };
    let subject = ("crm_view", saved.id);
    record(tx, call, subject, old, &saved, audience, Frame::default()).await?;
    Ok(saved)
}
/// The place behind all views that this one stands among. The place of a shared one says nothing
/// about private ones, and that of a private one nothing about those of others.
async fn behind(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    of: CrmKind,
    visibility: Scope,
) -> Result<f64, ErrorCode> {
    sqlx::query_scalar(
        "SELECT COALESCE(max(position)+1000,0) FROM crm_views WHERE workspace_id=$1 AND of=$5
           AND (visibility='workspace' OR $6 AND (owner_id=$2 OR $4 AND owner_id=$3))",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(wire(&of))
    .bind(visibility == Scope::Private)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// The place behind all others.
async fn last(
    tx: &mut Tx<'_>,
    workspace: Id,
    table: &str,
    of: Option<CrmKind>,
) -> Result<f64, ErrorCode> {
    let kind = if of.is_some() {
        "of=$2"
    } else {
        "$2::text IS NULL"
    };
    sqlx::query_scalar(&format!(
        "SELECT COALESCE(max(position)+1000,0) FROM {table} WHERE workspace_id=$1 AND {kind}"
    ))
    .bind(workspace)
    .bind(of.as_ref().map(wire))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Whether what is stored for one type can stay as it is for another.
fn alike(from: FieldType, to: FieldType) -> bool {
    use FieldType::*;
    from == to
        || matches!(to, Text | Long) && matches!(from, Text | Long | Mail | Phone | Link)
        || matches!((from, to), (Number, Percent) | (Percent | Money, Number))
}
async fn field_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    edit: FieldEdit,
) -> Result<Field, ErrorCode> {
    let workspace = viewer.workspace;
    let before = stored_fields(tx, workspace, &[edit.id]).await?.pop();
    let old = before.as_ref();
    guard(edit.expected, old.map(|f| f.rev))?;
    let of = old.map(|f| f.of).or(edit.of).ok_or_else(|| wrong("of"))?;
    if of == CrmKind::Task || edit.of.is_some_and(|new| new != of) {
        return Err(wrong("of"));
    }
    let sent = edit.key.map(|k| k.to_string());
    let key = old.map(|f| f.key.clone()).or(sent.clone());
    let key = key.ok_or_else(|| wrong("key"))?;
    if sent.is_some_and(|new| new != key) {
        return Err(wrong("key"));
    }
    let name = edit.name.map(|n| n.to_string());
    let name = name
        .or(old.map(|f| f.name.clone()))
        .ok_or_else(|| wrong("name"))?;
    let kind = edit
        .r#type
        .or(old.map(|f| f.r#type))
        .ok_or_else(|| wrong("type"))?;
    if old.is_none() {
        let all = fields(tx, workspace, Some(of)).await?;
        if all.iter().any(|f| f.key == key) {
            return Err(refuse(
                InvalidTransition,
                format!("There is a field with the key {key} already."),
                "Change that one, or bring it back with archived false if it is off.",
            ));
        }
        // As many as one save of a record can carry.
        if all.len() >= 300 {
            return Err(TooLarge);
        }
    }
    if old.is_some_and(|f| !alike(f.r#type, kind))
        && let Some(seen) = used(tx, viewer, of, &key).await?
    {
        return Err(blocked(
            seen,
            format!("{name} has values already, and they do not fit another type."),
            "Make a new field and switch this one off.",
        ));
    }
    let options = match edit.options {
        Some(new) => new,
        None => old.and_then(|f| f.options.clone()),
    };
    let chosen = matches!(kind, FieldType::Choice | FieldType::Choices);
    let options = options.filter(|_| chosen).unwrap_or_default();
    let keys: BTreeSet<&str> = options.iter().map(|o| &*o.key).collect();
    if chosen && options.is_empty() || keys.len() != options.len() {
        return Err(wrong("options"));
    }
    let group = match edit.group {
        Some(new) => new.and_then(Short::filled),
        None => old.and_then(|f| f.group.clone()),
    };
    let required = edit.required.or(old.and_then(|f| f.required));
    let position = match edit.position.or(old.map(|f| f.position)) {
        Some(position) => position,
        None => last(tx, workspace, "crm_fields", Some(of)).await?,
    };
    let archived = edit.archived.unwrap_or(old.is_some_and(|f| f.archived));
    if archived && of == CrmKind::Deal && old.is_some_and(|f| !f.archived) {
        // Nobody could fill it in any more, so no deal would get into that stage.
        let named = format!("fields.{key}");
        let needs = |s: &DealStage| s.needs.iter().flatten().any(|n| **n == *named);
        let all = pipelines(tx, workspace, None).await?;
        if let Some(stage) = all.iter().flat_map(|p| &p.stages).find(|s| needs(s)) {
            return Err(refuse(
                InvalidTransition,
                format!("The stage {} needs {name}.", &*stage.name),
                "Take it out of the stage first.",
            ));
        }
    }
    if let Some(old) = old.filter(|_| of == CrmKind::Deal) {
        // A stage would ask every deal for a value that it cannot have.
        let new = Field {
            r#type: kind,
            options: Some(options.clone()),
            archived,
            ..old.clone()
        };
        let named = format!("fields.{key}");
        let takes = |field: &Field, value: &FieldValue| {
            let patch = FieldPatch::from([(key.clone(), Some(value.clone()))]);
            let done = check_fields(std::slice::from_ref(field), &patch, None);
            done.is_ok_and(|d| d.values.contains_key(&key))
        };
        let sets = |s: &DealStage| {
            let mut all = s.on_enter.iter().flatten();
            all.any(|a| {
                matches!(a, StageAction::Set { field, value }
                    if **field == *named && takes(old, value) && !takes(&new, value))
            })
        };
        let all = pipelines(tx, workspace, None).await?;
        if let Some(stage) = all.iter().flat_map(|p| &p.stages).find(|s| sets(s)) {
            return Err(refuse(
                InvalidTransition,
                format!(
                    "The stage {} sets {name}, and this value would not fit any more.",
                    &*stage.name
                ),
                "Change what the stage does first.",
            ));
        }
    }
    let row = sqlx::query(
        "INSERT INTO crm_fields AS f(workspace_id,id,of,key,name,type,options,\"group\",required,position,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,CASE WHEN $11 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,type=excluded.type,options=excluded.options,
           \"group\"=excluded.\"group\",required=excluded.required,position=excluded.position,
           archived_at=CASE WHEN $11 THEN COALESCE(f.archived_at,now()) END,rev=f.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(edit.id)
    .bind(wire(&of))
    .bind(key)
    .bind(name)
    .bind(wire(&kind))
    .bind(json(&options)?)
    .bind(group)
    .bind(required == Some(true))
    .bind(position)
    .bind(archived)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = field(&row)?;
    let subject = ("crm_field", saved.id);
    let all = Audience::workspace();
    record(tx, call, subject, old, &saved, all, Frame::default()).await?;
    Ok(saved)
}
/// A refusal because records are in the way. Those that the caller cannot see are not counted out
/// loud, so nobody learns from it that there are any.
fn blocked(seen: bool, why: String, next: &'static str) -> ErrorCode {
    let why = match seen {
        true => why,
        false => "Records you cannot see may be in the way.".into(),
    };
    refuse(InvalidTransition, why, next)
}
/// Whether any record holds something under this key, and whether the caller sees one of them.
async fn used(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    of: CrmKind,
    key: &str,
) -> Result<Option<bool>, ErrorCode> {
    let (from, seen) = match of {
        CrmKind::Contact => ("contacts k", contact_visible!()),
        CrmKind::Company => ("companies c", company_visible!()),
        CrmKind::Deal => ("deals d", deal_visible!()),
        CrmKind::Task => return Ok(None),
    };
    sqlx::query_scalar(&format!(
        "SELECT bool_or({seen}) FROM {from} WHERE workspace_id=$1 AND fields ? $5"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(key)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

async fn pipeline_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    edit: PipelineEdit,
) -> Result<Pipeline, ErrorCode> {
    let workspace = viewer.workspace;
    let all = pipelines(tx, workspace, None).await?;
    let old = all.iter().find(|p| p.id == edit.id);
    guard(edit.expected, old.map(|p| p.rev))?;
    let name = edit.name.map(|n| n.to_string());
    let name = name
        .or(old.map(|p| p.name.clone()))
        .ok_or_else(|| wrong("name"))?;
    let stages = edit.stages.or(old.map(|p| p.stages.clone()));
    let stages = stages.ok_or_else(|| wrong("stages"))?;
    let goals = edit.goals.or(old.and_then(|p| p.goals.clone()));
    let mut goals = goals.unwrap_or_default();
    // A goal is one of a person, like the deals that count for it.
    for goal in &mut goals {
        if let Ok(person) = accountable(tx, workspace, goal.person).await {
            goal.person = person;
        }
    }
    let known: &[DealStage] = old.map_or(&[], |p| &p.stages);
    check_stages(tx, workspace, &all, edit.id, known, &stages).await?;
    check_goals(tx, workspace, old, &goals).await?;
    let position = match edit.position.or(old.map(|p| p.position)) {
        Some(position) => position,
        None => last(tx, workspace, "crm_pipelines", None).await?,
    };
    let archived = edit.archived.unwrap_or(old.is_some_and(|p| p.archived));
    if archived && old.is_none_or(|p| !p.archived) {
        if !all.iter().any(|p| p.id != edit.id && !p.archived) {
            return Err(refuse(
                InvalidTransition,
                "This is the only pipeline.".into(),
                "Make another one first.",
            ));
        }
        let open: Option<bool> = sqlx::query_scalar(concat!(
            "SELECT bool_or(",
            deal_visible!(),
            ") FROM deals d WHERE d.workspace_id=$1 AND d.pipeline_id=$5 AND d.state='open' AND d.archived_at IS NULL"
        ))
        .bind(workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(edit.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if let Some(seen) = open {
            return Err(blocked(
                seen,
                "There are open deals in this pipeline.".into(),
                "Win, lose or move them first.",
            ));
        }
    }
    let row = sqlx::query(
        "INSERT INTO crm_pipelines AS p(workspace_id,id,name,position,stages,goals,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,CASE WHEN $7 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,position=excluded.position,stages=excluded.stages,
           goals=excluded.goals,archived_at=CASE WHEN $7 THEN COALESCE(p.archived_at,now()) END,
           rev=p.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(edit.id)
    .bind(name)
    .bind(position)
    .bind(json(&stages)?)
    .bind(json(&goals)?)
    .bind(archived)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = pipeline(&row)?;
    let moved = edit.moved.unwrap_or_default();
    let mut frame = Frame::default();
    rehome(tx, viewer, known, &saved, &moved, &mut frame).await?;
    let subject = ("crm_pipeline", saved.id);
    record(tx, call, subject, old, &saved, Audience::workspace(), frame).await?;
    Ok(saved)
}

/// Deals of a stage that is not there any more go where `moved` says. Their clock runs on, because
/// nothing happened to them, and their way through the pipeline gets its line. The places of shared
/// ones say nothing about private ones.
///
/// Ported from `deleteStage` in `src/features/pipelines/stageActions.ts` of warpdrive (MIT, 0040c18f):
/// deals have to be moved, never by themselves, and keep `stage_entered_at`.
async fn rehome(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    known: &[DealStage],
    saved: &Pipeline,
    moved: &BTreeMap<Id, Id>,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    let now = |id: Id| saved.stages.iter().find(|s| s.id == id);
    for old in known {
        if let Some(new) = now(old.id)
            && new.kind == old.kind
        {
            continue;
        }
        let used: Option<bool> = sqlx::query_scalar(concat!(
            "SELECT bool_or(",
            deal_visible!(),
            ") FROM deals d WHERE d.workspace_id=$1 AND d.pipeline_id=$5 AND d.stage_id=$6"
        ))
        .bind(viewer.workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(saved.id)
        .bind(old.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        let Some(seen) = used else {
            continue;
        };
        if now(old.id).is_some() {
            return Err(blocked(
                seen,
                format!(
                    "There are deals in {}, so it stays open, won or lost as it is.",
                    &*old.name
                ),
                "Make a new stage and move them there.",
            ));
        }
        let to = moved.get(&old.id).and_then(|to| now(*to));
        let Some(to) = to.filter(|to| to.kind == old.kind) else {
            return Err(blocked(
                seen,
                format!("There are deals in {}.", &*old.name),
                "Say in moved to which other stage they go. It has to be open, won or lost like this one.",
            ));
        };
        let rows: Vec<super::deals::Follows> = sqlx::query_as(
            concat!(
            "WITH goes AS (SELECT o.*,row_number() OVER (PARTITION BY o.keeper ORDER BY o.position,o.id) AS n
                FROM (SELECT d.id,d.position,CASE WHEN d.scope='private' THEN ",
            human_of!("d.workspace_id", "d.creator_id"),
            " END AS keeper FROM deals d WHERE d.workspace_id=$1 AND d.pipeline_id=$2 AND d.stage_id=$3) o),
              shared AS (SELECT COALESCE((SELECT max(position) FROM deals WHERE workspace_id=$1 AND stage_id=$4 AND scope='workspace'),0) AS after,
                (SELECT count(*) FROM goes WHERE keeper IS NULL) AS n),
              place AS (SELECT g.id,1000*g.n+CASE WHEN g.keeper IS NULL THEN s.after ELSE greatest(s.after+1000*s.n,
                  (SELECT max(d.position) FROM deals d WHERE d.workspace_id=$1 AND d.stage_id=$4 AND d.scope='private' AND g.keeper=",
            human_of!("d.workspace_id", "d.creator_id"),
            ")) END AS place FROM goes g,shared s),
              went AS (UPDATE deals d SET stage_id=$4,position=place.place,rev=rev+1,updated_at=now()
                FROM place WHERE d.workspace_id=$1 AND d.id=place.id RETURNING d.id,d.rev,d.state,d.scope='private' AS private,d.creator_id),
              line AS (INSERT INTO deal_moves(workspace_id,deal_id,from_pipeline,from_stage,pipeline_id,stage_id,state,actor_id)
                SELECT $1,id,$2,$3,$2,$4,state,$5 FROM went)
             SELECT id,rev,private,creator_id FROM went ORDER BY id"),
        )
        .bind(viewer.workspace)
        .bind(saved.id)
        .bind(old.id)
        .bind(to.id)
        .bind(viewer.actor)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        super::deals::follow(tx, viewer.workspace, "deal", rows, frame).await?;
    }
    Ok(())
}

/// Every stage makes sense, and what it asks for or does exists. What was there before is not asked
/// again, or nobody could rename a stage after somebody left the team.
async fn check_stages(
    tx: &mut Tx<'_>,
    workspace: Id,
    all: &[Pipeline],
    pipeline: Id,
    known: &[DealStage],
    stages: &[DealStage],
) -> Result<(), ErrorCode> {
    let others = all.iter().filter(|p| p.id != pipeline);
    let others: BTreeSet<Id> = others.flat_map(|p| &p.stages).map(|s| s.id).collect();
    let own = fields(tx, workspace, Some(CrmKind::Deal)).await?;
    let mut people = vec![];
    for stage in stages {
        let before = known.iter().find(|s| s.id == stage.id);
        let sure = match stage.kind {
            StageKind::Open => true,
            StageKind::Won => stage.probability == 100,
            StageKind::Lost => stage.probability == 0,
        };
        let days = stage
            .stale_days
            .is_none_or(|days| (1..=3650).contains(&days));
        if others.contains(&stage.id) || !sure || !days {
            return Err(refuse(
                InvalidInput,
                format!("The stage {} does not fit.", &*stage.name),
                "Won is always 100 percent and lost 0. stale_days is between 1 and 3650. A stage has an id of its own.",
            ));
        }
        let held = |name: &Short<80>| {
            before.is_some_and(|b| b.needs.iter().flatten().any(|old| old == name))
        };
        for need in stage.needs.iter().flatten() {
            let there = match need.strip_prefix("fields.") {
                Some(key) => own.iter().any(|f| f.key == key && !f.archived),
                None => super::deals::needed(need),
            };
            if !there && !held(need) {
                return Err(refuse(
                    InvalidInput,
                    format!("{} needs a field that no deal has.", &*stage.name),
                    "Name a field of a deal that can be changed, or fields.KEY.",
                ));
            }
        }
        for action in stage.on_enter.iter().flatten() {
            if before.is_some_and(|b| b.on_enter.iter().flatten().any(|old| old == action)) {
                continue;
            }
            let fits = match action {
                StageAction::Task {
                    title, days, to, ..
                } => {
                    people.extend(*to);
                    !title.is_empty() && *days <= 3650
                }
                StageAction::Tell { who } => {
                    people.push(*who);
                    true
                }
                StageAction::Set { field, value } => match field.strip_prefix("fields.") {
                    Some(key) => {
                        let patch = FieldPatch::from([(key.to_owned(), Some(value.clone()))]);
                        let done = check_fields(&own, &patch, None)?;
                        people.extend(&done.people);
                        done.values.contains_key(key)
                    }
                    None => super::deals::settable(field, value),
                },
            };
            if !fits {
                return Err(refuse(
                    InvalidInput,
                    format!("{} cannot do this when a deal comes in.", &*stage.name),
                    "A task has a title and at most 3650 days. Set takes a field that every deal has once, never the stage, or fields.KEY, with a value that fits.",
                ));
            }
        }
    }
    members(tx, workspace, &people).await
}
async fn check_goals(
    tx: &mut Tx<'_>,
    workspace: Id,
    old: Option<&Pipeline>,
    goals: &[Goal],
) -> Result<(), ErrorCode> {
    let each: BTreeSet<_> = goals
        .iter()
        .map(|g| (g.person, &g.money.currency))
        .collect();
    if each.len() != goals.len() || goals.iter().any(|g| g.money.cents > MOST) {
        return Err(wrong("goals"));
    }
    let had = |person: Id| {
        let mut held = old.iter().flat_map(|p| p.goals.iter().flatten());
        held.any(|g| g.person == person)
    };
    let new = goals.iter().map(|g| g.person).filter(|p| !had(*p));
    members(tx, workspace, &new.collect::<Vec<_>>()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn own(key: &str, kind: FieldType, more: impl FnOnce(&mut Field)) -> Field {
        let mut field = Field {
            id: Id::new_v4(),
            rev: Rev::from(1),
            of: CrmKind::Deal,
            key: key.into(),
            name: key.to_uppercase(),
            r#type: kind,
            options: None,
            group: None,
            required: None,
            position: 0.0,
            archived: false,
        };
        more(&mut field);
        field
    }
    fn options(keys: &[&str]) -> Option<Vec<FieldOption>> {
        let one = |k: &&str| FieldOption {
            key: Short::new(k).unwrap(),
            name: Short::new(k).unwrap(),
        };
        Some(keys.iter().map(one).collect())
    }
    fn patch(all: serde_json::Value) -> FieldPatch {
        serde_json::from_value(all).unwrap()
    }
    fn values(all: serde_json::Value) -> FieldValues {
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn a_value_fits_its_type_or_is_refused() {
        use FieldType::*;
        let member = "0198a000-0000-7000-8000-000000000001";
        for (kind, good, bad) in [
            (
                Text,
                vec![(json!("a"), json!("a"))],
                vec![json!(1), json!("a\0b")],
            ),
            (
                Number,
                vec![(json!(1.5), json!(1.5))],
                vec![json!("1.5"), json!(true)],
            ),
            (
                Money,
                vec![(json!(1250), json!(1250.0))],
                vec![json!(12.5), json!(1e15)],
            ),
            (
                Yesno,
                vec![(json!(false), json!(false))],
                vec![json!("yes"), json!(1)],
            ),
            (
                Date,
                vec![(json!("2026-01-02"), json!("2026-01-02"))],
                vec![json!("2026-1-2"), json!("29.12.2026"), json!("2026-02-30")],
            ),
            (
                Moment,
                vec![(
                    json!("2026-12-29T15:00:00+01:00"),
                    json!("2026-12-29T14:00:00Z"),
                )],
                vec![json!("2026-12-29"), json!("now")],
            ),
            (
                Choice,
                vec![(json!("a"), json!("a"))],
                vec![json!("c"), json!(["a"])],
            ),
            (
                Choices,
                vec![(json!(["b", "a", "b"]), json!(["b", "a"]))],
                vec![json!(["a", "c"]), json!("a")],
            ),
            (
                Mail,
                vec![(json!("ada@example.com"), json!("ada@example.com"))],
                vec![json!("ada"), json!("a b@example.com"), json!("a@b@c")],
            ),
            (
                Phone,
                vec![(json!("+49 30 1"), json!("+49 30 1"))],
                vec![json!(49)],
            ),
            (
                Link,
                vec![
                    (
                        json!("https://example.com/a"),
                        json!("https://example.com/a"),
                    ),
                    (json!("example.com:80/a"), json!("example.com:80/a")),
                ],
                vec![
                    json!("javascript:alert(1)"),
                    json!("file:///etc"),
                    json!("a b"),
                ],
            ),
            (
                Person,
                vec![(json!(member), json!(member))],
                vec![json!("Ada")],
            ),
        ] {
            let field = own("x", kind, |f| f.options = options(&["a", "b"]));
            let check = |v: &serde_json::Value| {
                check_fields(
                    std::slice::from_ref(&field),
                    &patch(json!({ "x": v })),
                    None,
                )
            };
            for (sent, kept) in good {
                let done = check(&sent).unwrap();
                assert_eq!(done.values, values(json!({ "x": kept })), "{kind:?} {sent}");
                assert_eq!(done.people.len(), usize::from(kind == Person));
            }
            for sent in bad {
                assert_eq!(check(&sent), Err(InvalidInput), "{kind:?} {sent}");
            }
        }
    }

    // The cases of `backend/common/tests/test_custom_fields.py` of Django-CRM (MIT, 79119dac).
    #[test]
    fn what_a_record_holds_stays_unless_somebody_changes_it() {
        let all = [
            own("size", FieldType::Choice, |f| {
                f.options = options(&["s", "m"])
            }),
            own("old", FieldType::Text, |f| f.archived = true),
            own("must", FieldType::Text, |f| f.required = Some(true)),
            own("gone", FieldType::Text, |f| {
                (f.required, f.archived) = (Some(true), true)
            }),
        ];
        let held = values(json!({"size":"xl","old":"kept","must":"here"}));
        let check = |sent| check_fields(&all, &patch(sent), Some(&held)).unwrap();
        // Nothing sent, or everything sent back as it was: an option that is gone is no reason to refuse.
        for sent in [json!({}), json!({"size":"xl","old":"kept","must":"here"})] {
            let done = check(sent);
            assert_eq!((&done.values, done.missing.len()), (&held, 0));
        }
        // A field that is off cannot be written, and does not lose what it has.
        assert_eq!(check(json!({"old":"new"})).values, held);
        assert_eq!(check(json!({ "old": null })).values, held);
        // Empty means nothing there.
        for empty in [json!(null), json!(""), json!("  ")] {
            let done = check(json!({ "must": empty }));
            assert_eq!(done.values, values(json!({"size":"xl","old":"kept"})));
            assert_eq!(done.missing, ["MUST"]);
        }
        // A key that nobody has is left out and named.
        let done = check(json!({"nothing":"x","size":"m"}));
        assert_eq!(done.unknown, ["nothing"]);
        let new = json!({"size":"m","old":"kept","must":"here"});
        assert_eq!(done.values, values(new));
    }
}
