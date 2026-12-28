//! Projects and the small records that structure issues.

use crate::access::{
    Cursor, Get, Viewer, accountable, db, json, object, page_size, person, total, wire, wrong,
};
use crate::backlinks::Around;
use crate::issues::{Draft, propose};
use crate::rights::{self, Saved};
use crate::sync::{Audience, Frame, bump_epoch, diff};
use crate::{Call, Tx};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode::*, *};

fn project(row: &PgRow) -> Result<Project, ErrorCode> {
    Ok(Project {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        slug: row.get("slug"),
        tier: row.code("tier")?,
        side: row.maybe("side")?,
        goal: row.get("goal"),
        lead_id: row.get("lead_id"),
        start_date: row.get("start_date"),
        target_date: row.get("target_date"),
        health: row.code("health")?,
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}
fn milestone(row: &PgRow) -> Result<Milestone, ErrorCode> {
    Ok(Milestone {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        project: row.get("project_id"),
        name: row.get("name"),
        due_on: row.get("due_on"),
    })
}
fn cycle(row: &PgRow) -> Result<Cycle, ErrorCode> {
    Ok(Cycle {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        project: row.get("project_id"),
        name: row.get("name"),
        start: row.get("start_date"),
        end: row.get("end_date"),
    })
}
fn label(row: &PgRow) -> Result<Label, ErrorCode> {
    Ok(Label {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        color: row.get("color"),
    })
}
fn view(row: &PgRow) -> Result<View, ErrorCode> {
    Ok(View {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        filter: row.document("filter")?.ok_or(Unavailable)?,
        layout: row.code("layout")?,
        visibility: row.code("visibility")?,
        owner: row.get("owner_id"),
    })
}

pub(crate) async fn projects(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Project>, ErrorCode> {
    sqlx::query("SELECT * FROM projects WHERE workspace_id=$1 AND id=ANY($2) ORDER BY id")
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?
        .iter()
        .map(project)
        .collect()
}
/// By own id or by project.
pub(crate) async fn milestones(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
    projects: &[Id],
) -> Result<Vec<Milestone>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM milestones WHERE workspace_id=$1 AND (id=ANY($2) OR project_id=ANY($3)) AND archived_at IS NULL
         ORDER BY due_on NULLS LAST,id",
    )
    .bind(workspace)
    .bind(ids)
    .bind(projects)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(milestone)
    .collect()
}
pub(crate) async fn cycles(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
    projects: &[Id],
) -> Result<Vec<Cycle>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM cycles WHERE workspace_id=$1 AND (id=ANY($2) OR project_id=ANY($3)) AND archived_at IS NULL
         ORDER BY start_date,id",
    )
    .bind(workspace)
    .bind(ids)
    .bind(projects)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(cycle)
    .collect()
}
pub(crate) async fn labels(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Label>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM labels WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL ORDER BY id",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(label)
    .collect()
}
pub(crate) async fn views(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<View>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM saved_views WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL
           AND (visibility='workspace' OR owner_id=$3 OR ($5 AND owner_id=$4)) ORDER BY id",
    )
    .bind(viewer.workspace)
    .bind(ids)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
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
) -> Result<Vec<View>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM saved_views WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(view)
    .collect()
}

pub async fn project_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ProjectListInput,
) -> Result<ProjectListOutput, ErrorCode> {
    let workspace = call.auth.workspace;
    let limit = page_size(input.limit)?;
    let cursors = Cursor::new(call.auth, &("project.list", input.id, input.archived))?;
    let after: Option<Id> = cursors.read(input.cursor.as_deref())?;
    // Naming a project finds it either way. A plain list shows active work.
    let archived = input.archived.or(input.id.is_none().then_some(false));
    let rows = sqlx::query(
        "WITH found AS (SELECT *,count(*) OVER () AS total FROM projects WHERE workspace_id=$1
           AND ($2::uuid IS NULL OR id=$2) AND ($3::boolean IS NULL OR (archived_at IS NOT NULL)=$3))
         SELECT * FROM found WHERE ($4::uuid IS NULL OR id>$4) ORDER BY id LIMIT $5",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(archived)
    .bind(after)
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = total(&rows)?;
    let more = rows.len() as i64 > limit;
    let found = rows
        .iter()
        .take(limit as usize)
        .map(project)
        .collect::<Result<Vec<_>, _>>()?;
    let ids: Vec<Id> = found.iter().map(|p| p.id).collect();
    let (milestones, cycles) = (
        milestones(tx, workspace, &[], &ids).await?,
        cycles(tx, workspace, &[], &ids).await?,
    );
    Ok(List {
        cursor: match ids.last() {
            Some(last) if more => Some(cursors.write(last)?),
            _ => None,
        },
        items: found
            .into_iter()
            .map(|p| ProjectDetail {
                milestones: milestones
                    .iter()
                    .filter(|m| m.project == p.id)
                    .cloned()
                    .collect(),
                cycles: cycles
                    .iter()
                    .filter(|c| c.project == Some(p.id))
                    .cloned()
                    .collect(),
                id: p.id,
                rev: p.rev,
                name: p.name,
                slug: p.slug,
                tier: p.tier,
                side: p.side,
                health: p.health,
                archived: p.archived,
            })
            .collect(),
        total_count,
    })
}

/// What a suggested change would replace. None once the record is gone.
pub async fn current(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    op: ProposalOp,
    id: Id,
) -> Result<Option<serde_json::Value>, ErrorCode> {
    let found = match op {
        ProposalOp::ProjectSave => projects(tx, viewer.workspace, &[id])
            .await?
            .pop()
            .map(|p| json(&p)),
        ProposalOp::LabelSave => labels(tx, viewer.workspace, &[id])
            .await?
            .pop()
            .map(|l| json(&l)),
        _ => None,
    };
    found.transpose()
}

/// Zero creates, a positive revision replaces exactly that version.
pub(crate) fn guard(expected: Rev, current: Option<Rev>) -> Result<(), ErrorCode> {
    match (expected, current) {
        (Rev::ZERO, None) => Ok(()),
        (Rev::ZERO, Some(_)) => Err(StaleRevision),
        (_, None) => Err(NotFound),
        (e, Some(c)) if e == c => Ok(()),
        _ => Err(StaleRevision),
    }
}

struct Entry<'a, T> {
    op: &'a str,
    kind: &'a str,
    id: Id,
    before: Option<T>,
    after: &'a T,
    audience: Audience,
}
async fn record<T: serde::Serialize>(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    saved: Entry<'_, T>,
) -> Result<(), ErrorCode> {
    let subject = object(saved.kind, saved.id);
    let before = saved.before.as_ref().map(json).transpose()?;
    let after = json(saved.after)?;
    let rev = after["rev"].as_str().ok_or(Unavailable)?.parse()?;
    let changes = diff(&subject, before.as_ref(), Some(&after));
    let mut frame = Frame::default();
    frame.event(saved.op, vec![subject], changes, true, saved.audience);
    frame.upsert(saved.kind, saved.id, rev);
    frame.stage(tx, call.auth).await
}

pub async fn project_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ProjectSaveInput,
) -> Result<Saved<ProjectSaveOutput>, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = call.auth.workspace;
    if input.side.is_some() && input.tier != Tier::Produkt {
        return Err(wrong("side"));
    }
    if input.name.trim().is_empty() {
        return Err(wrong("name"));
    }
    if input.slug.trim().is_empty() {
        return Err(wrong("slug"));
    }
    if matches!((input.start_date,input.target_date),(Some(s),Some(t)) if t<s) {
        return Err(wrong("target_date"));
    }
    let before = projects(tx, workspace, &[input.id]).await?.pop();
    guard(input.expected, before.as_ref().map(|p| p.rev))?;
    if let Some(lead) = input.lead_id
        && before.as_ref().and_then(|p| p.lead_id) != Some(lead)
    {
        person(tx, workspace, lead)
            .await
            .map_err(|_| wrong("lead_id"))?;
    }
    // Issues keep a side only while their project is a product.
    if input.tier != Tier::Produkt {
        let sided: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND project_id=$2 AND side IS NOT NULL AND archived_at IS NULL)",
        )
        .bind(workspace)
        .bind(input.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if sided {
            return Err(wrong("tier"));
        }
    }
    // Said now, not to somebody who already agreed to the suggestion.
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM projects WHERE workspace_id=$1 AND slug=$2 AND id<>$3)",
    )
    .bind(workspace)
    .bind(&input.slug)
    .bind(input.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if taken {
        return Err(wrong("slug"));
    }
    let subject = object("project", input.id);
    let lead = before.as_ref().and_then(|p| p.lead_id);
    if let Some(reviewer) =
        rights::asks(tx, &viewer, call.waits, &subject, before.is_some(), lead).await?
    {
        let draft = Draft {
            kind: ProposalKind::Suggestion,
            op: ProposalOp::ProjectSave,
            target: input.id,
            base: input.expected,
            reviewer,
            evidence: input.evidence.clone(),
            input: TypedInput::ProjectSave(input),
            private: false,
        };
        return Ok(Saved::waiting(propose(tx, call, &viewer, draft).await?));
    }
    let slugs: Vec<&str> = before
        .iter()
        .map(|p| p.slug.as_str())
        .chain([input.slug.as_str()])
        .collect();
    let around = Around::project(tx, workspace, input.id, &slugs).await?;
    let row = sqlx::query(
        "INSERT INTO projects(workspace_id,id,name,slug,tier,side,goal,lead_id,start_date,target_date,health,archived_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,CASE WHEN $12 THEN now() END)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,slug=excluded.slug,tier=excluded.tier,side=excluded.side,
           goal=excluded.goal,lead_id=excluded.lead_id,start_date=excluded.start_date,target_date=excluded.target_date,
           health=excluded.health,archived_at=CASE WHEN $12 THEN COALESCE(projects.archived_at,now()) END,
           rev=projects.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(&input.name)
    .bind(&input.slug)
    .bind(wire(&input.tier))
    .bind(input.side.as_ref().map(wire))
    .bind(&input.goal)
    .bind(input.lead_id)
    .bind(input.start_date)
    .bind(input.target_date)
    .bind(wire(&input.health))
    .bind(input.archived)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = project(&row)?;
    zack_memory::index::refresh(tx, workspace, EntityKind::Project, saved.id).await?;
    let mut pages = Frame::default();
    around.touch(tx, workspace, &mut pages, false).await?;
    record(
        tx,
        call,
        Entry {
            op: "project.save",
            kind: "project",
            id: saved.id,
            before,
            after: &saved,
            audience: Audience::workspace(),
        },
    )
    .await?;
    pages.stage_any(tx, call.auth).await?;
    Ok(Saved::Done(saved))
}

pub async fn milestone_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: MilestoneSaveInput,
) -> Result<MilestoneSaveOutput, ErrorCode> {
    let workspace = call.auth.workspace;
    if projects(tx, workspace, &[input.project]).await?.is_empty() {
        return Err(NotFound);
    }
    let before = milestones(tx, workspace, &[input.id], &[]).await?.pop();
    guard(input.expected, before.as_ref().map(|m| m.rev))?;
    // Issues point at (project, milestone) together, so a used milestone cannot change project.
    let row = sqlx::query(
        "INSERT INTO milestones(workspace_id,id,project_id,name,due_on) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,due_on=excluded.due_on,
           rev=milestones.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(input.project)
    .bind(&input.name)
    .bind(input.due_on)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = milestone(&row)?;
    record(
        tx,
        call,
        Entry {
            op: "milestone.save",
            kind: "milestone",
            id: saved.id,
            before,
            after: &saved,
            audience: Audience::workspace(),
        },
    )
    .await?;
    Ok(saved)
}

pub async fn cycle_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CycleSaveInput,
) -> Result<CycleSaveOutput, ErrorCode> {
    let workspace = call.auth.workspace;
    if input.start >= input.end {
        return Err(wrong("end"));
    }
    if let Some(id) = input.project
        && projects(tx, workspace, &[id]).await?.is_empty()
    {
        return Err(NotFound);
    }
    let before = cycles(tx, workspace, &[input.id], &[]).await?.pop();
    guard(input.expected, before.as_ref().map(|c| c.rev))?;
    let row = sqlx::query(
        "INSERT INTO cycles(workspace_id,id,project_id,name,start_date,end_date) VALUES($1,$2,$3,$4,$5,$6)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,
           start_date=excluded.start_date,end_date=excluded.end_date,rev=cycles.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(input.project)
    .bind(&input.name)
    .bind(input.start)
    .bind(input.end)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = cycle(&row)?;
    record(
        tx,
        call,
        Entry {
            op: "cycle.save",
            kind: "cycle",
            id: saved.id,
            before,
            after: &saved,
            audience: Audience::workspace(),
        },
    )
    .await?;
    Ok(saved)
}

pub async fn label_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: LabelSaveInput,
) -> Result<Saved<LabelSaveOutput>, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let workspace = call.auth.workspace;
    if input.color.trim().is_empty() {
        return Err(wrong("color"));
    }
    let before = labels(tx, workspace, &[input.id]).await?.pop();
    guard(input.expected, before.as_ref().map(|l| l.rev))?;
    let subject = object("label", input.id);
    if let Some(reviewer) =
        rights::asks(tx, &viewer, call.waits, &subject, before.is_some(), None).await?
    {
        let draft = Draft {
            kind: ProposalKind::Suggestion,
            op: ProposalOp::LabelSave,
            target: input.id,
            base: input.expected,
            reviewer,
            evidence: input.evidence.clone(),
            input: TypedInput::LabelSave(input),
            private: false,
        };
        return Ok(Saved::waiting(propose(tx, call, &viewer, draft).await?));
    }
    let row = sqlx::query(
        "INSERT INTO labels(workspace_id,id,name,color) VALUES($1,$2,$3,$4)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,color=excluded.color,
           rev=labels.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(&input.name)
    .bind(&input.color)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = label(&row)?;
    record(
        tx,
        call,
        Entry {
            op: "label.save",
            kind: "label",
            id: saved.id,
            before,
            after: &saved,
            audience: Audience::workspace(),
        },
    )
    .await?;
    Ok(Saved::Done(saved))
}

pub async fn view_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ViewSaveInput,
) -> Result<ViewSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM saved_views WHERE workspace_id=$1 AND id=$2)",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let before = views(tx, &viewer, &[input.id]).await?.pop();
    // Somebody else's private view looks missing, whatever revision was expected.
    if before.is_none() && taken {
        return Err(NotFound);
    }
    guard(input.expected, before.as_ref().map(|v| v.rev))?;
    if let Some(old) = &before {
        let own = old.owner == viewer.actor || viewer.reads_private_of(old.owner);
        // Anyone may tune a shared view. Only whose it is takes it private or publishes it.
        if !own && !viewer.human {
            return Err(Forbidden);
        }
        if old.visibility != input.visibility {
            let owner = accountable(tx, viewer.workspace, old.owner).await?;
            if !viewer.decides_audience(owner) {
                return Err(Forbidden);
            }
        }
    }
    let row = sqlx::query(
        "INSERT INTO saved_views(workspace_id,id,owner_id,name,filter,layout,visibility) VALUES($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,filter=excluded.filter,layout=excluded.layout,
           visibility=excluded.visibility,rev=saved_views.rev+1,updated_at=now() RETURNING *",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .bind(viewer.actor)
    .bind(&input.name)
    .bind(json(&input.filter)?)
    .bind(wire(&input.layout))
    .bind(wire(&input.visibility))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = view(&row)?;
    if before
        .as_ref()
        .is_some_and(|b| b.visibility != saved.visibility)
    {
        bump_epoch(tx, viewer.workspace).await?;
    }
    let audience = if saved.visibility == Scope::Workspace
        && before
            .as_ref()
            .is_none_or(|b| b.visibility == Scope::Workspace)
    {
        Audience::workspace()
    } else {
        Audience::private(viewer.owner, saved.owner)
    };
    record(
        tx,
        call,
        Entry {
            op: "view.save",
            kind: "saved_view",
            id: saved.id,
            before,
            after: &saved,
            audience,
        },
    )
    .await?;
    Ok(saved)
}
